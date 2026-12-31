//! Screen time (the Screen time add-on): how long each app was in front,
//! day by day, for the last [`HISTORY_DAYS`] days (or [`KEEP_DAYS`], as set).
//!
//! The last [`KEEP_DAYS`] days are kept in full in the file saved every
//! minute. Older ones are moved, once a day, to a second file (the same
//! shape), and only each one's total stays behind ([`Usage::totals`]).
//!
//! The app adds a stretch of time to the app that was in front when it
//! ends: another window came to the front, the PC was locked or its screen
//! went off, or nobody touched it for a while. Days are local dates
//! ("2026-11-23"), so they sort as text.

use crate::datetime::{civil_from_days, days_from_civil, weekday_from_days};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Days kept in full: today and the six before it.
pub const KEEP_DAYS: usize = 7;
/// Days kept in all, unless set to [`KEEP_DAYS`].
pub const HISTORY_DAYS: usize = 90;

/// One app's time on one day.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppTime {
    /// The name people know it by ("Google Chrome").
    pub name: String,
    /// Where its program is, for its icon.
    #[serde(default)]
    pub path: String,
    pub secs: u64,
}

/// Every day kept: date -> app (its program's name, lowercase) -> time.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub days: BTreeMap<String, BTreeMap<String, AppTime>>,
    /// The whole-day seconds of days moved to the older file.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub totals: BTreeMap<String, u64>,
}

/// A local date as the days are keyed.
pub fn day_key(year: i32, month: u8, day: u8) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// The Monday of the Monday-to-Sunday week holding `day` (days since
/// 1970-01-01).
pub fn week_start(day: i64) -> i64 {
    day - (i64::from(weekday_from_days(day)) + 6) % 7
}

/// The first day of the `keep` days that end on `today` (None: `today` isn't
/// a date).
fn first_key(today: &str, keep: usize) -> Option<String> {
    let (y, m, d) = civil_from_days(parse_key(today)? - (keep as i64 - 1));
    Some(day_key(y, m, d))
}

/// Day number `day` (since 1970-01-01) as the days are keyed.
fn key_of(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    day_key(y, m, d)
}

/// A key as days since 1970-01-01.
fn parse_key(key: &str) -> Option<i64> {
    let mut p = key.splitn(3, '-');
    let (y, m, d) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    Some(days_from_civil(y, m, d))
}

impl Usage {
    /// Add `secs` of `key` (named `name`, its program at `path`) to `day`.
    pub fn add(&mut self, day: &str, key: &str, name: &str, path: &str, secs: u64) {
        if secs == 0 || key.is_empty() {
            return;
        }
        let app = self.days.entry(day.to_string()).or_default().entry(key.to_string()).or_default();
        app.secs += secs;
        if !name.is_empty() {
            app.name = name.to_string();
        }
        if !path.is_empty() {
            app.path = path.to_string();
        }
    }

    /// Keep only the days (and totals) of the last `keep` up to `today`, by
    /// date, not by count: a PC used one day a week keeps no more. Days dated
    /// after today stay (a clock with a dead battery reads years back, and
    /// would otherwise wipe everything); they just aren't shown. True when
    /// any went.
    pub fn prune(&mut self, today: &str, keep: usize) -> bool {
        let Some(first) = first_key(today, keep) else { return false };
        let before = self.days.len();
        self.days.retain(|d, _| *d >= first);
        let totals = self.prune_totals(today, keep);
        self.days.len() != before || totals
    }

    /// [`Usage::prune`] for the totals alone.
    pub fn prune_totals(&mut self, today: &str, keep: usize) -> bool {
        let Some(first) = first_key(today, keep) else { return false };
        let before = self.totals.len();
        self.totals.retain(|d, _| *d >= first);
        self.totals.len() != before
    }

    /// The days old enough to move to the older file: those before the last
    /// [`KEEP_DAYS`].
    pub fn to_archive(&self, today: &str) -> Usage {
        let Some(first) = first_key(today, KEEP_DAYS) else { return Usage::default() };
        let days = self.days.iter().filter(|(d, _)| **d < first).map(|(d, a)| (d.clone(), a.clone())).collect();
        Usage { days, ..Default::default() }
    }

    /// Put `done`'s days into this history, then drop what's older than
    /// `keep`. A day already there takes each app's longer entry (time, name
    /// and path), so doing it twice changes nothing and a stretch counted on a
    /// day already moved (a clock set back) can't replace the whole day.
    pub fn merge(&mut self, done: &Usage, today: &str, keep: usize) {
        for (day, apps) in &done.days {
            let into = self.days.entry(day.clone()).or_default();
            for (key, a) in apps {
                let have = into.entry(key.clone()).or_default();
                if a.secs >= have.secs {
                    *have = a.clone();
                }
            }
        }
        self.prune(today, keep);
    }

    /// `done`'s days are safely in the older file: they leave this one, their
    /// totals staying. A day that changed since it was copied stays, for next
    /// time.
    pub fn archived(&mut self, done: &Usage, today: &str, keep: usize) {
        for (day, apps) in &done.days {
            if self.days.get(day) == Some(apps) {
                self.days.remove(day);
                let secs = apps.values().map(|a| a.secs).sum();
                let total = self.totals.entry(day.clone()).or_default();
                *total = (*total).max(secs);
            }
        }
        self.prune_totals(today, keep);
    }

    /// The oldest day with any time among the `keep` ending on day `today`
    /// (days since 1970-01-01).
    pub fn oldest(&self, today: i64, keep: usize) -> Option<i64> {
        let (first, last) = (key_of(today - (keep as i64 - 1)), key_of(today));
        let kept = |d: &&String| **d >= first && **d <= last;
        let full = self.days.keys().filter(kept).find(|d| self.total(d) > 0);
        let summed = self.totals.iter().filter(|(d, t)| kept(d) && **t > 0).map(|(d, _)| d).next();
        full.into_iter().chain(summed).min().and_then(|d| parse_key(d))
    }

    /// How the Monday-to-Sunday week `weeks_back` weeks before today's
    /// compares with the one before it, in percent. This week compares its
    /// complete days (Monday to yesterday) with the same weekdays a week
    /// earlier. None on a Monday for this week (no day is complete), and
    /// unless counting had started by the earlier span's first day and that
    /// span has any time.
    pub fn week_change(&self, today: i64, weeks_back: u32, keep: usize) -> Option<i64> {
        let start = week_start(today) - 7 * i64::from(weeks_back);
        let days = if weeks_back == 0 { today - start } else { 7 };
        if days == 0 || self.oldest(today, keep)? > start - 7 {
            return None;
        }
        let sum = |from: i64| (from..from + days).map(|d| self.total(&key_of(d))).sum::<u64>() as i64;
        let (now, before) = (sum(start), sum(start - 7));
        (before > 0).then(|| (((now - before) * 100) as f64 / before as f64).round() as i64)
    }

    /// `day`'s apps, most time first (ties by name).
    pub fn apps(&self, day: &str) -> Vec<(String, AppTime)> {
        let mut v: Vec<(String, AppTime)> = self.days.get(day).map(|m| m.iter().map(|(k, a)| (k.clone(), a.clone())).collect()).unwrap_or_default();
        sort_apps(&mut v);
        v
    }

    /// Each app's time added up over `days`, most first. Its name and path
    /// are the newest day's that has one.
    pub fn span_apps(&self, days: &[String]) -> Vec<(String, AppTime)> {
        // The map goes by date, so a later day's name wins.
        sum_apps(self.days.iter().filter(|(d, _)| days.contains(d)).map(|(_, apps)| apps))
    }

    /// `day`'s whole screen time: from its apps, or the total it left.
    pub fn total(&self, day: &str) -> u64 {
        match self.days.get(day) {
            Some(m) => m.values().map(|a| a.secs).sum(),
            None => self.totals.get(day).copied().unwrap_or(0),
        }
    }
}

/// Each app's time added up over `days` (oldest first, so a later day's name
/// and path win), most first.
pub fn sum_apps<'a>(days: impl Iterator<Item = &'a BTreeMap<String, AppTime>>) -> Vec<(String, AppTime)> {
    let mut sum: BTreeMap<&str, AppTime> = BTreeMap::new();
    for apps in days {
        for (key, a) in apps {
            let s = sum.entry(key).or_default();
            s.secs += a.secs;
            if !a.name.is_empty() {
                s.name.clone_from(&a.name);
            }
            if !a.path.is_empty() {
                s.path.clone_from(&a.path);
            }
        }
    }
    let mut v: Vec<(String, AppTime)> = sum.into_iter().map(|(k, a)| (k.to_string(), a)).collect();
    sort_apps(&mut v);
    v
}

/// How a week compares, in words, longest first (the page shows the longest
/// that fits): "12% less than the week before", "−12% vs week before",
/// "−12%". `this_week`: only its complete days were compared
/// ([`Usage::week_change`]), so the words say "the same days last week", then
/// "last week". An older week's middle form drops "the" to fit the narrowest
/// island.
pub fn change_text(percent: i64, this_week: bool) -> [String; 3] {
    let (than, vs) = if this_week { ("the same days last week", "last week") } else { ("the week before", "week before") };
    let figure = match percent {
        0 => "0%".to_string(),
        p if p < 0 => format!("\u{2212}{}%", -p),
        p => format!("+{p}%"),
    };
    let (long, middle) = match percent {
        0 if this_week => (format!("No change from {than}"), format!("Same as {vs}")),
        0 => (format!("Same as {than}"), format!("Same as {vs}")),
        p => (format!("{}% {} than {than}", p.abs(), if p < 0 { "less" } else { "more" }), format!("{figure} vs {vs}")),
    };
    [long, middle, figure]
}

/// Most time first, ties by name.
pub fn sort_apps(apps: &mut [(String, AppTime)]) {
    apps.sort_by(|a, b| b.1.secs.cmp(&a.1.secs).then_with(|| a.1.name.cmp(&b.1.name)));
}

/// "3h 24m", "45m", "under a minute" (`secs` 0: "0m").
pub fn fmt_dur(secs: u64) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, 0) if secs > 0 => "<1m".to_string(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_adds_up_per_app_and_day() {
        let mut u = Usage::default();
        u.add("2026-11-23", "chrome.exe", "Google Chrome", "C:\\chrome.exe", 600);
        u.add("2026-11-23", "code.exe", "Visual Studio Code", "", 1200);
        u.add("2026-11-23", "chrome.exe", "Google Chrome", "", 300);
        u.add("2026-11-22", "chrome.exe", "Google Chrome", "", 60);
        u.add("2026-11-23", "idle.exe", "Nothing", "", 0);
        let apps = u.apps("2026-11-23");
        assert_eq!(apps.iter().map(|(k, a)| (k.as_str(), a.secs)).collect::<Vec<_>>(), [("code.exe", 1200), ("chrome.exe", 900)]);
        assert_eq!(apps[1].1.path, "C:\\chrome.exe", "a later stretch without a path keeps the one known");
        assert_eq!(u.total("2026-11-23"), 2100);
        assert_eq!(u.total("2026-11-21"), 0);
    }

    #[test]
    fn days_add_up_per_app() {
        let mut u = Usage::default();
        u.add("2026-11-21", "a.exe", "Old name", "C:\\old.exe", 100);
        u.add("2026-11-22", "a.exe", "New name", "", 50);
        u.add("2026-11-22", "b.exe", "B", "", 120);
        u.add("2026-11-23", "b.exe", "B", "", 40);
        u.add("2026-11-20", "c.exe", "Not asked for", "", 900);
        // Asked for newest first: the newest day's name still wins.
        let days = ["2026-11-23", "2026-11-22", "2026-11-21"].map(String::from);
        let apps = u.span_apps(&days);
        assert_eq!(apps.iter().map(|(k, a)| (k.as_str(), a.secs)).collect::<Vec<_>>(), [("b.exe", 160), ("a.exe", 150)]);
        assert_eq!(apps[1].1.name, "New name");
        assert_eq!(apps[1].1.path, "C:\\old.exe", "the newest day that knows the path");
        assert!(u.span_apps(&[]).is_empty());
    }

    #[test]
    fn a_week_is_kept() {
        let mut u = Usage::default();
        for d in 10..=20 {
            u.add(&day_key(2026, 11, d), "a.exe", "A", "", 60);
        }
        // Dated after today: kept (it used to be dropped), since a clock set
        // years back by a dead battery would drop every real day.
        u.add("2027-01-01", "a.exe", "A", "", 60);
        assert!(u.prune(&day_key(2026, 11, 20), KEEP_DAYS));
        let mut want: Vec<String> = (14..=20).map(|d| day_key(2026, 11, d)).collect();
        want.push("2027-01-01".into());
        assert_eq!(u.days.keys().cloned().collect::<Vec<_>>(), want);
        assert!(!u.prune(&day_key(2026, 11, 20), KEEP_DAYS));
        assert!(!u.prune("2015-01-01", KEEP_DAYS), "a clock far back drops nothing");
        assert_eq!(u.days.len(), 8);
    }

    #[test]
    fn days_apart_go_by_their_date() {
        let mut u = Usage::default();
        for k in [day_key(2026, 11, 30), day_key(2026, 12, 7), day_key(2026, 12, 15), day_key(2026, 12, 21)] {
            u.add(&k, "a.exe", "A", "", 60);
        }
        assert!(u.prune(&day_key(2026, 12, 21), KEEP_DAYS));
        assert_eq!(u.days.keys().cloned().collect::<Vec<_>>(), [day_key(2026, 12, 15), day_key(2026, 12, 21)]);
    }

    /// Day `i` after 2026-01-01.
    fn nth(i: i64) -> String {
        key_of(days_from_civil(2026, 1, 1) + i)
    }

    #[test]
    fn old_days_are_archived_and_leave_their_totals() {
        let mut u = Usage::default();
        for i in 0..12 {
            u.add(&nth(i), "a.exe", "A", "C:\\a.exe", 60);
            u.add(&nth(i), "b.exe", "B", "", 40);
        }
        let today = nth(11);
        let done = u.to_archive(&today);
        assert_eq!(done.days.keys().cloned().collect::<Vec<_>>(), (0..5).map(nth).collect::<Vec<_>>());
        let mut older = Usage::default();
        older.merge(&done, &today, HISTORY_DAYS);
        let once = older.clone();
        older.merge(&done, &today, HISTORY_DAYS);
        assert_eq!(older, once, "doing it again changes nothing");
        assert_eq!(older, done);
        u.archived(&done, &today, HISTORY_DAYS);
        assert_eq!(u.days.len(), KEEP_DAYS);
        assert_eq!(u.totals.len(), 5);
        assert_eq!(u.total(&nth(0)), 100, "from the totals");
        assert_eq!(u.total(&nth(11)), 100, "from the day");
        assert!(u.to_archive(&today).days.is_empty());
        let back: Usage = serde_json::from_str(&serde_json::to_string(&u).unwrap()).unwrap();
        assert_eq!(back, u);
        // Seven days only: the totals go.
        assert!(u.prune(&today, KEEP_DAYS));
        assert!(u.totals.is_empty());
    }

    #[test]
    fn the_history_is_pruned_by_date() {
        let mut older = Usage::default();
        let mut done = Usage::default();
        for i in [0, 10, 11, 200] {
            done.add(&nth(i), "a.exe", "A", "", 60);
        }
        // Today is day 100: day 11 is the oldest of the 90, day 200 is ahead.
        older.merge(&done, &nth(100), HISTORY_DAYS);
        assert_eq!(older.days.keys().cloned().collect::<Vec<_>>(), [nth(11), nth(200)]);
    }

    #[test]
    fn a_day_changed_while_archiving_stays() {
        let mut u = Usage::default();
        u.add(&nth(0), "a.exe", "A", "", 60);
        let done = u.to_archive(&nth(20));
        u.add(&nth(0), "a.exe", "A", "", 30);
        u.archived(&done, &nth(20), HISTORY_DAYS);
        assert_eq!(u.total(&nth(0)), 90);
        assert!(u.totals.is_empty());
        // A stretch on a day already moved (a clock set back) adds to
        // neither's loss: the longer time stays.
        let mut older = done.clone();
        let mut late = Usage::default();
        late.add(&nth(0), "a.exe", "A", "", 5);
        older.merge(&late, &nth(20), HISTORY_DAYS);
        assert_eq!(older.total(&nth(0)), 60);
    }

    #[test]
    fn the_longer_entry_wins_whole() {
        let entry = |u: &Usage| {
            let a = &u.days[&nth(0)]["foo.exe"];
            (a.secs, a.name.clone(), a.path.clone())
        };
        let mut older = Usage::default();
        older.add(&nth(0), "foo.exe", "Foo App", "C:\\Program Files\\Foo\\foo.exe", 600);
        let mut late = Usage::default();
        late.add(&nth(0), "foo.exe", "Foo", "foo.exe", 5);
        older.merge(&late, &nth(20), HISTORY_DAYS);
        assert_eq!(entry(&older), (600, "Foo App".into(), "C:\\Program Files\\Foo\\foo.exe".into()));
        let mut longer = Usage::default();
        longer.add(&nth(0), "foo.exe", "Foo 2", "D:\\Foo\\foo.exe", 900);
        older.merge(&longer, &nth(20), HISTORY_DAYS);
        assert_eq!(entry(&older), (900, "Foo 2".into(), "D:\\Foo\\foo.exe".into()));
    }

    #[test]
    fn the_oldest_day_is_the_oldest_shown() {
        let today = days_from_civil(2026, 1, 1) + 100;
        let mut u = Usage::default();
        assert_eq!(u.oldest(today, HISTORY_DAYS), None);
        u.totals.insert(nth(5), 60);
        u.totals.insert(nth(40), 60);
        u.add(&nth(99), "a.exe", "A", "", 60);
        u.add(&nth(150), "a.exe", "A", "", 60);
        assert_eq!(u.oldest(today, HISTORY_DAYS), Some(today - 60), "day 5 is past the 90");
        assert_eq!(u.oldest(today, KEEP_DAYS), Some(today - 1));
    }

    #[test]
    fn a_week_starts_on_monday() {
        let d = days_from_civil;
        // Monday 28 December 2026 to Sunday 3 January 2027: all seven
        // weekdays, across a month's and a year's end.
        for i in 0..7 {
            assert_eq!(week_start(d(2026, 12, 28) + i), d(2026, 12, 28), "day {i}");
        }
        assert_eq!(week_start(d(2026, 12, 27)), d(2026, 12, 21), "Sunday ends its week");
        assert_eq!(week_start(d(2027, 1, 4)), d(2027, 1, 4), "the next Monday starts one");
        assert_eq!(week_start(d(2026, 12, 1)), d(2026, 11, 30), "into the month before");
        assert_eq!(week_start(d(1969, 12, 28)), d(1969, 12, 22), "before 1970 too");
    }

    #[test]
    fn a_week_compares_with_the_one_before() {
        // Day 39 (9 February 2026) is a Monday.
        let monday = days_from_civil(2026, 1, 1) + 39;
        assert_eq!(week_start(monday), monday);
        let thursday = monday + 3;
        let mut u = Usage::default();
        let set = |u: &mut Usage, i: i64, secs: u64| {
            u.totals.insert(nth(i), secs);
        };
        // The week before (32..=38) at 100 s, this Monday to Wednesday at 80 s,
        // Thursday on far more.
        for i in 32..39 {
            set(&mut u, i, 100);
        }
        for i in 39..42 {
            set(&mut u, i, 80);
        }
        for i in 42..46 {
            set(&mut u, i, 9999);
        }
        // Monday: no complete day yet.
        assert_eq!(u.week_change(monday, 0, HISTORY_DAYS), None);
        // Midweek: Monday to Wednesday against the same days, today left out.
        assert_eq!(u.week_change(thursday, 0, HISTORY_DAYS), Some(-20));
        // Sunday: Monday to Saturday against the same six days.
        let mut full = u.clone();
        for i in 42..45 {
            set(&mut full, i, 120);
        }
        assert_eq!(full.week_change(monday + 6, 0, HISTORY_DAYS), Some(0));
        // A past week: all seven days of 32..=38 against 25..=31.
        assert_eq!(u.week_change(thursday, 1, HISTORY_DAYS), None, "counting hadn't started");
        set(&mut u, 25, 350);
        assert_eq!(u.week_change(thursday, 1, HISTORY_DAYS), Some(100));
        assert_eq!(u.week_change(thursday, 0, KEEP_DAYS), None, "seven days kept: last Monday is gone");
        // Counting started one day into the earlier span.
        let mut late = u.clone();
        late.totals.retain(|d, _| *d >= nth(33));
        assert_eq!(late.week_change(thursday, 0, HISTORY_DAYS), None);
        // An earlier span with no time at all.
        let mut empty = u.clone();
        empty.totals.retain(|d, _| *d < nth(32) || *d > nth(38));
        assert_eq!(empty.week_change(thursday, 0, HISTORY_DAYS), None);
    }

    #[test]
    fn changes_read_as_words() {
        assert_eq!(change_text(-12, false), ["12% less than the week before", "\u{2212}12% vs week before", "\u{2212}12%"]);
        assert_eq!(change_text(8, false), ["8% more than the week before", "+8% vs week before", "+8%"]);
        assert_eq!(change_text(0, false), ["Same as the week before", "Same as week before", "0%"]);
        assert_eq!(change_text(-12, true), ["12% less than the same days last week", "\u{2212}12% vs last week", "\u{2212}12%"]);
        assert_eq!(change_text(8, true), ["8% more than the same days last week", "+8% vs last week", "+8%"]);
        assert_eq!(change_text(0, true), ["No change from the same days last week", "Same as last week", "0%"]);
    }

    #[test]
    fn a_file_without_totals_loads() {
        let u: Usage = serde_json::from_str(r#"{"days":{}}"#).unwrap();
        assert!(u.totals.is_empty());
    }

    #[test]
    fn durations_read_short() {
        assert_eq!(fmt_dur(0), "0m");
        assert_eq!(fmt_dur(30), "<1m");
        assert_eq!(fmt_dur(45 * 60), "45m");
        assert_eq!(fmt_dur(2 * 3600), "2h");
        assert_eq!(fmt_dur(3 * 3600 + 24 * 60 + 59), "3h 24m");
    }

    #[test]
    fn it_saves_and_comes_back() {
        let mut u = Usage::default();
        u.add("2026-11-23", "chrome.exe", "Google Chrome", "C:\\chrome.exe", 600);
        let back: Usage = serde_json::from_str(&serde_json::to_string(&u).unwrap()).unwrap();
        assert_eq!(back, u);
    }
}
