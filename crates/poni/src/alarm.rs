//! Alarms that ring until stopped: the free timer's end and reminders
//! (Settings > General > Alarm).
//!
//! An alarm is a notice that stays until the person deals with it. They queue
//! here, the first one on show, so none is lost. This module is the state
//! only: [`AppState::sync_alarm`] puts the notice up and says which alarm
//! should be heard, and `app/alarm.rs` plays it and times it out.

use crate::icons::Icon;
use crate::pages::PageKind;
use crate::state::{AppState, InlineAction, Notice, NoticeAction, NOTICE_S};
use poni_core::geom::Color;

/// An alarm is heard at most this long; its notice stays after.
pub const RING_S: u32 = 120;

struct Entry {
    id: u64,
    notice: Notice,
    /// The event or task, for "10 min".
    reminded: u64,
    /// Heard already: it shows without a sound from now on.
    rung: bool,
}

#[derive(Default)]
pub struct Alarms {
    /// The first is the one on show.
    queue: Vec<Entry>,
    /// The one being heard now.
    playing: Option<u64>,
    /// Another notice that came while an alarm held the island: it shows after.
    waiting: Option<Notice>,
    /// The pointer came onto the silent alarm on show.
    seen: bool,
    last_id: u64,
}

impl Alarms {
    /// An alarm is being heard: its notice shows and takes clicks, even over
    /// a full-screen app or on a locked island.
    pub fn ringing(&self) -> bool {
        self.playing.is_some()
    }

    /// Nothing is left to be heard: all of them were, or Sounds is off.
    fn silent(&self, sounds: bool) -> bool {
        !sounds || self.queue.iter().all(|e| e.rung)
    }

    /// No alarm waits to be dealt with.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    fn holds(&self, n: &Notice) -> bool {
        self.queue.iter().any(|e| e.notice == *n)
    }

    fn push(&mut self, notice: Notice, reminded: u64) {
        self.last_id += 1;
        let entry = Entry { id: self.last_id, notice, reminded, rung: false };
        // Ahead of one that already fell silent, behind one still to be heard.
        if self.queue.first().is_some_and(|e| e.rung) {
            self.queue.insert(0, entry);
        } else {
            self.queue.push(entry);
        }
    }

    /// The sound stops; that alarm isn't heard again.
    fn silence(&mut self) {
        if let Some(id) = self.playing.take() {
            if let Some(e) = self.queue.iter_mut().find(|e| e.id == id) {
                e.rung = true;
            }
        }
    }

    /// [`RING_S`] is up. One still to be heard takes the place of the one
    /// that was.
    pub fn time_out(&mut self) {
        self.silence();
        if self.queue.first().is_some_and(|e| e.rung) {
            if let Some(i) = self.queue.iter().position(|e| !e.rung) {
                let next = self.queue.remove(i);
                self.queue.insert(0, next);
            }
        }
    }
}

impl AppState {
    /// Queue an alarm: a notice with `inline` (and `also`) as its pills that
    /// opens `page` on a click.
    #[allow(clippy::too_many_arguments)]
    pub fn ring(&mut self, icon: Icon, color: Color, title: impl Into<String>, subtitle: impl Into<String>, page: PageKind, inline: InlineAction, also: Option<InlineAction>, reminded: u64) {
        let notice = Notice {
            icon,
            color,
            title: title.into(),
            title_dim: String::new(),
            subtitle: subtitle.into(),
            until: f64::INFINITY,
            action: Some(NoticeAction::OpenPage(page)),
            inline: Some(inline),
            reveal: None,
            also,
        };
        self.alarm.push(notice, reminded);
    }

    /// The notice on show is an alarm's.
    pub fn alarm_shows(&self) -> bool {
        self.alarm.queue.first().is_some_and(|e| self.notice.as_ref() == Some(&e.notice))
    }

    /// The event or task of the alarm on show.
    pub fn alarm_reminded(&self) -> Option<u64> {
        self.alarm_shows().then(|| self.alarm.queue[0].reminded)
    }

    /// A prayer's adzan or notice goes before any alarm.
    fn prayer_first(&self) -> bool {
        self.prayer.adzan || self.notice.as_ref().is_some_and(|n| n.action == Some(NoticeAction::OpenPage(PageKind::Prayer)))
    }

    /// An alarm not heard yet is about to be: an open island closes for it, so
    /// its Stop is there to see.
    pub fn alarm_about_to_ring(&self) -> bool {
        self.settings.sounds && !self.prayer_first() && self.alarm.queue.first().is_some_and(|e| !e.rung && self.alarm.playing != Some(e.id))
    }

    /// Put the first alarm's notice up and say which alarm should be heard
    /// now (None: silence). `open`: the island is open, so no notice shows.
    pub fn sync_alarm(&mut self, open: bool) -> Option<u64> {
        if self.alarm.queue.is_empty() {
            self.alarm.playing = None;
            if self.notice.is_none() {
                if let Some(mut n) = self.alarm.waiting.take() {
                    n.until = self.now + NOTICE_S;
                    self.notice = Some(n);
                }
            }
            return None;
        }
        // A pill just pressed shows its check for a moment first.
        let checking = self.notice.as_ref().is_some_and(|n| n.icon == Icon::Check && n.inline.is_some() && n.until.is_finite());
        if open || checking || self.prayer_first() {
            self.alarm.silence();
            return None;
        }
        if !self.alarm_shows() {
            // With nothing left to hear, another notice has its own time; the
            // alarm comes back when it has gone.
            if self.notice.is_some() && self.alarm.silent(self.settings.sounds) {
                self.alarm.silence();
                return None;
            }
            if let Some(n) = self.notice.take() {
                if !self.alarm.holds(&n) {
                    self.alarm.waiting = Some(n);
                }
            }
            self.notice = Some(self.alarm.queue[0].notice.clone());
            self.alarm.seen = false;
        }
        let first = &self.alarm.queue[0];
        let want = (!first.rung && self.settings.sounds).then_some(first.id);
        if self.alarm.playing != want {
            self.alarm.silence();
            self.alarm.playing = want;
        }
        want
    }

    /// The alarm on show is dealt with (Stop, Done, 10 min, a click on it).
    /// Its notice stays for the caller to take away. False: none shows.
    pub fn alarm_dismiss(&mut self) -> bool {
        if !self.alarm_shows() {
            return false;
        }
        self.alarm.queue.remove(0);
        self.alarm.playing = None;
        true
    }

    /// Stop for the alarm being heard (the lock shortcut), even with another
    /// notice just come over it. False: none rings.
    pub fn alarm_stop(&mut self) -> bool {
        let Some(id) = self.alarm.playing.take() else { return false };
        if self.alarm_shows() {
            self.notice = None;
        }
        self.alarm.queue.retain(|e| e.id != id);
        true
    }

    /// The island opened: the alarm on show goes with its notice, and the
    /// ones behind it show later without a sound.
    pub fn alarm_opened(&mut self) {
        if self.alarm_dismiss() {
            self.notice = None;
        }
        self.alarm.silence();
        for e in &mut self.alarm.queue {
            e.rung = true;
        }
    }

    /// The pointer came onto the closed island (`on`) or left it. A silent
    /// alarm it was on goes as it leaves. True: one went.
    pub fn alarm_pointer(&mut self, on: bool) -> bool {
        if on {
            self.alarm.seen |= !self.alarm.ringing() && self.alarm_shows();
            false
        } else if std::mem::take(&mut self.alarm.seen) && self.alarm_dismiss() {
            self.notice = None;
            true
        } else {
            false
        }
    }

    /// Every alarm goes (an import).
    pub fn alarm_clear(&mut self) {
        if self.alarm_shows() {
            self.notice = None;
        }
        self.alarm = Alarms::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Command, Sound};
    use poni_core::geom::palette;

    fn state() -> AppState {
        AppState::new(Default::default(), Default::default())
    }

    fn ring(st: &mut AppState, title: &str) {
        st.ring(Icon::Timer, palette::ORANGE, title, "5 min", PageKind::Focus, InlineAction::StopAlarm, None, 7);
    }

    fn shown(st: &AppState) -> Option<&str> {
        st.notice.as_ref().map(|n| n.title.as_str())
    }

    #[test]
    fn it_rings_until_stopped() {
        let mut st = state();
        ring(&mut st, "Timer done");
        assert!(st.alarm_about_to_ring());
        let id = st.sync_alarm(false);
        assert!(id.is_some() && st.alarm.ringing());
        assert_eq!((shown(&st), st.alarm_reminded()), (Some("Timer done"), Some(7)));
        assert!(st.notice.as_ref().is_some_and(|n| n.until.is_infinite()));
        assert_eq!(st.sync_alarm(false), id, "the same one goes on");
        assert!(st.alarm_dismiss());
        st.notice = None;
        assert_eq!(st.sync_alarm(false), None);
        assert!(!st.alarm.ringing() && st.notice.is_none());
    }

    #[test]
    fn after_two_minutes_the_notice_stays_without_a_sound() {
        let mut st = state();
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        st.alarm.time_out();
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Timer done"));
        // Pointed at, it goes as the pointer leaves.
        assert!(!st.alarm_pointer(true));
        assert!(st.alarm_pointer(false));
        assert!(st.notice.is_none() && st.sync_alarm(false).is_none() && st.notice.is_none());
    }

    #[test]
    fn a_pointer_on_a_ringing_alarm_leaves_it() {
        let mut st = state();
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        st.alarm_pointer(true);
        assert!(!st.alarm_pointer(false));
        assert!(st.alarm.ringing() && st.alarm_shows());
    }

    #[test]
    fn a_chime_doesn_t_cut_a_ringing_alarm() {
        let mut st = state();
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        st.chime();
        assert!(st.cmds.is_empty());
        st.alarm.time_out();
        st.chime();
        assert_eq!(st.cmds, vec![Command::Play(Sound::Chime)]);
    }

    #[test]
    fn a_prayer_stops_the_ring_and_the_alarm_comes_back_silent() {
        let mut st = state();
        ring(&mut st, "Meeting");
        st.sync_alarm(false);
        st.notify(Icon::Moon, palette::BLUE, "Dzuhur", "12:00", 10.0, Some(NoticeAction::OpenPage(PageKind::Prayer)));
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Dzuhur"));
        st.notice = None;
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Meeting"));
        // The adzan's flag holds it back even with its notice clicked away.
        ring(&mut st, "Later");
        st.alarm_dismiss();
        st.notice = None;
        st.prayer.adzan = true;
        assert_eq!(st.sync_alarm(false), None);
        assert!(st.notice.is_none());
        st.prayer.adzan = false;
        assert!(st.sync_alarm(false).is_some());
        assert_eq!(shown(&st), Some("Later"));
    }

    #[test]
    fn two_alarms_are_both_kept() {
        let mut st = state();
        ring(&mut st, "First");
        let first = st.sync_alarm(false);
        ring(&mut st, "Second");
        assert_eq!(st.sync_alarm(false), first);
        st.alarm_dismiss();
        st.notice = None;
        let second = st.sync_alarm(false);
        assert!(second.is_some() && second != first);
        assert_eq!(shown(&st), Some("Second"));
        // One that fell silent makes way for a new one, and comes after it.
        st.alarm.time_out();
        st.sync_alarm(false);
        ring(&mut st, "Third");
        assert!(st.sync_alarm(false).is_some());
        assert_eq!(shown(&st), Some("Third"));
        st.alarm_dismiss();
        st.notice = None;
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Second"));
    }

    #[test]
    fn a_queued_one_is_heard_when_the_first_times_out() {
        let mut st = state();
        ring(&mut st, "First");
        ring(&mut st, "Second");
        st.sync_alarm(false);
        st.alarm.time_out();
        assert!(st.sync_alarm(false).is_some());
        assert_eq!(shown(&st), Some("Second"));
    }

    #[test]
    fn opening_the_island_takes_it_and_quiets_the_rest() {
        let mut st = state();
        ring(&mut st, "First");
        ring(&mut st, "Second");
        st.sync_alarm(false);
        st.alarm_opened();
        assert!(!st.alarm.ringing() && st.notice.is_none() && !st.alarm_about_to_ring());
        assert_eq!(st.sync_alarm(true), None);
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Second"));
    }

    #[test]
    fn a_snoozed_one_rings_again() {
        let mut st = state();
        ring(&mut st, "Meeting");
        st.sync_alarm(false);
        // "10 min": the check shows for a moment, silently.
        st.alarm_dismiss();
        if let Some(n) = st.notice.as_mut() {
            n.icon = Icon::Check;
            n.until = 1.0;
        }
        assert_eq!(st.sync_alarm(false), None);
        st.notice = None;
        ring(&mut st, "Meeting");
        assert!(st.sync_alarm(false).is_some());
    }

    #[test]
    fn with_sounds_off_the_notice_still_stays() {
        let mut st = state();
        st.settings.sounds = false;
        ring(&mut st, "Timer done");
        assert!(!st.alarm_about_to_ring());
        assert_eq!(st.sync_alarm(false), None);
        assert!(st.alarm_shows());
        // Switched off while ringing, it falls silent for good.
        st.settings.sounds = true;
        assert!(st.sync_alarm(false).is_some());
        st.settings.sounds = false;
        assert_eq!(st.sync_alarm(false), None);
        st.settings.sounds = true;
        assert_eq!(st.sync_alarm(false), None);
    }

    #[test]
    fn a_silent_one_lets_another_notice_have_its_time() {
        let mut st = state();
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        st.alarm.time_out();
        st.sync_alarm(false);
        st.alarm_pointer(true);
        st.notify(Icon::Coffee, palette::GREEN, "Focus done", "5 min break", 6.0, None);
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Focus done"));
        // Neither pointing at the card nor opening the island takes the alarm.
        st.alarm_pointer(true);
        assert!(!st.alarm_pointer(false) && !st.alarm_dismiss());
        st.alarm_opened();
        // The card's time is up.
        st.notice = None;
        assert_eq!(st.sync_alarm(false), None);
        assert_eq!(shown(&st), Some("Timer done"));
    }

    #[test]
    fn with_sounds_off_a_new_one_waits_only_for_the_card_on_show() {
        let mut st = state();
        st.settings.sounds = false;
        st.notify(Icon::Coffee, palette::GREEN, "Focus done", "5 min break", 6.0, None);
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        assert_eq!(shown(&st), Some("Focus done"));
        st.notice = None;
        st.sync_alarm(false);
        assert_eq!(shown(&st), Some("Timer done"));
    }

    #[test]
    fn a_new_one_takes_over_a_card() {
        let mut st = state();
        st.notify(Icon::Coffee, palette::GREEN, "Focus done", "5 min break", 6.0, None);
        ring(&mut st, "Timer done");
        assert!(st.sync_alarm(false).is_some());
        assert_eq!(shown(&st), Some("Timer done"));
    }

    #[test]
    fn stop_takes_the_one_being_heard_and_only_that() {
        let mut st = state();
        assert!(!st.alarm_stop());
        ring(&mut st, "First");
        ring(&mut st, "Second");
        st.sync_alarm(false);
        // Another notice just came, not yet put behind the alarm: it stays.
        st.notify(Icon::Coffee, palette::GREEN, "Focus done", "5 min break", 6.0, None);
        assert!(st.alarm_stop() && !st.alarm.ringing());
        assert_eq!(shown(&st), Some("Focus done"));
        // The next one is heard.
        assert!(st.sync_alarm(false).is_some());
        assert_eq!(shown(&st), Some("Second"));
        st.alarm.time_out();
        st.sync_alarm(false);
        assert!(!st.alarm_stop(), "a silent one isn't ringing");
        assert_eq!(shown(&st), Some("Second"));
    }

    #[test]
    fn another_notice_waits_behind_it() {
        let mut st = state();
        ring(&mut st, "Timer done");
        st.sync_alarm(false);
        st.notify(Icon::Coffee, palette::GREEN, "Focus done", "5 min break", 6.0, None);
        st.sync_alarm(false);
        assert_eq!(shown(&st), Some("Timer done"));
        st.alarm_dismiss();
        st.notice = None;
        st.sync_alarm(false);
        assert_eq!(shown(&st), Some("Focus done"));
    }
}
