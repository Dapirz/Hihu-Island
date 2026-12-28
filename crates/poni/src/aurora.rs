//! Aurora's ground: Classic's island, black at the top (so it meets the
//! bezel) and fading at the bottom into a deep colour: the base picked in
//! Settings > Island > Aurora's colour (indigo, another preset, a custom one,
//! or one of the day's), or while a song is on the closed island a deep shade
//! of its cover (Settings > Music and lyrics > Cover's colour, eased in and
//! out as the other themes' shade is); an open page keeps the colour the
//! closed island has.
//!
//! An open page keeps mostly black, the colour only along its last [`CALM`]
//! DIPs, so text and buttons keep their contrast. The two looks are
//! one function of the island's height, so a morph between closed and open
//! never jumps. Every stop is opaque (see `Canvas::fill_path_stops`).

use crate::gfx::{notch_segments, Canvas};
use poni_core::datetime::{days_from_civil, LocalDateTime};
use poni_core::geom::{Color, Rect};
use poni_core::settings::{AuroraColour, Settings};

/// The first preset: the night's indigo.
pub const NIGHT: Color = Color::hex(0x26215C);
const TEAL: Color = Color::hex(0x0A433F);
const MAGENTA: Color = Color::hex(0x4F1A55);
const MAROON: Color = Color::hex(0x5A1A22);
const OCEAN: Color = Color::hex(0x0F3D66);
/// A base colour is never brighter than this: stricter than a cover's shade,
/// because it stays all day, under coloured words too (accent blue, orange,
/// red), not only white.
pub const BASE_MAX_LUMINANCE: f32 = 0.045;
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

/// The colour at `hue` (degrees), `vivid` (0..=100) and `depth` (20..=100).
/// Its brightness is set so that its luminance is `depth` % of
/// [`BASE_MAX_LUMINANCE`], whatever the hue: every one reads the same. Only
/// the brightness (HSV's value) is turned down, so the hue and how vivid it
/// is stay as picked.
pub fn custom(hue: u32, vivid: u32, depth: u32) -> Color {
    let h = (hue % 360) as f32 / 60.0;
    let s = vivid.min(100) as f32 / 100.0;
    let channel = |n: f32| {
        let k = (n + h) % 6.0;
        1.0 - s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let full = (channel(5.0), channel(3.0), channel(1.0));
    let at = |v: f32| Color::rgba(full.0 * v, full.1 * v, full.2 * v, 1.0);
    let want = BASE_MAX_LUMINANCE * depth.clamp(20, 100) as f32 / 100.0;
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..20 {
        let mid = (lo + hi) / 2.0;
        if relative_luminance(at(mid)) <= want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(lo)
}

/// The day's colour (`day`: the local date, in days from 1970). Nothing is
/// stored: the hue steps by the golden angle from day to day, so neighbours
/// are far apart, with a little jitter; how vivid and deep it is varies too.
pub fn daily(day: i64) -> Color {
    // A small integer hash of the date (splitmix64).
    let mut x = (day as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    // At most 8 either way: more would let two days of a week come too close.
    let jitter = (x % 17) as f64 - 8.0;
    let hue = (day as f64 * 137.508 + jitter).rem_euclid(360.0).round() as u32;
    custom(hue, 65 + ((x >> 8) % 36) as u32, 70 + ((x >> 16) % 31) as u32)
}

/// A preset's colour (none for Custom, which is made from its settings).
pub fn preset(colour: AuroraColour) -> Option<Color> {
    match colour {
        AuroraColour::Indigo => Some(NIGHT),
        AuroraColour::Teal => Some(TEAL),
        AuroraColour::Magenta => Some(MAGENTA),
        AuroraColour::Maroon => Some(MAROON),
        AuroraColour::Ocean => Some(OCEAN),
        AuroraColour::Custom => None,
    }
}

/// The colour without a song, as the settings have it on `today`.
pub fn base(s: &Settings, today: &LocalDateTime) -> Color {
    if s.aurora_daily {
        return daily(days_from_civil(today.year, today.month, today.day));
    }
    preset(s.aurora_colour).unwrap_or_else(|| custom(s.aurora_hue, s.aurora_vivid, s.aurora_depth))
}

/// The colour the island fades into: `base`, or `tint`'s cover shade by as
/// much as it shows now (`App::tint`: the colour and 0..=1).
pub fn deep(base: Color, tint: (Color, f32)) -> Color {
    let (cover, k) = tint;
    if k <= 0.0 {
        return base;
    }
    // (Exactly the shade once it shows whole: a lerp at 1 may miss by a hair.)
    if k >= 1.0 {
        return shade(cover);
    }
    Color::lerp(base, shade(cover), k)
}

/// The gradient down a body `h` tall: where each stop is (0 the top, 1 the
/// bottom) and its colour.
pub fn stops(h: f32, base: Color, tint: (Color, f32)) -> [(f32, Color); 3] {
    let h = h.max(1.0);
    let open = smooth(OPENING.0, OPENING.1, h);
    let black_to = BLACK_TO * h + ((h - CALM).max(0.0) - BLACK_TO * h) * open;
    let strength = (1.0 + (CALM_STRENGTH - 1.0) * open) * smooth(STRIP.0, STRIP.1, h);
    let black = Color::black(1.0);
    let bottom = Color::lerp(black, deep(base, tint), strength);
    [(0.0, black), ((black_to / h).clamp(0.0, 0.99), black), (1.0, bottom)]
}

/// The colour `y` DIPs below the top of a body `h` tall (what pages fade
/// into).
pub fn color_at(h: f32, y: f32, base: Color, tint: (Color, f32)) -> Color {
    let [_, (from, black), (_, bottom)] = stops(h, base, tint);
    let t = ((y / h.max(1.0) - from) / (1.0 - from)).clamp(0.0, 1.0);
    Color::lerp(black, bottom, t)
}

/// The island's body hanging from the top edge, with Classic's `border` round
/// its sides and bottom.
pub fn draw(c: &mut Canvas, body: Rect, radius: f32, shoulder: f32, base: Color, tint: (Color, f32), border: Option<Color>) {
    let stops = stops(body.h, base, tint);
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
            let bg = deep(NIGHT, (cover, 1.0));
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
        for base in [NIGHT, custom(330, 80, 80)] {
            assert_eq!(deep(base, (cover, 0.0)), base);
            assert_eq!(deep(base, (cover, 1.0)), shade(cover));
            assert_eq!(deep(base, (cover, 0.5)), Color::lerp(base, shade(cover), 0.5));
            // And back: the song gone, the base again.
            assert_eq!(stops(32.0, base, (cover, 0.0))[2].1, base);
        }
    }

    /// (white, dim white, accent blue) over `bg`, and its luminance checked.
    fn readable(bg: Color) -> (f32, f32, f32) {
        let l = relative_luminance(bg);
        assert!(l <= BASE_MAX_LUMINANCE + 0.002, "{bg:?}: {l}");
        let blue = (relative_luminance(Color::hex(0x0A84FF)) + 0.05) / (l + 0.05);
        let got = (contrast(1.0, bg), contrast(0.62, bg), blue);
        assert!(got.0 >= 9.0 && got.1 >= 4.5 && got.2 >= 2.9, "{bg:?}: {got:?}");
        got
    }

    /// HSV's hue in degrees.
    fn hue_of(c: Color) -> f32 {
        let (max, min) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
        let d = max - min;
        let h = if d <= 0.0 {
            0.0
        } else if max == c.r {
            (c.g - c.b) / d
        } else if max == c.g {
            (c.b - c.r) / d + 2.0
        } else {
            (c.r - c.g) / d + 4.0
        };
        (h * 60.0).rem_euclid(360.0)
    }

    /// The degrees between two hues, the short way round.
    fn apart(a: f32, b: f32) -> f32 {
        ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs()
    }

    #[test]
    fn words_stay_readable_on_every_base_colour() {
        let mut least = (f32::MAX, f32::MAX, f32::MAX);
        let mut note = |got: (f32, f32, f32)| least = (least.0.min(got.0), least.1.min(got.1), least.2.min(got.2));
        for colour in AuroraColour::ALL {
            if let Some(c) = preset(colour) {
                note(readable(c));
            }
        }
        for hue in 0..360 {
            for vivid in [0, 50, 100] {
                for depth in [20, 60, 100] {
                    let c = custom(hue, vivid, depth);
                    note(readable(c));
                    let want = BASE_MAX_LUMINANCE * depth as f32 / 100.0;
                    assert!((relative_luminance(c) - want).abs() < 0.0005, "{hue} {vivid} {depth}");
                    if vivid >= 50 && depth >= 60 {
                        assert!(apart(hue_of(c), hue as f32) <= 3.0, "{hue} {vivid} {depth}: {}", hue_of(c));
                    }
                }
            }
        }
        println!("least contrast: white {:.2}, dim {:.2}, blue {:.2}", least.0, least.1, least.2);
    }

    #[test]
    fn the_days_colour_keeps_all_day_and_differs_from_its_neighbours() {
        let start = days_from_civil(2026, 12, 28);
        let s = Settings { aurora_daily: true, aurora_colour: AuroraColour::Teal, ..Settings::default() };
        let at = |hour| LocalDateTime { year: 2026, month: 12, day: 28, hour, minute: 0, second: 0 };
        assert_eq!(base(&s, &at(0)), base(&s, &at(23)));
        assert_eq!(base(&s, &at(9)), daily(start));
        // Off again, the earlier pick is back.
        assert_eq!(base(&Settings { aurora_daily: false, ..s }, &at(9)), TEAL);
        let hues: Vec<f32> = (0..800).map(|d| hue_of(daily(start + d))).collect();
        let (mut next, mut week) = (f32::MAX, f32::MAX);
        for i in 0..hues.len() {
            readable(daily(start + i as i64));
            if i > 0 {
                next = next.min(apart(hues[i], hues[i - 1]));
            }
            for j in i.saturating_sub(6)..i {
                week = week.min(apart(hues[i], hues[j]));
            }
        }
        println!("least hue step: next day {next:.1}, within a week {week:.1}");
        assert!(next >= 90.0, "{next}");
        assert!(week >= 15.0, "{week}");
    }

    #[test]
    fn closed_it_is_black_to_a_quarter_and_open_mostly_black() {
        let tint = (Color::hex(0xD85A30), 1.0);
        let [top, black, bottom] = stops(32.0, NIGHT, tint);
        assert_eq!((top.1, black.0, black.1, bottom.1), (Color::black(1.0), 0.25, Color::black(1.0), shade(tint.0)));
        // The open card: the last 105 DIPs, nearly at full strength.
        let [_, black, bottom] = stops(400.0, NIGHT, tint);
        assert!((black.0 * 400.0 - (400.0 - CALM)).abs() < 0.01);
        assert_eq!(bottom.1, Color::lerp(Color::black(1.0), shade(tint.0), CALM_STRENGTH));
        // The strip at the top edge is plain black.
        assert_eq!(stops(5.0, NIGHT, tint)[2].1, Color::black(1.0));
        // Every stop is opaque, and in order.
        for h in [1.0, 5.0, 30.0, 74.0, 132.0, 190.0, 229.0, 230.0, 500.0] {
            let s = stops(h, NIGHT, tint);
            assert!(s.iter().all(|(_, c)| c.a == 1.0), "{h}");
            assert!(s[0].0 <= s[1].0 && s[1].0 < s[2].0, "{h}: {s:?}");
        }
    }

    #[test]
    fn a_morph_never_jumps() {
        // Under a song's shade, and on a custom base alone.
        for (base, k) in [(NIGHT, 1.0), (custom(330, 100, 100), 0.0)] {
            let tint = (Color::hex(0xFFFF00), k);
            // The red as a share of the whole colour's, so a brighter base
            // is held to the same measure.
            let full = deep(base, tint).r;
            let at = |h: f32| {
                let [_, black, bottom] = stops(h, base, tint);
                (black.0 * h, bottom.1.r / full)
            };
            let mut last = at(5.0);
            let mut h = 5.0;
            while h < 500.0 {
                h += 1.0;
                let now = at(h);
                assert!((now.0 - last.0).abs() < 4.0, "black end at {h}: {} after {}", now.0, last.0);
                assert!((now.1 - last.1).abs() < 0.1, "colour at {h}: {} after {}", now.1, last.1);
                last = now;
            }
        }
    }
}
