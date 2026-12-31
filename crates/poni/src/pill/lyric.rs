//! The line being sung, for the collapsed music pill: which synced lyric
//! line is current, when the next one starts (a one-shot wake, never a
//! poll), and drawing it with a short cross-fade when it changes.
//! [`super::media`] calls [`draw`] where the title would go and falls back
//! to the title when it returns `None`. Classic and Glass sing the
//! line the same way while a song has synced lyrics ([`sings`],
//! `activities::draw_music`); their pill stays compact otherwise.
//!
//! The line is the Music page's (`pages/media.rs`): the player's position,
//! plus the person's own shift (`lyrics_offset_ms`), on a [`LyricClock`] that
//! rides out jumpy reports,
//! picked a moment early ([`LYRIC_LEAD_S`]). The page's clock runs only while
//! the page draws, so the pill keeps its own. Without the equalizer's frames
//! the pill draws about once a line, too seldom for the clock to smooth
//! anything, so it also never steps back a line for a report that lands a
//! moment behind ([`steady`]).
//!
//! The title shows instead (no line, `None`) in the intro before a late
//! first line, after the last one, for songs without synced lyrics, with
//! lyrics switched off, and once a pause has lasted [`PAUSE_HOLD_S`].
//!
//! An instrumental break in the middle of a song (the page's • • • rows,
//! [`GAP_MIN_S`] or longer, words before and after) shows the page's three
//! dots, filling as the break passes, and asks for the width of the line
//! that follows, so the island moves once, as the break starts. The dots
//! move only on frames drawn anyway (the equalizer's).
//!
//! Readings (`LyricsState::ruby`: romaji under Japanese, Korean and Chinese)
//! sing along under the line, as on the Music page: the line as it is
//! written, for everyone who reads the script, and under it, smaller and a
//! little dimmer, how it sounds in Latin letters, so anyone can sing it
//! (`romanize::reading`). A song with readings makes the pill two rows tall
//! for the whole song ([`reads`]), so it doesn't grow and shrink line by
//! line; a line that needs none (English in a Japanese song) sits in the
//! middle on its own. Readings run longer than their lines, so the pill
//! takes the wider of the two. Switching readings off
//! (`lyrics_pronunciation`) gives the pill back its one row.
//!
//! Karaoke (`lyrics_karaoke`): the line fills with the cover's colour as it
//! is sung (`poni_core::karaoke`), its reading in step. The fill asks for no
//! frames and no wakes: it moves on the equalizer's, which run whenever a
//! song plays, save on battery saver, where the line stays whole.

use crate::pages::media::{dots_breathe, gap_dots, DOTS_W, DOT_UNLIT};
use crate::gfx::{Canvas, TextStyle, Weight};
use poni_core::geom::Color;
use poni_core::karaoke::{self, Sung};
use crate::state::{AppState, LyricsStatus, MediaSession};
use crate::ui::Ui;
use poni_core::geom::{palette, Point, Rect};
use poni_core::lrc::{LyricLine, Lyrics};
use poni_core::romanize;
use poni_core::timeline::LyricClock;
use std::cell::RefCell;

/// As on the Music page: a line turns current this early, so the change
/// lands as the line starts.
use poni_core::karaoke::LYRIC_LEAD_S;
/// A pause this long before the first line (the page's intro rule) gives the
/// pill to the title, and one this long after a line (an empty line in the
/// lyrics) to the dots, or to the title after the last line. A shorter one
/// keeps the line before it (before the first line: that line), so neither
/// flashes up for a breath.
const GAP_MIN_S: f64 = 3.0;
/// A paused song keeps its line this long, so a short pause doesn't swap the
/// line for the title and back; then the title says what is paused.
const PAUSE_HOLD_S: f64 = 3.0;
/// A line change: the old line rises away and fades out by [`LEAVE_UNTIL`]
/// of the way, the new one rises into place from [`COME_FROM`], so the two
/// barely overlap and never read as one. Lines move up as on the Music page.
const FADE_S: f64 = 0.2;
const RISE: f32 = 4.0;
const LEAVE_UNTIL: f32 = 0.5;
const COME_FROM: f32 = 0.25;
/// A report this far before the line on screen is a seek back, not a
/// jumpy player.
const BACK_S: f64 = LyricClock::JUMP_S;
/// Wakes land this much after a change, so the frame they ask for shows it.
const WAKE_PAD_S: f64 = 0.01;
/// The pill counts as still on screen this long after it last drew, or
/// after the change it was waiting for when it last drew. A line that
/// changed meanwhile fades out only then (one hidden for a while just goes).
const AWAY_S: f64 = 0.5;
/// Narrower than this (the pill mid-morph), there is no room for a line.
const MIN_W: f32 = 20.0;
/// The line is laid out this much wider than its slot on each side: a slot
/// cut to the line's measured width can come out a hair short once laid out
/// (rounding to pixels), and the line would end in an ellipsis.
const SLACK: f32 = 1.0;
/// A line with its reading: the line's middle sits this far above the
/// pill's and the reading's this far below, in boxes this tall, so the two
/// read as one block in the two-row pill (`super::media::H_READS`).
const LINE_DY: f32 = -7.5;
const READING_DY: f32 = 8.5;
const LINE_BOX: f32 = 20.0;
const READING_BOX: f32 = 16.0;
/// The reading is this opaque, as under the Music page's lines.
const READING_ALPHA: f32 = 0.78;
/// [`Shown::line`] for a break's dots (its text is empty).
const DOTS: usize = usize::MAX;

/// Draw the current line centred in `area`, its reading under it when it
/// has one, or a break's dots, cross-fading when it changes. Returns how wide
/// the line is (or its reading, the wider of the two; in a break, the line
/// that follows) for the pill's width; `None` = nothing to show now (draw the
/// title instead).
///
/// `area` is the line's slot at the pill's settled size: a line laid out in
/// a narrower slot ends in an ellipsis. While the pill still grows or
/// shrinks to a new line, clip to the slot it has now, so the line opens
/// out with the pill instead of running over what sits beside it. A line
/// that takes over from the title (after a break, a pause, a new track's
/// title) is drawn at once: the music pill cross-fades that hand-off, and
/// dims the text while paused.
pub fn draw(ui: &mut Ui, st: &AppState, area: Rect) -> Option<f32> {
    with_state(|s| s.draw(ui, st, area)).flatten()
}

/// Whether the lane last drew a break's dots (for the self-test).
pub(crate) fn dots_shown() -> bool {
    with_state(|s| s.shown.as_ref().is_some_and(|s| s.line == DOTS)).unwrap_or(false)
}

/// The colour the sung part of a line takes, when lines fill at all: Karaoke
/// on and not on battery saver. `light`: the look is a light one.
pub(crate) fn fill_colour(st: &AppState, light: bool) -> Option<Color> {
    (st.settings.lyrics_karaoke && !st.power.saver).then(|| karaoke::colour(st.media.as_ref().and_then(|m| m.art_color), light))
}

/// The line that takes over next (an index into `Lyrics::lines`) and when
/// (app clock), while the song plays: the pill grows for a longer one a
/// moment before it comes. Nothing while what comes next is a break.
pub fn upcoming(st: &AppState) -> Option<(usize, f64)> {
    st.media.as_ref().filter(|m| m.is_playing())?;
    let p = with_state(|s| s.follow.update(st)).flatten()?;
    Some((p.next?, p.wake?))
}

/// How wide line `i` is on the island: its words, or its reading when that
/// is wider. `measure` says how wide a text is in a style.
pub(crate) fn line_w(st: &AppState, i: usize, mut measure: impl FnMut(&str, &TextStyle) -> f32) -> f32 {
    let w = line_text(st, i).map_or(0.0, |t| measure(t, &style(&st.settings)));
    let reading = reading_at(st, i).map_or(0.0, |r| measure(&r, &reading_style()));
    w.max(reading)
}

/// When the next line starts, for the app's one-shot wake. Also when an
/// instrumental break starts, and once while paused: when the pause has lasted
/// long enough for the title to come back. Nothing while the line can't
/// change.
pub fn next_wake(st: &AppState) -> Option<f64> {
    with_state(|s| s.follow.update(st).and_then(|p| p.wake)).flatten()
}

/// Whether the music pill sings this song: lyrics on, synced lyrics found
/// for this track, and a player that says how long it is. Playing or not,
/// and in the intro and the breaks too (the title and the dots show then),
/// so a pill that sings keeps its height for the whole song.
pub fn sings(st: &AppState) -> bool {
    followed(st).is_some()
}

/// Whether the pill sings this song with readings under its lines (two
/// rows): it sings, readings are on, and some line has one. For the whole
/// song, as [`sings`] is.
pub fn reads(st: &AppState) -> bool {
    sings(st) && st.settings.lyrics_pronunciation && st.lyrics.ruby.iter().any(|p| p.iter().any(|r| !r.roman.is_empty()))
}

/// A browser's media shorter than this is a social clip (Instagram, TikTok,
/// X), not a song to sing along to: the island stays compact for it.
const BROWSER_CLIP_S: f64 = 60.0;

/// Whether this is a browser's media that doesn't sing on the closed island,
/// synced lyrics or not (they stay on the Music page): Lyrics from browsers
/// is off, or it's a short clip.
fn browser_keeps_compact(st: &AppState, m: &MediaSession) -> bool {
    poni_core::nowplaying::is_browser(&m.app_id) && (!st.settings.lyrics_browser || m.timeline.duration_s < BROWSER_CLIP_S)
}

/// The lyrics the pill follows for the song playing now (see [`sings`]).
fn followed(st: &AppState) -> Option<&Lyrics> {
    let m = st.media.as_ref()?;
    let lyr = &st.lyrics;
    // A song without a known length has no position to follow.
    if !st.settings.lyrics || lyr.status != LyricsStatus::Found || lyr.track_key != m.track_key || !m.timeline.has_duration() || browser_keeps_compact(st, m) {
        return None;
    }
    lyr.lyrics.as_ref().filter(|l| l.synced)
}

/// How [`draw`] sets the line (its colour aside), for sizing the pill to it.
/// The size and weight come from Settings (Music and lyrics > Lyrics).
pub fn style(s: &poni_core::settings::Settings) -> TextStyle {
    TextStyle::new(s.lyrics_size as f32).weight(if s.lyrics_bold { Weight::Semibold } else { Weight::Regular })
}

/// How [`draw`] sets a reading (its colour aside): the Music page's, at the
/// type scale's smallest size.
fn reading_style() -> TextStyle {
    TextStyle::caption().weight(Weight::Medium)
}

// ---------------------------------------------------------------- picking

/// What the pill shows during a stretch of a synced song: a line (an index
/// into `Lyrics::lines`) or a break (`None`), from `start` until `next`
/// (lyric seconds; `None` after the last line).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Spot {
    line: Option<usize>,
    start: f64,
    next: Option<f64>,
}

fn has_text(l: &LyricLine) -> bool {
    !l.text.trim().is_empty()
}

/// The spot at lyric time `t` (`None` for lyrics without timings or words).
/// The Music page's rows, except that a pause shorter than [`GAP_MIN_S`]
/// stays with the line before it.
fn spot_at(l: &Lyrics, t: f64) -> Option<Spot> {
    if !l.synced {
        return None;
    }
    let lines = &l.lines;
    let first = lines.iter().position(has_text)?;
    let text_after = |i: usize| lines.iter().skip(i + 1).position(has_text).map(|k| i + 1 + k);
    // When the pause that starts at row `g` ends (at the next line with
    // words; never, after the last), and whether it is long enough to show.
    let pause = |g: usize| {
        let end = text_after(g).map(|j| lines[j].time_s);
        (end, end.is_none_or(|e| e - lines[g].time_s >= GAP_MIN_S))
    };
    // When line `i` gives way: at the next row, or at the line after a
    // pause too short to show.
    let ends = |i: usize| {
        let n = i + 1;
        let row = lines.get(n)?;
        if has_text(row) {
            return Some(row.time_s);
        }
        match pause(n) {
            (end, false) => end,
            (_, true) => Some(row.time_s),
        }
    };
    let line = |i: usize| Spot { line: Some(i), start: lines[i].time_s, next: ends(i) };
    match l.line_index_at(t) {
        Some(r) if r >= first => {
            if has_text(&lines[r]) {
                return Some(line(r));
            }
            // In a pause: from its first empty row, after line `g - 1`.
            let g = (first + 1..=r).rev().take_while(|&i| !has_text(&lines[i])).last().unwrap_or(r);
            Some(match pause(g) {
                (end, true) => Spot { line: None, start: lines[g].time_s, next: end },
                (_, false) => line(g - 1),
            })
        }
        // Before the first line: the intro, unless the line starts soon.
        _ if lines[first].time_s >= GAP_MIN_S => Some(Spot { line: None, start: 0.0, next: Some(lines[first].time_s) }),
        _ => Some(line(first)),
    }
}

/// `new`, unless it steps back to an earlier spot while the song is less
/// than [`BACK_S`] before the one on screen: players report late and
/// unevenly, and following such a report would flick
/// the line back and forth. A bigger step back is a seek and is taken.
fn steady(shown: Option<Spot>, new: Spot, t: f64) -> Spot {
    match shown {
        Some(s) if new.start < s.start && t > s.start - BACK_S => s,
        _ => new,
    }
}

/// Where the song stands for the pill at `st.now`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pick {
    /// The line being sung (an index into `Lyrics::lines`), `None` in a break.
    line: Option<usize>,
    /// In a break in the middle of the song (words before it and after):
    /// when it started and when it ends (lyric seconds).
    gap: Option<(f64, f64)>,
    /// The line that takes over at the next change, when that is a line.
    next: Option<usize>,
    /// When that line became current (app clock).
    started: f64,
    /// Where the song is now (lyric seconds, the lead aside).
    t: f64,
    /// When the pill changes next on its own (app clock): the next line or
    /// break, or the end of a pause's hold.
    wake: Option<f64>,
}

/// The song as the pill follows it, kept between frames.
#[derive(Default)]
struct Follow {
    /// The lyrics followed: track and shape (lines, first and last timing),
    /// told apart the way the Music page does.
    sig: Option<(String, usize, u64, u64)>,
    clock: LyricClock,
    /// The `st.now` the clock was last read at and what it said (lyric
    /// seconds). Several calls a frame read it once.
    read: Option<(f64, f64)>,
    /// The spot on screen and when it became current (app clock).
    spot: Option<Spot>,
    started: f64,
    /// Counts the lyrics followed, so a line from other lyrics never fades
    /// out over the new ones.
    generation: u32,
    /// Keeps the karaoke fill from stepping back.
    hold: karaoke::Hold,
    /// The spot was reached by a seek: lyric time went on further than the
    /// app clock allows.
    jumped: bool,
}

fn line_bits(l: Option<&LyricLine>) -> u64 {
    l.map_or(0, |x| x.time_s.to_bits() ^ x.text.len() as u64)
}

impl Follow {
    fn update(&mut self, st: &AppState) -> Option<Pick> {
        let l = followed(st)?;
        let (m, lyr) = (st.media.as_ref()?, &st.lyrics);
        let now = st.now;
        let playing = m.is_playing();
        let hold_end = if playing { None } else { Some(st.media_paused_at? + PAUSE_HOLD_S) };
        if hold_end.is_some_and(|end| now >= end) {
            return None;
        }

        let shape = (l.lines.len(), line_bits(l.lines.first()), line_bits(l.lines.last()));
        if !self.sig.as_ref().is_some_and(|(k, n, a, b)| *k == lyr.track_key && (*n, *a, *b) == shape) {
            self.sig = Some((lyr.track_key.clone(), shape.0, shape.1, shape.2));
            self.clock.reset();
            self.read = None;
            self.spot = None;
            self.jumped = false;
            self.generation = self.generation.wrapping_add(1);
        }

        let tl = m.timeline;
        let rate = if tl.rate.is_finite() && tl.rate > 0.0 { tl.rate } else { 1.0 };
        let before = self.read;
        // Lyric time `t` at app time `at`.
        let (at, t) = match self.read {
            // Asked again before the next frame (an event between frames): what this frame said.
            Some((at, t)) if now <= at => (at, t),
            _ => {
                // The shift goes on after the clock, which would ease into a
                // change of it instead of taking it at once.
                let shift = f64::from(st.lyrics_offset_ms()) / 1000.0;
                let t = self.clock.tick(now, tl.position_at(now), playing, rate) + shift + LYRIC_LEAD_S;
                self.read = Some((now, t));
                (now, t)
            }
        };
        let spot = steady(self.spot, spot_at(l, t)?, t);
        if self.spot != Some(spot) {
            self.spot = Some(spot);
            // Kept with the spot: this may run between frames, before `draw`.
            self.jumped = before.is_some_and(|(at0, t0)| {
                // A paused song goes nowhere by itself.
                let ran = if playing { (at - at0).max(0.0) * rate } else { 0.0 };
                t - t0 > ran + LyricClock::JUMP_S
            });
            self.started = at - (t - spot.start).max(0.0) / rate;
        }
        let next = spot.next.and_then(|n| l.line_index_at(n)).filter(|&i| has_text(&l.lines[i]));
        // Words before and after: not the intro, not the end.
        let mid = spot.line.is_none() && next.is_some() && l.lines.iter().any(|x| has_text(x) && x.time_s <= spot.start);
        let gap = spot.next.filter(|_| mid).map(|end| (spot.start, end));
        let wake = match hold_end {
            // Paused: nothing changes, but the title comes back once the hold is over.
            Some(end) => (spot.line.is_some() || gap.is_some()).then_some(end),
            None => spot.next.map(|n| at + (n - t).max(0.0) / rate + WAKE_PAD_S),
        };
        Some(Pick { line: spot.line, gap, next, started: self.started, t: t - LYRIC_LEAD_S, wake })
    }
}

fn line_text(st: &AppState, i: usize) -> Option<&str> {
    st.lyrics.lyrics.as_ref()?.lines.get(i).map(|l| l.text.trim())
}

/// Line `i`'s reading in Latin letters, when readings are on and it has one.
fn reading_at(st: &AppState, i: usize) -> Option<String> {
    let pieces = st.lyrics.ruby.get(i).filter(|_| st.settings.lyrics_pronunciation)?;
    romanize::reading(pieces)
}

/// How far line `i`'s reading is sung when `share` of its `text` is: timed
/// letters carried over piece by piece, each reading in step with its own.
fn reading_share(st: &AppState, i: usize, text: &str, reading: &str, share: Sung) -> Sung {
    let Sung::Letters(at) = share else { return share };
    let by_piece = st.lyrics.ruby.get(i).and_then(|p| romanize::reading_pos(p, text, at));
    // Pieces that aren't the line's: the same share of the letters.
    Sung::Letters(by_piece.unwrap_or_else(|| at * reading.chars().count() as f32 / text.chars().count().max(1) as f32))
}

/// Tells line `i`'s readings apart without building them: they change when
/// readings are switched on or off, or when the Japanese readings add-on
/// comes in and the song is read again.
fn reading_sig(st: &AppState, i: usize) -> usize {
    match st.lyrics.ruby.get(i) {
        Some(pieces) if st.settings.lyrics_pronunciation => pieces.iter().map(|p| p.roman.len() + 1).sum(),
        _ => 0,
    }
}

// ---------------------------------------------------------------- drawing

/// The line on screen (or a break's dots), and the change that brought it.
struct Shown {
    /// An index into `Lyrics::lines`, or [`DOTS`].
    line: usize,
    text: String,
    /// Its reading in Latin letters ([`reading_at`]), built once for the
    /// line, and what it was built from ([`reading_sig`]).
    reading: Option<String>,
    sig: usize,
    /// The lyrics it is from ([`Follow::generation`]).
    generation: u32,
    /// The width of the slot it was last drawn in: a line that leaves keeps
    /// its layout while the pill takes the next line's size.
    slot_w: f32,
    /// How much of it is sung (Karaoke; for dots, how far the break is), and
    /// of the one leaving.
    share: Sung,
    /// The same of its reading.
    reading_share: Sung,
    leaving_share: (Sung, Sung),
    /// When the song was to move on from it (lyric seconds): where the next
    /// spot starts if it simply did.
    ends: Option<f64>,
    /// The line it replaced, with its reading (and its slot's width), rising
    /// away while this one comes in.
    leaving: Option<(String, Option<String>, f32)>,
    /// When the change began (app clock; long ago for a line that just showed).
    since: f64,
}

impl Shown {
    /// `share` of line `i` is sung, and as much of its reading.
    fn fill(&mut self, st: &AppState, i: usize, share: Sung) {
        self.share = share;
        self.reading_share = self.reading.as_deref().map_or(share, |r| reading_share(st, i, &self.text, r, share));
    }
}

#[derive(Default)]
struct State {
    follow: Follow,
    shown: Option<Shown>,
    /// Until when (app clock) the pill counts as still on screen.
    seen_until: f64,
}

thread_local! {
    // The pill only ever draws on the UI thread.
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.try_with(|s| s.try_borrow_mut().ok().map(|mut s| f(&mut s))).ok().flatten()
}

/// Opacity and rise (DIPs, up is negative) of the line coming in and of the
/// one leaving, `k` (0..1) of the way through a change.
fn fade(k: f32) -> ((f32, f32), (f32, f32)) {
    let k = k.clamp(0.0, 1.0);
    // Ease-out: quick to start, gentle to land.
    let ease = |x: f32| 1.0 - (1.0 - x).powi(3);
    let come = ease(((k - COME_FROM) / (1.0 - COME_FROM)).clamp(0.0, 1.0));
    let gone = (k / LEAVE_UNTIL).min(1.0);
    ((come, RISE * (1.0 - come)), ((1.0 - gone) * (1.0 - gone), -RISE * ease(gone)))
}

impl State {
    /// Whether the pill has been on screen up to `now` (it drew on the frame
    /// before, or the change it was waiting for is due), noting this draw:
    /// the next one counts as on screen until the change this one waits for
    /// (`wake`), give or take [`AWAY_S`].
    fn seen(&mut self, now: f64, wake: Option<f64>) -> bool {
        let on = now <= self.seen_until;
        self.seen_until = wake.unwrap_or(now).max(now) + AWAY_S;
        on
    }

    /// The line on screen once line `i` (`text`, its readings told apart by
    /// `sig`, [`reading_sig`]) is current at `now`. A change from a line that
    /// was on screen until now, from the same lyrics, starts a fade between
    /// the two; any other line just shows (it takes over from the title, or
    /// from a pill that was away). `reading` builds the line's reading, once
    /// a line, and again when its readings change under it.
    fn show(&mut self, now: f64, on_screen: bool, i: usize, text: &str, sig: usize, reading: impl FnOnce() -> Option<String>) -> &mut Shown {
        let generation = self.follow.generation;
        let shown = match self.shown.take() {
            Some(mut s) if s.line == i && s.text == text => {
                // The same line, read again (readings switched, or the
                // Japanese readings add-on came in): new words under it, no fade.
                if s.sig != sig {
                    s.reading = reading();
                    s.sig = sig;
                }
                s
            }
            old => {
                let old = old.filter(|s| on_screen && s.generation == generation);
                // The view moves on as the fill ends, so the last frame drawn
                // is just short of it: a line the song moved on from leaves
                // fully sung. One left by a seek keeps what it had.
                let spot = self.follow.spot;
                let leaving_share = old.as_ref().map_or_else(Default::default, |s| match spot {
                    Some(new) if s.ends == Some(new.start) && !self.follow.jumped => (Sung::Width(1.0), Sung::Width(1.0)),
                    _ => (s.share, s.reading_share),
                });
                let ends = spot.and_then(|s| s.next);
                let leaving = old.map(|s| (s.text, s.reading, s.slot_w));
                let since = if leaving.is_some() { now } else { f64::NEG_INFINITY };
                Shown { line: i, text: text.to_string(), reading: reading(), sig, generation, slot_w: 0.0, share: Sung::default(), reading_share: Sung::default(), leaving_share, ends, leaving, since }
            }
        };
        self.shown.insert(shown)
    }

    /// A frame's state, drawing aside: puts what is current on [`State::shown`]
    /// and says how much of it is sung (`fills`: lines fill). `None` = nothing
    /// to show.
    fn advance(&mut self, st: &AppState, fills: bool) -> Option<(Option<Pick>, usize, Sung)> {
        let now = st.now;
        let pick = self.follow.update(st);
        let on_screen = self.seen(now, pick.and_then(|p| p.wake));
        let what = pick.and_then(|p| match (p.line, p.gap) {
            (Some(i), _) => line_text(st, i).map(|t| (i, t)),
            (None, Some(_)) => Some((DOTS, "")),
            (None, None) => None,
        });
        let Some((i, text)) = what else {
            self.shown = None;
            return None;
        };
        let share = match (pick, st.lyrics.lyrics.as_ref()) {
            (Some(Pick { gap: Some((from, to)), t, .. }), _) => Sung::Width((((t + LYRIC_LEAD_S - from) / (to - from).max(0.05)) as f32).clamp(0.0, 1.0)),
            (Some(p), Some(l)) if fills => {
                let t = self.follow.hold.at(u64::from(self.follow.generation) << 32 | i as u64, p.t);
                let next = l.lines.get(i + 1).map(|x| x.time_s);
                l.lines.get(i).map_or_else(Default::default, |line| karaoke::line(t, line, next))
            }
            _ => Sung::default(),
        };
        self.show(now, on_screen, i, text, reading_sig(st, i), || reading_at(st, i));
        Some((pick, i, share))
    }

    fn draw(&mut self, ui: &mut Ui, st: &AppState, area: Rect) -> Option<f32> {
        let now = st.now;
        let colour = fill_colour(st, ui.c.look().light);
        let (pick, i, share) = self.advance(st, colour.is_some())?;
        // The dots breathe on the frames the bars draw, while the song plays.
        let playing = st.media.as_ref().is_some_and(|m| m.is_playing());
        let breathe = if playing && !st.power.saver { dots_breathe(now) } else { 1.0 };
        let shown = self.shown.as_mut()?;
        let line_style = style(&st.settings);
        let w = match pick.filter(|p| p.gap.is_some()).and_then(|p| p.next) {
            // A break asks for the room of the line that follows it.
            Some(next) => line_w(st, next, |t, s| ui.c.measure(t, s, 10_000.0).0),
            None => {
                let text_w = ui.c.measure(&shown.text, &line_style, 10_000.0).0;
                let reading_w = shown.reading.as_ref().map_or(0.0, |r| ui.c.measure(r, &reading_style(), 10_000.0).0);
                text_w.max(reading_w)
            }
        };
        if area.w < MIN_W {
            return Some(w);
        }
        let area = area.inset(-SLACK, 0.0);
        shown.slot_w = area.w;
        shown.fill(st, i, share);
        let share = (shown.share, shown.reading_share);
        // On battery saver a change is a plain swap: one frame a line, not a
        // fade's worth (the change repeats all song long).
        let k = if st.power.saver { 1.0 } else { ((now - shown.since) / FADE_S) as f32 };
        if k >= 1.0 {
            shown.leaving = None;
            row(ui.c, &line_style, &shown.text, shown.reading.as_deref(), area, colour, share, breathe);
            return Some(w);
        }
        // Moving lines glide between pixels; at rest they sit on whole pixels.
        ui.request_anim();
        let snap = ui.c.set_text_snap(false);
        let ((come_a, come_dy), (gone_a, gone_dy)) = fade(k);
        if let Some((old, old_reading, w)) = shown.leaving.as_ref().filter(|_| gone_a > 0.0) {
            let r = Rect::from_center(area.center(), *w, area.h).offset(0.0, gone_dy);
            let was = shown.leaving_share;
            ui.c.with_alpha(gone_a, |c| row(c, &line_style, old, old_reading.as_deref(), r, colour, was, 1.0));
        }
        ui.c.with_alpha(come_a, |c| row(c, &line_style, &shown.text, shown.reading.as_deref(), area.offset(0.0, come_dy), colour, share, breathe));
        ui.c.set_text_snap(snap);
        Some(w)
    }
}

/// Where a line and its reading go in `area`: a line alone in the middle,
/// or a line above the middle and its reading under it.
fn rows(area: Rect, reading: bool) -> (Rect, Option<Rect>) {
    if !reading {
        return (area, None);
    }
    let c = area.center();
    let line = Rect::from_center(Point::new(c.x, c.y + LINE_DY), area.w, LINE_BOX);
    (line, Some(Rect::from_center(Point::new(c.x, c.y + READING_DY), area.w, READING_BOX)))
}

/// The part of a filling line not sung yet is this white.
pub(crate) const UNSUNG: f32 = 0.6;

/// What one row of the lane paints: a line and its reading, or (an empty
/// `text`) a break's dots. `colour`: the sung colour, when lines fill;
/// `share`: how much of the line and of its reading is sung, or (the first,
/// by width) how far the break is.
#[allow(clippy::too_many_arguments)]
fn row(c: &mut Canvas, style: &TextStyle, text: &str, reading: Option<&str>, area: Rect, colour: Option<Color>, share: (Sung, Sung), breathe: f32) {
    if text.is_empty() {
        let (Sung::Width(far) | Sung::Letters(far)) = share.0;
        dots(c, area, colour, far, breathe);
    } else {
        words(c, style, text, reading, area, colour.map(|x| (x, share)));
    }
}

/// A break's three dots in the middle of `area`, in the lines' colours: they
/// fill with the cover's colour when lines do, else in the plain text colour.
fn dots(c: &mut Canvas, area: Rect, colour: Option<Color>, share: f32, breathe: f32) {
    let mid = area.center();
    gap_dots(mid.x - DOTS_W / 2.0, mid.y, 1.0, Some(share), breathe, |at, r, full| match colour {
        Some(sung) => {
            if full < 1.0 {
                c.fill_circle(at, r, Color::white(DOT_UNLIT * (1.0 - full)));
            }
            if full > 0.0 {
                c.fill_circle(at, r, sung.mul_alpha(full));
            }
        }
        None => c.fill_circle(at, r, palette::TEXT.mul_alpha(DOT_UNLIT + (1.0 - DOT_UNLIT) * full)),
    });
}

/// A line centred in `area`, with its reading under it when it has one;
/// `fill`: the sung colour and how much of each is sung (Karaoke).
fn words(c: &mut Canvas, style: &TextStyle, text: &str, reading: Option<&str>, area: Rect, fill: Option<(Color, (Sung, Sung))>) {
    let (line, under) = rows(area, reading.is_some());
    let mut put = |text: &str, r: Rect, st: TextStyle, alpha: f32, share: Sung| match fill {
        Some((sung, _)) => c.text_filled(text, r, &st.color(Color::white(UNSUNG * alpha)), sung.mul_alpha(alpha), share),
        None => c.text(text, r, &st.color(palette::TEXT.mul_alpha(alpha))),
    };
    let share = fill.map_or_else(Default::default, |(_, share)| share);
    put(text, line, style.center(), 1.0, share.0);
    if let (Some(reading), Some(under)) = (reading, under) {
        put(reading, under, reading_style().center(), READING_ALPHA, share.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{LyricsState, MediaSession};
    use poni_core::lrc::parse_lrc;
    use poni_core::romanize::Ruby;
    use poni_core::settings::Settings;
    use poni_core::store::Store;
    use poni_core::timeline::Timeline;

    // Original placeholder text, not real song lyrics: a late first line, a
    // long break, a pause too short to show, and a last line.
    const SONG: &str = "\
[00:10.00]Paper lanterns on the line
[00:14.00]Count the windows one by one
[00:18.00]
[00:30.00]Morning folds the map away
[00:31.50]
[00:32.50]Half a breath and on again
[00:40.00]Last light over the bay
";

    fn spot(line: Option<usize>, start: f64, next: Option<f64>) -> Spot {
        Spot { line, start, next }
    }

    fn song(lrc: &str) -> AppState {
        let mut st = AppState::new(Settings::default(), Store::default());
        let key = MediaSession::make_track_key("Paper Boats", "The Lanterns", "Harbor Lights");
        st.media = Some(MediaSession {
            app_id: "Spotify.exe".into(),
            app_name: "Spotify".into(),
            title: "Paper Boats".into(),
            artist: "The Lanterns".into(),
            album: "Harbor Lights".into(),
            art: None,
            art_color: None,
            timeline: Timeline::new(0.0, 200.0, 0.0, true),
            can_prev: true,
            can_next: true,
            can_play_pause: true,
            can_seek: true,
            track_key: key.clone(),
        });
        st.lyrics = LyricsState { track_key: key, status: LyricsStatus::Found, lyrics: Some(parse_lrc(lrc)), source: "Sample".into(), ..Default::default() };
        st
    }

    /// The player reports `pos` at `now`.
    fn report(st: &mut AppState, now: f64, pos: f64, playing: bool) {
        st.now = now;
        st.media.as_mut().unwrap().timeline = Timeline::new(pos, 200.0, now, playing);
    }

    #[test]
    fn picks_the_line_being_sung() {
        let l = parse_lrc(SONG);
        // The first line starts late: the intro, until then.
        assert_eq!(spot_at(&l, 2.0), Some(spot(None, 0.0, Some(10.0))));
        assert_eq!(spot_at(&l, 9.99), Some(spot(None, 0.0, Some(10.0))));
        assert_eq!(spot_at(&l, 10.0), Some(spot(Some(0), 10.0, Some(14.0))));
        // A line followed by a long break ends where the break starts.
        assert_eq!(spot_at(&l, 16.0), Some(spot(Some(1), 14.0, Some(18.0))));
        assert_eq!(spot_at(&l, 50.0), Some(spot(Some(6), 40.0, None)));
        assert_eq!(spot_at(&l, 35.0), Some(spot(Some(5), 32.5, Some(40.0))));
    }

    #[test]
    fn long_breaks_leave_the_line_and_short_ones_keep_it() {
        let l = parse_lrc(SONG);
        // 12 s of instrumental: a break, until the next line.
        assert_eq!(spot_at(&l, 18.0), Some(spot(None, 18.0, Some(30.0))));
        assert_eq!(spot_at(&l, 29.0), Some(spot(None, 18.0, Some(30.0))));
        // A 1 s pause: the line before it stays, through to the next line.
        let held = spot(Some(3), 30.0, Some(32.5));
        assert_eq!(spot_at(&l, 31.0), Some(held));
        assert_eq!(spot_at(&l, 32.0), Some(held));
        // Lyrics that end on an empty line end on a break.
        let l = parse_lrc("[00:10.00]Only line\n[00:20.00]\n");
        assert_eq!(spot_at(&l, 15.0), Some(spot(Some(0), 10.0, Some(20.0))));
        assert_eq!(spot_at(&l, 25.0), Some(spot(None, 20.0, None)));
        // Consecutive empty rows are one break.
        let l = parse_lrc("[00:10.00]One\n[00:12.00]\n[00:15.00]\n[00:20.00]Two\n");
        assert_eq!(spot_at(&l, 16.0), Some(spot(None, 12.0, Some(20.0))));
        assert_eq!(spot_at(&l, 11.0), Some(spot(Some(0), 10.0, Some(12.0))));
    }

    #[test]
    fn an_early_first_line_shows_from_the_start() {
        // As on the Music page: no intro when the first line comes within 3 s.
        let l = parse_lrc("[00:01.50]Straight in\n[00:05.00]Next\n");
        assert_eq!(spot_at(&l, 0.0), Some(spot(Some(0), 1.5, Some(5.0))));
        assert_eq!(spot_at(&l, 2.0), Some(spot(Some(0), 1.5, Some(5.0))));
        // An empty first row (LRCLIB's "[00:00.00]") counts as the intro.
        let l = parse_lrc("[00:00.00]\n[00:01.00]Soon\n[00:04.00]Then\n");
        assert_eq!(spot_at(&l, 0.5), Some(spot(Some(1), 1.0, Some(4.0))));
        let l = parse_lrc("[00:00.00]\n[00:05.00]Late\n");
        assert_eq!(spot_at(&l, 1.0), Some(spot(None, 0.0, Some(5.0))));
        // Two lines on one stamp: the second is the one sung (as on the page).
        let l = parse_lrc("[00:10.00]Under\n[00:10.00]Over\n[00:12.00]After\n");
        assert_eq!(spot_at(&l, 11.0), Some(spot(Some(1), 10.0, Some(12.0))));
    }

    #[test]
    fn nothing_to_follow_without_timed_words() {
        assert_eq!(spot_at(&parse_lrc("plain words\nno stamps\n"), 5.0), None);
        assert_eq!(spot_at(&parse_lrc("[00:01.00]\n[00:02.00]\n"), 5.0), None);
        assert_eq!(spot_at(&Lyrics::default(), 5.0), None);
    }

    #[test]
    fn a_jumpy_report_never_steps_the_line_back() {
        let line = spot(Some(1), 14.0, Some(18.0));
        let before = spot(Some(0), 10.0, Some(14.0));
        // Reported 0.6 s before the line on screen: it stays.
        assert_eq!(steady(Some(line), before, 13.4), line);
        // 1.5 s back: a seek, taken.
        assert_eq!(steady(Some(line), before, 12.5), before);
        // Forward is always taken.
        assert_eq!(steady(Some(before), line, 14.1), line);
        assert_eq!(steady(None, before, 10.5), before);

        // Through the app state: frames a second apart (no equalizer), as with wakes.
        let mut st = song(SONG);
        let mut f = Follow::default();
        report(&mut st, 100.0, 10.05, true);
        assert_eq!(f.update(&st).unwrap().line, Some(0));
        // The next report lands 0.45 s behind, before the first line: the line holds.
        report(&mut st, 101.0, 9.6, true);
        assert_eq!(f.update(&st).unwrap().line, Some(0));
        // A seek back to the intro.
        report(&mut st, 102.0, 4.0, true);
        assert_eq!(f.update(&st).unwrap().line, None);
    }

    #[test]
    fn the_persons_shift_moves_the_line() {
        // The first line (10 s) turns current 0.12 s early, as on the page...
        let at = |offset_ms: i32, pos: f64| {
            let mut st = song(SONG);
            st.settings.lyrics_offset_ms = offset_ms;
            report(&mut st, 100.0, pos, true);
            Follow::default().update(&st).unwrap().line
        };
        assert_eq!(at(0, 9.87), None);
        assert_eq!(at(0, 9.89), Some(0));
        // ...and as the person shifted it (positive: earlier).
        assert_eq!(at(500, 9.39), Some(0));
        assert_eq!(at(-1000, 10.87), None);
        assert_eq!(at(-1000, 10.89), Some(0));
    }

    #[test]
    fn wakes_once_a_line_when_the_next_one_starts() {
        let mut st = song(SONG);
        let mut f = Follow::default();
        // 9 s in: the first line starts in 0.88 s (10 - 9 - 0.12).
        report(&mut st, 100.0, 9.0, true);
        let p = f.update(&st).unwrap();
        assert_eq!(p.line, None);
        assert!((p.wake.unwrap() - (100.88 + WAKE_PAD_S)).abs() < 1e-9, "{:?}", p.wake);
        // Woken then: the first line, and the next wake at the second (14 s).
        st.now = p.wake.unwrap();
        let p = f.update(&st).unwrap();
        assert_eq!(p.line, Some(0));
        let next = 100.0 + (14.0 - 9.0 - LYRIC_LEAD_S) + WAKE_PAD_S;
        assert!((p.wake.unwrap() - next).abs() < 1e-6, "{:?} vs {next}", p.wake);
        // In the long break: woken when the line after it starts (30 s).
        report(&mut st, 200.0, 20.0, true);
        let p = f.update(&st).unwrap();
        assert_eq!(p.line, None);
        assert!((p.wake.unwrap() - (200.0 + 30.0 - 20.12 + WAKE_PAD_S)).abs() < 1e-6);
        // After the last line: no more wakes.
        report(&mut st, 300.0, 45.0, true);
        assert_eq!(f.update(&st).unwrap().wake, None);
        // At double speed the next line comes twice as soon.
        report(&mut st, 400.0, 9.0, true);
        st.media.as_mut().unwrap().timeline.rate = 2.0;
        let p = Follow::default().update(&st).unwrap();
        assert!((p.wake.unwrap() - (400.0 + 0.88 / 2.0 + WAKE_PAD_S)).abs() < 1e-9);
    }

    /// What the lane has at lyric position `pos` of `lrc`.
    fn pick(lrc: &str, pos: f64) -> Pick {
        let mut st = song(lrc);
        report(&mut st, 100.0, pos, true);
        Follow::default().update(&st).unwrap()
    }

    #[test]
    fn only_a_break_in_the_middle_shows_dots() {
        // The intro: the title (no line, no dots), the first line next.
        let p = pick(SONG, 2.0);
        assert_eq!((p.line, p.gap, p.next), (None, None, Some(0)));
        // A line followed by a break: nothing grows ahead of the break.
        let p = pick(SONG, 16.0);
        assert_eq!((p.line, p.gap, p.next), (Some(1), None, None));
        // The break: dots, with the line after it next.
        let p = pick(SONG, 20.0);
        assert_eq!((p.line, p.gap, p.next), (None, Some((18.0, 30.0)), Some(3)));
        // A short pause: the line stays, the next one after it.
        let p = pick(SONG, 31.0);
        assert_eq!((p.line, p.gap, p.next), (Some(3), None, Some(5)));
        // After the last line: the title.
        let ended = "[00:10.00]Only line\n[00:20.00]\n";
        let p = pick(ended, 25.0);
        assert_eq!((p.line, p.gap, p.next), (None, None, None));
        // An empty first row is still the intro.
        let p = pick("[00:00.00]\n[00:05.00]Late\n", 1.0);
        assert_eq!((p.gap, p.next), (None, Some(1)));
    }

    #[test]
    fn a_browser_song_that_stays_compact_has_no_dots() {
        let mut st = song(SONG);
        report(&mut st, 100.0, 20.0, true);
        st.media.as_mut().unwrap().app_id = "Brave".into();
        assert!(Follow::default().update(&st).unwrap().gap.is_some());
        st.settings.lyrics_browser = false;
        assert_eq!(Follow::default().update(&st), None);
    }

    #[test]
    fn a_break_takes_the_width_of_the_line_after_it() {
        let mut st = song_ja();
        st.lyrics.lyrics = Some(parse_lrc("[00:10.00]紙の舟よ\n[00:14.00]\n[00:30.00]光を見つける\n"));
        st.lyrics.ruby = vec![Vec::new(), Vec::new(), pieces(&[("光を", "hikari wo"), ("見つける", "mitsukeru")])];
        // A stand-in for the canvas: a DIP a byte.
        let width = |st: &AppState, i| line_w(st, i, |t, _| t.len() as f32);
        let mut f = Follow::default();
        report(&mut st, 100.0, 20.0, true);
        let in_break = f.update(&st).unwrap();
        let asked = width(&st, in_break.next.unwrap());
        report(&mut st, 110.0, 30.0, true);
        let arrived = f.update(&st).unwrap();
        assert_eq!(width(&st, arrived.line.unwrap()), asked);
        // The reading counts when it is the wider.
        assert_eq!(asked, "hikari wo mitsukeru".len() as f32);
    }

    #[test]
    fn a_line_leaves_for_the_dots_and_they_for_the_next() {
        let mut s = State::default();
        assert!(!s.seen(100.0, Some(103.0)));
        s.show(100.0, false, 1, "Before", 0, || None);
        assert!(s.seen(103.0, Some(110.0)));
        let dots = s.show(103.0, true, DOTS, "", 0, || None);
        assert_eq!((dots.leaving.clone().map(|l| l.0), dots.since), (Some("Before".to_string()), 103.0));
        assert!(s.seen(110.0, Some(113.0)));
        let after = s.show(110.0, true, 3, "After", 0, || None);
        assert_eq!((after.leaving.clone().map(|l| l.0), after.since), (Some(String::new()), 110.0));
    }

    #[test]
    fn a_line_keeps_its_start_while_it_is_sung() {
        let mut st = song(SONG);
        let mut f = Follow::default();
        report(&mut st, 100.0, 11.0, true);
        let p = f.update(&st).unwrap();
        // 1.12 s into the first line (with the 0.12 s lead).
        assert!((p.started - 98.88).abs() < 1e-9);
        st.now = 101.5;
        assert_eq!(f.update(&st).unwrap().started, p.started);
        // Asked again before the next frame (an event): the same answer.
        st.now = 101.2;
        assert_eq!(f.update(&st), f.update(&st));
    }

    #[test]
    fn a_pause_holds_the_line_then_gives_it_back_to_the_title() {
        // (In a break too: the dots are held, then the title.)
        let mut st = song(SONG);
        let mut f = Follow::default();
        report(&mut st, 100.0, 12.0, true);
        assert_eq!(f.update(&st).unwrap().line, Some(0));
        // Paused at 101 s: the line holds, with one wake for when the hold ends.
        report(&mut st, 101.0, 13.0, false);
        st.media_paused_at = Some(101.0);
        let p = f.update(&st).unwrap();
        assert_eq!((p.line, p.wake), (Some(0), Some(101.0 + PAUSE_HOLD_S)));
        st.now = 101.0 + PAUSE_HOLD_S;
        assert_eq!(f.update(&st), None);
        // Playing again: the line is back.
        report(&mut st, 110.0, 13.0, true);
        st.media_paused_at = None;
        assert_eq!(f.update(&st).unwrap().line, Some(0));
        // Paused in a break: the dots hold, still, and then the title.
        report(&mut st, 120.0, 20.0, false);
        st.media_paused_at = Some(120.0);
        let p = f.update(&st).unwrap();
        assert_eq!((p.line, p.gap, p.wake), (None, Some((18.0, 30.0)), Some(120.0 + PAUSE_HOLD_S)));
        st.now = 120.0 + PAUSE_HOLD_S - 0.5;
        assert_eq!(f.update(&st).unwrap().t, p.t, "the break doesn't pass while paused");
        st.now = 120.0 + PAUSE_HOLD_S;
        assert_eq!(f.update(&st), None);
        // A session that was never playing here: the title.
        st.media_paused_at = None;
        assert_eq!(f.update(&st), None);
    }

    #[test]
    fn only_synced_lyrics_for_this_song_when_lyrics_are_on() {
        let mut st = song(SONG);
        report(&mut st, 100.0, 12.0, true);
        assert!(Follow::default().update(&st).is_some());
        st.settings.lyrics = false;
        assert_eq!(Follow::default().update(&st), None);
        st.settings.lyrics = true;
        st.lyrics.status = LyricsStatus::Loading;
        assert_eq!(Follow::default().update(&st), None);
        st.lyrics.status = LyricsStatus::Found;
        st.lyrics.track_key = "another song".into();
        assert_eq!(Follow::default().update(&st), None);
        // Unsynced words, or a player that doesn't say how long the song is.
        let mut st = song("plain words\nno stamps\n");
        report(&mut st, 100.0, 12.0, true);
        assert_eq!(Follow::default().update(&st), None);
        let mut st = song(SONG);
        report(&mut st, 100.0, 12.0, true);
        st.media.as_mut().unwrap().timeline.duration_s = 0.0;
        assert_eq!(Follow::default().update(&st), None);
    }

    #[test]
    fn new_lyrics_start_over() {
        let mut st = song(SONG);
        let mut f = Follow::default();
        report(&mut st, 100.0, 35.0, true);
        assert_eq!(f.update(&st).unwrap().line, Some(5));
        // Another song whose first line is earlier than the line on screen:
        // not held back, it's not the same song.
        let other = song("[00:30.00]Another song\n[00:40.00]Its next line\n");
        st.lyrics = other.lyrics.clone();
        st.media.as_mut().unwrap().track_key = other.media.as_ref().unwrap().track_key.clone();
        report(&mut st, 101.0, 34.5, true);
        assert_eq!(f.update(&st).unwrap().line, Some(0));
    }

    #[test]
    fn only_a_line_that_was_on_screen_fades_out() {
        let mut s = State::default();
        // First draw: nothing was on screen before, so the line just shows.
        assert!(!s.seen(100.0, Some(103.0)));
        let first = s.show(100.0, false, 0, "First", 0, || None);
        assert_eq!((first.leaving.clone(), first.since), (None, f64::NEG_INFINITY));
        // The same line a frame later: nothing new.
        assert!(s.seen(100.016, Some(103.0)));
        assert_eq!(s.show(100.016, true, 0, "First", 0, || None).since, f64::NEG_INFINITY);
        // No frames until the wake for the next line (no equalizer): still on screen.
        assert!(s.seen(103.02, Some(106.0)));
        s.shown.as_mut().unwrap().slot_w = 180.0;
        let next = s.show(103.02, true, 1, "Second", 0, || None);
        // It leaves in the slot it had.
        assert_eq!((next.leaving.clone(), next.since), (Some(("First".to_string(), None, 180.0)), 103.02));
        // Back after a while away (the page was open): the old line just goes.
        assert!(!s.seen(120.0, Some(121.0)));
        let back = s.show(120.0, false, 5, "Sixth", 0, || None);
        assert_eq!((back.leaving.clone(), back.since), (None, f64::NEG_INFINITY));
        // Other lyrics (another song): never fade a line of the last one out over them.
        assert!(s.seen(120.016, None));
        s.follow.generation += 1;
        assert_eq!(s.show(120.016, true, 0, "Another song", 0, || None).leaving, None);
        // After the title (a break, drawn every frame): the line takes over at
        // once, the music pill fades the hand-off.
        s.shown = None;
        assert_eq!(s.show(130.0, true, 1, "After the break", 0, || None).since, f64::NEG_INFINITY);
    }

    /// The pieces of a line of [`SONG_JA`], as a reader gives them.
    fn pieces(parts: &[(&str, &str)]) -> Vec<Ruby> {
        parts.iter().map(|(text, roman)| Ruby { text: (*text).into(), roman: (*roman).into() }).collect()
    }

    // Original placeholder text, not real song lyrics: two Japanese lines
    // around one in English, which needs no reading.
    const SONG_JA: &str = "\
[00:10.00]紙の舟よ
[00:14.00]Paper boats
[00:18.00]光を見つける
";

    fn song_ja() -> AppState {
        let mut st = song(SONG_JA);
        st.lyrics.ruby = vec![
            pieces(&[("紙の", "kami no"), ("舟よ", "fune yo")]),
            Vec::new(),
            pieces(&[("光を", "hikari wo"), ("見つける", "mitsukeru")]),
        ];
        st
    }

    #[test]
    fn a_song_with_readings_sings_them_under_its_lines() {
        let mut st = song_ja();
        assert!(reads(&st));
        assert_eq!(reading_at(&st, 0).as_deref(), Some("kami no fune yo"));
        // The English line needs none: it sits in the middle on its own.
        assert_eq!(reading_at(&st, 1), None);
        assert_eq!(reading_at(&st, 2).as_deref(), Some("hikari wo mitsukeru"));
        // Readings switched off: one row, the lines as they are written.
        st.settings.lyrics_pronunciation = false;
        assert!(!reads(&st));
        assert_eq!(reading_at(&st, 0), None);
        assert_ne!(reading_sig(&st, 0), reading_sig(&song_ja(), 0));
        // A song with nothing to read, or one the pill doesn't sing.
        assert!(!reads(&song(SONG)));
        let mut st = song_ja();
        st.settings.lyrics = false;
        assert!(!reads(&st));
    }

    #[test]
    fn a_line_brings_its_reading_and_takes_it_along_when_it_leaves() {
        let st = song_ja();
        let mut s = State::default();
        assert!(!s.seen(100.0, Some(103.0)));
        let first = s.show(100.0, false, 0, "紙の舟よ", reading_sig(&st, 0), || reading_at(&st, 0));
        assert_eq!(first.reading.as_deref(), Some("kami no fune yo"));
        first.slot_w = 180.0;
        // The next line rises in while this one rises away, its reading with it.
        assert!(s.seen(103.0, Some(106.0)));
        let next = s.show(103.0, true, 2, "光を見つける", reading_sig(&st, 2), || reading_at(&st, 2));
        assert_eq!(next.reading.as_deref(), Some("hikari wo mitsukeru"));
        assert_eq!(next.leaving, Some(("紙の舟よ".to_string(), Some("kami no fune yo".to_string()), 180.0)));
    }

    #[test]
    fn readings_that_come_in_under_a_line_show_without_a_fade() {
        // Before the Japanese readings add-on: only the kana read.
        let mut st = song_ja();
        st.lyrics.ruby[2] = pieces(&[("光を", "wo"), ("見つける", "")]);
        let mut s = State::default();
        let mut built = 0;
        assert!(!s.seen(100.0, Some(103.0)));
        s.show(100.0, false, 2, "光を見つける", reading_sig(&st, 2), || {
            built += 1;
            reading_at(&st, 2)
        });
        assert_eq!(s.shown.as_ref().unwrap().reading.as_deref(), Some("wo 見つける"));
        // Frame after frame, the same readings: built once.
        for i in 1..5 {
            assert!(s.seen(100.0 + f64::from(i) * 0.016, Some(103.0)));
            s.show(100.0 + f64::from(i) * 0.016, true, 2, "光を見つける", reading_sig(&st, 2), || {
                built += 1;
                reading_at(&st, 2)
            });
        }
        assert_eq!(built, 1);
        // The add-on comes in and the song is read again: the same line, its new reading at once.
        let read = song_ja();
        assert!(s.seen(100.1, Some(103.0)));
        let now = s.show(100.1, true, 2, "光を見つける", reading_sig(&read, 2), || reading_at(&read, 2));
        assert_eq!((now.reading.as_deref(), now.leaving.clone(), now.since), (Some("hikari wo mitsukeru"), None, f64::NEG_INFINITY));
    }

    /// Frames `dt` apart from `now`, the song playing from `pos`, until the
    /// line on screen changes. Gives back how much of the old line and of its
    /// reading was sung on the last frame, and what it leaves with. `drop`
    /// skips the frames this long before the change at lyric time `change`.
    fn leaves(s: &mut State, st: &mut AppState, now: &mut f64, dt: f64, drop: Option<(f64, f64)>) -> ((Sung, Sung), (Sung, Sung)) {
        let mut last: Option<(usize, (Sung, Sung))> = None;
        for _ in 0..2000 {
            st.now = *now;
            let (pick, i, share) = s.advance(st, true).unwrap();
            let shown = s.shown.as_mut().unwrap();
            shown.fill(st, i, share);
            match last {
                Some((was, sung)) if was != i => return (sung, shown.leaving_share),
                _ => last = Some((i, (shown.share, shown.reading_share))),
            }
            let t = pick.unwrap().t + LYRIC_LEAD_S;
            *now += match drop {
                Some((change, gap)) if t + dt >= change - 0.1 && t < change => gap,
                _ => dt,
            };
        }
        panic!("the line never changed");
    }

    const FULL: (Sung, Sung) = (Sung::Width(1.0), Sung::Width(1.0));

    #[test]
    fn a_line_the_song_moved_on_from_leaves_fully_sung() {
        // Words timed to the last moment, then lines by the guess, a pause too
        // short to show and a break with its dots.
        let timed = "[00:10.00]<00:10.00>paper <00:11.00>boats\n[00:12.00]<00:12.00>far <00:12.90>shore\n[00:13.00]grey water going by the landing\n[00:14.20]\n[00:15.00]home\n[00:16.00]\n[00:22.00]again\n[00:23.00]and on\n";
        let mut ja = song_ja();
        ja.lyrics.lyrics = Some(parse_lrc("[00:10.00]紙の舟よ\n[00:11.10]光を見つける\n[00:12.40]紙の舟よ\n"));
        ja.lyrics.ruby = vec![pieces(&[("紙の", "kami no"), ("舟よ", "fune yo")]), pieces(&[("光を", "hikari wo"), ("見つける", "mitsukeru")]), Vec::new()];
        for (mut st, changes) in [(song(timed), &[12.0, 13.0, 15.0, 16.0, 22.0, 23.0][..]), (ja, &[11.1, 12.4][..])] {
            for (fps, rate) in [(15.0, 1.0), (30.0, 1.0), (60.0, 1.0), (30.0, 2.0), (60.0, 2.0)] {
                for drop in [None, Some(0.25)] {
                    let mut s = State::default();
                    let mut now = 100.0;
                    report(&mut st, now, 10.0, true);
                    st.media.as_mut().unwrap().timeline.rate = rate;
                    for &change in changes {
                        let (_, left) = leaves(&mut s, &mut st, &mut now, 1.0 / fps, drop.map(|d| (change, d)));
                        assert_eq!(left, FULL, "{fps} fps at {rate}x, dropped {drop:?}, change at {change}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_seek_leaves_the_line_as_it_was() {
        let lrc = "[00:10.00]Paper lanterns on the line\n[00:20.00]Count the windows\n[00:30.00]Morning folds the map\n[00:40.00]Last light\n";
        // From the second line: back to the first, on to the last.
        for (to, i) in [(11.0, 0), (41.0, 3)] {
            let mut st = song(lrc);
            let mut s = State::default();
            report(&mut st, 100.0, 21.0, true);
            let mut was = None;
            for k in 0..3 {
                st.now = 100.0 + f64::from(k) * 0.016;
                let (_, i, share) = s.advance(&st, true).unwrap();
                let shown = s.shown.as_mut().unwrap();
                shown.fill(&st, i, share);
                was = Some((shown.share, shown.reading_share));
            }
            assert!(matches!(was, Some((Sung::Width(w), _)) if w > 0.0 && w < 1.0), "{was:?}");
            report(&mut st, 100.05, to, true);
            let (_, now, _) = s.advance(&st, true).unwrap();
            assert_eq!(now, i);
            assert_eq!(Some(s.shown.as_ref().unwrap().leaving_share), was, "seek to {to}");
        }
        // Into exactly the next line: past its start, and right on it.
        for to in [35.0, 30.0] {
            let mut st = song(lrc);
            let mut s = State::default();
            report(&mut st, 100.0, 21.0, true);
            let mut was = None;
            for k in 0..3 {
                st.now = 100.0 + f64::from(k) * 0.016;
                let (_, i, share) = s.advance(&st, true).unwrap();
                let shown = s.shown.as_mut().unwrap();
                shown.fill(&st, i, share);
                was = Some((shown.share, shown.reading_share));
            }
            assert!(matches!(was, Some((Sung::Width(w), _)) if w > 0.0 && w < 1.0), "{was:?}");
            report(&mut st, 100.05, to, true);
            let (_, now, _) = s.advance(&st, true).unwrap();
            assert_eq!(now, 2);
            assert_eq!(Some(s.shown.as_ref().unwrap().leaving_share), was, "seek to {to}");
        }
    }

    #[test]
    fn a_seek_long_into_a_pause_leaves_the_line_as_it_was() {
        let mut st = song("[00:10.00]Paper lanterns on the line\n[00:12.00]Count the windows\n[00:30.00]Morning folds the map\n[00:40.00]Last light\n");
        let mut s = State::default();
        report(&mut st, 100.0, 10.5, false);
        st.media_paused_at = Some(100.0);
        let (_, i, share) = s.advance(&st, true).unwrap();
        s.shown.as_mut().unwrap().fill(&st, i, share);
        // No frame for 2 s: as long as the seek is.
        report(&mut st, 102.0, 12.3, false);
        assert_eq!(s.advance(&st, true).unwrap().1, 1);
        let shown = s.shown.as_ref().unwrap();
        assert!(shown.leaving.is_some() && matches!(share, Sung::Width(w) if w > 0.0 && w < 1.0));
        assert_eq!(shown.leaving_share.0, share);
    }

    #[test]
    fn the_reading_sits_under_its_line_and_a_line_alone_in_the_middle() {
        let area = Rect::new(0.0, 0.0, 300.0, 46.0);
        assert_eq!(rows(area, false), (area, None));
        let (line, under) = rows(area, true);
        let under = under.unwrap();
        assert!(line.center().y < area.center().y && under.center().y > area.center().y);
        assert!(line.bottom() <= under.y + 4.0, "the boxes barely overlap: {line:?} over {under:?}");
        // Both inside the two-row pill, centred across it.
        assert!(line.y >= area.y && under.bottom() <= area.bottom());
        assert_eq!((line.center().x, under.center().x), (150.0, 150.0));
    }

    #[test]
    fn a_change_brings_the_new_line_up_as_the_old_one_leaves() {
        let ((a0, dy0), (g0, gy0)) = fade(0.0);
        assert_eq!((a0, dy0, g0, gy0), (0.0, RISE, 1.0, 0.0));
        let ((a1, dy1), (g1, gy1)) = fade(1.0);
        assert_eq!((a1, dy1, g1, gy1), (1.0, 0.0, 0.0, -RISE));
        // The old line is gone halfway; the new one starts a quarter of the way in.
        assert_eq!(fade(LEAVE_UNTIL).1 .0, 0.0);
        assert_eq!(fade(COME_FROM).0 .0, 0.0);
        let ((a, _), (g, _)) = fade(0.4);
        assert!(a < 0.6 && g < 0.1, "they barely overlap: {a} in, {g} out");
        let mut prev = fade(0.0);
        for i in 1..=100 {
            let f = fade(i as f32 / 100.0);
            assert!(f.0 .0 >= prev.0 .0 && f.0 .1 <= prev.0 .1, "the new line only comes in");
            assert!(f.1 .0 <= prev.1 .0 && f.1 .1 <= prev.1 .1, "the old line only leaves");
            prev = f;
        }
    }
}
