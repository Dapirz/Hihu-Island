//! The Screen time add-on's tracker and its files: screentime.json (the last
//! seven days, saved each minute) and screentime-older.json (the days before,
//! written once a day and read only when the page asks).

use super::*;
use crate::state::ScreenOld;
use poni_core::screentime::{Usage, KEEP_DAYS};

/// The same for screentime.json: one write at a time, the newest snapshot wins.
static SCREEN_WRITE: Mutex<()> = Mutex::new(());
static SCREEN_LATEST: AtomicU64 = AtomicU64::new(0);
/// A write of screentime.json failed: the next call of `save_screentime`
/// writes again even if nothing changed.
static SCREEN_UNSAVED: AtomicBool = AtomicBool::new(false);
/// Moves on when Screen time goes off: a thread that reads or writes the older
/// file from before stands down, and its answer is ignored.
static SCREEN_ERA: AtomicU64 = AtomicU64::new(0);

impl App {
    // ------------------------------------------------------------ screen time

    /// Screen time came on (or was on at start): its saved days back, the
    /// foreground hook reporting, and a stretch for what's in front.
    pub(super) fn screentime_on(&mut self) {
        let (usage, outcome): (Usage, _) = poni_core::store::load_json(&paths::screentime_path());
        // One that couldn't be read isn't saved over this run (audit A5).
        self.screen_writable = outcome.writable();
        if let Some(m) = outcome.message() {
            pwarn!("screen time: {m}");
        }
        self.st.screen = usage;
        // The tracker first: a sweep only saves while there is one.
        self.screen.get_or_insert_with(Default::default);
        self.screen_swept.clear();
        self.screen_sweep();
        self.sync_front_reports();
        pinfo!("screen time: counting");
        self.screen_presence();
    }

    /// Screen time went off: nothing counts, and the counted days go.
    pub(super) fn screentime_off(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_SCREEN);
        }
        self.screen = None;
        // The hook keeps saying which window is in front for the island's lock.
        self.sync_front_reports();
        self.st.screen = Usage::default();
        self.screen_archiving = false;
        self.screen_swept.clear();
        self.st.screen_live = None;
        self.st.screen_icons.clear();
        crate::pages::screentime::reset(&mut self.st);
        self.screen_dirty = false;
        // A save still in flight must not bring the file back: it stands down
        // (the ticket moved on) and the delete waits for one that's writing.
        SCREEN_LATEST.fetch_add(1, Ordering::SeqCst);
        SCREEN_ERA.fetch_add(1, Ordering::SeqCst);
        let _turn = SCREEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        // A write that failed before this mustn't bring one on later.
        SCREEN_UNSAVED.store(false, Ordering::SeqCst);
        delete_days(paths::screentime_path());
        delete_days(paths::screentime_older_path());
        pinfo!("screen time: stopped");
    }

    /// Once a day (and at start): the days that left the last seven move to
    /// the older file, and what's older than the keep goes. A failure waits
    /// for the next day or start.
    fn screen_sweep(&mut self) {
        let today = self.st.local.day_key();
        if self.selftest.is_some() || !self.screen_writable || self.screen_archiving || self.screen_swept == today {
            return;
        }
        self.screen_swept.clone_from(&today);
        let keep = self.st.settings.screen_keep_days as usize;
        let era = SCREEN_ERA.load(Ordering::SeqCst);
        if keep <= KEEP_DAYS {
            if self.st.screen.prune(&today, keep) {
                self.screen_dirty = true;
                self.save_screentime(true);
            }
            let _ = std::thread::Builder::new().name("poni-screen-drop".into()).spawn(move || {
                let _turn = SCREEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
                if SCREEN_ERA.load(Ordering::SeqCst) == era {
                    delete_days(paths::screentime_older_path());
                }
            });
            return;
        }
        // A total gone means the older file holds a day past the keep too.
        let expired = self.st.screen.prune_totals(&today, keep);
        if expired {
            self.screen_dirty = true;
            self.save_screentime(true);
        }
        let done = self.st.screen.to_archive(&today);
        if done.days.is_empty() && !expired {
            return;
        }
        let sink = self.sink.clone();
        let spawned = std::thread::Builder::new().name("poni-screen-archive".into()).spawn(move || {
            let turn = SCREEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
            if SCREEN_ERA.load(Ordering::SeqCst) != era {
                return;
            }
            let path = paths::screentime_older_path();
            let (mut older, outcome): (Usage, _) = poni_core::store::load_json(&path);
            if let Some(m) = outcome.message() {
                crate::plog::write("WARN", &format!("screen time: {m}"));
            }
            older.merge(&done, &today, keep);
            // One that couldn't be read isn't written over.
            let ok = outcome.writable()
                && poni_core::store::save_json_atomic(&path, &older)
                    .inspect_err(|e| crate::plog::write("WARN", &format!("screen time: couldn't save the older days ({e})")))
                    .is_ok();
            drop(turn);
            sink.send(AppEvent::ScreenArchived { era, done: ok.then_some(done) });
        });
        self.screen_archiving = spawned.is_ok();
    }

    /// The older file has `done`'s days now (None: it couldn't be written, and
    /// they stay where they are).
    pub(super) fn screen_archived(&mut self, era: u64, done: Option<Usage>) {
        if era != SCREEN_ERA.load(Ordering::SeqCst) || self.screen.is_none() {
            return;
        }
        self.screen_archiving = false;
        let Some(done) = done else { return };
        let today = self.st.local.day_key();
        let keep = self.st.settings.screen_keep_days as usize;
        self.st.screen.archived(&done, &today, keep);
        self.screen_dirty = true;
        self.save_screentime(true);
        // The page's copy mustn't fall behind; one still on its way is asked
        // for again.
        match &mut self.st.screen_old {
            ScreenOld::Ready(old) => old.merge(&done, &today, keep),
            ScreenOld::Loading => {
                self.st.screen_old = ScreenOld::NotLoaded;
                self.screen_load += 1;
            }
            ScreenOld::NotLoaded => {}
        }
        if self.expanded && self.st.page == PageKind::Screentime {
            self.request_frame();
        }
    }

    /// Read the older days for the page, on a thread of their own.
    pub(super) fn screen_history(&mut self) {
        if self.selftest.is_some() {
            return;
        }
        self.screen_load += 1;
        let (load, era, sink) = (self.screen_load, SCREEN_ERA.load(Ordering::SeqCst), self.sink.clone());
        let _ = std::thread::Builder::new().name("poni-screen-history".into()).spawn(move || {
            let turn = SCREEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
            if SCREEN_ERA.load(Ordering::SeqCst) != era {
                return;
            }
            let (older, outcome): (Usage, _) = poni_core::store::load_json(&paths::screentime_older_path());
            if let Some(m) = outcome.message() {
                crate::plog::write("WARN", &format!("screen time: {m}"));
            }
            drop(turn);
            sink.send(AppEvent::ScreenHistory { load, days: older });
        });
    }

    /// The older days, if the page still waits for them.
    pub(super) fn screen_history_loaded(&mut self, load: u64, days: Usage) {
        if load == self.screen_load && matches!(self.st.screen_old, ScreenOld::Loading) {
            self.st.screen_old = ScreenOld::Ready(days);
            self.request_frame();
        }
    }

    /// Someone can be at the PC: not locked, the screen on.
    fn screen_present(&self) -> bool {
        !self.session_locked && !self.display_off
    }

    /// The PC was locked or unlocked, or its screen went off or on: the
    /// stretch ends while nobody's there, and the minute's look rests; back,
    /// a stretch starts for what's in front.
    pub(super) fn screen_presence(&mut self) {
        self.sync_ping();
        self.sync_net_speed();
        if self.screen.is_none() {
            return;
        }
        // Stamps below must be now's, not the last frame's.
        self.refresh_time();
        if self.screen_present() {
            if let Some(t) = self.screen.as_mut() {
                t.idle = false;
            }
            self.screen_open_front();
            unsafe {
                SetTimer(self.hwnd, TIMER_SCREEN, crate::screentime::CHECK_MS, None);
            }
        } else {
            self.screen_close(self.st.unix);
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_SCREEN);
            }
            self.save_screentime(true);
        }
    }

    /// End the stretch under way at `at` (unix seconds).
    pub(super) fn screen_close(&mut self, at: i64) {
        let Some(t) = self.screen.as_mut() else { return };
        if t.close(&mut self.st.screen, at) {
            self.screen_dirty = true;
        }
        self.st.screen_live = None;
    }

    /// Start a stretch for what's in front now.
    fn screen_open_front(&mut self) {
        self.refresh_time();
        let pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let (now, day) = (self.st.unix, self.st.local.day_key());
        let Some(t) = self.screen.as_mut() else { return };
        t.clock(now);
        let front = t.foreground(pid);
        t.close(&mut self.st.screen, now).then(|| self.screen_dirty = true);
        t.open(front, now, &day);
        self.st.screen_live = Self::live_of(t);
    }

    /// The minute's cut: end the stretch at `at` (the last touch) and start
    /// the next one there; never before what's already counted or today's
    /// midnight.
    fn screen_cut(&mut self, at: i64) {
        let pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let (floor, day) = (self.st.day_start_unix(), self.st.local.day_key());
        let Some(t) = self.screen.as_mut() else { return };
        let front = t.foreground(pid);
        if t.cut(&mut self.st.screen, front, at, floor, &day) {
            self.screen_dirty = true;
        }
        self.st.screen_live = Self::live_of(t);
    }

    fn live_of(t: &crate::screentime::Tracker) -> Option<crate::state::ScreenLive> {
        t.current().map(|(f, since, day)| crate::state::ScreenLive { key: f.key.clone(), name: f.name.clone(), path: f.path.clone(), since, day: day.to_string() })
    }

    /// Another window came to the front.
    pub(super) fn screen_front(&mut self, hwnd: HWND) {
        if !self.screen_present() {
            return;
        }
        // The hook can fire while no frame draws: st.unix may be a minute old.
        self.refresh_time();
        let pid = unsafe { windows::Win32::System::Threading::GetCurrentProcessId() };
        let (now, day) = (self.st.unix, self.st.local.day_key());
        let Some(t) = self.screen.as_mut() else { return };
        t.clock(now);
        t.idle = false;
        if t.switch(&mut self.st.screen, hwnd, pid, now, &day) {
            self.screen_dirty = true;
        }
        self.st.screen_live = Self::live_of(t);
        if self.expanded && self.st.page == PageKind::Screentime {
            self.request_frame();
        }
    }

    /// The minute's look: nobody there for a while ends the stretch back at
    /// the last touch; back, one starts; otherwise a cut (the page and the
    /// file keep up, and a new day starts at midnight). Then a save if
    /// anything changed.
    pub(super) fn screen_check(&mut self) {
        if self.screen.is_none() || !self.screen_present() {
            return;
        }
        self.refresh_time();
        if let Some(t) = self.screen.as_mut() {
            t.clock(self.st.unix);
        }
        let idle = crate::screentime::idle_secs();
        let was_idle = self.screen.as_ref().is_some_and(|t| t.idle);
        if idle >= crate::screentime::IDLE_S {
            if !was_idle {
                self.screen_close(self.st.unix - idle as i64);
                if let Some(t) = self.screen.as_mut() {
                    t.idle = true;
                }
            }
        } else {
            if let Some(t) = self.screen.as_mut() {
                t.idle = false;
            }
            // Cut back at the last touch, so the idle close later lands right.
            self.screen_cut(self.st.unix - idle as i64);
        }
        self.screen_sweep();
        self.save_screentime(true);
        if self.expanded && self.st.page == PageKind::Screentime {
            self.request_frame();
        }
    }

    /// Write the counted days when they changed (`thread`: off the UI
    /// thread; at the end, right here).
    pub(super) fn save_screentime(&mut self, thread: bool) {
        // `|`, not `||`: both flags are cleared.
        let dirty = std::mem::take(&mut self.screen_dirty) | SCREEN_UNSAVED.swap(false, Ordering::SeqCst);
        if !dirty || self.screen.is_none() || self.selftest.is_some() || !self.screen_writable {
            return;
        }
        let usage = self.st.screen.clone();
        // One write at a time, and only the newest snapshot: an older save
        // that gets the lock late stands down (like the clipboard's).
        let ticket = SCREEN_LATEST.fetch_add(1, Ordering::SeqCst) + 1;
        let save = move || {
            let _turn = SCREEN_WRITE.lock().unwrap_or_else(|e| e.into_inner());
            if SCREEN_LATEST.load(Ordering::SeqCst) != ticket {
                return;
            }
            if let Err(e) = poni_core::store::save_json_atomic(&paths::screentime_path(), &usage) {
                crate::plog::write("WARN", &format!("screen time: couldn't save ({e})"));
                SCREEN_UNSAVED.store(true, Ordering::SeqCst);
            }
        };
        if thread {
            if std::thread::Builder::new().name("poni-screen-save".into()).spawn(save).is_err() {
                SCREEN_UNSAVED.store(true, Ordering::SeqCst);
            }
        } else {
            save();
        }
    }

    /// The icons the Screen time page asked for (once each), on a thread of
    /// their own.
    pub(super) fn screen_icons(&mut self, list: Vec<(String, String)>) {
        let sink = self.sink.clone();
        let _ = std::thread::Builder::new().name("poni-screen-icons".into()).spawn(move || {
            for (key, path) in list {
                if let Ok(img) = services::imaging::shell_icon(&path, 48) {
                    sink.send(AppEvent::ScreenIcon(key, img));
                }
            }
        });
    }
}

/// Delete a file of counted days, with its backup and any damaged copy moved
/// aside: they hold days too.
fn delete_days(path: std::path::PathBuf) {
    let copies = poni_core::store::other_copies(&path);
    for p in std::iter::once(path).chain(copies) {
        if let Err(e) = std::fs::remove_file(p) {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::plog::write("WARN", &format!("screen time: couldn't delete the counted days ({e})"));
            }
        }
    }
}
