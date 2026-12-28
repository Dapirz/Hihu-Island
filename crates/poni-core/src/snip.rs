//! The screen tools' arithmetic: the picked colour's words, the dragged box,
//! where the magnifier goes, how a small crop is made readable for Windows'
//! text reader and how its words are put back together.

use crate::settings::ColourFormat;

/// The smallest box (px, both sides) that is read; a click isn't one.
pub const MIN_BOX: i32 = 8;
/// Room of the crop's own colour round it, in read pixels.
pub const OCR_PAD: u32 = 16;

/// A box in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Box4 {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// The box two corners span, cut to a `w` x `h` picture; None when it is
/// too small to hold text.
pub fn drag_box(a: (i32, i32), b: (i32, i32), w: i32, h: i32) -> Option<Box4> {
    let (x0, x1) = (a.0.min(b.0).clamp(0, w), a.0.max(b.0).clamp(0, w));
    let (y0, y1) = (a.1.min(b.1).clamp(0, h), a.1.max(b.1).clamp(0, h));
    (x1 - x0 >= MIN_BOX && y1 - y0 >= MIN_BOX).then_some(Box4 { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
}

/// Where a `size` panel goes beside the pointer: right and below, flipped to
/// the other side where that would leave the monitor `mon`.
pub fn beside(pointer: (i32, i32), size: (i32, i32), mon: Box4, gap: i32) -> (i32, i32) {
    let flip = |p: i32, len: i32, start: i32, span: i32| {
        let after = p + gap;
        let at = if after + len <= start + span { after } else { p - gap - len };
        at.clamp(start, (start + span - len).max(start))
    };
    (flip(pointer.0, size.0, mon.x, mon.w), flip(pointer.1, size.1, mon.y, mon.h))
}

/// The picked colour as text in `format`.
pub fn colour_text([r, g, b]: [u8; 3], format: ColourFormat) -> String {
    match format {
        ColourFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        ColourFormat::Rgb => format!("rgb({r}, {g}, {b})"),
        ColourFormat::Hsl => {
            let (h, s, l) = hsl([r, g, b]);
            format!("hsl({h}, {s}%, {l}%)")
        }
    }
}

/// Whole degrees, and whole percent of saturation and lightness.
fn hsl([r, g, b]: [u8; 3]) -> (u32, u32, u32) {
    let [r, g, b] = [r, g, b].map(|c| f64::from(c) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (d, l) = (max - min, (max + min) / 2.0);
    if d == 0.0 {
        return (0, 0, (l * 100.0).round() as u32);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).round() as u32 % 360, (s * 100.0).round() as u32, (l * 100.0).round() as u32)
}

/// How much a `w` x `h` crop is scaled before reading: small print is read
/// badly, so up to 3 times, within the reader's `max` side (padding included).
pub fn ocr_scale(w: u32, h: u32, max: u32) -> f64 {
    let want: f64 = if w.max(h) <= 600 { 3.0 } else { 2.0 };
    let room = f64::from(max.saturating_sub(2 * OCR_PAD).max(1));
    want.min(room / f64::from(w.max(h).max(1)))
}

/// `crop` of a top-down BGRA picture `stride` pixels wide, scaled and framed
/// in its own edge colour: (pixels, width, height). None when the crop
/// doesn't fit the picture.
pub fn ocr_picture(pixels: &[u8], stride: u32, crop: Box4, max: u32) -> Option<(Vec<u8>, u32, u32)> {
    let (x, y, w, h) = (u32::try_from(crop.x).ok()?, u32::try_from(crop.y).ok()?, u32::try_from(crop.w).ok()?, u32::try_from(crop.h).ok()?);
    if w == 0 || h == 0 || x.checked_add(w)? > stride || (u64::from(y) + u64::from(h)) * u64::from(stride) * 4 > pixels.len() as u64 {
        return None;
    }
    let at = |px: u32, py: u32| {
        let i = ((y + py) as usize * stride as usize + (x + px) as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let mut sum = [0u64; 3];
    let mut count = 0u64;
    let edge = (0..w).flat_map(|i| [(i, 0), (i, h - 1)]).chain((0..h).flat_map(|j| [(0, j), (w - 1, j)]));
    for (px, py) in edge {
        for (s, c) in sum.iter_mut().zip(at(px, py)) {
            *s += u64::from(c);
        }
        count += 1;
    }
    let ground = sum.map(|s| (s / count.max(1)) as u8);

    let scale = ocr_scale(w, h, max);
    let (sw, sh) = (((f64::from(w) * scale).round() as u32).max(1), ((f64::from(h) * scale).round() as u32).max(1));
    let (ow, oh) = (sw + 2 * OCR_PAD, sh + 2 * OCR_PAD);
    let mut out = [ground[0], ground[1], ground[2], 255].repeat(ow as usize * oh as usize);
    // Bilinear, pixel centres on pixel centres.
    let sample = |i: u32, n: u32| {
        let f = ((f64::from(i) + 0.5) / scale - 0.5).clamp(0.0, f64::from(n - 1));
        let a = f as u32;
        (a, (a + 1).min(n - 1), ((f - f64::from(a)) * 256.0) as u32)
    };
    let columns: Vec<(u32, u32, u32)> = (0..sw).map(|i| sample(i, w)).collect();
    for j in 0..sh {
        let (y0, y1, fy) = sample(j, h);
        let row = ((j + OCR_PAD) * ow + OCR_PAD) as usize * 4;
        for (i, &(x0, x1, fx)) in columns.iter().enumerate() {
            let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
            for k in 0..3 {
                let top = u32::from(a[k]) * (256 - fx) + u32::from(b[k]) * fx;
                let bottom = u32::from(c[k]) * (256 - fx) + u32::from(d[k]) * fx;
                out[row + i * 4 + k] = ((top * (256 - fy) + bottom * fy) >> 16) as u8;
            }
        }
    }
    Some((out, ow, oh))
}

/// Whether a reader of this language tag writes words without spaces.
pub fn spaceless(tag: &str) -> bool {
    matches!(tag.split('-').next(), Some("ja" | "zh"))
}

/// Chinese characters, kana and the full-width forms.
fn cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// One line from its words: spaces between them, except, for a `spaceless`
/// reader, where either side is Chinese or Japanese writing.
pub fn join_words<'a>(words: impl IntoIterator<Item = &'a str>, spaceless: bool) -> String {
    let mut out = String::new();
    for word in words.into_iter().filter(|w| !w.is_empty()) {
        let tight = spaceless && (out.chars().next_back().is_some_and(cjk) || word.chars().next().is_some_and(cjk));
        if !out.is_empty() && !tight {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// The first words of what was read, on one line, for the pop-up.
pub fn preview(text: &str) -> String {
    const CHARS: usize = 60;
    let mut words = text.split_whitespace();
    let mut out = String::new();
    for word in words.by_ref() {
        if !out.is_empty() {
            out.push(' ');
        }
        // One past the room, so a cut word is noticed.
        out.extend(word.chars().take(CHARS + 1));
        if out.chars().count() >= CHARS {
            break;
        }
    }
    if out.chars().count() > CHARS || words.next().is_some() {
        out = out.chars().take(CHARS).collect::<String>().trim_end().to_string();
        out.push('\u{2026}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_in_each_format() {
        let blue = [0x1F, 0x6F, 0xEB];
        assert_eq!(colour_text(blue, ColourFormat::Hex), "#1F6FEB");
        assert_eq!(colour_text(blue, ColourFormat::Rgb), "rgb(31, 111, 235)");
        assert_eq!(colour_text(blue, ColourFormat::Hsl), "hsl(216, 84%, 52%)");
        assert_eq!(colour_text([0, 0, 0], ColourFormat::Hsl), "hsl(0, 0%, 0%)");
        assert_eq!(colour_text([255, 255, 255], ColourFormat::Hsl), "hsl(0, 0%, 100%)");
        assert_eq!(colour_text([255, 0, 0], ColourFormat::Hsl), "hsl(0, 100%, 50%)");
        // Just short of a full turn is red again, not 360.
        assert_eq!(colour_text([255, 0, 1], ColourFormat::Hsl), "hsl(0, 100%, 50%)");
    }

    #[test]
    fn the_dragged_box_in_any_direction_and_never_a_click() {
        let want = Some(Box4 { x: 10, y: 20, w: 30, h: 40 });
        assert_eq!(drag_box((10, 20), (40, 60), 100, 100), want);
        assert_eq!(drag_box((40, 60), (10, 20), 100, 100), want);
        assert_eq!(drag_box((-50, -50), (500, 500), 100, 90), Some(Box4 { x: 0, y: 0, w: 100, h: 90 }));
        assert_eq!(drag_box((10, 10), (17, 60), 100, 100), None);
        assert_eq!(drag_box((10, 10), (10, 10), 100, 100), None);
    }

    #[test]
    fn the_magnifier_flips_at_the_edges_of_its_monitor() {
        // A monitor left of the main one.
        let mon = Box4 { x: -1920, y: 0, w: 1920, h: 1080 };
        assert_eq!(beside((-1000, 500), (110, 140), mon, 20), (-980, 520));
        assert_eq!(beside((-10, 1070), (110, 140), mon, 20), (-140, 910));
    }

    #[test]
    fn a_small_crop_is_scaled_and_framed_in_its_own_colour() {
        assert_eq!(ocr_scale(100, 20, 2600), 3.0);
        assert_eq!(ocr_scale(700, 20, 2600), 2.0);
        assert!((ocr_scale(5000, 100, 2600) - (2600.0 - 32.0) / 5000.0).abs() < 1e-9);
        // 4 x 2 grey pixels, one row of them inside a wider picture.
        let mut px = vec![0u8; 8 * 4 * 4];
        for p in px.chunks_exact_mut(4) {
            p.copy_from_slice(&[40, 50, 60, 0]);
        }
        let (out, w, h) = ocr_picture(&px, 8, Box4 { x: 2, y: 1, w: 4, h: 2 }, 2600).unwrap();
        assert_eq!((w, h), (12 + 32, 6 + 32));
        assert!(out.chunks_exact(4).all(|p| p == [40, 50, 60, 255]));
        assert_eq!(ocr_picture(&px, 8, Box4 { x: 6, y: 0, w: 4, h: 2 }, 2600), None);
        assert_eq!(ocr_picture(&px, 8, Box4 { x: 0, y: 3, w: 4, h: 2 }, 2600), None);
        assert_eq!(ocr_picture(&px, 8, Box4 { x: -1, y: 0, w: 4, h: 2 }, 2600), None);
    }

    #[test]
    fn words_join_with_spaces_but_not_between_chinese_or_japanese() {
        assert_eq!(join_words(["Hello", "there"], false), "Hello there");
        assert_eq!(join_words(["\u{65e5}", "\u{672c}", "\u{3067}"], true), "\u{65e5}\u{672c}\u{3067}");
        assert_eq!(join_words(["Windows", "11", "\u{3067}", "OK"], true), "Windows 11\u{3067}OK");
        // Korean writes spaces.
        assert_eq!(join_words(["\u{c548}", "\u{b155}"], false), "\u{c548} \u{b155}");
        assert!(spaceless("ja") && spaceless("zh-Hans-CN") && !spaceless("ko") && !spaceless("en-US"));
    }

    #[test]
    fn the_preview_is_the_first_words_on_one_line() {
        assert_eq!(preview("Hello\r\nthere"), "Hello there");
        let long = preview(&"word ".repeat(40));
        assert!(long.ends_with('\u{2026}') && long.chars().count() <= 61, "{long}");
        assert_eq!(preview(&"x".repeat(200)).chars().count(), 61);
        assert_eq!(preview(""), "");
    }
}
