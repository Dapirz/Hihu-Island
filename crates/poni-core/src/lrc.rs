//! LRC (timed lyrics) parsing and lookup.
//!
//! Supports `[mm:ss.xx]`, `[mm:ss.xxx]`, `[mm:ss:xx]`, `[mm:ss]`, several
//! timestamps on one line and `[offset:±ms]`, and ignores metadata tags
//! (`[ar:…]`, `[ti:…]`, …). Enhanced word timings (`<mm:ss.xx>`) are taken
//! out of the text and kept beside it (`LyricLine::words`); [`to_lrc`] writes
//! them back.

use std::fmt::Write;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricLine {
    pub time_s: f64,
    pub text: String,
    /// When each word is sung, in order; empty when unknown.
    pub words: Vec<Word>,
    /// When the line's singing ends, when known (only beside `words`).
    pub sung_end_s: Option<f64>,
}

/// One word's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word {
    /// The word's first character, counted in `char`s of the line's text.
    pub at: usize,
    pub time_s: f64,
}

impl LyricLine {
    /// A line with no word timings.
    pub fn new(time_s: f64, text: impl Into<String>) -> Self {
        Self { time_s, text: text.into(), ..Default::default() }
    }

    /// Take `words` as this line's, when they make sense for it: the first
    /// near the line's start, times never going back, places going forward
    /// and inside the text. Otherwise the line is left as it was. `end`: when
    /// the singing ends; one before the last word is dropped.
    pub fn set_words(&mut self, words: Vec<Word>, end: Option<f64>) -> bool {
        let len = self.text.chars().count();
        let Some(first) = words.first() else { return false };
        let ordered = words.windows(2).all(|w| w[1].at > w[0].at && w[1].time_s >= w[0].time_s);
        let inside = words.iter().all(|w| w.at < len && w.time_s.is_finite());
        if !(ordered && inside && (first.time_s - self.time_s).abs() <= FIRST_WORD_S) {
            return false;
        }
        let last = words[words.len() - 1].time_s;
        self.sung_end_s = end.filter(|e| e.is_finite() && *e >= last);
        self.words = words;
        true
    }
}

/// How far a line's first word may start from the line itself.
const FIRST_WORD_S: f64 = 1.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// `true` when lines carry real timestamps.
    pub synced: bool,
}

impl Lyrics {
    /// Unsynced lyrics from plain text (one line per row, all at t=0).
    pub fn plain(text: &str) -> Lyrics {
        let lines = text
            .lines()
            .map(|l| LyricLine::new(0.0, l.trim()))
            .collect();
        Lyrics { lines, synced: false }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|l| l.text.trim().is_empty())
    }

    /// Number of lines with text (blank stanza breaks don't count).
    pub fn text_lines(&self) -> usize {
        self.lines.iter().filter(|l| !l.text.trim().is_empty()).count()
    }

    /// Forget the words of a line whose last one starts after the next line
    /// does: such times are wrong, and counting them would keep good ones out.
    pub(crate) fn drop_late_words(&mut self) {
        for i in 1..self.lines.len() {
            // A hair of slack: times moved by sums may miss by an ulp.
            let next = self.lines[i].time_s + 1e-7;
            let line = &mut self.lines[i - 1];
            if line.words.last().is_some_and(|w| w.time_s > next) {
                line.words.clear();
                line.sung_end_s = None;
            }
        }
    }

    /// At least half the lines with text have their words' times.
    pub fn has_words(&self) -> bool {
        let lines = self.text_lines();
        lines > 0 && self.lines.iter().filter(|l| !l.words.is_empty()).count() * 2 >= lines
    }

    /// Index of the line active at `t` seconds: the last line whose time is
    /// `<= t`. `None` before the first line or for unsynced lyrics.
    pub fn line_index_at(&self, t: f64) -> Option<usize> {
        if !self.synced || self.lines.is_empty() {
            return None;
        }
        // partition_point: first index whose time > t
        let idx = self.lines.partition_point(|l| l.time_s <= t);
        if idx == 0 {
            None
        } else {
            Some(idx - 1)
        }
    }

    /// Progress 0..=1 through line `i` at time `t` (used for smooth scrolling).
    pub fn line_progress(&self, i: usize, t: f64) -> f32 {
        let Some(line) = self.lines.get(i) else { return 0.0 };
        let next = self.lines.get(i + 1).map(|l| l.time_s).unwrap_or(line.time_s + 4.0);
        let span = (next - line.time_s).max(0.05);
        ((t - line.time_s) / span).clamp(0.0, 1.0) as f32
    }
}

/// What one LRC document may hold, however it was written: a song has a
/// few hundred lines, a line a few repeats and a sentence. More is a broken
/// or hostile reply (a line with half a million stamps, each copying its
/// text, asked for terabytes); past these the rest is dropped.
const MAX_LINES: usize = 5_000;
const MAX_STAMPS_PER_LINE: usize = 32;
const MAX_TEXT_CHARS: usize = 500;
/// Word stamps in a line: one a character and the end.
const MAX_MARKS: usize = MAX_TEXT_CHARS + 1;
/// The `[offset:]` tag, in milliseconds, at most this far either way.
const MAX_OFFSET_MS: f64 = 600_000.0;
/// A stamp past this many minutes isn't in any song.
const MAX_MINUTES: u32 = 600;

/// Parse LRC text. Lines without timestamps are ignored when at least one
/// timestamped line exists; otherwise the text is treated as plain lyrics.
pub fn parse_lrc(src: &str) -> Lyrics {
    let mut offset_ms: f64 = 0.0;
    let mut out: Vec<LyricLine> = Vec::new();
    let mut plain_rows: Vec<String> = Vec::new();

    for raw in src.lines() {
        let mut rest = raw.trim_start_matches('\u{feff}').trim();
        let mut stamps: Vec<f64> = Vec::new();
        let mut is_tag = false;
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let inner = &stripped[..end];
            if let Some(t) = parse_stamp(inner) {
                if stamps.len() < MAX_STAMPS_PER_LINE {
                    stamps.push(t);
                }
            } else if let Some((key, val)) = inner.split_once(':') {
                is_tag = true;
                if key.trim().eq_ignore_ascii_case("offset") {
                    // NaN or infinity would put every line at 0.
                    offset_ms = val.trim().parse::<f64>().ok().filter(|v| v.is_finite()).map_or(0.0, |v| v.clamp(-MAX_OFFSET_MS, MAX_OFFSET_MS));
                }
            } else {
                break;
            }
            rest = stripped[end + 1..].trim_start();
        }
        if stamps.is_empty() {
            if !is_tag && !rest.is_empty() && plain_rows.len() < MAX_LINES {
                plain_rows.push(clip(rest));
            }
            continue;
        }
        let mut marks = Vec::new();
        let stripped = strip_word_timings(rest, &mut marks);
        let text = clip(stripped.trim());
        // Word times are absolute, so a line repeated by several stamps has none.
        let once = stamps.len() == 1;
        for t in stamps {
            if out.len() >= MAX_LINES {
                break;
            }
            let mut line = LyricLine::new(t, text.clone());
            if once && !marks.is_empty() {
                let lead = stripped.chars().take_while(|c| c.is_whitespace()).count();
                add_marks(&mut line, &marks, lead);
            }
            out.push(line);
        }
    }

    if out.is_empty() {
        return Lyrics::plain(&plain_rows.join("\n"));
    }
    // Positive offset means lyrics appear earlier (LRC convention).
    let shift = offset_ms / 1000.0;
    for l in &mut out {
        l.time_s = (l.time_s - shift).max(0.0);
        for w in &mut l.words {
            w.time_s = (w.time_s - shift).max(0.0);
        }
        l.sung_end_s = l.sung_end_s.map(|e| (e - shift).max(0.0));
    }
    out.sort_by(|a, b| a.time_s.partial_cmp(&b.time_s).unwrap_or(std::cmp::Ordering::Equal));
    let mut l = Lyrics { lines: out, synced: true };
    l.drop_late_words();
    l
}

/// The `<…>` stamps of a line (`marks`: the `char` each stands at, before
/// `lead` spaces were trimmed off) as its words: a stamp belongs to the next
/// character that isn't a space, and one after the last word is the line's
/// end.
fn add_marks(line: &mut LyricLine, marks: &[(usize, f64)], lead: usize) {
    if marks.len() > MAX_MARKS {
        return;
    }
    let chars: Vec<char> = line.text.chars().collect();
    let mut words = Vec::with_capacity(marks.len());
    let mut end = None;
    for (i, &(at, time_s)) in marks.iter().enumerate() {
        let mut at = at.saturating_sub(lead);
        while chars.get(at).is_some_and(|c| c.is_whitespace()) {
            at += 1;
        }
        if at >= chars.len() && i + 1 == marks.len() {
            end = Some(time_s);
        } else {
            words.push(Word { at, time_s });
        }
    }
    line.set_words(words, end);
}

/// Whether `src` has an `[offset:]` tag that moves its times.
pub(crate) fn has_offset(src: &str) -> bool {
    let tags = src.split('[').skip(1).filter_map(|s| s.split_once(']')?.0.split_once(':'));
    tags.into_iter().any(|(k, v)| k.trim().eq_ignore_ascii_case("offset") && v.trim().parse::<f64>().is_ok_and(|v| v.is_finite() && v != 0.0))
}

/// Timed synced lyrics back as LRC, with millisecond stamps (microsecond ones
/// for a time between two, which rounding could move past its neighbour) and
/// the words' stamps; [`parse_lrc`] reads it back. A text starting with `[`
/// gets a word stamp before it even without words: right after the line's
/// own stamp, `[Part: A]` would read back as a tag and be lost.
pub fn to_lrc(l: &Lyrics) -> String {
    fn stamp(out: &mut String, open: char, t: f64, close: char) {
        let us = (t.max(0.0) * 1_000_000.0).round() as u64;
        let (s, part) = (us / 1_000_000, us % 1_000_000);
        let (part, digits) = if part % 1000 == 0 { (part / 1000, 3) } else { (part, 6) };
        let _ = write!(out, "{open}{:02}:{:02}.{part:0digits$}{close}", s / 60, s % 60);
    }
    let mut out = String::new();
    for line in &l.lines {
        stamp(&mut out, '[', line.time_s, ']');
        let first = line.words.first();
        if line.text.starts_with('[') && first.is_none_or(|w| w.at > 0) {
            stamp(&mut out, '<', first.map_or(line.time_s, |w| w.time_s.min(line.time_s)), '>');
        }
        let mut words = line.words.iter().peekable();
        for (i, c) in line.text.chars().enumerate() {
            if let Some(w) = words.next_if(|w| w.at == i) {
                stamp(&mut out, '<', w.time_s, '>');
            }
            out.push(c);
        }
        if let Some(end) = line.sung_end_s.filter(|_| !line.words.is_empty()) {
            stamp(&mut out, '<', end, '>');
        }
        out.push('\n');
    }
    out
}

/// At most [`MAX_TEXT_CHARS`] of a line, with no space left at the cut: read
/// again, the text would be trimmed and not match.
fn clip(s: &str) -> String {
    match s.char_indices().nth(MAX_TEXT_CHARS) {
        Some((i, _)) => s[..i].trim_end().to_string(),
        None => s.to_string(),
    }
}

/// `mm:ss`, `mm:ss.xx`, `mm:ss.xxx`, `mm:ss:xx` → seconds. Minutes past
/// [`MAX_MINUTES`], seconds past 59 and fractions longer than 6 digits
/// aren't times.
fn parse_stamp(s: &str) -> Option<f64> {
    let s = s.trim();
    let (min, rest) = s.split_once(':')?;
    let min: u32 = min.trim().parse().ok().filter(|m| *m <= MAX_MINUTES)?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    if sec.is_empty() || !sec.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sec: u32 = sec.parse().ok().filter(|s| *s < 60)?;
    let frac_s = match frac {
        Some(f) if !f.is_empty() => {
            if f.len() > 6 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let v: f64 = f.parse().ok()?;
            v / 10f64.powi(f.len() as i32)
        }
        _ => 0.0,
    };
    Some(min as f64 * 60.0 + sec as f64 + frac_s)
}

/// Remove enhanced-LRC word timings like `<00:12.34>`, noting in `marks`
/// where each stood (in `char`s of the result) and its time.
fn strip_word_timings(s: &str, marks: &mut Vec<(usize, f64)>) -> String {
    let mut out = String::with_capacity(s.len());
    let mut n = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '<' {
            let mut buf = String::new();
            let mut closed = false;
            for d in chars.by_ref() {
                if d == '>' {
                    closed = true;
                    break;
                }
                buf.push(d);
            }
            if let Some(t) = parse_stamp(&buf).filter(|_| closed) {
                if marks.len() <= MAX_MARKS {
                    marks.push((n, t));
                }
                continue;
            }
            out.push('<');
            out.push_str(&buf);
            n += 1 + buf.chars().count() + usize::from(closed);
            if closed {
                out.push('>');
            }
        } else {
            out.push(c);
            n += 1;
        }
    }
    out
}

/// A test's document, mangled: the next of a fixed xorshift's choices.
#[cfg(test)]
pub(crate) fn mutate(src: &str, seed: &mut u64) -> String {
    const PIECES: [&str; 18] = ["|", ">", "'", "\"", "-", ":", "#", "\n", "    ", "- ", "|-\n", ">9\n", "[", "]", "<", "[00:01.00]", "<00:02.00>", "\\"];
    let mut next = |n: usize| {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % n.max(1) as u64) as usize
    };
    let mut c: Vec<char> = src.chars().collect();
    for _ in 0..1 + next(4) {
        let at = next(c.len() + 1);
        let end = (at + 1 + next(20)).min(c.len());
        match next(8) {
            0 => drop(c.drain(at..end.max(at))),
            1 => {
                let copy = c[at..end.max(at)].to_vec();
                c.splice(at..at, copy);
            }
            2 if !c.is_empty() => {
                let (a, b) = (next(c.len()), next(c.len()));
                c.swap(a, b);
            }
            3 => c.truncate(at.max(c.len() / 2)),
            4 => {
                let spaces = if next(64) == 0 { 70_000 } else { 1 + next(40) };
                c.splice(at..at, std::iter::repeat_n(' ', spaces));
            }
            _ => {
                let piece = PIECES[next(PIECES.len())];
                c.splice(at..at, piece.chars());
            }
        }
    }
    c.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Test fixtures are original placeholder text, not real song lyrics.
    const SAMPLE: &str = "[ti:Test]\n[ar:Nobody]\n[00:01.00]first line\n[00:05.50][00:20.00]repeat line\n[00:10.250]third <00:10.50>word <00:11.00>timed\n[00:15:00]colon fraction\nno stamp here\n";

    #[test]
    fn parses_multiple_formats() {
        let l = parse_lrc(SAMPLE);
        assert!(l.synced);
        let times: Vec<f64> = l.lines.iter().map(|x| x.time_s).collect();
        assert_eq!(times, vec![1.0, 5.5, 10.25, 15.0, 20.0]);
        assert_eq!(l.lines[2].text, "third word timed");
        assert_eq!(l.lines[1].text, "repeat line");
        assert_eq!(l.lines[4].text, "repeat line");
    }

    #[test]
    fn words_past_the_next_line_are_no_words() {
        let l = parse_lrc("[00:10.00]<00:10.00>paper <00:15.00>boats<00:16.00>\n[00:12.00]<00:12.00>far <00:14.00>shore\n[00:14.00]<00:14.00>home <00:30.00>again\n");
        assert!(l.lines[0].words.is_empty() && l.lines[0].sung_end_s.is_none(), "{:?}", l.lines[0]);
        // On the next line's start is on time, and the last line is never late.
        assert_eq!((l.lines[1].words.len(), l.lines[2].words.len()), (2, 2));
        let late = parse_lrc("[00:10.00]<00:10.00>paper <00:15.00>boats\n[00:12.00]<00:12.00>far <00:19.00>shore\n[00:14.00]home\n");
        assert!(!late.has_words());
    }

    #[test]
    fn index_lookup() {
        let l = parse_lrc(SAMPLE);
        assert_eq!(l.line_index_at(0.5), None);
        assert_eq!(l.line_index_at(1.0), Some(0));
        assert_eq!(l.line_index_at(7.0), Some(1));
        assert_eq!(l.line_index_at(999.0), Some(4));
        let p = l.line_progress(0, 3.25);
        assert!((p - 0.5).abs() < 1e-6);
    }

    #[test]
    fn offset_applies() {
        let l = parse_lrc("[offset:+500]\n[00:02.00]a\n");
        assert!((l.lines[0].time_s - 1.5).abs() < 1e-9);
    }

    #[test]
    fn plain_text_fallback() {
        let l = parse_lrc("hello\nworld\n");
        assert!(!l.synced);
        assert_eq!(l.lines.len(), 2);
        assert_eq!(l.line_index_at(5.0), None);
    }

    #[test]
    fn a_hostile_document_is_held_to_a_song_s_size() {
        // Half a million stamps on one long line: 32 lines, each cut short.
        let src = format!("{}{}", "[00:01]".repeat(20_000), "a".repeat(200_000));
        let l = parse_lrc(&src);
        assert_eq!(l.lines.len(), MAX_STAMPS_PER_LINE);
        assert!(l.lines.iter().all(|x| x.text.chars().count() == MAX_TEXT_CHARS));
        let many = "[00:01]x\n".repeat(MAX_LINES + 10);
        assert_eq!(parse_lrc(&many).lines.len(), MAX_LINES);
        // An offset that isn't a finite number doesn't move every line to 0...
        for tag in ["NaN", "inf", "1e400"] {
            let l = parse_lrc(&format!("[offset:{tag}]\n[00:10.00]a\n[00:20.00]b\n"));
            assert_eq!(l.lines[1].time_s, 20.0, "{tag}");
        }
        // ...and a huge one is held to ten minutes.
        let l = parse_lrc("[offset:-99999999]\n[00:10.00]a\n");
        assert_eq!(l.lines[0].time_s, 610.0);
        // Times no song has.
        assert!(parse_lrc("[4294967295:59.9]a\n").lines.is_empty() || !parse_lrc("[4294967295:59.9]a\n").synced);
        assert!(!parse_lrc("[00:99.00]a\n").synced);
        assert!(!parse_lrc(&format!("[00:00.{}]a\n", "9".repeat(400))).synced);
    }

    #[test]
    fn rejects_bad_stamps() {
        assert_eq!(parse_stamp("ab:cd"), None);
        assert_eq!(parse_stamp("01:2x"), None);
        assert_eq!(parse_stamp("01:02"), Some(62.0));
    }

    #[test]
    fn keeps_non_timing_angle_brackets() {
        assert_eq!(strip_word_timings("a <b> c", &mut Vec::new()), "a <b> c");
    }

    fn word(at: usize, time_s: f64) -> Word {
        Word { at, time_s }
    }

    #[test]
    fn enhanced_word_stamps_are_kept_beside_the_text() {
        let l = parse_lrc("[00:10.00]<00:10.00>paper <00:10.40>boats <00:11.90>go<00:12.50>\n[00:20.00] <00:20.10> <b> here <00:21.00>\n");
        assert_eq!(l.lines[0].text, "paper boats go");
        assert_eq!(l.lines[0].words, vec![word(0, 10.0), word(6, 10.4), word(12, 11.9)]);
        assert_eq!(l.lines[0].sung_end_s, Some(12.5));
        assert_eq!(l.lines[1].text, "<b> here");
        assert_eq!(l.lines[1].words, vec![word(0, 20.1)]);
        assert_eq!(l.lines[1].sung_end_s, Some(21.0));
        assert!(l.has_words());
        // The offset moves the words with the line.
        let l = parse_lrc("[offset:+500]\n[00:10.00]<00:10.00>paper <00:10.40>boats<00:11.00>\n");
        assert_eq!((l.lines[0].time_s, l.lines[0].words[1].time_s, l.lines[0].sung_end_s), (9.5, 9.9, Some(10.5)));
    }

    #[test]
    fn bad_word_stamps_leave_the_text_alone_and_no_words() {
        for (src, text) in [
            // Going back in time.
            ("[00:10.00]<00:10.00>one <00:09.00>two", "one two"),
            // The first word long after the line.
            ("[00:10.00]<00:12.00>one <00:12.50>two", "one two"),
            // Two stamps on one place, and stamps past the end.
            ("[00:10.00]<00:10.00><00:10.20>one two", "one two"),
            ("[00:10.00]<00:10.00>one<00:11.00> <00:12.00>", "one"),
            // A repeated line: its words' times fit only one of them.
            ("[00:10.00][00:30.00]<00:10.00>one <00:10.50>two", "one two"),
            // Only an end.
            ("[00:10.00]one two<00:12.00>", "one two"),
        ] {
            let l = parse_lrc(src);
            assert!(l.lines.iter().all(|x| x.text == text && x.words.is_empty() && x.sung_end_s.is_none()), "{src}: {l:?}");
        }
        // Thousands of stamps: dropped, not collected.
        let l = parse_lrc(&format!("[00:00.00]{}a", "<00:00.00>x".repeat(5_000)));
        assert!(l.lines[0].words.is_empty());
    }

    #[test]
    fn times_between_milliseconds_keep_their_order() {
        let l = parse_lrc("[00:10.0004]a\n[00:10.00049]b\n[00:11.5]c\n");
        let out = to_lrc(&l);
        assert_eq!(out, "[00:10.000400]a\n[00:10.000490]b\n[00:11.500]c\n");
        let again = parse_lrc(&out);
        assert!(again.lines.iter().zip(&l.lines).all(|(a, b)| a.text == b.text && (a.time_s - b.time_s).abs() < 1e-9));
    }

    #[test]
    fn mangled_lyrics_never_panic_written_back_or_read_again() {
        let mut seed = 0x2545_F491_4F6C_DD1D;
        for _ in 0..20_000 {
            let l = parse_lrc(&mutate(SAMPLE, &mut seed));
            let _ = parse_lrc(&to_lrc(&l));
        }
    }

    #[test]
    fn finds_an_offset_that_moves_the_times() {
        assert!(has_offset("[offset:+500]\n[00:02.00]a\n") && has_offset("[ar:x][ Offset : -2 ]\n"));
        assert!(!has_offset("[offset:0]\n[00:02.00]a\n") && !has_offset("[offset:soon]\n") && !has_offset("[00:02.00]offset: 5\n"));
    }

    #[test]
    fn lyrics_written_back_read_the_same() {
        let src = "[00:01.00]<00:01.10>紙の<00:01.90>舟よ<00:03.00>\n[00:04.50]\n[10:05.25]plain line\n[offset:100]\n[11:00.00]<11:00.00>ok <b> <11:00.50>go\n";
        let l = parse_lrc(src);
        let again = parse_lrc(&to_lrc(&l));
        assert_eq!(again.lines.len(), l.lines.len());
        for (a, b) in again.lines.iter().zip(&l.lines) {
            assert_eq!(a.text, b.text);
            assert!((a.time_s - b.time_s).abs() < 0.001);
            assert_eq!(a.words.len(), b.words.len());
            assert!(a.words.iter().zip(&b.words).all(|(a, b)| a.at == b.at && (a.time_s - b.time_s).abs() < 0.001));
        }
        assert_eq!(to_lrc(&again), to_lrc(&l));
        assert!(to_lrc(&l).contains("<00:01.800>舟よ<00:02.900>"));
    }
}
