//! The fill that runs along the sung line. Where a line has its words' times
//! it follows them ([`line`]); else how much is sung is a guess: it fills
//! evenly for about as long as singing those words would take.

use crate::geom::{palette, Color};
use crate::lrc::LyricLine;
use crate::timeline::LyricClock;

/// A view shows a line this much before its start.
pub const LYRIC_LEAD_S: f64 = 0.12;

/// A line's natural singing time: this much, plus a little for each letter.
const BASE_S: f64 = 0.9;
const LETTER_S: f64 = 0.16;
/// A Chinese, Japanese or Korean character is a syllable or more.
const CJK_S: f64 = 0.28;
/// The fill takes at least this long, however close the next line is.
const MIN_S: f64 = 0.6;
/// The fill is done a little before the next line starts.
const GAP_SHARE: f64 = 0.95;
/// How bright the sung colour is at least (on a dark island) and at most
/// (on a light one).
const FLOOR: f32 = 0.55;
const CEILING: f32 = 0.25;

fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF66..=0xFF9F | 0x20000..=0x3FFFF)
}

/// How long singing `text` would take at an easy pace (seconds). Spaces and
/// punctuation take no time.
fn natural_s(text: &str) -> f64 {
    let letters: f64 = text.chars().filter(|c| c.is_alphanumeric()).map(|c| if cjk(c) { CJK_S } else { LETTER_S }).sum();
    BASE_S + letters
}

/// How much of a line is sung at lyric time `t` (0..=1): it starts at
/// `start`, `next` is the next line's start (none for the last) and `text`
/// its words. It is full by the time a view moves to the next line,
/// [`LYRIC_LEAD_S`] early.
pub fn sung(t: f64, start: f64, next: Option<f64>, text: &str) -> f32 {
    let natural = natural_s(text);
    let span = next.map_or(natural, |n| natural.min((n - start) * GAP_SHARE).min(n - start - LYRIC_LEAD_S)).max(MIN_S);
    let share = (t - start) / span;
    if share.is_finite() {
        share.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
}

/// How much of a line is sung, and by what measure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sung {
    /// This share (0..=1) of its width: the guess.
    Width(f32),
    /// Its first characters, as timed: a fraction is into the next one.
    Letters(f32),
}

impl Default for Sung {
    fn default() -> Self {
        Sung::Width(0.0)
    }
}

/// How much of `line` is sung at lyric time `t`; `next` is the next line's
/// start (none for the last).
pub fn line(t: f64, line: &LyricLine, next: Option<f64>) -> Sung {
    match by_words(t, line, next) {
        Some(at) => Sung::Letters(at),
        None => Sung::Width(sung(t, line.time_s, next, line.text.trim())),
    }
}

/// A word sung last takes at least this long, plus its letters'.
const WORD_S: f64 = 0.2;
/// A word moved up before the next line keeps this long.
const WORD_MIN_S: f64 = 0.15;
/// Words moved up to make room for the last one stay this far apart: little,
/// for their own times are real.
const WORD_STEP_S: f64 = 0.05;

/// Where the fill stands among the line's characters, by its words' times:
/// inside a word it moves evenly from that word's start to the next one's.
/// The last word takes until the line's sung end or its own natural time,
/// whichever is later. All is filled when the view moves to the next line,
/// [`LYRIC_LEAD_S`] early: words starting too late for that are moved up, in
/// order. `None` without word times, or with one after the next line.
fn by_words(t: f64, line: &LyricLine, next: Option<f64>) -> Option<f32> {
    let words = &line.words;
    let n = words.len();
    if n == 0 || next.is_some_and(|next| words[n - 1].time_s > next) {
        return None;
    }
    let limit = next.map(|next| next - LYRIC_LEAD_S);
    // The latest each word may start, squeezed when the line is too short.
    let before_end = |k: usize| WORD_MIN_S + WORD_STEP_S * (n - 1 - k) as f64;
    // A line on screen for less than the lead still gets half its gap.
    let room = next.map(|next| (next - line.time_s).max(0.0)).map(|gap| (gap - LYRIC_LEAD_S).max(gap / 2.0));
    let squeeze = room.map_or(1.0, |room| (room / before_end(0)).min(1.0));
    let start = |k: usize| limit.map_or(words[k].time_s, |l| words[k].time_s.min(l - squeeze * before_end(k)));
    let mut k = words.partition_point(|w| w.time_s <= t);
    while k < n && start(k) <= t {
        k += 1;
    }
    if k == 0 {
        return Some(0.0);
    }
    let (word, from) = (words[k - 1], start(k - 1));
    let (to, end) = match words.get(k) {
        Some(after) => (after.at, start(k)),
        None => {
            let (mut len, mut natural) = (word.at, WORD_S);
            for c in line.text.chars().skip(word.at) {
                len += 1;
                if c.is_alphanumeric() {
                    natural += if cjk(c) { CJK_S } else { LETTER_S };
                }
            }
            let mut end = line.sung_end_s.unwrap_or(from).max(from + natural);
            if let (Some(next), Some(limit)) = (next, limit) {
                end = end.min(from + (next - from) * GAP_SHARE).min(limit);
            }
            (len, end)
        }
    };
    // Words on one time are sung at once: the later one is past `t` here.
    let share = ((t - from) / (end - from).max(1e-3)).clamp(0.0, 1.0);
    Some((word.at as f64 + to.saturating_sub(word.at) as f64 * share) as f32)
}

/// Keeps the fill from stepping back within a line when a player's report
/// lands a moment behind; a bigger step back is a seek and is followed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    last: Option<(u64, f64)>,
}

impl Hold {
    /// The time to fill line `line` to, the player saying `t`.
    pub fn at(&mut self, line: u64, t: f64) -> f64 {
        match self.last {
            Some((l, held)) if l == line && t < held && held - t < LyricClock::JUMP_S => held,
            _ => {
                self.last = Some((line, t));
                t
            }
        }
    }
}

/// Where the fill ends among pieces of these widths, read in order, when
/// `share` of them all is sung: the first piece not wholly sung and how much
/// of it is. `(len, 0.0)` once everything is.
pub fn split(widths: impl Iterator<Item = f32> + Clone, share: f32) -> (usize, f32) {
    let mut left = widths.clone().map(|w| w.max(0.0)).sum::<f32>() * share.clamp(0.0, 1.0);
    let mut n = 0;
    for w in widths {
        let w = w.max(0.0);
        if share < 1.0 && left < w {
            return (n, left);
        }
        left -= w;
        n += 1;
    }
    (n, 0.0)
}

/// The sung colour: the cover's, lightened until it reads on a dark island
/// (darkened on a light one), or the text's own without a cover colour.
pub fn colour(cover: Option<Color>, light: bool) -> Color {
    let Some(c) = cover else { return palette::TEXT };
    let l = c.luminance();
    let c = if light && l > CEILING {
        Color::lerp(c, Color::black(1.0), (l - CEILING) / l)
    } else if !light && l < FLOOR {
        Color::lerp(c, Color::white(1.0), (FLOOR - l) / (1.0 - l))
    } else {
        c
    };
    c.with_alpha(palette::TEXT.a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_fills_for_its_singing_time_or_the_gap() {
        // "la la": four letters, 0.9 + 4 * 0.16 = 1.54 s; a far next line.
        assert_eq!(sung(9.0, 10.0, Some(20.0), "la la"), 0.0);
        assert!((sung(10.77, 10.0, Some(20.0), "la la") - 0.5).abs() < 1e-3);
        assert_eq!(sung(11.54, 10.0, Some(20.0), "la la"), 1.0);
        // The next line is close: full when the view moves on to it.
        assert!((sung(10.44, 10.0, Some(11.0), "la la") - 0.5).abs() < 1e-3);
        assert_eq!(sung(10.881, 10.0, Some(11.0), "la la"), 1.0);
        // Never quicker than 0.6 s, even with two lines on one stamp.
        assert!((sung(10.3, 10.0, Some(10.2), "la la") - 0.5).abs() < 1e-3);
        assert!((sung(10.3, 10.0, Some(10.0), "la la") - 0.5).abs() < 1e-3);
        // The last line: its natural time.
        assert_eq!(sung(11.54, 10.0, None, "la la"), 1.0);
    }

    #[test]
    fn a_guessed_line_is_full_when_the_view_moves_on() {
        let text = "set the paper boats on the grey water";
        for gap in [0.8, 1.0, 1.5, 2.0, 2.3, 3.0, 8.0] {
            let at = sung(10.0 + gap - LYRIC_LEAD_S + 1e-9, 10.0, Some(10.0 + gap), text);
            assert_eq!(at, 1.0, "gap {gap}");
        }
    }

    #[test]
    fn a_line_shorter_than_the_lead_still_fills() {
        for gap in [0.03, 0.06, 0.12, 0.2] {
            for src in ["<00:10.000>boats", "<00:10.000>a <00:10.005>b <00:10.010>c <00:10.015>d"] {
                let l = crate::lrc::parse_lrc(&format!("[00:10.000]{src}\n")).lines.remove(0);
                assert!(!l.words.is_empty());
                let (next, len) = (10.0 + gap, l.text.chars().count() as f32);
                // On screen from the lead before it to the lead before the next.
                let (from, to) = (10.0 - LYRIC_LEAD_S, next - LYRIC_LEAD_S);
                let (mut prev, mut between) = (0.0, 0);
                for i in 0..=1000 {
                    let t = from + (to - from) * f64::from(i) / 1000.0;
                    let Sung::Letters(a) = line(t, &l, Some(next)) else { panic!("gap {gap}") };
                    assert!(a.is_finite() && a >= prev && a <= len, "gap {gap}, {t}: {a} after {prev}");
                    between += usize::from(a > 0.0 && a < len);
                    prev = a;
                }
                assert!(between > 0, "gap {gap}, {src}: nothing filled before the view moved");
                assert_eq!(line(to + 1e-9, &l, Some(next)), Sung::Letters(len), "gap {gap}");
            }
        }
        let l = crate::lrc::parse_lrc("[00:10.00]<00:10.00>boats\n").lines.remove(0);
        for t in [9.0, 9.88, 10.0, 11.0] {
            let Sung::Letters(a) = line(t, &l, Some(10.0)) else { panic!() };
            assert!(a.is_finite());
        }
    }

    #[test]
    fn cjk_characters_take_longer_and_punctuation_none() {
        assert!((natural_s("abc") - (0.9 + 0.48)).abs() < 1e-9);
        assert!((natural_s("紙の舟") - (0.9 + 0.84)).abs() < 1e-9);
        assert!((natural_s("배, 배!") - (0.9 + 0.56)).abs() < 1e-9);
        assert!((natural_s("… — !") - 0.9).abs() < 1e-9);
    }

    #[test]
    fn the_fill_only_grows_as_the_song_does() {
        let mut prev = 0.0;
        for i in 0..1000 {
            let s = sung(5.0 + f64::from(i) * 0.01, 6.0, Some(12.0), "Set it on the water");
            assert!((0.0..=1.0).contains(&s) && s >= prev);
            prev = s;
        }
        assert_eq!(prev, 1.0);
        assert_eq!(sung(f64::NAN, 1.0, None, "x"), 0.0);
        assert_eq!(sung(2.0, f64::INFINITY, None, "x"), 0.0);
    }

    #[test]
    fn the_fill_follows_the_words_where_they_are_timed() {
        let timed = crate::lrc::parse_lrc("[00:10.00]<00:10.00>Slow <00:14.00>the <00:14.40>boats <00:14.80>go\n");
        let l = &timed.lines[0];
        let at = |t| match line(t, l, Some(20.0)) {
            Sung::Letters(a) => a,
            other => panic!("{other:?}"),
        };
        assert_eq!(at(9.0), 0.0);
        // A held word fills slowly, a short one quickly.
        assert!((at(12.0) - 2.5).abs() < 1e-4);
        assert!((at(14.2) - 7.0).abs() < 1e-4);
        // The last word: its natural time (0.2 + 2 * 0.16), then all of it.
        assert!((at(14.8 + 0.26) - 16.0).abs() < 1e-3);
        assert_eq!(at(16.0), 17.0);
        // A sung end makes it longer; the next line cuts it short, and the
        // word is moved up to keep 0.15 s.
        let mut held = l.clone();
        held.sung_end_s = Some(18.8);
        assert_eq!(line(16.8, &held, Some(20.0)), Sung::Letters(16.0));
        assert_eq!(line(14.8 + 0.19, &held, Some(15.0)), Sung::Letters(17.0));
        assert_eq!(line(14.8 + 0.075, &held, Some(14.8)), Sung::Letters(17.0));
        assert_eq!(line(30.0, &held, None), Sung::Letters(17.0));
        // Without words: the guess.
        let plain = LyricLine::new(10.0, "la la");
        assert_eq!(line(10.77, &plain, Some(20.0)), Sung::Width(sung(10.77, 10.0, Some(20.0), "la la")));
        // It only grows.
        let mut prev = 0.0;
        for i in 0..900 {
            let a = at(9.5 + f64::from(i) * 0.01);
            assert!(a >= prev, "{a} after {prev}");
            prev = a;
        }
    }

    #[test]
    fn a_late_word_is_filled_before_the_view_moves_on() {
        let timed = |src| crate::lrc::parse_lrc(src).lines.remove(0);
        let l = timed("[00:10.00]<00:10.00>a <00:10.90>b\n");
        let at = |t| match line(t, &l, Some(11.0)) {
            Sung::Letters(a) => a,
            other => panic!("{other:?}"),
        };
        assert!(at(10.87) > 2.8 && at(10.87) < 3.0, "{}", at(10.87));
        assert_eq!(at(11.0 - LYRIC_LEAD_S), 3.0);
        // Quick words before it keep their own times but for a moment.
        let quick = timed("[00:10.00]<00:10.40>a <00:10.52>b <00:10.64>c <00:10.76>d\n");
        assert!((0..100).all(|i| {
            let t = 10.0 + f64::from(i) * 0.004;
            line(t, &quick, Some(11.0)) == line(t, &quick, None)
        }));
        // A word after the next line: the times are wrong.
        let late = timed("[00:10.00]<00:10.00>a <00:15.00>b\n");
        assert_eq!(line(10.5, &late, Some(11.0)), Sung::Width(sung(10.5, 10.0, Some(11.0), "a b")));
        // With room, the next line changes nothing.
        for i in 0..200 {
            let t = 9.9 + f64::from(i) * 0.01;
            assert_eq!(line(t, &l, Some(30.0)), line(t, &l, None), "{t}");
        }
    }

    #[test]
    fn the_fill_never_goes_back_in_a_crowded_line() {
        let src = format!("[00:10.00]{}\n", (0..40).map(|i| format!("<00:10.{:02}>w ", i * 2)).collect::<String>());
        let many = crate::lrc::parse_lrc(&src).lines.remove(0);
        assert_eq!(many.words.len(), 40);
        for next in [10.0, 10.1, 10.5, 11.0, 30.0] {
            let mut prev = 0.0;
            for i in 0..2000 {
                let t = 9.5 + f64::from(i) * 0.001;
                if let Sung::Letters(a) = line(t, &many, Some(next)) {
                    assert!(a >= prev, "next {next}, {t}: {a} after {prev}");
                    prev = a;
                }
            }
            // A next line the words run past leaves the guess.
            assert!(next < 10.78 || prev == many.text.chars().count() as f32, "next {next}: {prev}");
        }
        // The next line on the line's own start.
        let l = crate::lrc::parse_lrc("[00:10.00]<00:10.00>a <00:10.00>b\n").lines.remove(0);
        assert_eq!(line(9.0, &l, Some(10.0)), Sung::Letters(0.0));
        assert_eq!(line(10.0, &l, Some(10.0)), Sung::Letters(3.0));
    }

    #[test]
    fn a_small_step_back_holds_and_a_seek_is_followed() {
        let mut h = Hold::default();
        assert_eq!(h.at(1, 10.0), 10.0);
        assert_eq!(h.at(1, 9.6), 10.0);
        assert_eq!(h.at(1, 10.1), 10.1);
        assert_eq!(h.at(1, 8.0), 8.0);
        // Another line starts where it is.
        assert_eq!(h.at(2, 7.9), 7.9);
    }

    #[test]
    fn the_fill_runs_through_rows_in_order() {
        let rows = [100.0, 50.0];
        let at = |s| split(rows.iter().copied(), s);
        assert_eq!(at(0.0), (0, 0.0));
        assert_eq!(at(0.5), (0, 75.0));
        let (k, into) = at(0.8);
        assert!(k == 1 && (into - 20.0).abs() < 1e-3, "{k} {into}");
        assert_eq!(at(1.0), (2, 0.0));
        assert_eq!(split(std::iter::empty(), 0.5), (0, 0.0));
    }

    #[test]
    fn the_sung_colour_reads_on_the_island() {
        let dark = Color::rgba(0.1, 0.1, 0.5, 1.0);
        assert!(colour(Some(dark), false).luminance() >= FLOOR - 1e-3);
        let pale = Color::rgba(0.9, 0.9, 0.7, 1.0);
        assert!(colour(Some(pale), true).luminance() <= CEILING + 1e-3);
        assert_eq!(colour(None, false), palette::TEXT);
    }
}
