//! Values that ease to where the person moved them: the Settings window's
//! switches and highlights, and the open island's washes, bars, rows and
//! cross-fades. A critically damped spring a value, stepped by the frames
//! being drawn anyway; no timer and no thread, and no frame asked for once
//! it has arrived.
//!
//! The Settings window keeps a [`Motion`] of its own. The open island has
//! one ([`island`], reached through [`crate::ui::Ui`]): a value asked for
//! the first time is already where it's going (nothing moves because a page
//! opened), one not asked for in a frame is dropped, and all go as the
//! island closes. With Smooth pages off (Settings > Island, `page_motion`)
//! or on battery saver everything lands at once. Windows' Animation effects
//! aren't read: the island's own springs never followed them.

use poni_core::geom::Rect;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

// A pace is a critically damped spring of this many radians a second, so a
// value never overshoots and has all but arrived after about 4.5 / pace
// seconds.

/// The open island's highlights, bars, rows and cross-fades: there in
/// about a fifth of a second.
pub(crate) const MOVE: f32 = 40.0;

/// Hover and press washes: under a tenth of a second.
pub(crate) const WASH: f32 = 92.0;
/// A switch's knob and colour.
pub(crate) const SWITCHING: f32 = 32.0;
/// A highlight going to another row or choice.
pub(crate) const SLIDE: f32 = 32.0;
/// The content after a mouse wheel.
pub(crate) const SCROLLING: f32 = 29.3;
/// A motion's first step out of rest: about one refresh (144 Hz's is 1/144,
/// 60 Hz's 1/60), however long the window was still.
const FIRST_STEP: f32 = 1.0 / 120.0;

/// Values that glide to where they're going, a step a frame at the
/// display's own rate (120 Hz on ProMotion, 144 Hz on a 144 Hz screen),
/// and stop there. Only answers to the person move: a value first asked
/// for starts where it's going, so the window opens complete.
#[derive(Default)]
pub(crate) struct Motion {
    /// Each value, its speed, and whether it is the section's content's,
    /// by key.
    vals: HashMap<u64, (f32, f32, bool)>,
    /// Values asked for from now on (this frame) are the section's content's.
    pub(crate) content: bool,
    /// Seconds since the last frame, at most a thirtieth: a long pause
    /// doesn't jump.
    dt: f32,
    last: f64,
    /// Something hasn't arrived yet.
    pub(crate) moving: bool,
    /// This frame, everything lands at once.
    snap: bool,
    /// So does the next one (a section opened from outside).
    pub(crate) snap_next: bool,
    /// Where the last frame's sliders take the wheel: the content doesn't
    /// scroll under them.
    pub(crate) sliders: Vec<Rect>,
    /// Where what still moves will be drawn on the next frame (from where
    /// it is to where it's going): a frame of a glide redraws only that.
    pub(crate) next: Option<Rect>,
    /// Values nothing asked for in a frame are dropped at the next (the
    /// open island's: a page's rows come and go).
    prune: bool,
    used: HashSet<u64>,
    swaps: HashMap<u64, Swap>,
}

/// What showed at a key before what shows now, while it fades out.
struct Swap {
    stamp: u64,
    text: String,
    old_stamp: u64,
    old: String,
}

impl Motion {
    pub(crate) fn begin(&mut self, now: f64, still: bool) {
        // Out of rest, a motion starts with one refresh's step, not the whole
        // time since the last frame (a jump on its first frame).
        let dt = if self.moving { (now - self.last) as f32 } else { FIRST_STEP };
        self.dt = dt.clamp(0.0, 1.0 / 30.0);
        self.last = now;
        self.moving = false;
        self.snap = still || std::mem::take(&mut self.snap_next);
        self.next = None;
        self.content = false;
        if self.prune {
            let used = std::mem::take(&mut self.used);
            self.vals.retain(|k, _| used.contains(k));
            self.swaps.retain(|k, _| used.contains(k));
        }
    }

    /// Another section opens: its rows start where they're going, not where
    /// the last section's rows in their place were (a switch would slide).
    pub(crate) fn leave_section(&mut self) {
        self.vals.retain(|_, v| !v.2);
    }

    /// Something in `r` still moves: the next frame redraws it.
    pub(crate) fn cover(&mut self, r: Rect) {
        self.next = Some(match self.next {
            Some(n) => {
                let (x0, y0) = (n.x.min(r.x), n.y.min(r.y));
                Rect::new(x0, y0, n.right().max(r.right()) - x0, n.bottom().max(r.bottom()) - y0)
            }
            None => r,
        });
    }

    /// `key`'s value this frame on its way to `target` at `pace`; within
    /// `near` it has arrived.
    pub(crate) fn glide(&mut self, key: u64, target: f32, pace: f32, near: f32) -> f32 {
        if self.prune {
            self.used.insert(key);
        }
        let content = self.content;
        let e = self.vals.entry(key).or_insert((target, 0.0, content));
        let (x, v, _) = *e;
        if self.snap || ((x - target).abs() < near && v.abs() < near * pace) {
            *e = (target, 0.0, content);
            return target;
        }
        self.moving = true;
        if self.dt <= 0.0 {
            return x;
        }
        let (t, d) = (self.dt, x - target);
        let k = (-pace * t).exp();
        let nd = (d + (v + pace * d) * t) * k;
        let nv = (v - pace * (v + pace * d) * t) * k;
        *e = (target + nd, nv, content);
        target + nd
    }

    /// A 0..1 value (an opacity, a switch's way across): within 0.4 % it
    /// has arrived.
    pub(crate) fn fade(&mut self, key: u64, target: f32, pace: f32) -> f32 {
        self.glide(key, target, pace, 0.004)
    }

    /// A position or a size, in DIPs: within a third of one it has arrived
    /// (under a pixel at any scale), so no frames go to a tail nobody sees.
    pub(crate) fn slide(&mut self, key: u64, target: f32, pace: f32) -> f32 {
        self.glide(key, target, pace, 0.3)
    }

    /// Put `key` at `value` now (a trackpad's scroll).
    pub(crate) fn jump(&mut self, key: u64, value: f32) {
        if self.prune {
            self.used.insert(key);
        }
        self.vals.insert(key, (value, 0.0, self.content));
    }

    /// Where `key` is now, if it has been asked for.
    pub(crate) fn value(&self, key: u64) -> Option<f32> {
        self.vals.get(&key).map(|v| v.0)
    }

    /// `text` at `key`, cross-faded when `stamp` changes (a change of text
    /// alone is at once): the text it replaces while that still shows, and
    /// how far the new one is in (0..1). Changed again half way, what shows
    /// most goes out from where it is.
    pub(crate) fn swap(&mut self, key: u64, stamp: u64, text: &str, pace: f32) -> (Option<String>, f32) {
        let k = mkey(key, K_SWAP);
        let t = self.value(k).unwrap_or(1.0).clamp(0.0, 1.0);
        let e = self.swaps.entry(key).or_insert_with(|| Swap { stamp, text: text.to_string(), old_stamp: stamp, old: String::new() });
        let mut restart = None;
        if e.stamp != stamp {
            if t >= 0.5 || stamp == e.old_stamp {
                e.old = std::mem::take(&mut e.text);
                e.old_stamp = e.stamp;
                restart = Some(1.0 - t);
            }
            e.stamp = stamp;
        }
        if e.text != text {
            e.text = text.to_string();
        }
        if let Some(v) = restart {
            self.jump(k, v);
        }
        let t = self.fade(k, 1.0, pace);
        if self.prune {
            self.used.insert(key);
        }
        let old = self.swaps.get(&key).filter(|_| t < 1.0).map(|e| e.old.clone());
        (old, t)
    }
}

/// A key for one of a widget's moving values.
pub(crate) fn mkey(id: u64, what: u64) -> u64 {
    id.wrapping_mul(0x9E3779B97F4A7C15) ^ what
}

const K_SWAP: u64 = 0x5157;

thread_local! {
    static ISLAND: RefCell<Motion> = RefCell::new(Motion { prune: true, ..Motion::default() });
}

/// The open island's values.
pub(crate) fn island<R>(f: impl FnOnce(&mut Motion) -> R) -> R {
    ISLAND.with(|m| f(&mut m.borrow_mut()))
}

/// A frame of the island starts; `still`: everything lands at once.
pub(crate) fn island_begin(now: f64, still: bool) {
    island(|m| m.begin(now, still));
}

/// The island closed: nothing of its pages is kept.
pub(crate) fn island_clear() {
    island(|m| {
        m.vals.clear();
        m.swaps.clear();
        m.used.clear();
        m.moving = false;
    });
}

/// Something of the island's last frame hasn't arrived.
pub(crate) fn island_moving() -> bool {
    island(|m| m.moving)
}

/// Everything lands at once this frame.
pub(crate) fn island_still() -> bool {
    island(|m| m.snap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_glides_without_overshoot_and_stops() {
        let mut m = Motion::default();
        // Asked for the first time, a value starts where it's going: the
        // window opens complete.
        m.begin(1.0, false);
        assert_eq!(m.slide(7, 100.0, SLIDE), 100.0);
        assert!(!m.moving);
        // Sent elsewhere, it moves a little every frame at 144 Hz, never
        // past where it's going, and stops there.
        let (mut t, mut last, mut frames) = (1.0, 100.0f32, 0);
        loop {
            t += 1.0 / 144.0;
            m.begin(t, false);
            let x = m.slide(7, 0.0, SLIDE);
            assert!(x <= last + 1e-4 && x >= 0.0, "frame {frames}: {x} after {last}");
            last = x;
            frames += 1;
            if !m.moving {
                break;
            }
            assert!(frames < 144, "still moving after a second");
        }
        assert_eq!(last, 0.0);
        // About a quarter of a second, then no more frames.
        assert!((22..45).contains(&frames), "{frames} frames");
        m.begin(t + 1.0 / 144.0, false);
        assert_eq!(m.slide(7, 0.0, SLIDE), 0.0);
        assert!(!m.moving);
        // A switch's knob arrives sooner; a hover wash sooner still.
        let count = |pace: f32| {
            let mut m = Motion::default();
            m.begin(1.0, false);
            m.fade(1, 0.0, pace);
            let (mut t, mut n) = (1.0, 0);
            loop {
                t += 1.0 / 144.0;
                m.begin(t, false);
                m.fade(1, 1.0, pace);
                n += 1;
                if !m.moving || n > 300 {
                    return n;
                }
            }
        };
        assert!(count(WASH) < count(SWITCHING) && count(SWITCHING) <= 36, "wash {} switch {}", count(WASH), count(SWITCHING));
        // Smooth pages off (or a picture): everything lands at once.
        m.begin(t + 1.0, true);
        assert_eq!(m.slide(7, 50.0, SLIDE), 50.0);
        assert!(!m.moving);
        // Out of rest, the first step is about one refresh, however long the
        // window was still: no jump as it starts.
        let mut m = Motion::default();
        m.begin(1.0, false);
        m.slide(9, 0.0, SLIDE);
        m.begin(10.0, false);
        let first = m.slide(9, 100.0, SLIDE);
        assert!(first > 0.0 && first < 3.0, "first step {first}");
        // A long pause on the way doesn't jump either: a step is at most a 30th of a second.
        m.begin(20.0, false);
        let next = m.slide(9, 100.0, SLIDE);
        assert!(next < 40.0, "{first} then {next}");
        // Another section opens: the switch in a row's place starts as it is
        // (no slide from the last section's), while the sidebar's highlight
        // glides on.
        let mut m = Motion::default();
        m.begin(1.0, false);
        m.slide(1, 0.0, SLIDE);
        m.content = true;
        m.fade(2, 1.0, SWITCHING);
        m.begin(1.0 + 1.0 / 144.0, false);
        m.leave_section();
        let highlight = m.slide(1, 100.0, SLIDE);
        m.content = true;
        assert_eq!(m.fade(2, 0.0, SWITCHING), 0.0);
        assert!(highlight > 0.0 && highlight < 100.0 && m.moving, "{highlight}");
    }

    #[test]
    fn the_islands_values_start_where_they_are_retarget_and_are_dropped() {
        let mut m = Motion { prune: true, ..Motion::default() };
        m.begin(1.0, false);
        assert_eq!(m.slide(1, 40.0, MOVE), 40.0);
        assert!(!m.moving);
        // Sent away and back on the way: no jump, it goes on from there.
        let mut t = 1.0;
        let mut step = |m: &mut Motion, to: f32| {
            t += 1.0 / 144.0;
            m.begin(t, false);
            m.slide(1, to, MOVE)
        };
        let a = step(&mut m, 140.0);
        let b = step(&mut m, 140.0);
        let c = step(&mut m, 40.0);
        assert!(a > 40.0 && b > a && (c - b).abs() < 8.0, "{a} {b} {c}");
        for _ in 0..144 {
            step(&mut m, 40.0);
        }
        assert!(!m.moving);
        // Not asked for in a frame: gone, and back where it's going.
        m.begin(t + 0.1, false);
        m.begin(t + 0.2, false);
        assert!(m.vals.is_empty() && m.swaps.is_empty());
        assert_eq!(m.slide(1, 90.0, MOVE), 90.0);
    }

    #[test]
    fn a_swap_fades_the_old_text_out_and_lands_at_once_when_still() {
        let mut m = Motion { prune: true, ..Motion::default() };
        m.begin(1.0, false);
        assert_eq!(m.swap(3, 0, "1h", MOVE), (None, 1.0));
        // The same view with another number: at once.
        m.begin(1.01, false);
        assert_eq!(m.swap(3, 0, "1h 1m", MOVE), (None, 1.0));
        m.begin(1.02, false);
        let (old, t) = m.swap(3, 1, "7h", MOVE);
        assert_eq!(old.as_deref(), Some("1h 1m"));
        assert!(t < 0.5 && m.moving, "{t}");
        // Back before it got half way: the old one goes on from where it shows.
        m.begin(1.03, false);
        let (old, back) = m.swap(3, 0, "1h 1m", MOVE);
        assert_eq!(old.as_deref(), Some("7h"));
        assert!(back > 0.5, "{t} then {back}");
        m.begin(2.0, true);
        assert_eq!(m.swap(3, 2, "2h", MOVE), (None, 1.0));
        assert!(!m.moving);
    }
}
