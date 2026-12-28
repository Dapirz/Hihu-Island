//! The fill that runs along the sung line. Synced lyrics time each line, not
//! its words, so how much of a line is sung is a guess: it fills evenly for
//! about as long as singing those words would take.

use crate::geom::{palette, Color};
use crate::timeline::LyricClock;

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
/// its words.
pub fn sung(t: f64, start: f64, next: Option<f64>, text: &str) -> f32 {
    let natural = natural_s(text);
    let span = next.map_or(natural, |n| natural.min((n - start) * GAP_SHARE)).max(MIN_S);
    let share = (t - start) / span;
    if share.is_finite() {
        share.clamp(0.0, 1.0) as f32
    } else {
        0.0
    }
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
        // The next line is close: full a little before it.
        assert!((sung(10.475, 10.0, Some(11.0), "la la") - 0.5).abs() < 1e-3);
        assert_eq!(sung(10.95, 10.0, Some(11.0), "la la"), 1.0);
        // Never quicker than 0.6 s, even with two lines on one stamp.
        assert!((sung(10.3, 10.0, Some(10.2), "la la") - 0.5).abs() < 1e-3);
        assert!((sung(10.3, 10.0, Some(10.0), "la la") - 0.5).abs() < 1e-3);
        // The last line: its natural time.
        assert_eq!(sung(11.54, 10.0, None, "la la"), 1.0);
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
