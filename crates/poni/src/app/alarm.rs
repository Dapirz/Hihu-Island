//! The alarm's sound and its 2 minutes (`crate::alarm` has the queue), and
//! the check for a newer release.

use super::*;
use crate::services::update::Answer;
use crate::state::UpdateNote;

impl App {
    /// Each frame: the alarm that should be heard now is, with a one-shot
    /// timer for its end. No sound in the self-test.
    pub(super) fn sync_alarm(&mut self) {
        // The open island hides notices: it closes so the Stop is there.
        if self.expanded && self.st.alarm_about_to_ring() {
            // Kept open: opened again once no alarm is left.
            self.repin |= self.st.pinned;
            self.st.pinned = false;
            self.cancel_hover();
            self.collapse();
        }
        let want = self.st.sync_alarm(self.expanded);
        self.restore_pinned();
        if want == self.alarm_heard {
            return;
        }
        self.stop_alarm_sound();
        if want.is_some() {
            if !self.testing {
                services::sound::ring(self.st.settings.alarm_tone);
            }
            unsafe { SetTimer(self.hwnd, TIMER_ALARM, crate::alarm::RING_S * 1000, None) };
            pinfo!("alarm: ringing");
        }
        self.alarm_heard = want;
        self.request_frame();
    }

    /// Keep island open, taken away for an alarm, comes back after the last
    /// one and whatever notice follows it (the check mark, a card).
    fn restore_pinned(&mut self) {
        if !self.repin || !self.st.alarm.is_empty() || self.st.notice.is_some() {
            return;
        }
        self.repin = false;
        if self.locked() {
            return;
        }
        self.st.pinned = true;
        if !self.fullscreen_hidden {
            self.expand();
        }
    }

    /// Stop, from the lock shortcut or a click on a locked island: the alarm
    /// being heard goes and the lock stays as it is. False: none rings.
    pub(super) fn stop_ringing_alarm(&mut self) -> bool {
        if !self.st.alarm_stop() {
            return false;
        }
        pinfo!("alarm: stopped");
        self.sync_alarm();
        self.request_frame();
        true
    }

    /// The lock shortcut: Stop while an alarm rings, else lock or unlock.
    pub(super) fn on_lock_hotkey(&mut self) {
        if !self.stop_ringing_alarm() {
            self.toggle_lock();
        }
    }

    /// Silence now (Quit, shutdown, an import, or the next alarm's turn).
    pub(super) fn stop_alarm_sound(&mut self) {
        if self.alarm_heard.take().is_some() {
            unsafe {
                let _ = KillTimer(self.hwnd, TIMER_ALARM);
            }
            services::sound::stop();
        }
    }

    /// Ask GitHub for a newer release: from Check now (`asked`), or as the
    /// island opens when the setting is on and the last check is a day old.
    pub(super) fn check_update(&mut self, asked: bool) {
        if self.testing {
            return;
        }
        let now = clock::unix_now();
        if !asked && !(self.st.settings.update_check && poni_core::update::due(self.st.store.update_checked, now)) {
            return;
        }
        if asked {
            self.st.ui.update_note = Some(UpdateNote::Checking);
        }
        if std::mem::replace(&mut self.st.ui.update_busy, true) {
            return;
        }
        // Counted now: a check that fails isn't tried again on every open.
        self.st.store.update_checked = Some(now);
        unsafe { SetTimer(self.hwnd, TIMER_SAVE, 800, None) };
        services::update::check(self.sink.clone());
    }

    pub(super) fn on_update(&mut self, answer: Answer) {
        self.st.ui.update_busy = false;
        self.st.ui.update_note = Some(match answer {
            Answer::Latest => {
                self.st.store.update_latest = None;
                UpdateNote::Latest
            }
            Answer::Newer(v) => {
                self.st.store.update_latest = Some(poni_core::update::text(v));
                pinfo!("update check: version {} is out", poni_core::update::text(v));
                UpdateNote::Newer
            }
            Answer::Unreachable => UpdateNote::Unreachable,
        });
        unsafe { SetTimer(self.hwnd, TIMER_SAVE, 800, None) };
        if let Some(w) = self.settings_win.as_mut() {
            w.view.dirty = true;
        }
    }
}
