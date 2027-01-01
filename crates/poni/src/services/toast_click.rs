//! A notification clicked the way Windows clicks it: the app is told what was
//! clicked (the toast's `launch` text), so it opens that chat and not only
//! itself. Apps that take this register a COM class, their "toast activator";
//! Windows calls its `INotificationActivationCallback`, and so does this.
//!
//! The class is only looked for on a click, where Windows keeps it: the
//! registry (`AppUserModelId\<id>`), a packaged app's manifest, or the Start
//! menu shortcut of a desktop app. It is only ever run in the app's own
//! process (`CLSCTX_LOCAL_SERVER`): no other app's code loads into Hihu.
//! The launch text can name people and is never logged.

use crate::services::wpndb;
use std::path::{Path, PathBuf};
use windows::core::{w, GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS};
use windows::Win32::Storage::EnhancedStorage::{PKEY_AppUserModel_ID, PKEY_AppUserModel_ToastActivatorCLSID};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
use windows::Win32::System::Com::{CoAllowSetForegroundWindow, CoCreateInstance, CLSCTX_LOCAL_SERVER};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT};
use windows::Win32::UI::Shell::{FOLDERID_CommonPrograms, FOLDERID_Programs};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

/// The longest launch text passed on (bytes).
const MAX_LAUNCH: usize = 8 << 10;
/// The largest package manifest read (bytes).
const MAX_MANIFEST: u64 = 1 << 20;
/// How far the Start menu is walked: folders deep, and entries in all.
const MAX_DEPTH: u32 = 4;
const MAX_ENTRIES: u32 = 4000;

/// Hand notification `id` to `app_id`'s toast activator. False when there is
/// nothing to hand over or it didn't work: the caller opens the app instead.
/// Needs a COM apartment (the "poni-shell" thread).
pub fn activate(app_id: &str, id: u32) -> bool {
    if id == 0 {
        return false;
    }
    let Some(launch) = wpndb::payload(id).as_deref().and_then(foreground_launch) else { return false };
    let Some(class) = activator(app_id) else { return false };
    match call(&class, app_id, &launch) {
        Ok(()) => {
            crate::pinfo!("notification: the app took the click");
            true
        }
        Err(e) => {
            crate::pwarn!("notification: the app didn't take the click ({:?})", e.code());
            false
        }
    }
}

fn call(class: &GUID, app_id: &str, launch: &str) -> windows::core::Result<()> {
    unsafe {
        let app: INotificationActivationCallback = CoCreateInstance(class, None, CLSCTX_LOCAL_SERVER)?;
        // So the app may come to the front. Either one failing costs only that.
        let _ = CoAllowSetForegroundWindow(&app, None);
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        app.Activate(&HSTRING::from(app_id), &HSTRING::from(launch), &[])
    }
}

/// The toast's `launch`, when a click on it goes to the app itself
/// (`activationType` absent or "foreground") and it is not too long.
fn foreground_launch(xml: &str) -> Option<String> {
    let tag = wpndb::toast_tag(xml)?;
    if wpndb::attr(tag, "activationType").is_some_and(|t| t != "foreground") {
        return None;
    }
    wpndb::attr(tag, "launch").filter(|l| !l.is_empty() && l.len() <= MAX_LAUNCH && !l.contains('\0'))
}

/// `app_id`'s toast activator class, if it has registered one.
fn activator(app_id: &str) -> Option<GUID> {
    from_registry(app_id).or_else(|| from_package(app_id)).or_else(|| from_shortcut(app_id))
}

/// A class id as written: 8-4-4-4-12 hex digits, with or without braces, and
/// not the null one.
fn clsid(s: &str) -> Option<GUID> {
    let s = match s.strip_prefix('{') {
        Some(rest) => rest.strip_suffix('}')?,
        None => s,
    };
    let dash = |i| matches!(i, 8 | 13 | 18 | 23);
    if s.len() != 36 || !s.bytes().enumerate().all(|(i, c)| if dash(i) { c == b'-' } else { c.is_ascii_hexdigit() }) {
        return None;
    }
    let n = u128::from_str_radix(&s.replace('-', ""), 16).ok()?;
    (n != 0).then(|| GUID::from_u128(n))
}

fn from_registry(app_id: &str) -> Option<GUID> {
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{app_id}"));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| {
        let mut buf = [0u16; 64];
        let mut size = std::mem::size_of_val(&buf) as u32;
        let r = unsafe { RegGetValueW(hive, &key, w!("CustomActivator"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
        if r != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0)?;
        clsid(&String::from_utf16_lossy(&buf[..end]))
    })
}

/// A packaged app's ("Family!App"): from its package's manifest.
fn from_package(app_id: &str) -> Option<GUID> {
    let (family, app) = app_id.split_once('!')?;
    package_folders(family).into_iter().find_map(|folder| manifest_activator(&read_manifest(&folder.join("AppxManifest.xml"))?, app))
}

/// Where this user's packages of `family` are installed.
fn package_folders(family: &str) -> Vec<PathBuf> {
    let family = HSTRING::from(family);
    let (mut count, mut len) = (0u32, 0u32);
    let r = unsafe { GetPackagesByPackageFamily(&family, &mut count, None, &mut len, PWSTR::null()) };
    if r != ERROR_INSUFFICIENT_BUFFER || count == 0 || count > 64 || len > 64 * 256 {
        return Vec::new();
    }
    let mut names = vec![PWSTR::null(); count as usize];
    let mut buf = vec![0u16; len as usize];
    let r = unsafe { GetPackagesByPackageFamily(&family, &mut count, Some(names.as_mut_ptr()), &mut len, PWSTR(buf.as_mut_ptr())) };
    if r != ERROR_SUCCESS {
        return Vec::new();
    }
    names
        .iter()
        .take(count as usize)
        .filter_map(|name| {
            let mut path = [0u16; 1024];
            let mut n = path.len() as u32;
            let r = unsafe { GetPackagePathByFullName(PCWSTR(name.0), &mut n, PWSTR(path.as_mut_ptr())) };
            if r != ERROR_SUCCESS {
                return None;
            }
            let end = path.iter().position(|&c| c == 0)?;
            Some(PathBuf::from(String::from_utf16_lossy(&path[..end])))
        })
        .collect()
}

fn read_manifest(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(MAX_MANIFEST + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_MANIFEST).then(|| String::from_utf8_lossy(&bytes).into_owned())
}

/// The `ToastActivatorCLSID` in a package manifest, of the `Application`
/// called `app` when there are several.
fn manifest_activator(xml: &str, app: &str) -> Option<GUID> {
    // Each "<Application ...>...</Application>" (not "<Applications>").
    let apps: Vec<&str> = xml
        .match_indices("<Application")
        .map(|(i, m)| (i, &xml[i + m.len()..]))
        .filter(|(_, after)| after.starts_with(|c: char| c.is_whitespace() || c == '>'))
        .map(|(i, _)| {
            let rest = &xml[i..];
            &rest[..rest.find("</Application>").unwrap_or(rest.len())]
        })
        .collect();
    let ours = match apps.as_slice() {
        [only] => only,
        _ => apps.iter().find(|a| wpndb::element_tag(a).and_then(|t| wpndb::attr(t, "Id")).is_some_and(|id| id.eq_ignore_ascii_case(app)))?,
    };
    let at = ours.find("ToastActivatorCLSID")?;
    let tag = wpndb::element_tag(&ours[ours[..at].rfind('<')?..])?;
    clsid(&wpndb::attr(tag, "ToastActivatorCLSID")?)
}

/// A desktop app's: from the Start menu shortcut with its AppUserModelID
/// (the Apps folder's own item doesn't carry the class).
fn from_shortcut(app_id: &str) -> Option<GUID> {
    let mut left = MAX_ENTRIES;
    [&FOLDERID_Programs, &FOLDERID_CommonPrograms]
        .into_iter()
        .filter_map(crate::paths::known_folder)
        .find_map(|root| walk(&root, 0, &mut left, app_id))
}

fn walk(dir: &Path, depth: u32, left: &mut u32, app_id: &str) -> Option<GUID> {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        if *left == 0 {
            return None;
        }
        *left -= 1;
        // The entry's own attributes: a link is not followed.
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_attributes() & REPARSE_POINT != 0 {
            continue;
        }
        let path = entry.path();
        let found = if meta.is_dir() {
            if depth < MAX_DEPTH { walk(&path, depth + 1, left, app_id) } else { None }
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            shortcut_activator(&path, app_id)
        } else {
            None
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn shortcut_activator(path: &Path, app_id: &str) -> Option<GUID> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreFromParsingName(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT).ok()?;
        if !store.GetValue(&PKEY_AppUserModel_ID).ok()?.to_string().eq_ignore_ascii_case(app_id) {
            return None;
        }
        let value = store.GetValue(&PKEY_AppUserModel_ToastActivatorCLSID).ok()?;
        PropVariantToGUID(&value).ok().filter(|g| *g != GUID::zeroed())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_that_goes_to_the_app_has_its_launch_text() {
        let plain = r#"<toast launch="chat=4&amp;name=&quot;A&quot;&#10;&#x41;" displayTimestamp="x"><visual/></toast>"#;
        assert_eq!(foreground_launch(plain).as_deref(), Some("chat=4&name=\"A\"\nA"));
        let said = r#"<?xml version="1.0"?><toast activationType='foreground' launch='a>b "c"'><visual/></toast>"#;
        assert_eq!(foreground_launch(said).as_deref(), Some("a>b \"c\""));
        for none in [
            r#"<toast activationType="protocol" launch="https://example.com"/>"#,
            r#"<toast activationType="background" launch="x"/>"#,
            r#"<toast activationType="system" launch="x"/>"#,
            r#"<toast launch=""/>"#,
            r#"<toast><visual/><actions><action arguments="x" launch="y"/></actions></toast>"#,
            r#"<toasts launch="x"/>"#,
            r#"<toast launch="x"#,
        ] {
            assert_eq!(foreground_launch(none), None, "{none}");
        }
        let long = format!(r#"<toast launch="{}"/>"#, "a".repeat(MAX_LAUNCH + 1));
        assert_eq!(foreground_launch(&long), None);
    }

    const MADE_UP: u128 = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef;

    #[test]
    fn a_class_id_is_read_strictly() {
        let want = Some(GUID::from_u128(MADE_UP));
        assert_eq!(clsid("{01234567-89AB-CDEF-0123-456789ABCDEF}"), want);
        assert_eq!(clsid("01234567-89ab-cdef-0123-456789abcdef"), want);
        for bad in [
            "",
            "{01234567-89AB-CDEF-0123-456789ABCDEF",
            "01234567-89AB-CDEF-0123-456789ABCDEF}",
            " 01234567-89AB-CDEF-0123-456789ABCDEF",
            "0123456789ABCDEF0123456789ABCDEF",
            "+1234567-89AB-CDEF-0123-456789ABCDEF",
            "01234567-89AB-CDEF-0123-456789ABCDEG",
            "00000000-0000-0000-0000-000000000000",
        ] {
            assert_eq!(clsid(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_manifest_gives_the_matching_application_s_activator() {
        let one = |id: &str, class: &str| {
            format!(r#"<Application Id="{id}" Executable="a.exe"><Extensions><desktop:Extension Category="windows.toastNotificationActivation"><desktop:ToastNotificationActivation ToastActivatorCLSID="{class}"/></desktop:Extension></Extensions></Application>"#)
        };
        let want = Some(GUID::from_u128(MADE_UP));
        let class = "01234567-89AB-CDEF-0123-456789ABCDEF";
        let other = "11111111-2222-3333-4444-555555555555";
        let single = format!("<Package><Applications>{}</Applications></Package>", one("App", class));
        assert_eq!(manifest_activator(&single, "App"), want);
        let two = format!("<Package><Applications>{}{}</Applications></Package>", one("Other", other), one("Main", class));
        assert_eq!(manifest_activator(&two, "main"), want);
        assert_eq!(manifest_activator(&two, "Third"), None);
        // The matching one has none: not the other's.
        let bare = format!(r#"<Applications><Application Id="Main"></Application>{}</Applications>"#, one("Other", other));
        assert_eq!(manifest_activator(&bare, "Main"), None);
        assert_eq!(manifest_activator("<Package/>", "App"), None);
    }

    /// By hand: `PONI_TOAST_APP=<id> cargo test -p poni --release
    /// the_activator_of -- --ignored --nocapture`. Only looks: nothing is
    /// activated.
    #[test]
    #[ignore]
    fn the_activator_of_an_app_on_this_pc() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let app_id = std::env::var("PONI_TOAST_APP").expect("PONI_TOAST_APP");
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let t = std::time::Instant::now();
        let found = activator(&app_id);
        println!("{app_id}: {found:?} in {:?}", t.elapsed());
    }
}
