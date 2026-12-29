//! Edge light's ring: a 2 DIP line just inside the floating island's edge.
//!
//! A dim track goes all the way round, and over it, from the top centre and
//! clockwise, how far something has got: the song on the closed island (in the
//! cover's colour, dimmed while paused), the volume or the brightness, the
//! battery in its pop-up, the focus timer, or what's left of the countdown to
//! a prayer. An open page keeps the song's ring if the closed island would
//! show the song. Everything else (the resting island, notices, other pages)
//! is the track alone, which doesn't move. The share is measured along the path, through
//! the straight parts and the corner arcs alike, for a capsule and a card.
//!
//! The ring follows what it shows exactly; only a jump (another source, a
//! seek, a new song, a change of colour) eases over [`EASE_S`]. It takes no
//! timer of its own: it is drawn with whatever frames the island already
//! draws, and asks for a single wake ([`next_wake`]) only while a song moves
//! it and nothing else is drawing. On an open page the song keeps the frame
//! clock near 30 a second instead ([`clock`]): a tall card's ring is long, and
//! a once-a-second step on it jumped 10 to 15 pixels.

use crate::activities::{self, Activity, Mode};
use crate::gfx::Canvas;
use crate::state::{AppState, HudKind};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::pomodoro::Phase;
use poni_core::prayer::Prayer;
use poni_core::svgpath::Seg;
use std::f32::consts::{FRAC_PI_2, PI};
use std::hash::{DefaultHasher, Hash, Hasher};

/// The ring's width (DIPs); it lands on whole pixels ([`width`]).
pub const WIDTH: f32 = 2.0;
/// The line under the colour, all the way round.
pub const TRACK: Color = Color::hex(0x2C2C2C);
/// The volume's and the brightness' colour.
pub const LEVEL: Color = Color::hex(0xAFA9EC);
/// A paused song or timer keeps its place, this opaque.
pub const PAUSED_ALPHA: f32 = 0.55;
/// A body lower than this has no ring: the Hidden look's and make way's
/// strips keep Pill's hairline.
const MIN_H: f32 = 12.0;
/// A jump eases over this long.
const EASE_S: f32 = 0.25;
/// A share that differs from where it should be by more than this (plus what
/// it moves in 1.5 s) is a jump, not the next step.
const JUMP: f32 = 0.01;

/// What the ring is showing: a change of this is a jump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    /// The track alone.
    Nothing,
    /// The song, named by a hash of its identity.
    Song(u64),
    Volume,
    Brightness,
    /// The charging or low-battery pop-up.
    Power,
    Timer(Phase),
    /// The countdown to the moment (unix seconds).
    Countdown(i64),
}

/// What the ring should show now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub source: Source,
    /// 0..=1 of the way round.
    pub share: f32,
    /// Its colour (its alpha dims a paused one).
    pub color: Color,
    /// How fast the share moves by itself (of the ring a second; 0 while it
    /// stands).
    pub rate: f32,
}

impl Target {
    const NOTHING: Target = Target { source: Source::Nothing, share: 0.0, color: TRACK, rate: 0.0 };
}

/// What the ring draws: how far and in which colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub share: f32,
    pub color: Color,
}

/// The ring's memory between frames: what it showed, to follow or to ease from.
#[derive(Default)]
pub struct Ring {
    last: Option<Last>,
    /// Where an ease started, and how far it has got (0..1).
    ease: Option<(Shown, f32)>,
}

#[derive(Clone, Copy)]
struct Last {
    target: Target,
    at: f64,
    shown: Shown,
}

/// What the ring shows for the closed (or open) island in `mode`.
pub fn target(mode: &Mode, st: &AppState) -> Target {
    // A level pop-up is the ring's too, under music as well as alone.
    if let (Mode::Hud(_), Some(hud)) = (mode, st.hud.as_ref()) {
        match hud.kind {
            HudKind::Volume { level, muted } => return level_target(Source::Volume, st, if muted { 0.0 } else { level }),
            HudKind::Brightness { percent } => return level_target(Source::Brightness, st, percent as f32 / 100.0),
            HudKind::Charging { percent, plugged } => return power_target(percent, if plugged { palette::GREEN } else { palette::TEXT }),
            HudKind::LowBattery { percent } => return power_target(percent, palette::RED),
            _ => {}
        }
    }
    // An open page keeps the song's ring, and only the song's.
    if matches!(mode, Mode::Expanded(_)) {
        return if activities::song_colours(mode, st) { song(st) } else { Target::NOTHING };
    }
    // Else what's on top of the closed island: the song, the timer, or a
    // countdown with nothing else running.
    match activities::top_activity(mode, st) {
        Some(Activity::Media | Activity::MediaTimer | Activity::LyricsTimer) => song(st),
        // The stopwatch counts up to nothing: the track alone.
        Some(Activity::Timer) if activities::stopwatch_shows(st) => Target::NOTHING,
        Some(Activity::Timer) => timer(st),
        Some(Activity::Prayer) => countdown(st),
        None => Target::NOTHING,
    }
}

/// The level the pop-up's own bar shows on this frame (it glides there, and
/// the ring with it).
fn level_target(source: Source, st: &AppState, level: f32) -> Target {
    let (shown, _) = activities::level_glide(st.ui.hud_level, level);
    Target { source, share: shown.clamp(0.0, 1.0), color: LEVEL, rate: 0.0 }
}

fn power_target(percent: u8, color: Color) -> Target {
    Target { source: Source::Power, share: (percent as f32 / 100.0).clamp(0.0, 1.0), color, rate: 0.0 }
}

fn song(st: &AppState) -> Target {
    // A live stream has no length: the track alone.
    let Some(m) = st.media.as_ref().filter(|m| m.timeline.has_duration()) else { return Target::NOTHING };
    let playing = m.is_playing();
    let mut h = DefaultHasher::new();
    m.track_key.hash(&mut h);
    let color = st.media_accent();
    let rate = if playing {
        let speed = if m.timeline.rate > 0.0 { m.timeline.rate } else { 1.0 };
        (speed / m.timeline.duration_s) as f32
    } else {
        0.0
    };
    Target {
        source: Source::Song(h.finish()),
        share: m.timeline.progress_at(st.now),
        color: if playing { color } else { color.mul_alpha(PAUSED_ALPHA) },
        rate,
    }
}

fn timer(st: &AppState) -> Target {
    let p = &st.pomodoro;
    let running = p.is_running();
    let share = p.progress(st.now);
    let color = activities::phase_color(p.phase);
    let left = p.remaining(st.now) as f32;
    Target {
        source: Source::Timer(p.phase),
        share,
        color: if running { color } else { color.mul_alpha(PAUSED_ALPHA) },
        rate: if running && left > 0.0 { (1.0 - share) / left } else { 0.0 },
    }
}

/// What's left of the countdown that shows: Imsak's, the prayer's or the
/// iqomah's (the order its words take).
fn countdown(st: &AppState) -> Target {
    let before = st.settings.prayer.remind_before_min;
    let found = if let Some(at) = st.imsak_due() {
        Some((at, before))
    } else if activities::prayer_countdown(st).is_some() {
        st.prayer_countdown_due().map(|(m, _)| (m.at, before))
    } else {
        st.iqomah_due().map(|(prayer, at)| {
            let i = Prayer::ALL.iter().position(|p| *p == prayer).unwrap_or(0);
            (at, st.settings.prayer.iqomah_min[i])
        })
    };
    let Some((at, minutes)) = found else { return Target::NOTHING };
    let window = minutes as f32 * 60.0;
    if window <= 0.0 {
        return Target::NOTHING;
    }
    let left = (at - st.prayer_now()).max(0) as f32;
    Target { source: Source::Countdown(at), share: (left / window).clamp(0.0, 1.0), color: st.accent, rate: -1.0 / window }
}

impl Ring {
    /// Forget what was shown (hidden, another theme): the next step shows its
    /// target at once, without easing from something stale.
    pub fn reset(&mut self) {
        *self = Ring::default();
    }

    /// Follow `target`, `dt` seconds after the last step. True while a jump is
    /// still easing (one more frame).
    pub fn step(&mut self, target: Target, now: f64, dt: f32) -> bool {
        if let Some(last) = self.last {
            let elapsed = (now - last.at).max(0.0) as f32;
            let expected = (last.target.share + last.target.rate * elapsed).clamp(0.0, 1.0);
            // A level glides on its own; the rest jump when they're not where
            // they were heading.
            let tolerance = JUMP + 1.5 * target.rate.abs().max(last.target.rate.abs());
            let level = matches!(target.source, Source::Volume | Source::Brightness);
            let moved = !level && (target.share - expected).abs() > tolerance;
            if target.source != last.target.source || target.color != last.target.color || moved {
                self.ease = Some((last.shown, 0.0));
            }
        }
        let mut shown = Shown { share: target.share, color: target.color };
        if let Some((from, done)) = self.ease {
            let done = done + dt / EASE_S;
            if done >= 1.0 {
                self.ease = None;
            } else {
                self.ease = Some((from, done));
                let k = done * done * (3.0 - 2.0 * done);
                // Nothing to show on one side: that side has no colour.
                let start = if from.share <= 0.0 { target.color } else { from.color };
                let end = if target.share <= 0.0 { start } else { target.color };
                shown = Shown { share: from.share + (target.share - from.share) * k, color: Color::lerp(start, end, k) };
            }
        }
        self.last = Some(Last { target, at: now, shown });
        self.ease.is_some()
    }

    /// What to draw, as of the last step.
    pub fn shown(&self) -> Option<Shown> {
        self.last.map(|l| l.shown)
    }

    /// What the last step followed.
    pub fn target(&self) -> Option<Target> {
        self.last.map(|l| l.target)
    }

    pub fn easing(&self) -> bool {
        self.ease.is_some()
    }
}

/// When the ring's end has moved about a pixel, for a song that moves it
/// while nothing else draws it (the bars stand on battery saver): at most once
/// a second. `perimeter_px` is the ring's length in pixels.
pub fn next_wake(target: &Target, perimeter_px: f32, now: f64) -> Option<f64> {
    if !moves(target) || perimeter_px <= 0.0 {
        return None;
    }
    let per_px = f64::from(1.0 / (target.rate * perimeter_px));
    Some(now + per_px.max(1.0))
}

/// Whether an open page keeps the ambient frame clock running for the ring:
/// a playing song that hasn't reached its end. The closed island has its own
/// frames (or [`next_wake`]), and battery saver keeps the once-a-second wake.
pub fn clock(target: &Target, open: bool, saver: bool) -> bool {
    open && !saver && moves(target)
}

/// A song still on its way round.
fn moves(target: &Target) -> bool {
    matches!(target.source, Source::Song(_)) && target.rate > 0.0 && target.share < 1.0
}

/// Whether a body this tall holds a ring.
pub fn fits(body: Rect) -> bool {
    body.h >= MIN_H
}

/// The ring's width in DIPs at `scale`: whole pixels.
pub fn width(scale: f32) -> f32 {
    let s = scale.max(0.25);
    (WIDTH * s).round().max(1.0) / s
}

/// The line the ring is stroked along inside `body` (on whole pixels) with
/// its corner `radius`, for a stroke `w` wide: its rectangle and radius.
pub fn centreline(body: Rect, radius: f32, w: f32) -> (Rect, f32) {
    let r = radius.min(body.h / 2.0).min(body.w / 2.0).max(0.0);
    (body.inset(w / 2.0, w / 2.0), (r - w / 2.0).max(0.0))
}

fn corner(r: Rect, radius: f32) -> f32 {
    radius.min(r.h / 2.0).min(r.w / 2.0).max(0.0)
}

/// The length of the outline of `r` with corner `radius`.
pub fn perimeter(r: Rect, radius: f32) -> f32 {
    let k = corner(r, radius);
    2.0 * (r.w - 2.0 * k) + 2.0 * (r.h - 2.0 * k) + 2.0 * PI * k
}

/// The outline of `r` with corner `radius` from the top centre clockwise, as
/// far as `share` of its length; closed (no seam) when that's all of it, and
/// empty at none.
pub fn segments(r: Rect, radius: f32, share: f32) -> Vec<Seg> {
    let share = share.clamp(0.0, 1.0);
    let total = perimeter(r, radius);
    if share <= 0.0 || total <= 0.0 {
        return Vec::new();
    }
    let k = corner(r, radius);
    let (x0, y0, x1, y1, cx) = (r.x, r.y, r.right(), r.bottom(), r.x + r.w / 2.0);
    enum Piece {
        Line(Point, Point),
        /// A quarter circle: centre and the angle it starts at.
        Arc(Point, f32),
    }
    let pieces = [
        Piece::Line(Point::new(cx, y0), Point::new(x1 - k, y0)),
        Piece::Arc(Point::new(x1 - k, y0 + k), -FRAC_PI_2),
        Piece::Line(Point::new(x1, y0 + k), Point::new(x1, y1 - k)),
        Piece::Arc(Point::new(x1 - k, y1 - k), 0.0),
        Piece::Line(Point::new(x1 - k, y1), Point::new(x0 + k, y1)),
        Piece::Arc(Point::new(x0 + k, y1 - k), FRAC_PI_2),
        Piece::Line(Point::new(x0, y1 - k), Point::new(x0, y0 + k)),
        Piece::Arc(Point::new(x0 + k, y0 + k), PI),
        Piece::Line(Point::new(x0 + k, y0), Point::new(cx, y0)),
    ];
    let full = share >= 1.0;
    let mut left = if full { f32::INFINITY } else { share * total };
    let mut segs = vec![Seg::MoveTo(cx, y0)];
    for piece in pieces {
        if left <= 0.0 {
            break;
        }
        match piece {
            Piece::Line(a, b) => {
                let len = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
                if len < 1e-4 {
                    continue;
                }
                let t = (left / len).min(1.0);
                segs.push(Seg::LineTo(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
                left -= len;
            }
            Piece::Arc(c, start) => {
                let len = FRAC_PI_2 * k;
                if len < 1e-4 {
                    continue;
                }
                let angle = start + FRAC_PI_2 * (left / len).min(1.0);
                segs.push(Seg::ArcTo(k, k, 0.0, false, true, c.x + k * angle.cos(), c.y + k * angle.sin()));
                left -= len;
            }
        }
    }
    if full {
        segs.push(Seg::Close);
    }
    segs
}

/// The ring on the floating `body` with its corner `radius`.
pub fn draw(c: &mut Canvas, body: Rect, radius: f32, shown: Shown) {
    let s = c.scale();
    let w = width(s);
    let (line, r) = centreline(crate::pill::shape::snap(body, s), radius, w);
    c.edge_ring(line, r, w, shown.share, TRACK, shown.color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Hud, MediaSession};
    use poni_core::settings::{Settings, Theme};
    use poni_core::store::Store;
    use poni_core::timeline::Timeline;

    fn state() -> AppState {
        let mut st = AppState::new(Settings { theme: Theme::EdgeLight, ..Settings::default() }, Store::default());
        st.now = 100.0;
        st
    }

    fn song_state(playing: bool, duration: f64) -> AppState {
        let mut st = state();
        st.media = Some(MediaSession {
            app_id: "Player.exe".into(),
            app_name: "Player".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: String::new(),
            art: None,
            art_color: Some(Color::hex(0xF0997B)),
            timeline: Timeline::new(50.0, duration, 100.0, playing),
            can_prev: true,
            can_next: true,
            can_play_pause: true,
            can_seek: true,
            track_key: "Song\u{1}Artist\u{1}".into(),
        });
        if !playing {
            st.media_paused_at = Some(100.0);
        }
        st
    }

    /// How long the path `segs` is.
    fn length(segs: &[Seg], radius: f32) -> f32 {
        let mut at = (0.0f32, 0.0f32);
        let mut first = at;
        let mut total = 0.0;
        for s in segs {
            match *s {
                Seg::MoveTo(x, y) => {
                    at = (x, y);
                    first = at;
                }
                Seg::LineTo(x, y) => {
                    total += ((x - at.0).powi(2) + (y - at.1).powi(2)).sqrt();
                    at = (x, y);
                }
                Seg::ArcTo(_, _, _, _, _, x, y) => {
                    let chord = ((x - at.0).powi(2) + (y - at.1).powi(2)).sqrt();
                    total += 2.0 * radius * (chord / (2.0 * radius)).min(1.0).asin();
                    at = (x, y);
                }
                Seg::Close => {
                    total += ((first.0 - at.0).powi(2) + (first.1 - at.1).powi(2)).sqrt();
                }
                _ => panic!("unexpected segment"),
            }
        }
        total
    }

    fn end(segs: &[Seg]) -> (f32, f32) {
        match segs.iter().rev().find(|s| !matches!(s, Seg::Close)) {
            Some(Seg::MoveTo(x, y) | Seg::LineTo(x, y) | Seg::ArcTo(_, _, _, _, _, x, y)) => (*x, *y),
            _ => panic!("no point"),
        }
    }

    /// Capsules (as the closed island is) and cards (as the open one is).
    const SHAPES: [(f32, f32, f32); 5] = [(120.0, 30.0, 15.0), (680.0, 46.0, 23.0), (372.0, 132.0, 24.0), (620.0, 420.0, 30.0), (150.0, 14.0, 7.0)];

    #[test]
    fn a_share_of_the_ring_is_that_share_of_its_length() {
        for (w, h, radius) in SHAPES {
            let r = Rect::new(10.0, 20.0, w, h);
            let total = perimeter(r, radius);
            for i in 1..=200 {
                let share = i as f32 / 200.0;
                let segs = segments(r, radius, share);
                let got = length(&segs, corner(r, radius));
                assert!((got - share * total).abs() < 0.05, "{w}x{h} r{radius} at {share}: {got} of {total}");
            }
        }
    }

    #[test]
    fn the_ring_starts_at_the_top_centre_and_runs_clockwise() {
        for (w, h, radius) in SHAPES {
            let r = Rect::new(10.0, 20.0, w, h);
            let start = segments(r, radius, 0.01);
            assert_eq!(start[0], Seg::MoveTo(10.0 + w / 2.0, 20.0), "{w}x{h}");
            // A little of it goes right along the top: clockwise.
            let (x, y) = end(&start);
            assert!(x > 10.0 + w / 2.0 && (y - 20.0).abs() < 1e-3, "{w}x{h}: {x}, {y}");
            // A quarter of the way is on the right half, three quarters on the left.
            assert!(end(&segments(r, radius, 0.25)).0 > r.x + r.w / 2.0);
            assert!(end(&segments(r, radius, 0.75)).0 < r.x + r.w / 2.0);
            // Half is at the bottom centre.
            let (x, y) = end(&segments(r, radius, 0.5));
            assert!((x - (r.x + r.w / 2.0)).abs() < 0.05 && (y - r.bottom()).abs() < 0.05, "{w}x{h}: {x}, {y}");
        }
    }

    #[test]
    fn the_end_moves_on_as_the_share_grows() {
        for (w, h, radius) in SHAPES {
            let r = Rect::new(0.0, 0.0, w, h);
            let mut last = 0.0;
            for i in 1..=500 {
                let got = length(&segments(r, radius, i as f32 / 500.0), corner(r, radius));
                assert!(got > last, "{w}x{h} at {i}: {got} after {last}");
                last = got;
            }
        }
    }

    #[test]
    fn none_is_empty_and_all_is_closed() {
        let r = Rect::new(0.0, 0.0, 200.0, 32.0);
        assert!(segments(r, 16.0, 0.0).is_empty());
        assert!(segments(r, 16.0, -1.0).is_empty());
        for share in [1.0, 1.5] {
            let full = segments(r, 16.0, share);
            assert_eq!(full.last(), Some(&Seg::Close), "{share}");
            // It comes back to where it began, so there's no seam.
            let (x, y) = end(&full);
            assert!((x - 100.0).abs() < 1e-3 && y.abs() < 1e-3, "{x}, {y}");
        }
        assert_ne!(segments(r, 16.0, 0.999).last(), Some(&Seg::Close));
    }

    #[test]
    fn the_ring_lies_just_inside_the_body_at_every_scale() {
        let body = Rect::new(8.0, 8.0, 290.0, 32.0);
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let w = width(scale);
            assert!(((w * scale).round() - w * scale).abs() < 1e-4, "whole pixels at {scale}");
            assert!((w - WIDTH).abs() <= 0.5, "{scale}: {w}");
            let (line, r) = centreline(body, 16.0, w);
            assert!((line.x - w / 2.0 - body.x).abs() < 1e-4 && (line.bottom() + w / 2.0 - body.bottom()).abs() < 1e-4);
            assert!((r + w / 2.0 - 16.0).abs() < 1e-4, "{scale}: concentric");
        }
    }

    #[test]
    fn idle_is_the_track_alone() {
        let st = state();
        assert_eq!(target(&Mode::Idle, &st), Target::NOTHING);
        assert_eq!(target(&Mode::Notice, &st), Target::NOTHING);
        assert_eq!(target(&Mode::Expanded(crate::pages::PageKind::Media), &state()), Target::NOTHING);
    }

    #[test]
    fn an_open_page_keeps_the_songs_ring_and_only_that() {
        let page = Mode::Expanded(crate::pages::PageKind::Tasks);
        for st in [song_state(true, 200.0), song_state(false, 200.0)] {
            // Paused past its linger, the closed island drops it too.
            let closed = activities::resting_mode(&st);
            assert_eq!(target(&page, &st), target(&closed, &st));
        }
        let mut st = state();
        st.pomodoro.run = poni_core::pomodoro::RunState::Running { ends_at: st.now + 60.0 };
        assert_eq!(target(&page, &st), Target::NOTHING, "the timer's ring stays closed");
    }

    #[test]
    fn the_song_is_the_ring_and_pauses_dim_it() {
        let st = song_state(true, 200.0);
        let t = target(&Mode::Activity(Activity::Media), &st);
        assert!(matches!(t.source, Source::Song(_)));
        assert!((t.share - 0.25).abs() < 1e-6 && (t.rate - 0.005).abs() < 1e-6, "{t:?}");
        assert_eq!(t.color, Color::hex(0xF0997B));
        let paused = target(&Mode::Activity(Activity::Media), &song_state(false, 200.0));
        assert_eq!((paused.share, paused.rate), (0.25, 0.0));
        assert!((paused.color.a - PAUSED_ALPHA).abs() < 1e-6);
        // A live stream has no length: the track alone.
        assert_eq!(target(&Mode::Activity(Activity::Media), &song_state(true, 0.0)), Target::NOTHING);
    }

    #[test]
    fn level_pop_ups_take_the_ring_alone_or_over_the_song() {
        for mut st in [state(), song_state(true, 200.0)] {
            st.ui.hud_level = 0.64;
            st.hud = Some(Hud { kind: HudKind::Volume { level: 0.64, muted: false }, until: 130.0 });
            let mode = Mode::Hud(activities::HudTag::Volume);
            let t = target(&mode, &st);
            assert_eq!((t.source, t.share, t.color), (Source::Volume, 0.64, LEVEL));
            st.hud = Some(Hud { kind: HudKind::Volume { level: 0.64, muted: true }, until: 130.0 });
            st.ui.hud_level = 0.0;
            assert_eq!(target(&mode, &st).share, 0.0);
            st.ui.hud_level = 0.5;
            st.hud = Some(Hud { kind: HudKind::Brightness { percent: 50 }, until: 130.0 });
            let t = target(&Mode::Hud(activities::HudTag::Brightness), &st);
            assert_eq!((t.source, t.share, t.color), (Source::Brightness, 0.5, LEVEL));
            st.hud = Some(Hud { kind: HudKind::Charging { percent: 76, plugged: true }, until: 130.0 });
            let t = target(&Mode::Hud(activities::HudTag::Charging), &st);
            assert_eq!((t.source, t.share, t.color), (Source::Power, 0.76, palette::GREEN));
            st.hud = Some(Hud { kind: HudKind::LowBattery { percent: 9 }, until: 130.0 });
            let t = target(&Mode::Hud(activities::HudTag::LowBattery), &st);
            assert_eq!((t.share, t.color), (0.09, palette::RED));
        }
        // Any other pop-up over a song leaves the ring to the song, and alone is nothing.
        let mut st = song_state(true, 200.0);
        st.hud = Some(Hud { kind: HudKind::Lock { key: "Caps Lock", on: true }, until: 130.0 });
        assert!(matches!(target(&Mode::Hud(activities::HudTag::Lock), &st).source, Source::Song(_)));
        st.media = None;
        assert_eq!(target(&Mode::Hud(activities::HudTag::Lock), &st), Target::NOTHING);
    }

    #[test]
    fn the_timer_fills_in_its_phases_colour() {
        let mut st = state();
        st.pomodoro.phase = Phase::Focus;
        st.pomodoro.start(100.0);
        st.now = 100.0 + 300.0;
        let t = target(&Mode::Activity(Activity::Timer), &st);
        assert_eq!(t.source, Source::Timer(Phase::Focus));
        assert!((t.share - 0.2).abs() < 1e-4 && (t.rate - 1.0 / 1500.0).abs() < 1e-6, "{t:?}");
        assert_eq!(t.color, palette::ORANGE);
        st.pomodoro.pause(st.now);
        let t = target(&Mode::Activity(Activity::Timer), &st);
        assert!(t.rate == 0.0 && (t.color.a - PAUSED_ALPHA).abs() < 1e-6, "{t:?}");
        // The stopwatch counts up to nothing: the track alone.
        let mut watch = state();
        watch.stopwatch.start(100.0, watch.local);
        assert_eq!(target(&Mode::Activity(Activity::Timer), &watch), Target::NOTHING);
        // With music it's the song's ring.
        let mut both = song_state(true, 200.0);
        both.pomodoro.start(both.now);
        assert!(matches!(target(&Mode::Activity(Activity::MediaTimer), &both).source, Source::Song(_)));
    }

    #[test]
    fn a_jump_eases_and_settles_exactly() {
        let song = |share: f32| Target { source: Source::Song(1), share, color: Color::hex(0xF0997B), rate: 0.005 };
        let level = Target { source: Source::Volume, share: 0.64, color: LEVEL, rate: 0.0 };
        let mut ring = Ring::default();
        // The first step shows at once.
        assert!(!ring.step(song(0.25), 10.0, 0.016));
        assert_eq!(ring.shown().unwrap().share, 0.25);
        // Playing on is exact, however long since the last frame.
        assert!(!ring.step(song(0.25 + 0.005 * 0.016), 10.016, 0.016));
        assert!(!ring.step(song(0.25 + 0.005 * 30.0), 40.0, 0.016));
        assert_eq!(ring.shown().unwrap().share, 0.25 + 0.005 * 30.0);
        // Volume takes over: it eases there...
        assert!(ring.step(level, 40.016, 0.016));
        let mid = ring.shown().unwrap();
        assert!(mid.share > 0.4 && mid.share < 0.64, "{mid:?}");
        let mut now = 40.016;
        let mut frames = 1;
        while ring.step(level, now, 0.016) {
            now += 0.016;
            frames += 1;
            assert!(frames < 100, "never settles");
        }
        // ...in about a quarter of a second, and stops exactly on it.
        assert_eq!(ring.shown(), Some(Shown { share: 0.64, color: LEVEL }));
        assert!((12..=20).contains(&frames), "{frames} frames");
        assert!(!ring.step(level, now + 1.0, 0.016), "no more frames once there");
        // A seek is a jump; a volume change is the pop-up bar's glide.
        assert!(!ring.step(Target { share: 0.9, ..level }, now + 1.02, 0.016));
        ring.reset();
        assert!(!ring.step(song(0.5), 50.0, 0.016), "after a reset nothing eases");
        assert!(ring.step(song(0.8), 50.016, 0.016), "a seek eases");
        ring.reset();
        assert!(!ring.step(song(0.5), 60.0, 0.016));
        assert!(ring.step(Target { source: Source::Song(2), ..song(0.5) }, 60.016, 0.016), "a new song eases");
    }

    #[test]
    fn the_ring_grows_in_from_the_track_in_its_own_colour() {
        let color = Color::hex(0xF0997B);
        let mut ring = Ring::default();
        ring.step(Target::NOTHING, 0.0, 0.016);
        ring.step(Target { source: Source::Song(1), share: 0.5, color, rate: 0.0 }, 0.016, 0.05);
        assert_eq!(ring.shown().unwrap().color, color, "not blended from the track's grey");
        // Going away, it keeps its colour as it shrinks.
        ring.reset();
        ring.step(Target { source: Source::Song(1), share: 0.5, color, rate: 0.0 }, 1.0, 0.016);
        ring.step(Target::NOTHING, 1.016, 0.05);
        assert_eq!(ring.shown().unwrap().color, color);
    }

    #[test]
    fn only_a_playing_song_on_an_open_page_keeps_the_clock() {
        let song = target(&Mode::Expanded(crate::pages::PageKind::Settings), &song_state(true, 200.0));
        assert!(clock(&song, true, false));
        assert!(!clock(&song, false, false), "closed");
        assert!(!clock(&song, true, true), "battery saver");
        assert!(!clock(&Target { share: 1.0, ..song }, true, false), "over");
        let paused = target(&Mode::Expanded(crate::pages::PageKind::Settings), &song_state(false, 200.0));
        assert!(!clock(&paused, true, false), "paused");
        assert!(!clock(&Target::NOTHING, true, false));
        let level = Target { source: Source::Volume, share: 0.5, color: LEVEL, rate: 0.0 };
        assert!(!clock(&level, true, false));
    }

    #[test]
    fn a_song_wakes_the_ring_a_pixel_at_a_time_and_nothing_else_does() {
        let t = |playing: bool| target(&Mode::Activity(Activity::Media), &song_state(playing, 200.0));
        // 700 px round, a 200 s song: 3.5 px a second, so once a second.
        assert_eq!(next_wake(&t(true), 700.0, 100.0), Some(101.0));
        // A long one: a pixel every 2 s.
        let long = Target { rate: 1.0 / 1400.0, ..t(true) };
        assert_eq!(next_wake(&long, 700.0, 100.0), Some(102.0));
        assert_eq!(next_wake(&t(false), 700.0, 100.0), None, "paused");
        assert_eq!(next_wake(&Target::NOTHING, 700.0, 100.0), None, "idle");
        let mut st = state();
        st.pomodoro.start(st.now);
        assert_eq!(next_wake(&target(&Mode::Activity(Activity::Timer), &st), 700.0, 100.0), None, "the timer wakes on its seconds");
        let done = Target { share: 1.0, ..t(true) };
        assert_eq!(next_wake(&done, 700.0, 100.0), None);
    }
}
