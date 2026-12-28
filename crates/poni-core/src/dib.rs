//! Device-independent bitmaps, as the clipboard carries pictures: a header
//! checked before anything reads the pixels, turned into a BMP file for the
//! image decoder, and the plain 24-bit one Hihu puts back on the clipboard.
//! The data comes from any app, so every field is checked.

/// The biggest picture taken in, in pixels and in raw bytes.
pub const MAX_PIXELS: u64 = 40_000_000;
pub const MAX_RAW_BYTES: usize = 200 * 1024 * 1024;

const FILE_HEADER: usize = 14;
const BI_RGB: u32 = 0;
const BI_BITFIELDS: u32 = 3;

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

/// The packed DIB (`CF_DIB`, `CF_DIBV5`) as a BMP file, or why not.
pub fn bmp_file(dib: &[u8]) -> Result<Vec<u8>, &'static str> {
    if dib.len() > MAX_RAW_BYTES {
        return Err("too big");
    }
    let size = u32_at(dib, 0).ok_or("no header")? as usize;
    if ![40, 52, 56, 108, 124].contains(&size) || dib.len() < size {
        return Err("unknown header");
    }
    let field = |at| u32_at(dib, at).ok_or("short header");
    let width = field(4)? as i32;
    let height = field(8)? as i32;
    let planes = u16_at(dib, 12).ok_or("short header")?;
    let bpp = u16_at(dib, 14).ok_or("short header")?;
    let compression = field(16)?;
    let used = field(32)? as usize;
    // Negative height: top-down rows.
    if width <= 0 || height == 0 || height == i32::MIN || planes != 1 {
        return Err("bad size");
    }
    let (w, h) = (width as u64, u64::from(height.unsigned_abs()));
    if w.saturating_mul(h) > MAX_PIXELS {
        return Err("too many pixels");
    }
    if ![1, 4, 8, 16, 24, 32].contains(&bpp) {
        return Err("bad depth");
    }
    match compression {
        BI_RGB => {}
        BI_BITFIELDS if bpp == 16 || bpp == 32 => {}
        _ => return Err("compressed"),
    }
    // The masks follow a 40-byte header; later headers hold them.
    let masks = if compression == BI_BITFIELDS && size == 40 { 12 } else { 0 };
    if compression == BI_BITFIELDS && (0..3).any(|i| u32_at(dib, 40 + 4 * i).is_none_or(|m| m == 0)) {
        return Err("bad masks");
    }
    let colours = match bpp {
        1 | 4 | 8 => {
            let most = 1usize << bpp;
            if used > most {
                return Err("bad palette");
            }
            if used == 0 { most } else { used }
        }
        _ if used <= 256 => used,
        _ => return Err("bad palette"),
    };
    let stride = (w * u64::from(bpp)).div_ceil(32) * 4;
    let pixels = stride.checked_mul(h).ok_or("too big")?;
    let mut offset = size + masks + colours * 4;
    let needed = |offset: usize| (offset as u64).saturating_add(pixels);
    // Windows' own CF_DIBV5 made from a CF_DIB repeats the three masks after
    // the header, though the header holds them already.
    if compression == BI_BITFIELDS && size >= 108 && needed(offset + 12) <= dib.len() as u64 && dib.get(offset..offset + 12) == dib.get(40..52) {
        offset += 12;
    }
    if needed(offset) > dib.len() as u64 {
        return Err("data shorter than claimed");
    }
    let mut out = Vec::with_capacity(FILE_HEADER + dib.len());
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((FILE_HEADER + dib.len()) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&((FILE_HEADER + offset) as u32).to_le_bytes());
    out.extend_from_slice(dib);
    Ok(out)
}

/// The length of the PNG at the front of `d`, up to its end chunk: global
/// memory may be longer than what was put in it. None when it isn't one.
pub fn png_len(d: &[u8]) -> Option<usize> {
    if d.get(..8)? != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut at = 8usize;
    loop {
        let len = u32::from_be_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize;
        let kind = d.get(at + 4..at + 8)?;
        // Length, type, data and checksum.
        at = at.checked_add(12)?.checked_add(len)?;
        if at > d.len() {
            return None;
        }
        if kind == b"IEND" {
            return Some(at);
        }
    }
}

/// A 24-bit bottom-up `CF_DIB` of straight BGRA pixels (top-down rows): the
/// form every program pastes. See-through pixels go over white, as this form
/// has no alpha (the PNG beside it keeps it).
pub fn from_bgra(w: u32, h: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w.checked_mul(h)?.checked_mul(4)? {
        return None;
    }
    let stride = (w * 3).div_ceil(4) * 4;
    let mut out = vec![0u8; 40 + stride.checked_mul(h)?];
    out[0..4].copy_from_slice(&40u32.to_le_bytes());
    out[4..8].copy_from_slice(&(w as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(h as i32).to_le_bytes());
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&24u16.to_le_bytes());
    out[20..24].copy_from_slice(&((stride * h) as u32).to_le_bytes());
    for y in 0..h {
        let src = &bgra[(h - 1 - y) * w * 4..][..w * 4];
        let row = &mut out[40 + y * stride..][..stride];
        for (px, to) in src.chunks_exact(4).zip(row.chunks_exact_mut(3)) {
            let a = u32::from(px[3]);
            for c in 0..3 {
                to[c] = ((u32::from(px[c]) * a + 255 * (255 - a) + 127) / 255) as u8;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(size: u32, w: i32, h: i32, bpp: u16, compression: u32, used: u32) -> Vec<u8> {
        let mut d = vec![0u8; size as usize];
        d[0..4].copy_from_slice(&size.to_le_bytes());
        d[4..8].copy_from_slice(&w.to_le_bytes());
        d[8..12].copy_from_slice(&h.to_le_bytes());
        d[12..14].copy_from_slice(&1u16.to_le_bytes());
        d[14..16].copy_from_slice(&bpp.to_le_bytes());
        d[16..20].copy_from_slice(&compression.to_le_bytes());
        d[32..36].copy_from_slice(&used.to_le_bytes());
        d
    }

    fn offset(bmp: &[u8]) -> usize {
        u32_at(bmp, 10).unwrap() as usize - FILE_HEADER
    }

    #[test]
    fn a_dib_becomes_a_bmp_file() {
        let mut d = header(40, 3, -2, 24, BI_RGB, 0);
        d.extend([7; 24]);
        let f = bmp_file(&d).unwrap();
        assert_eq!((&f[..2], f.len(), offset(&f)), (&b"BM"[..], 14 + d.len(), 40));
        // A palette, and the masks behind a short header, come before the pixels.
        let mut d = header(40, 4, 1, 8, BI_RGB, 2);
        d.extend([0; 8 + 4]);
        assert_eq!(offset(&bmp_file(&d).unwrap()), 48);
        let mut d = header(40, 1, 1, 32, BI_BITFIELDS, 0);
        d.extend([0xFF; 16]);
        assert_eq!(offset(&bmp_file(&d).unwrap()), 52);
    }

    #[test]
    fn repeated_masks_after_a_long_header_are_stepped_over() {
        let mut d = header(124, 1, 1, 32, BI_BITFIELDS, 0);
        let masks: Vec<u8> = [0x00FF_0000u32, 0xFF00, 0xFF].iter().flat_map(|m| m.to_le_bytes()).collect();
        d[40..52].copy_from_slice(&masks);
        d.extend([1, 2, 3, 4]);
        assert_eq!(offset(&bmp_file(&d).unwrap()), 124);
        d.truncate(124);
        d.extend(&masks);
        d.extend([1, 2, 3, 4]);
        assert_eq!(offset(&bmp_file(&d).unwrap()), 136);
    }

    #[test]
    fn hostile_headers_are_refused() {
        assert!(bmp_file(&[]).is_err());
        assert!(bmp_file(&[12, 0, 0, 0, 1, 0, 1, 0, 1, 0, 24, 0]).is_err(), "the old core header");
        assert!(bmp_file(&header(40, 0, 1, 24, 0, 0)).is_err());
        assert!(bmp_file(&header(40, -1, 1, 24, 0, 0)).is_err());
        assert!(bmp_file(&header(40, 1, i32::MIN, 24, 0, 0)).is_err());
        assert!(bmp_file(&header(40, i32::MAX, i32::MAX, 32, 0, 0)).is_err());
        assert!(bmp_file(&header(40, 10_000, 10_000, 32, 0, 0)).is_err(), "100 MP");
        assert!(bmp_file(&header(40, 4, 4, 7, 0, 0)).is_err());
        assert!(bmp_file(&header(40, 4, 4, 8, 1, 0)).is_err(), "RLE");
        assert!(bmp_file(&header(40, 4, 4, 24, BI_BITFIELDS, 0)).is_err());
        assert!(bmp_file(&header(40, 4, 4, 8, 0, 300)).is_err());
        assert!(bmp_file(&header(40, 4, 4, 32, 0, u32::MAX)).is_err());
        // Claims 4 x 4 pixels and has none.
        assert_eq!(bmp_file(&header(40, 4, 4, 32, 0, 0)), Err("data shorter than claimed"));
        // Zero masks.
        let mut d = header(40, 1, 1, 32, BI_BITFIELDS, 0);
        d.extend([0; 16]);
        assert!(bmp_file(&d).is_err());
    }

    #[test]
    fn a_png_ends_at_its_end_chunk() {
        let mut d = b"\x89PNG\r\n\x1a\n".to_vec();
        d.extend([0, 0, 0, 0]);
        d.extend(b"IEND");
        d.extend([1, 2, 3, 4]);
        let n = d.len();
        d.extend([0; 7]);
        assert_eq!(png_len(&d), Some(n));
        assert_eq!(png_len(&d[..n - 1]), None);
        assert_eq!(png_len(b"GIF89a"), None);
        let mut huge = d[..8].to_vec();
        huge.extend([0xFF; 4]);
        huge.extend(b"IDAT");
        assert_eq!(png_len(&huge), None);
    }

    #[test]
    fn the_clipboard_dib_is_24_bit_bottom_up_over_white() {
        // Top row: opaque blue, see-through black. Bottom row: red, half black.
        let px = [255, 0, 0, 255, 0, 0, 0, 0, 0, 0, 255, 255, 0, 0, 0, 128];
        let d = from_bgra(2, 2, &px).unwrap();
        assert_eq!(d.len(), 40 + 8 * 2);
        assert_eq!(&d[40..46], &[0, 0, 255, 127, 127, 127]);
        assert_eq!(&d[48..54], &[255, 0, 0, 255, 255, 255]);
        assert!(bmp_file(&d).is_ok());
        assert!(from_bgra(2, 2, &px[..8]).is_none());
        assert!(from_bgra(0, 2, &px).is_none());
    }
}
