//! The sender's picture for a notification card: the toast's own
//! `appLogoOverride` image (WhatsApp's photo of who wrote), which Windows'
//! notification listener doesn't hand over, read from Windows' own
//! notification database (`%LOCALAPPDATA%\Microsoft\Windows\Notifications\
//! wpndatabase.db`) with Windows' own SQLite (`winsqlite3.dll` in System32,
//! loaded the first time it's needed: nothing is added to the exe).
//!
//! Only the one notification the card shows is read, by its id, read-only;
//! only its image's place is taken from it, and only a picture already on
//! the PC is used (one on the internet is left alone). Nothing is written,
//! kept or sent.

use std::ffi::c_void;
use std::sync::OnceLock;
use windows::core::{s, w, HSTRING, PWSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_APPID};

type Db = *mut c_void;
type Stmt = *mut c_void;

const SQLITE_OK: i32 = 0;
const SQLITE_ROW: i32 = 100;
const SQLITE_OPEN_READONLY: i32 = 0x0000_0001;
/// The largest picture read (bytes): a sender's photo is a few KB.
const MAX_IMAGE: u64 = 4 << 20;
/// The largest toast XML read (bytes): Windows' own limit is a few KB.
const MAX_PAYLOAD: i32 = 256 << 10;

struct Sqlite {
    open: unsafe extern "system" fn(*const u8, *mut Db, i32, *const u8) -> i32,
    prepare: unsafe extern "system" fn(Db, *const u8, i32, *mut Stmt, *mut *const u8) -> i32,
    bind_int64: unsafe extern "system" fn(Stmt, i32, i64) -> i32,
    step: unsafe extern "system" fn(Stmt) -> i32,
    column_blob: unsafe extern "system" fn(Stmt, i32) -> *const c_void,
    column_bytes: unsafe extern "system" fn(Stmt, i32) -> i32,
    finalize: unsafe extern "system" fn(Stmt) -> i32,
    close: unsafe extern "system" fn(Db) -> i32,
}

/// Windows' SQLite, once (None where it isn't there). Each transmute's
/// target is the `Sqlite` field it fills, so it is written there.
#[allow(clippy::missing_transmute_annotations)]
fn sqlite() -> Option<&'static Sqlite> {
    static LIB: OnceLock<Option<Sqlite>> = OnceLock::new();
    LIB.get_or_init(|| unsafe {
        let lib = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        macro_rules! f {
            ($name:expr) => {
                std::mem::transmute(GetProcAddress(lib, $name)?)
            };
        }
        Some(Sqlite {
            open: f!(s!("sqlite3_open_v2")),
            prepare: f!(s!("sqlite3_prepare_v2")),
            bind_int64: f!(s!("sqlite3_bind_int64")),
            step: f!(s!("sqlite3_step")),
            column_blob: f!(s!("sqlite3_column_blob")),
            column_bytes: f!(s!("sqlite3_column_bytes")),
            finalize: f!(s!("sqlite3_finalize")),
            close: f!(s!("sqlite3_close")),
        })
    })
    .as_ref()
}

/// Notification `id`'s toast XML, from Windows' database.
pub(crate) fn payload(id: u32) -> Option<String> {
    let sql = sqlite()?;
    let path = std::env::var_os("LOCALAPPDATA")?;
    let path = std::path::Path::new(&path).join("Microsoft\\Windows\\Notifications\\wpndatabase.db");
    let mut cpath = path.to_str()?.as_bytes().to_vec();
    cpath.push(0);
    unsafe {
        let mut db: Db = std::ptr::null_mut();
        if (sql.open)(cpath.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null()) != SQLITE_OK {
            if !db.is_null() {
                (sql.close)(db);
            }
            return None;
        }
        let query = b"SELECT Payload FROM Notification WHERE Id = ?1\0";
        let mut stmt: Stmt = std::ptr::null_mut();
        let mut out = None;
        if (sql.prepare)(db, query.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) == SQLITE_OK && !stmt.is_null() {
            (sql.bind_int64)(stmt, 1, i64::from(id));
            if (sql.step)(stmt) == SQLITE_ROW {
                let p = (sql.column_blob)(stmt, 0) as *const u8;
                let n = (sql.column_bytes)(stmt, 0);
                if !p.is_null() && n > 0 && n <= MAX_PAYLOAD {
                    out = Some(String::from_utf8_lossy(std::slice::from_raw_parts(p, n as usize)).into_owned());
                }
            }
            (sql.finalize)(stmt);
        }
        (sql.close)(db);
        out
    }
}

/// The local file a toast shows as its sender (`appLogoOverride`), if any.
pub fn sender_picture_path(xml: &str) -> Option<std::path::PathBuf> {
    let mut rest = xml;
    while let Some(i) = rest.find("<image") {
        let tag_end = rest[i..].find('>').map(|e| i + e)?;
        let tag = &rest[i..tag_end];
        rest = &rest[tag_end..];
        if !tag.contains("placement=\"appLogoOverride\"") {
            continue;
        }
        let src = attr(tag, "src")?;
        return local_path(&src);
    }
    None
}

/// The element `s` starts with, up to its closing `>`: one inside a quoted
/// value doesn't end it. None when it never closes.
pub(crate) fn element_tag(s: &str) -> Option<&str> {
    let mut quote = None;
    let end = s.find(|c: char| {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') => quote = Some(c),
            None => return c == '>',
        }
        false
    })?;
    Some(&s[..end])
}

/// A toast's own `<toast ...` element.
pub(crate) fn toast_tag(xml: &str) -> Option<&str> {
    let (i, _) = xml.match_indices("<toast").find(|(i, m)| xml[i + m.len()..].starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/')))?;
    element_tag(&xml[i..])
}

/// Attribute `name` of an element ([`element_tag`]), in either kind of
/// quotes. Read one by one, so a name inside another's value isn't taken.
pub(crate) fn attr(tag: &str, name: &str) -> Option<String> {
    let mut rest = &tag[tag.find(char::is_whitespace)?..];
    loop {
        let (key, after) = rest.split_once('=')?;
        let after = after.trim_start();
        let quote = after.chars().next().filter(|&c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if key.trim() == name {
            return Some(unescape(value));
        }
        rest = next;
    }
}

/// XML's entities (the five named, and characters by number) decoded in one
/// pass, so "&amp;quot;" becomes "&quot;" and stays that, not a quote mark.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let hit = [("&amp;", '&'), ("&quot;", '"'), ("&apos;", '\''), ("&lt;", '<'), ("&gt;", '>')].into_iter().find(|(e, _)| rest.starts_with(e));
        match hit.map(|(e, c)| (e.len(), c)).or_else(|| numbered(rest)) {
            Some((len, c)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A character by number at the start of `s` ("&#10;", "&#xA;"), and how
/// long it is written.
fn numbered(s: &str) -> Option<(usize, char)> {
    let body = s.strip_prefix("&#")?;
    let (digits, _) = body.split_at(body.find(';').filter(|&n| n <= 8)?);
    let n = match digits.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => digits.parse(),
    };
    Some((digits.len() + 3, char::from_u32(n.ok()?)?))
}

/// A picture on this PC: a Windows path, or a file:/// address of one.
/// Internet and app-package addresses are left alone.
fn local_path(src: &str) -> Option<std::path::PathBuf> {
    let s = src.trim();
    let s = if let Some(rest) = s.strip_prefix("file:///") { percent_decode(rest).replace('/', "\\") } else { s.to_string() };
    let b = s.as_bytes();
    let drive = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    drive.then(|| std::path::PathBuf::from(s))
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    // On bytes: a `%` before a letter like "é" isn't cut through the letter.
    let hex = |c: u8| (c as char).to_digit(16);
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Where notification `id` takes you when clicked, as Windows would: the
/// address in its toast's `launch` when the toast opens one
/// (`activationType="protocol"`, as Windows Security's
/// "windowsdefender://..." do), if it's one that's safe to hand the shell
/// from `app_id`, the app that sent it ([`may_open`]). A refused one is
/// logged by its scheme only: the rest may name the user's files.
pub fn launch_uri(id: u32, app_id: &str) -> Option<String> {
    if id == 0 {
        return None;
    }
    match protocol_launch(&payload(id)?, app_id, protocol_owner)? {
        Ok(uri) => Some(uri),
        Err(uri) => {
            crate::pinfo!("notification's address refused (scheme {})", scheme_of(&uri).unwrap_or("none"));
            None
        }
    }
}

/// A toast's own address (see [`launch_uri`]): `Ok` to open it, `Err` when
/// it's refused, None when the toast opens no address. `owner` says which
/// app Windows has a scheme belong to.
fn protocol_launch(xml: &str, app_id: &str, owner: impl FnOnce(&str) -> Option<String>) -> Option<Result<String, String>> {
    let tag = toast_tag(xml)?;
    if attr(tag, "activationType")?.trim() != "protocol" {
        return None;
    }
    let uri = attr(tag, "launch")?.trim().to_string();
    Some(if may_open(&uri, app_id, owner) { Ok(uri) } else { Err(uri) })
}

/// The app Windows opens `scheme`'s addresses with, by its AppUserModelID
/// (None for a scheme no app has, or a handler without an id).
fn protocol_owner(scheme: &str) -> Option<String> {
    let scheme = HSTRING::from(scheme);
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_APPID, &scheme, None, PWSTR(buf.as_mut_ptr()), &mut len) }.ok().ok()?;
    let end = buf.iter().position(|&c| c == 0)?;
    Some(String::from_utf16_lossy(&buf[..end])).filter(|id| !id.is_empty())
}

/// Schemes any notification may open: a toast's address comes from
/// whichever app sent it, so only these well-known ones go to the shell
/// whoever that is. One more is allowed per sender: a scheme Windows says
/// belongs to that very packaged app ([`same_package`]; Snipping Tool's
/// "ms-screensketch:"). Anything else opens the app instead.
/// - http, https, mailto: web pages and mail links in toasts.
/// - ms-settings: Windows' Settings pages (updates, Bluetooth, ...).
/// - windowsdefender: Windows Security.
/// - ms-windows-store: the Store's pages (app updates).
///
/// Deliberately not open to every sender: file:, search-ms:, ms-msdt: and
/// other handlers that can run or fetch things from an address.
const ALLOWED: &[&str] = &["http", "https", "mailto", "ms-settings", "windowsdefender", "ms-windows-store"];

/// An address's scheme, if it is written like one (two characters at least,
/// so not a drive letter).
fn scheme_of(uri: &str) -> Option<&str> {
    let (scheme, _) = uri.split_once(':')?;
    let ok = scheme.len() >= 2
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    ok.then_some(scheme)
}

/// What every address must be, whoever sent it: a scheme with something
/// after it, no spaces, quotes or control characters, and not too long.
/// Its scheme, if so.
fn shaped(uri: &str) -> Option<&str> {
    let scheme = scheme_of(uri)?;
    let fine = uri.len() > scheme.len() + 1
        && uri.len() <= 2048
        && !uri.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '|' | '^' | '`'));
    fine.then_some(scheme)
}

/// Whether the two AppUserModelIDs are packaged apps ("Family!App") of one
/// package. An id without '!' never matches: anyone can claim a desktop
/// app's id, not a package family.
fn same_package(a: &str, b: &str) -> bool {
    match (a.split_once('!'), b.split_once('!')) {
        (Some((a, _)), Some((b, _))) => !a.is_empty() && a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

/// Whether a toast from `app_id` may open `uri`: [`shaped`], and either an
/// [`ALLOWED`] scheme (any letter case) or the sender's own. One of its own
/// may still not name a network path (two backslashes or the NT prefix
/// `\??\`, written or percent-encoded).
fn may_open(uri: &str, app_id: &str, owner: impl FnOnce(&str) -> Option<String>) -> bool {
    let Some(scheme) = shaped(uri) else { return false };
    if ALLOWED.contains(&scheme.to_ascii_lowercase().as_str()) {
        return true;
    }
    let plain = percent_decode(uri);
    !plain.contains(r"\\") && !plain.contains(r"\??\") && owner(scheme).is_some_and(|o| same_package(&o, app_id))
}

/// Notification `id`'s sender picture, decoded, if it has one on this PC.
pub fn sender_picture(id: u32, px: u32) -> Option<crate::gfx::Image> {
    use std::io::Read;
    use std::os::windows::fs::MetadataExt;
    let path = sender_picture_path(&payload(id)?)?;
    let meta = std::fs::metadata(&path).ok()?;
    // A cloud file that isn't on this PC (OneDrive's placeholders) would be
    // downloaded by reading it: left as the plain icon.
    const NOT_HERE: u32 = 0x1000 | 0x4_0000 | 0x40_0000; // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS
    if !meta.is_file() || meta.len() > MAX_IMAGE || meta.file_attributes() & NOT_HERE != 0 {
        return None;
    }
    // Read up to the cap, whatever the file grew to since.
    let mut bytes = Vec::new();
    std::fs::File::open(&path).ok()?.take(MAX_IMAGE + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_IMAGE {
        return None;
    }
    crate::services::imaging::decode_bytes(&bytes, px).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percent_before_a_letter_of_several_bytes_stays_as_it_is() {
        assert_eq!(percent_decode("%a\u{e9}x%41"), "%a\u{e9}xA");
        assert_eq!(percent_decode("C:/My%20Pictures/%"), "C:/My Pictures/%");
    }

    /// What a toast from some desktop app opens, no scheme being its own.
    fn opened(xml: &str) -> Option<String> {
        protocol_launch(xml, "Some.App", |_| None)?.ok()
    }

    #[test]
    fn a_toast_that_opens_an_address_opens_it() {
        // Windows Security's toast, as its database keeps it.
        let xml = r#"<toast duration="short" launch="windowsdefender://fullhistory" activationType="protocol"><visual/></toast>"#;
        assert_eq!(opened(xml).as_deref(), Some("windowsdefender://fullhistory"));
        let amp = r#"<toast launch="ms-settings:windowsupdate?a=1&amp;b=2" activationType="protocol"/>"#;
        assert_eq!(opened(amp).as_deref(), Some("ms-settings:windowsupdate?a=1&b=2"));
        // An app's own arguments: the app opens instead.
        assert_eq!(opened(r#"<toast launch="action=reply&amp;id=4"><visual/></toast>"#), None);
        assert_eq!(opened(r#"<toast><visual/></toast>"#), None);
        let mixed = r#"<toast launch="HTTPS://example.com/a" activationType="protocol"/>"#;
        assert_eq!(opened(mixed).as_deref(), Some("HTTPS://example.com/a"));
        for ok in ["mailto:a@b.c", "ms-windows-store://downloadsandupdates"] {
            let xml = format!(r#"<toast launch="{ok}" activationType="protocol"/>"#);
            assert_eq!(opened(&xml).as_deref(), Some(ok), "{ok}");
        }
        for bad in ["zoommtg://join?x=1", "ms-photos:", "myapp:open", "file:///C:/x.exe", "search-ms:query=x", "ms-msdt:/id", "javascript:alert(1)", "https://a b", "C:\\x.exe", "x:", "a"] {
            let xml = format!(r#"<toast launch="{bad}" activationType="protocol"/>"#);
            assert_eq!(opened(&xml), None, "{bad}");
        }
    }

    const SNIP_ID: &str = "Microsoft.ScreenSketch_8wekyb3d8bbwe!App";
    const SNIP_TOAST: &str = r#"<toast activationType="protocol" launch="ms-screensketch:edit?filePath=C%3A%5CUsers%5Cme%5CPictures%5CScreenshots%5CScreenshot%202026.png&amp;isTemporary=false&amp;saved=true&amp;source=Toast">"#;

    #[test]
    fn a_packaged_app_opens_its_own_scheme() {
        let snip = |scheme: &str| (scheme == "ms-screensketch").then(|| SNIP_ID.to_string());
        let want = "ms-screensketch:edit?filePath=C%3A%5CUsers%5Cme%5CPictures%5CScreenshots%5CScreenshot%202026.png&isTemporary=false&saved=true&source=Toast";
        assert_eq!(protocol_launch(SNIP_TOAST, SNIP_ID, snip), Some(Ok(want.to_string())));
        // Another app of the same package, any letter case.
        assert!(may_open(want, "microsoft.screensketch_8WEKYB3D8BBWE!Other", snip));
        // Another package's app, or a desktop app's id.
        for other in ["Microsoft.Other_8wekyb3d8bbwe!App", "Microsoft.ScreenSketch_8wekyb3d8bbwe", "Brave", ""] {
            assert!(!may_open(want, other, snip), "{other}");
        }
        // An owner without '!' is nobody's, even under the same name.
        assert!(!may_open("brave:x", "Brave", |_| Some("Brave".to_string())));
        assert!(!may_open("brave:x", "!App", |_| Some("!App".to_string())));
        for bad in ["ms-msdt:/id", "file:///C:/x.exe", "search-ms:query=x"] {
            assert!(!may_open(bad, SNIP_ID, |_| None), "{bad}");
        }
        // The shape is checked for an app's own scheme too.
        assert!(!may_open("ms-screensketch:a b", SNIP_ID, snip));
        assert!(!may_open("ms-screensketch:", SNIP_ID, snip));
    }

    #[test]
    fn an_apps_own_scheme_may_not_name_a_network_path() {
        let snip = |_: &str| Some(SNIP_ID.to_string());
        for bad in [r"ms-screensketch:edit?filePath=\\server\x.png", "ms-screensketch:edit?filePath=%5C%5Cserver%5Cx.png", r"ms-screensketch:edit?filePath=%5c\server", r"ms-screensketch:edit?filePath=\??\UNC\server\x.png", "ms-screensketch:edit?filePath=%5C%3F%3F%5CUNC%5Cserver%5Cx.png"] {
            assert!(!may_open(bad, SNIP_ID, snip), "{bad}");
        }
        for ok in ["ms-screensketch:a%", "ms-screensketch:a%5", "ms-screensketch:a%zz%\u{e9}"] {
            assert!(may_open(ok, SNIP_ID, snip), "{ok}");
        }
    }

    #[test]
    fn a_scheme_no_app_has_has_no_owner() {
        assert_eq!(protocol_owner("hihu-nonsense-scheme-7f3a9c"), None);
    }

    #[test]
    fn entities_decode_once() {
        assert_eq!(attr(r#"<t a="x&amp;quot;y &lt;&gt; &apos; &bogus;">"#, "a").as_deref(), Some("x&quot;y <> ' &bogus;"));
    }

    #[test]
    fn the_sender_picture_is_the_app_logo_override() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>No Modem</text><image src="C:\Users\A\AppData\Local\Temp\abc.png" placement="appLogoOverride" hint-crop="circle"/><image placement="hero" src="C:\x\hero.png"/></binding></visual></toast>"#;
        assert_eq!(sender_picture_path(xml), Some(std::path::PathBuf::from(r"C:\Users\A\AppData\Local\Temp\abc.png")));
        let file = r#"<image placement="appLogoOverride" src="file:///C:/Users/A%20B/p.png"/>"#;
        assert_eq!(sender_picture_path(file), Some(std::path::PathBuf::from(r"C:\Users\A B\p.png")));
        // On the internet, or none: nothing.
        assert_eq!(sender_picture_path(r#"<image placement="appLogoOverride" src="https://x.y/p.png"/>"#), None);
        assert_eq!(sender_picture_path(r#"<image placement="hero" src="C:\x.png"/>"#), None);
    }
}
