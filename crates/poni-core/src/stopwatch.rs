//! The stopwatch and the free timer's length. Time is a monotonic clock in
//! seconds supplied by the caller. Nothing here is saved over a restart.

use crate::datetime::LocalDateTime;

/// The free timer's length, minutes: 1 min to 23 h 59.
pub const TIMER_MIN_LO: u32 = 1;
pub const TIMER_MIN_HI: u32 = 23 * 60 + 59;
pub const TIMER_MIN_DEFAULT: u32 = 10;

/// A length as the timer keeps it (0 is one never set).
pub fn timer_len(min: u32) -> u32 {
    if min == 0 {
        TIMER_MIN_DEFAULT
    } else {
        min.clamp(TIMER_MIN_LO, TIMER_MIN_HI)
    }
}

/// The length after its hours (`hours`) or minutes field moved `by` steps.
/// A field wraps within itself and never carries into the other; a field
/// never wraps to a length of zero (it skips to 1).
pub fn step_timer(min: u32, hours: bool, by: i32) -> u32 {
    let (h, m) = ((timer_len(min) / 60) as i32, (timer_len(min) % 60) as i32);
    // The lowest value of the field that moves: 1 while the other is 0.
    let wrap = |v: i32, size: i32, other: i32| {
        let lo = i32::from(other == 0);
        lo + (v - lo + by).rem_euclid(size - lo)
    };
    let (h, m) = if hours { (wrap(h, 24, m), m) } else { (h, wrap(m, 60, h)) };
    (h * 60 + m) as u32
}

/// "10 min", "2 h", "1 h 30 min".
pub fn fmt_minutes(min: u32) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Run {
    #[default]
    Idle,
    /// As if it had started at `since` and never paused.
    Running { since: f64 },
    Paused { elapsed: f64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stopwatch {
    run: Run,
    /// The wall clock when it was first started, for "Started at".
    pub started: Option<LocalDateTime>,
}

impl Stopwatch {
    /// Start, or resume. Running already: nothing changes.
    pub fn start(&mut self, now: f64, local: LocalDateTime) {
        match self.run {
            Run::Idle => {
                self.run = Run::Running { since: now };
                self.started = Some(local);
            }
            Run::Paused { elapsed } => self.run = Run::Running { since: now - elapsed },
            Run::Running { .. } => {}
        }
    }

    pub fn pause(&mut self, now: f64) {
        if self.is_running() {
            self.run = Run::Paused { elapsed: self.elapsed(now) };
        }
    }

    pub fn toggle(&mut self, now: f64, local: LocalDateTime) {
        if self.is_running() {
            self.pause(now)
        } else {
            self.start(now, local)
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Seconds counted so far, pauses left out.
    pub fn elapsed(&self, now: f64) -> f64 {
        match self.run {
            Run::Idle => 0.0,
            Run::Running { since } => (now - since).max(0.0),
            Run::Paused { elapsed } => elapsed,
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self.run, Run::Running { .. })
    }

    /// Running or paused.
    pub fn is_active(&self) -> bool {
        !matches!(self.run, Run::Idle)
    }

    /// Seconds until the shown (whole) second changes.
    pub fn next_second_boundary(&self, now: f64) -> Option<f64> {
        self.is_running().then(|| 1.0 - self.elapsed(now).fract())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_while_running() {
        let local = LocalDateTime { hour: 13, minute: 22, ..Default::default() };
        let later = LocalDateTime { hour: 14, ..local };
        let mut s = Stopwatch::default();
        assert_eq!((s.elapsed(5.0), s.is_active(), s.next_second_boundary(5.0)), (0.0, false, None));
        s.start(10.0, local);
        assert_eq!(s.elapsed(14.5), 4.5);
        assert_eq!(s.next_second_boundary(14.25), Some(0.75));
        s.pause(20.0);
        assert_eq!((s.elapsed(500.0), s.is_running(), s.is_active(), s.next_second_boundary(500.0)), (10.0, false, true, None));
        s.start(500.0, later);
        assert_eq!(s.elapsed(505.0), 15.0, "resumes where it paused");
        assert_eq!(s.started, Some(local), "the first start is the one shown");
        s.start(600.0, later);
        assert_eq!(s.elapsed(600.0), 110.0, "starting a running one changes nothing");
        s.toggle(600.0, later);
        assert!(!s.is_running());
        s.reset();
        assert_eq!((s.elapsed(700.0), s.started), (0.0, None));
    }

    #[test]
    fn a_length_stays_between_a_minute_and_a_day() {
        assert_eq!(timer_len(0), 10);
        assert_eq!(timer_len(5000), TIMER_MIN_HI);
        assert_eq!(step_timer(10, false, 1), 11);
        assert_eq!(step_timer(59, false, 1), 1, "minutes wrap past zero while there are no hours");
        assert_eq!(step_timer(1, false, -1), 59);
        assert_eq!(step_timer(60 + 59, false, 1), 60, "no carry into the hours");
        assert_eq!(step_timer(60, false, -1), 60 + 59);
        assert_eq!(step_timer(30, true, 1), 90);
        assert_eq!(step_timer(30, true, -1), 23 * 60 + 30);
        assert_eq!(step_timer(60, true, -1), 23 * 60, "no minutes: the hours never reach zero");
        assert_eq!(step_timer(23 * 60, true, 1), 60);
        for min in [1, 59, 60, 61, TIMER_MIN_HI] {
            for hours in [false, true] {
                for by in [-61, -3, -1, 1, 3, 61] {
                    let got = step_timer(min, hours, by);
                    assert!((TIMER_MIN_LO..=TIMER_MIN_HI).contains(&got), "{min} {hours} {by} -> {got}");
                }
            }
        }
    }

    #[test]
    fn lengths_in_words() {
        assert_eq!(fmt_minutes(10), "10 min");
        assert_eq!(fmt_minutes(120), "2 h");
        assert_eq!(fmt_minutes(90), "1 h 30 min");
    }
}
