//! Aurora's ground: Classic's island, black at the top (so it meets the
//! bezel) and fading at the bottom into a deep colour: indigo, or while a song
//! is on the closed island a deep shade of its cover (Settings > Music and
//! lyrics > Cover's colour, eased in and out as the other themes' shade is);
//! an open page keeps the colour the closed island has.
//!
//! An open page keeps mostly black, the colour only along its last [`CALM`]
//! DIPs, so text and buttons keep their contrast. The two looks are
//! one function of the island's height, so a morph between closed and open
//! never jumps. Every stop is opaque (see `Canvas::fill_path_stops`).

use crate::gfx::{notch_segments, Canvas};
use poni_core::geom::{Color, Rect};

/// Without a song: the night's indigo.
pub const NIGHT: Color = Color::hex(0x26215C);
/// The cover's colour made deep: this share of each channel (a little less
/// blue, so a warm cover stays warm).
const SHADE: (f32, f32, f32) = (0.52, 0.48, 0.40);
/// The deepest colour is never brighter than this (relative luminance), so
/// white and dim words stay readable near the bottom over any cover.
const MAX_LUMINANCE: f32 = 0.10;
/// Black reaches this far down the closed island.
const BLACK_TO: f32 = 0.25;
/// Open, the colour shows only along this much at the bottom (DIPs)...
const CALM: f32 = 105.0;
/// ...and this much of its strength, so the bottom reads as the closed
/// island's colour (the shade's luminance cap keeps words readable).
const CALM_STRENGTH: f32 = 0.80;
/// The island is open from the first height to the second (the closed
/// island's cards stop under it, the smallest page is above it).
const OPENING: (f32, f32) = (150.0, 230.0);
/// Lower than this the colour has faded out (the make-way strip), by the second it's whole.
const STRIP: (f32, f32) = (8.0, 24.0);

fn smooth(a: f32, b: f32, v: f32) -> f32 {
    let t = ((v - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

/// WCAG's relative luminance.
pub fn relative_luminance(c: Color) -> f32 {
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// The deep shade of a cover's colour.
pub fn shade(cover: Color) -> Color {
    let c = Color::rgba(cover.r * SHADE.0, cover.g * SHADE.1, cover.b * SHADE.2, 1.0);
    let l = relative_luminance(c);
    if l <= MAX_LUMINANCE {
        return c;
    }
    let k = MAX_LUMINANCE / l;
    let cap = |v: f32| srgb(linear(v) * k).clamp(0.0, 1.0);
    Color::rgba(cap(c.r), cap(c.g), cap(c.b), 1.0)
}

/// The colour the island fades into: the night's indigo, or `tint`'s cover
/// shade by as much as it shows now (`App::tint`: the colour and 0..=1).
pub fn deep(tint: (Color, f32)) -> Color {
    let (cover, k) = tint;
    if k <= 0.0 {
        return NIGHT;
    }
    // (Exactly the shade once it shows whole: a lerp at 1 may miss by a hair.)
    if k >= 1.0 {
        return shade(cover);
    }
    Color::lerp(NIGHT, shade(cover), k)
}

/// The gradient down a body `h` tall: where each stop is (0 the top, 1 the
/// bottom) and its colour.
pub fn stops(h: f32, tint: (Color, f32)) -> [(f32, Color); 3] {
    let h = h.max(1.0);
    let open = smooth(OPENING.0, OPENING.1, h);
    let black_to = BLACK_TO * h + ((h - CALM).max(0.0) - BLACK_TO * h) * open;
    let strength = (1.0 + (CALM_STRENGTH - 1.0) * open) * smooth(STRIP.0, STRIP.1, h);
    let black = Color::black(1.0);
    let bottom = Color::lerp(black, deep(tint), strength);
    [(0.0, black), ((black_to / h).clamp(0.0, 0.99), black), (1.0, bottom)]
}

/// The colour `y` DIPs below the top of a body `h` tall (what pages fade
/// into).
pub fn color_at(h: f32, y: f32, tint: (Color, f32)) -> Color {
    let [_, (from, black), (_, bottom)] = stops(h, tint);
    let t = ((y / h.max(1.0) - from) / (1.0 - from)).clamp(0.0, 1.0);
    Color::lerp(black, bottom, t)
}

/// The island's body hanging from the top edge, with Classic's `border` round
/// its sides and bottom.
pub fn draw(c: &mut Canvas, body: Rect, radius: f32, shoulder: f32, tint: (Color, f32), border: Option<Color>) {
    let stops = stops(body.h, tint);
    c.fill_path_kept(&notch_segments(body, radius, shoulder), body.y, body.bottom(), &stops);
    if let Some(b) = border {
        c.notch_border(body, radius, shoulder, b);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast of white at `alpha` over `bg`.
    fn contrast(alpha: f32, bg: Color) -> f32 {
        let seen = Color::lerp(bg, Color::white(1.0), alpha);
        let (a, b) = (relative_luminance(seen), relative_luminance(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    const COVERS: [Color; 9] = [
        Color::hex(0xFFFFFF),
        Color::hex(0xFFFF00),
        Color::hex(0x000000),
        Color::hex(0x101010),
        Color::hex(0xFF0000),
        Color::hex(0x00FF00),
        Color::hex(0x0000FF),
        Color::hex(0xFF00FF),
        Color::hex(0x00FFFF),
    ];

    #[test]
    fn words_stay_readable_on_every_covers_shade() {
        for cover in COVERS {
            let bg = deep((cover, 1.0));
            assert!(relative_luminance(bg) <= MAX_LUMINANCE + 0.002, "{cover:?}: {bg:?}");
            // White, and dim text (palette::TEXT_DIM).
            assert!(contrast(1.0, bg) >= 6.9, "{cover:?}: {}", contrast(1.0, bg));
            assert!(contrast(0.62, bg) >= 3.6, "{cover:?}: {}", contrast(0.62, bg));
        }
    }

    #[test]
    fn the_shade_is_the_mockups_for_its_cover() {
        // design/theme-ideas/mockup.html: #D85A30 goes to #712B13.
        let c = shade(Color::hex(0xD85A30));
        let near = |a: f32, b: u32| (a * 255.0 - b as f32).abs() <= 3.0;
        assert!(near(c.r, 0x71) && near(c.g, 0x2B) && near(c.b, 0x13), "{c:?}");
    }

    #[test]
    fn without_a_song_it_is_indigo_and_eases_to_the_cover() {
        let cover = Color::hex(0xD85A30);
        assert_eq!(deep((cover, 0.0)), NIGHT);
        assert_eq!(deep((cover, 1.0)), shade(cover));
        assert_eq!(deep((cover, 0.5)), Color::lerp(NIGHT, shade(cover), 0.5));
    }

    #[test]
    fn closed_it_is_black_to_a_quarter_and_open_mostly_black() {
        let tint = (Color::hex(0xD85A30), 1.0);
        let [top, black, bottom] = stops(32.0, tint);
        assert_eq!((top.1, black.0, black.1, bottom.1), (Color::black(1.0), 0.25, Color::black(1.0), shade(tint.0)));
        // The open card: the last 105 DIPs, nearly at full strength.
        let [_, black, bottom] = stops(400.0, tint);
        assert!((black.0 * 400.0 - (400.0 - CALM)).abs() < 0.01);
        assert_eq!(bottom.1, Color::lerp(Color::black(1.0), shade(tint.0), CALM_STRENGTH));
        // The strip at the top edge is plain black.
        assert_eq!(stops(5.0, tint)[2].1, Color::black(1.0));
        // Every stop is opaque, and in order.
        for h in [1.0, 5.0, 30.0, 74.0, 132.0, 190.0, 229.0, 230.0, 500.0] {
            let s = stops(h, tint);
            assert!(s.iter().all(|(_, c)| c.a == 1.0), "{h}");
            assert!(s[0].0 <= s[1].0 && s[1].0 < s[2].0, "{h}: {s:?}");
        }
    }

    #[test]
    fn a_morph_never_jumps() {
        let tint = (Color::hex(0xFFFF00), 1.0);
        let at = |h: f32| {
            let [_, black, bottom] = stops(h, tint);
            (black.0 * h, bottom.1.r)
        };
        let mut last = at(5.0);
        let mut h = 5.0;
        while h < 500.0 {
            h += 1.0;
            let now = at(h);
            assert!((now.0 - last.0).abs() < 4.0, "black end at {h}: {} after {}", now.0, last.0);
            assert!((now.1 - last.1).abs() < 0.04, "colour at {h}: {} after {}", now.1, last.1);
            last = now;
        }
    }
}
