//! A backup of what Hihu keeps, to take to another PC or a fresh Windows:
//! the settings and the data (tasks, the calendar's events, the Shelf's list,
//! the Script, the Focus count), in one JSON file. What is sealed for this PC's
//! Windows account stays out: it can't be read anywhere else.

use crate::settings::Settings;
use crate::store::Store;
use serde::{Deserialize, Serialize};

/// What the file says it is, so another JSON file isn't taken for one.
pub const KIND: &str = "hihu-backup";

#[derive(Serialize, Deserialize)]
pub struct Backup {
    pub kind: String,
    pub version: u32,
    /// When it was made (unix seconds).
    pub made: i64,
    pub settings: Settings,
    pub store: Store,
}

/// The backup's text; Err rather than an empty file when it can't be
/// written out (audit H3).
pub fn make(settings: &Settings, store: &Store, now: i64) -> Result<String, String> {
    let b = Backup { kind: KIND.into(), version: 1, made: now, settings: settings.clone(), store: store.clone() };
    serde_json::to_string_pretty(&b).map_err(|e| e.to_string())
}

/// A backup read back, or why not (in plain words).
pub fn read(text: &str) -> Result<Backup, &'static str> {
    // Notepad and PowerShell 5.1 may put a BOM first.
    let b: Backup = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "That file isn't a Hihu backup")?;
    if b.kind != KIND {
        return Err("That file isn't a Hihu backup");
    }
    let mut store = b.store;
    // A file from elsewhere could fill the Shelf with addresses on any
    // server, which Windows would then sign in to (with this account) to
    // draw their thumbnails. Network items are added by dropping them again.
    store.shelf.items.retain(|it| !is_network(&it.path));
    Ok(Backup { settings: b.settings.sanitized(), store, ..b })
}

/// Clipboard history and Screen time delete what they kept, for good, when
/// switched off: a backup made while one was off doesn't switch it off, nor
/// shorten how long Screen time keeps its days.
pub fn keep_collecting(new: &mut Settings, now: &Settings) {
    if now.addon_on(crate::addons::SCREEN_TIME.id) {
        new.screen_keep_days = new.screen_keep_days.max(now.screen_keep_days);
    }
    for a in [crate::addons::CLIPBOARD, crate::addons::SCREEN_TIME] {
        if now.addon_on(a.id) {
            new.set_addon(a.id, true);
        }
    }
}

/// `\\server\share\…`, a `\\?\UNC\` path, or the NT form `\??\UNC\…`, which
/// Win32 takes too; `/` counts as `\`.
fn is_network(path: &str) -> bool {
    let p = path.trim_start().replace('/', "\\");
    p.starts_with(r"\\") || p.starts_with(r"\??\")
}

/// "Hihu backup 2026-11-24.json".
pub fn file_name(y: i32, m: u8, d: u8) -> String {
    format!("Hihu backup {y:04}-{m:02}-{d:02}.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_backup_never_switches_off_what_would_delete_its_data() {
        let mut now = Settings::default();
        now.set_addon(crate::addons::CLIPBOARD.id, true);
        let mut new = Settings::default();
        new.set_addon(crate::addons::CLIPBOARD.id, false);
        new.set_addon(crate::addons::SCREEN_TIME.id, true);
        keep_collecting(&mut new, &now);
        assert!(new.addon_on(crate::addons::CLIPBOARD.id), "on now: stays on");
        assert!(new.addon_on(crate::addons::SCREEN_TIME.id), "the backup may switch one on");
    }

    #[test]
    fn a_backup_never_shortens_screen_times_keep() {
        let mut now = Settings::default();
        now.set_addon(crate::addons::SCREEN_TIME.id, true);
        let mut new = Settings { screen_keep_days: 7, ..Default::default() };
        keep_collecting(&mut new, &now);
        assert_eq!(new.screen_keep_days, 90);
        // Off now: the backup's choice.
        let mut new = Settings { screen_keep_days: 7, ..Default::default() };
        keep_collecting(&mut new, &Settings::default());
        assert_eq!(new.screen_keep_days, 7);
        // And it may lengthen.
        now.screen_keep_days = 7;
        let mut new = Settings::default();
        keep_collecting(&mut new, &now);
        assert_eq!(new.screen_keep_days, 90);
    }

    #[test]
    fn a_backup_carries_the_exact_point() {
        let mut s = Settings::default();
        s.prayer.place = Some("jakarta".into());
        s.prayer.exact = true;
        s.prayer.point = Some((-6.1754, 106.8272));
        let b = read(&make(&s, &Store::default(), 99).unwrap()).unwrap();
        assert_eq!(b.settings.prayer, s.prayer);
        // A point that isn't one is dropped, not the whole file.
        let odd = make(&s, &Store::default(), 99).unwrap().replace("-6.1754", "\"south\"");
        let b = read(&odd).unwrap();
        assert_eq!((b.settings.prayer.point, b.settings.prayer.exact, b.settings.prayer.place.as_deref()), (None, true, Some("jakarta")));
    }

    #[test]
    fn a_backup_with_a_bom_reads() {
        let text = make(&Settings::default(), &Store::default(), 99).unwrap();
        assert!(read(&format!("\u{feff}{text}")).is_ok());
    }

    #[test]
    fn a_backup_comes_back_whole() {
        let mut s = Settings::default();
        s.music_clock = !s.music_clock;
        s.idle_battery = crate::settings::IdleBattery::Low;
        s.idle_date = true;
        let mut st = Store::default();
        st.tasks.add("Bayar listrik", 1);
        st.agenda.add("Rapat", 2026, 11, 24, crate::agenda::Every::Weeks(1), Some(10), None);
        let text = make(&s, &st, 99).unwrap();
        let b = read(&text).unwrap();
        assert_eq!(b.settings.music_clock, s.music_clock);
        assert_eq!((b.settings.idle_battery, b.settings.idle_date), (s.idle_battery, true));
        assert_eq!(b.store.tasks.tasks[0].text, "Bayar listrik");
        assert_eq!(b.store.agenda.events[0].title, "Rapat");
        // A Shelf item on a network share doesn't come back with it.
        let mut st = Store::default();
        st.shelf.add_paths(&["C:\\Users\\a\\x.png", "\\\\evil\\share\\y.png", "//evil/share/z.png", r"\??\UNC\server\share\a.png", "/??/UNC/server/share/a.png"], 1);
        let b = read(&make(&s, &st, 99).unwrap()).unwrap();
        assert_eq!(b.store.shelf.paths(), vec!["C:\\Users\\a\\x.png".to_string()]);
        assert!(read(r#"{"kind":"other"}"#).is_err());
        assert!(read("not json").is_err());
        assert_eq!(file_name(2026, 11, 4), "Hihu backup 2026-11-04.json");
    }
}
