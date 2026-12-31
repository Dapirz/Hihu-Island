//! LRCLIB's `lyricsfile`: the same synced lyrics as YAML, with a start time
//! for every word.
//!
//! ```yaml
//! lines:
//! - text: some line here
//!   start_ms: 27100
//!   end_ms: 28198
//!   words:
//!   - text: 'some '
//!     start_ms: 27139
//! ```
//!
//! A reader for the block-style YAML that the usual writers emit (serde_yaml,
//! js-yaml, PyYAML): mappings, sequences, plain, quoted, folded and `|` / `>`
//! scalars, every scalar kept as text. Anything else (anchors, tags, flow
//! collections with something in them) and the file has no words.

use std::collections::HashMap;

use crate::lrc::{Lyrics, Word};
use crate::lrclib::fold;

/// What is read at most: past these the file is left alone.
const MAX_BYTES: usize = 1 << 20;
const MAX_LINES: usize = 5_000;
const MAX_WORDS: usize = 500;
const MAX_DEPTH: u32 = 16;
/// An LRC line and the file's line of the same words start within this.
const SAME_START_S: f64 = 1.0;

/// One line of the file.
#[derive(Debug, PartialEq)]
pub(crate) struct FileLine {
    pub text: String,
    pub start_s: f64,
    pub end_s: Option<f64>,
    /// Each word's text and start.
    pub words: Vec<(String, f64)>,
}

/// The file's lines; `None` when it isn't understood.
pub(crate) fn read(src: &str) -> Option<Vec<FileLine>> {
    if src.len() > MAX_BYTES {
        return None;
    }
    let rows = src
        .trim_start_matches('\u{feff}')
        .split('\n')
        .map(|l| {
            let l = l.strip_suffix('\r').unwrap_or(l);
            let text = l.trim_start_matches(' ');
            Row { indent: l.len() - text.len(), text }
        })
        .collect();
    let root = Reader { rows, at: 0 }.document()?;
    let Node::Map(root) = root else { return None };
    let Node::Seq(lines) = get(&root, "lines")? else { return None };
    if lines.len() > MAX_LINES {
        return None;
    }
    let seconds = |map: &[(String, Node)], key: &str| {
        let Node::Text(t) = get(map, key)? else { return None };
        t.parse::<u64>().ok().map(|ms| ms as f64 / 1000.0)
    };
    let text = |map: &[(String, Node)]| match get(map, "text") {
        Some(Node::Text(t)) => Some(t.clone()),
        _ => None,
    };
    let mut out = Vec::with_capacity(lines.len());
    for line in lines {
        let Node::Map(line) = line else { return None };
        let mut words = Vec::new();
        if let Some(Node::Seq(list)) = get(line, "words") {
            if list.len() > MAX_WORDS {
                return None;
            }
            for w in list {
                let Node::Map(w) = w else { return None };
                words.push((text(w)?, seconds(w, "start_ms")?));
            }
        }
        out.push(FileLine { text: text(line).unwrap_or_default(), start_s: seconds(line, "start_ms")?, end_s: seconds(line, "end_ms"), words });
    }
    Some(out)
}

/// Give each line of `l` that has no words those of the file's line it is
/// paired with ([`pair`]), else those whose letters it spells
/// ([`by_letters`]).
pub(crate) fn attach(l: &mut Lyrics, file: &[FileLine]) {
    let ours: Vec<(&str, f64)> = l.lines.iter().map(|x| (x.text.as_str(), x.time_s)).collect();
    let theirs: Vec<(&str, f64)> = file.iter().map(|x| (x.text.as_str(), x.start_s)).collect();
    // The file's line each of ours got its words from.
    let mut took = vec![None; l.lines.len()];
    for (i, j) in pair(&ours, &theirs, SAME_START_S) {
        let line = &mut l.lines[i];
        let has = !line.words.is_empty() || place(&line.text, &file[j].words).is_some_and(|words| line.set_words(words, file[j].end_s));
        if has {
            took[i] = Some(j);
        }
    }
    by_letters(l, file, &took);
}

// ------------------------------------------------------------ by letters

/// A line's letters times its candidates' letters that are looked through,
/// at most; and the same for all of a song's lines together.
const LINE_CELLS: usize = 250_000;
const SONG_CELLS: usize = 8_000_000;
/// The file's words looked at for one line.
const LINE_WORDS: usize = 1_000;
/// A word may start this long after the next line does.
const LATE_S: f64 = 0.3;
/// How long the last line's words are looked for.
const LAST_LINE_S: f64 = 10.0;

/// One of the file's words, as letters.
struct Sung {
    time_s: f64,
    /// Where its letters are in the stream, and how many.
    first: usize,
    len: usize,
    /// The marks it is written to begin with, as in `'cause`.
    lead: Vec<char>,
    /// Its file line's end, when it is that line's last word.
    end_s: Option<f64>,
}

/// The letters and digits of `text` in lowercase (a char at a time, as in
/// [`place`]), each with the place of its char.
fn letters(text: &str) -> impl Iterator<Item = (char, usize)> + '_ {
    text.chars().enumerate().map(|(i, c)| (c.to_lowercase().next().unwrap_or(c), i)).filter(|(c, _)| c.is_alphanumeric())
}

/// Lines still without words, whose line breaks or spelling differ from the
/// file's: match their letters against those of the words sung in their time,
/// in the file's lines that no line of ours has taken. Order is kept, and a
/// word goes to one line.
fn by_letters(l: &mut Lyrics, file: &[FileLine], took: &[Option<usize>]) {
    if l.lines.iter().all(|x| !x.words.is_empty() || x.text.trim().is_empty()) {
        return;
    }
    let mut used = vec![false; file.len()];
    for &j in took.iter().flatten() {
        used[j] = true;
    }
    let mut stream: Vec<char> = Vec::new();
    let mut words: Vec<Sung> = Vec::new();
    // The words before each of the file's lines.
    let mut before = Vec::with_capacity(file.len());
    for (line, used) in file.iter().zip(used) {
        before.push(words.len());
        if used {
            continue;
        }
        let from = words.len();
        for (text, time_s) in &line.words {
            let first = stream.len();
            stream.extend(letters(text).map(|(c, _)| c));
            if stream.len() > first {
                let lead = text.trim_start().chars().take_while(|c| !c.is_alphanumeric()).collect();
                words.push(Sung { time_s: *time_s, first, len: stream.len() - first, lead, end_s: None });
            }
        }
        if words.len() > from {
            words.last_mut().expect("just pushed").end_s = line.end_s;
        }
    }
    // Times only grow in a good file; these two bound a window in any.
    let latest: Vec<f64> = words.iter().scan(f64::MIN, |m, w| {
        *m = m.max(w.time_s);
        Some(*m)
    }).collect();
    let mut earliest: Vec<f64> = words.iter().rev().scan(f64::MAX, |m, w| {
        *m = m.min(w.time_s);
        Some(*m)
    }).collect();
    earliest.reverse();
    // Where the next line that already has words stands in the stream.
    let mut until = vec![words.len(); l.lines.len()];
    let mut next = words.len();
    for i in (0..l.lines.len()).rev() {
        until[i] = next;
        if let Some(j) = took[i] {
            next = before[j];
        }
    }
    let mut from = 0;
    let mut budget = SONG_CELLS;
    for i in 0..l.lines.len() {
        if let Some(j) = took[i] {
            from = from.max(before[j]);
        }
        let t = l.lines[i].time_s;
        let end = l.lines.get(i + 1).map_or(t + LAST_LINE_S, |x| x.time_s) + LATE_S;
        let line = &mut l.lines[i];
        if !line.words.is_empty() {
            continue;
        }
        let ours: Vec<(char, usize)> = letters(&line.text).collect();
        let cjk = ours.iter().any(|&(c, _)| matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{AC00}'..='\u{D7A3}' | '\u{F900}'..='\u{FAFF}'));
        if ours.len() < if cjk { 2 } else { 3 } {
            continue;
        }
        let a = from.max(latest.partition_point(|&s| s < t - SAME_START_S));
        let b = until[i].min(earliest.partition_point(|&s| s <= end)).min(a.saturating_add(LINE_WORDS));
        // The candidates' letters: each one's word and place in the stream.
        let room = LINE_CELLS.min(budget) / ours.len();
        let mut theirs: Vec<(char, usize)> = Vec::new();
        for (k, w) in words.iter().enumerate().take(b).skip(a) {
            if w.time_s >= t - SAME_START_S && w.time_s <= end {
                if theirs.len() + w.len > room {
                    theirs.clear();
                    break;
                }
                theirs.extend(stream[w.first..w.first + w.len].iter().map(|&c| (c, k)));
            }
        }
        if theirs.is_empty() {
            continue;
        }
        budget -= ours.len() * theirs.len();
        let found = align(&ours, &theirs, |k| (words[k].time_s - t).abs());
        let (Some(&(_, head)), Some(&(_, tail))) = (found.first(), found.last()) else { continue };
        // Four in five of the line's letters, and of those sung from the first
        // matched to the last.
        if found.len() * 5 < ours.len() * 4 || found.len() * 5 < (tail - head + 1) * 4 {
            continue;
        }
        let chars: Vec<char> = line.text.chars().collect();
        let mut timed = Vec::new();
        let mut last = None;
        // The place after the letter matched before.
        let mut free = 0;
        for word in found.chunk_by(|x, y| theirs[x.1].1 == theirs[y.1].1) {
            let k = theirs[word[0].1].1;
            let first = ours[word[0].0].1;
            if word.len() * 2 >= words[k].len {
                // Back over letters nothing matched to the start of the
                // line's word, and over the marks theirs begins with.
                let mut at = first;
                while at > free && chars[at - 1].is_alphanumeric() {
                    at -= 1;
                }
                let lead = &words[k].lead;
                if at >= free + lead.len() && chars[..at].ends_with(lead) {
                    at -= lead.len();
                }
                timed.push(Word { at, time_s: words[k].time_s });
                last = Some(k);
            }
            free = ours[word[word.len() - 1].0].1 + 1;
        }
        let Some(last) = last else { continue };
        if line.set_words(timed, words[last].end_s) {
            from = last + 1;
        }
    }
}

/// The best common subsequence of `ours` and `theirs`, as pairs of places:
/// a matched letter counts three times what a skipped one of theirs, between
/// two matches, takes away; of equal ones, the one starting nearest in time
/// (`apart`, by the word of `theirs`), then the one ending first.
fn align(ours: &[(char, usize)], theirs: &[(char, usize)], apart: impl Fn(usize) -> f64) -> Vec<(usize, usize)> {
    /// One skipped letter; a time apart never adds up to it.
    const SKIP: i64 = 10_000_000;
    const MATCH: i64 = 3 * SKIP;
    const STOP: u8 = 0;
    const TAKE: u8 = 1;
    const OURS: u8 = 2;
    const THEIRS: u8 = 3;
    let width = theirs.len() + 1;
    let start: Vec<i64> = theirs.iter().map(|&(_, k)| (apart(k) * 1000.0).min((SKIP - 1) as f64) as i64).collect();
    let mut step = vec![STOP; (ours.len() + 1) * width];
    // A score of 0 is no alignment yet.
    let mut above = vec![0i64; width];
    let mut row = vec![0i64; width];
    let mut best = (0, 0, 0);
    for (i, &(c, _)) in ours.iter().enumerate() {
        for (j, &(d, _)) in theirs.iter().enumerate() {
            let mut cell = (0, STOP);
            if c == d {
                let score = if above[j] > 0 { above[j] + MATCH } else { MATCH - start[j] };
                cell = (score, TAKE);
                if score > best.0 || score == best.0 && j < best.2 {
                    best = (score, i, j);
                }
            }
            if above[j + 1] > cell.0 {
                cell = (above[j + 1], OURS);
            }
            if row[j] - SKIP > cell.0 {
                cell = (row[j] - SKIP, THEIRS);
            }
            row[j + 1] = cell.0;
            step[(i + 1) * width + j + 1] = cell.1;
        }
        std::mem::swap(&mut above, &mut row);
    }
    let mut out = Vec::new();
    if best.0 == 0 {
        return out;
    }
    let (mut i, mut j) = (best.1 + 1, best.2 + 1);
    loop {
        match step[i * width + j] {
            TAKE => {
                out.push((i - 1, j - 1));
                i -= 1;
                j -= 1;
            }
            OURS => i -= 1,
            THEIRS => j -= 1,
            _ => break,
        }
    }
    out.reverse();
    out
}

/// The lines looked at for one line, the nearest in time.
const CHOICES: usize = 8;

/// Pair the lines of two copies, each given as text and start: the same words,
/// starts within `within_s`, the order kept on both sides; the most pairs, and
/// of those the least time apart. Blank lines of `ours` stay alone.
pub(crate) fn pair(ours: &[(&str, f64)], theirs: &[(&str, f64)], within_s: f64) -> Vec<(usize, usize)> {
    /// A chain of pairs, ending in `link`.
    #[derive(Clone, Copy)]
    struct Chain {
        pairs: u32,
        apart: f64,
        link: usize,
    }
    fn better(a: Chain, b: Chain) -> Chain {
        if b.pairs > a.pairs || b.pairs == a.pairs && b.apart < a.apart {
            b
        } else {
            a
        }
    }
    const NONE: Chain = Chain { pairs: 0, apart: 0.0, link: usize::MAX };

    let mut same: HashMap<String, Vec<(f64, usize)>> = HashMap::new();
    for (j, &(text, start)) in theirs.iter().enumerate() {
        same.entry(fold(text)).or_default().push((start, j));
    }
    for list in same.values_mut() {
        list.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    // A Fenwick tree over `theirs`: the best chain ending before an index.
    let mut tree = vec![NONE; theirs.len() + 1];
    // Each pair made: the lines, and the link before it.
    let mut links: Vec<(usize, usize, usize)> = Vec::new();
    let mut best = NONE;
    for (i, &(text, start)) in ours.iter().enumerate() {
        if text.trim().is_empty() {
            continue;
        }
        let Some(list) = same.get(&fold(text)) else { continue };
        let mut left = list.partition_point(|&(s, j)| s < start || s == start && j < i);
        let mut right = left;
        let near = |&(s, j): &(f64, usize)| Some(((s - start).abs(), j.abs_diff(i), j)).filter(|c| c.0 <= within_s);
        // Every choice is looked up before the tree learns of any: a line is
        // paired once.
        let mut found = [(0, NONE); CHOICES];
        let mut n = 0;
        while n < CHOICES {
            let before = left.checked_sub(1).and_then(|k| near(&list[k]));
            let after = list.get(right).and_then(near);
            let (apart, _, j) = match (before, after) {
                (Some(b), Some(a)) if (b.0, b.1) <= (a.0, a.1) => {
                    left -= 1;
                    b
                }
                (_, Some(a)) => {
                    right += 1;
                    a
                }
                (Some(b), None) => {
                    left -= 1;
                    b
                }
                (None, None) => break,
            };
            let mut prev = NONE;
            let mut k = j;
            while k > 0 {
                prev = better(prev, tree[k]);
                k &= k - 1;
            }
            found[n] = (j, Chain { pairs: prev.pairs + 1, apart: prev.apart + apart, link: links.len() });
            links.push((i, j, prev.link));
            n += 1;
        }
        for &(j, chain) in &found[..n] {
            let mut k = j + 1;
            while k < tree.len() {
                tree[k] = better(tree[k], chain);
                k += k & k.wrapping_neg();
            }
            best = better(best, chain);
        }
    }
    let mut out = Vec::with_capacity(best.pairs as usize);
    let mut at = best.link;
    while let Some(&(i, j, prev)) = links.get(at) {
        out.push((i, j));
        at = prev;
    }
    out.reverse();
    out
}

/// Each word's first character in `text`, found left to right; `None` when
/// one isn't there.
pub(crate) fn place(text: &str, words: &[(String, f64)]) -> Option<Vec<Word>> {
    let chars: Vec<char> = text.chars().collect();
    let low = |c: char| c.to_lowercase().next().unwrap_or(c);
    let lower: Vec<char> = chars.iter().map(|&c| low(c)).collect();
    let mut from = 0;
    let mut out = Vec::with_capacity(words.len());
    for (word, time_s) in words {
        let mut want: Vec<char> = word.trim().chars().map(low).collect();
        if want.is_empty() {
            continue;
        }
        let find = |want: &[char]| lower[from..].windows(want.len()).position(|w| w == want);
        let mut at = find(&want);
        if at.is_none() {
            // Punctuation written otherwise in the line: the letters alone.
            while want.last().is_some_and(|c| !c.is_alphanumeric()) {
                want.pop();
            }
            let lead = want.iter().take_while(|c| !c.is_alphanumeric()).count();
            want.drain(..lead);
            if !want.is_empty() {
                at = find(&want);
            }
        }
        let at = from + at?;
        out.push(Word { at, time_s: *time_s });
        from = at + want.len();
    }
    (!out.is_empty()).then_some(out)
}

// ------------------------------------------------------------------ YAML

enum Node {
    Text(String),
    Seq(Vec<Node>),
    Map(Vec<(String, Node)>),
}

fn get<'a>(map: &'a [(String, Node)], key: &str) -> Option<&'a Node> {
    map.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

#[derive(Clone, Copy)]
struct Row<'a> {
    indent: usize,
    /// After the indentation.
    text: &'a str,
}

impl Row<'_> {
    fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }
}

struct Reader<'a> {
    rows: Vec<Row<'a>>,
    at: usize,
}

/// "- …" or "-".
fn is_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

/// `key: rest` of a mapping's line.
fn split_key(text: &str) -> Option<(String, &str)> {
    let (key, after) = match text.chars().next()? {
        '\'' | '"' => {
            let (key, used) = quoted(text, &[])?;
            (key, text.get(used..)?)
        }
        _ => {
            let colon = text.match_indices(':').map(|(i, _)| i).find(|&i| text[i + 1..].is_empty() || text[i + 1..].starts_with([' ', '\t']))?;
            (text[..colon].trim_end().to_string(), &text[colon..])
        }
    };
    let rest = after.trim_start().strip_prefix(':')?;
    (rest.is_empty() || rest.starts_with([' ', '\t'])).then(|| (key, rest.trim()))
}

/// The quoted scalar that `first` opens, running on into `more` rows: its
/// text and how many bytes of the joined rows it took.
fn quoted(first: &str, more: &[Row]) -> Option<(String, usize)> {
    let quote = first.chars().next()?;
    let mut out = String::new();
    let mut used = 1;
    let mut line = &first[1..];
    let mut rows = more.iter();
    loop {
        let mut chars = line.char_indices().peekable();
        // Spaces held back: dropped when the line ends on them.
        let mut space = String::new();
        let mut escaped_break = false;
        while let Some((i, c)) = chars.next() {
            match c {
                ' ' | '\t' => space.push(c),
                '\'' if quote == '\'' => {
                    out.push_str(&space);
                    space.clear();
                    if chars.next_if(|(_, n)| *n == '\'').is_some() {
                        out.push('\'');
                    } else {
                        return Some((out, used + i + 1));
                    }
                }
                '"' if quote == '"' => {
                    out.push_str(&space);
                    return Some((out, used + i + 1));
                }
                '\\' if quote == '"' => {
                    out.push_str(&space);
                    space.clear();
                    let Some((_, e)) = chars.next() else {
                        escaped_break = true;
                        break;
                    };
                    let mut hex = |n: usize| {
                        let mut v = 0u32;
                        for _ in 0..n {
                            v = v * 16 + chars.next()?.1.to_digit(16)?;
                        }
                        Some(v)
                    };
                    let c = match e {
                        '0' => '\0',
                        'a' => '\u{7}',
                        'b' => '\u{8}',
                        't' | '\t' => '\t',
                        'n' => '\n',
                        'v' => '\u{b}',
                        'f' => '\u{c}',
                        'r' => '\r',
                        'e' => '\u{1b}',
                        ' ' | '"' | '/' | '\\' => e,
                        'N' => '\u{85}',
                        '_' => '\u{a0}',
                        'L' => '\u{2028}',
                        'P' => '\u{2029}',
                        'x' => char::from_u32(hex(2)?)?,
                        'U' => char::from_u32(hex(8)?)?,
                        'u' => match hex(4)? {
                            // A surrogate pair written as two escapes.
                            high @ 0xD800..=0xDBFF => {
                                let mut two = || Some((chars.next()?.1, chars.next()?.1));
                                if two()? != ('\\', 'u') {
                                    return None;
                                }
                                let mut low = 0u32;
                                for _ in 0..4 {
                                    low = low * 16 + chars.next()?.1.to_digit(16)?;
                                }
                                char::from_u32(0x10000 + ((high - 0xD800) << 10) + low.checked_sub(0xDC00).filter(|l| *l < 0x400)?)?
                            }
                            v => char::from_u32(v)?,
                        },
                        _ => return None,
                    };
                    out.push(c);
                }
                _ => {
                    out.push_str(&space);
                    space.clear();
                    out.push(c);
                }
            }
        }
        // The line break: a space, or one newline for each empty line.
        used += line.len() + 1;
        let mut empty = 0;
        let next = loop {
            let row = rows.next()?;
            if row.blank() {
                empty += 1;
                used += row.indent + row.text.len() + 1;
            } else {
                break row;
            }
        };
        if empty > 0 {
            out.extend(std::iter::repeat_n('\n', empty));
        } else if !escaped_break {
            out.push(' ');
        }
        used += next.indent;
        let trimmed = next.text.trim_start_matches([' ', '\t']);
        used += next.text.len() - trimmed.len();
        line = trimmed;
    }
}

impl<'a> Reader<'a> {
    /// The next row that says something, not moving past it.
    fn peek(&mut self) -> Option<Row<'a>> {
        while let Some(row) = self.rows.get(self.at) {
            if !(row.blank() || row.text.starts_with('#') || row.indent == 0 && (row.text == "---" || row.text == "...")) {
                return Some(*row);
            }
            self.at += 1;
        }
        None
    }

    fn document(&mut self) -> Option<Node> {
        let indent = self.peek()?.indent;
        let node = self.node(indent, 0)?;
        self.peek().is_none().then_some(node)
    }

    /// The sequence or mapping whose entries stand at `indent`.
    fn node(&mut self, indent: usize, depth: u32) -> Option<Node> {
        if depth > MAX_DEPTH {
            return None;
        }
        if is_item(self.peek()?.text) {
            let mut items = Vec::new();
            while let Some(row) = self.peek().filter(|r| r.indent == indent && is_item(r.text)) {
                let rest = row.text[1..].trim_start_matches(' ');
                if rest.is_empty() {
                    self.at += 1;
                    items.push(self.below(indent, false, depth)?);
                    continue;
                }
                // "- key: …" opens a mapping (or sequence) where the key is.
                let inner = indent + row.text.len() - rest.len();
                self.rows[self.at] = Row { indent: inner, text: rest };
                items.push(if is_item(rest) || split_key(rest).is_some() {
                    self.node(inner, depth + 1)?
                } else {
                    self.at += 1;
                    self.scalar(rest, indent)?
                });
            }
            Some(Node::Seq(items))
        } else {
            let mut map = Vec::new();
            while let Some(row) = self.peek().filter(|r| r.indent == indent && !is_item(r.text)) {
                let (key, rest) = split_key(row.text)?;
                self.at += 1;
                let value = if rest.is_empty() || rest.starts_with('#') { self.below(indent, true, depth)? } else { self.scalar(rest, indent)? };
                map.push((key, value));
            }
            Some(Node::Map(map))
        }
    }

    /// The value on the rows under a "key:" or "-" at `indent`; empty text
    /// when there is none. A key's sequence may stand at the key's indent.
    fn below(&mut self, indent: usize, key: bool, depth: u32) -> Option<Node> {
        match self.peek() {
            Some(r) if r.indent > indent => {
                if is_item(r.text) || split_key(r.text).is_some() {
                    self.node(r.indent, depth + 1)
                } else {
                    self.at += 1;
                    self.scalar(r.text, indent)
                }
            }
            Some(r) if key && r.indent == indent && is_item(r.text) => self.node(indent, depth + 1),
            _ => Some(Node::Text(String::new())),
        }
    }

    /// A scalar starting with `first` (the row before `self.at`), whose
    /// further rows are indented more than `indent`.
    fn scalar(&mut self, first: &'a str, indent: usize) -> Option<Node> {
        match first.chars().next()? {
            '\'' | '"' => {
                let (text, used) = quoted(first, &self.rows[self.at..])?;
                // Step over the rows it ran into; only a comment may follow.
                let mut end = first.len();
                let mut line = first;
                while used > end {
                    let row = self.rows.get(self.at)?;
                    self.at += 1;
                    end += 1 + row.indent + row.text.len();
                    line = row.text;
                }
                let after = line.get(line.len().checked_sub(end - used)?..)?.trim();
                (after.is_empty() || after.starts_with('#')).then_some(Node::Text(text))
            }
            '|' | '>' => self.block(first, indent),
            '[' | '{' => match first {
                "[]" => Some(Node::Seq(Vec::new())),
                "{}" => Some(Node::Map(Vec::new())),
                _ => None,
            },
            '&' | '*' | '!' | '%' | '@' | '`' => None,
            _ => {
                let plain = |s: &'a str| s.find(" #").map_or(s, |i| &s[..i]).trim_end();
                let mut text = plain(first).to_string();
                let mut empty = 0;
                let mut at = self.at;
                while let Some(row) = self.rows.get(at) {
                    at += 1;
                    if row.blank() {
                        empty += 1;
                        continue;
                    }
                    if row.indent <= indent || row.text.starts_with('#') {
                        break;
                    }
                    if empty == 0 {
                        text.push(' ');
                    }
                    text.extend(std::iter::repeat_n('\n', empty));
                    text.push_str(plain(row.text.trim_start()));
                    empty = 0;
                    self.at = at;
                }
                Some(Node::Text(text))
            }
        }
    }

    /// A `|` or `>` block under a key at `indent`.
    fn block(&mut self, header: &str, indent: usize) -> Option<Node> {
        let folded = header.starts_with('>');
        let (mut chomp, mut fixed) = (' ', None);
        for c in header[1..].split(" #").next()?.trim().chars() {
            match c {
                '-' | '+' => chomp = c,
                '1'..='9' => fixed = Some(indent + c.to_digit(10)? as usize),
                _ => return None,
            }
        }
        let mut content = fixed;
        let mut lines: Vec<String> = Vec::new();
        while let Some(row) = self.rows.get(self.at) {
            if !row.blank() {
                let want = *content.get_or_insert(row.indent);
                if row.indent < want || want <= indent {
                    break;
                }
            }
            let extra = content.map_or(0, |c| row.indent.saturating_sub(c));
            // Not `{:extra$}`: a width past 65535 panics.
            lines.push(if row.blank() && extra == 0 { String::new() } else { " ".repeat(extra) + row.text });
            self.at += 1;
        }
        let trailing = lines.iter().rev().take_while(|l| l.is_empty()).count();
        lines.truncate(lines.len() - trailing);
        let mut text = String::new();
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                let prev = &lines[i - 1];
                let plain = |s: &str| !s.is_empty() && !s.starts_with([' ', '\t']);
                if !(folded && plain(prev) && plain(l)) {
                    // Folded: an empty line after words is the break itself.
                    if !(folded && plain(prev) && l.is_empty()) {
                        text.push('\n');
                    }
                } else {
                    text.push(' ');
                }
            }
            text.push_str(l);
        }
        if !lines.is_empty() {
            match chomp {
                '-' => {}
                '+' => text.extend(std::iter::repeat_n('\n', trailing + 1)),
                _ => text.push('\n'),
            }
        }
        Some(Node::Text(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lrc::parse_lrc;

    // Test fixtures are original placeholder text, not real song lyrics.
    const SAMPLE: &str = "\
version: '1.0'
metadata:
  title: Paper Boats
  instrumental: false
plain: |-
  first row
  second row
lines:
- text: Yes, paper boats
  start_ms: 10000
  end_ms: 12500
  words:
  - text: 'Yes, '
    start_ms: 10000
  - text: 'paper '
    start_ms: 10400
  - text: boats
    start_ms: 11900
- start_ms: 20000
  words:
    - start_ms: 20100
      text: \"it\\u2019s \"
    - {}
  text: \"it\\u2019s 'so' \\\"On\\\" \\x41\\U0001F600\"
";

    fn text(src: &str) -> Vec<FileLine> {
        read(src).unwrap_or_else(|| panic!("not read: {src}"))
    }

    fn line(body: &str) -> String {
        text(&format!("lines:\n- start_ms: 1\n  text: {body}\n"))[0].text.clone()
    }

    #[test]
    fn reads_lines_and_words() {
        // The second line's list holds an empty mapping, which has no text.
        assert!(read(SAMPLE).is_none());
        let f = text(&SAMPLE.replace("    - {}\n", ""));
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].text.as_str(), f[0].start_s, f[0].end_s), ("Yes, paper boats", 10.0, Some(12.5)));
        assert_eq!(f[0].words, vec![("Yes, ".into(), 10.0), ("paper ".into(), 10.4), ("boats".into(), 11.9)]);
        assert_eq!(f[1].text, "it\u{2019}s 'so' \"On\" A\u{1F600}");
        assert_eq!(f[1].words, vec![("it\u{2019}s ".into(), 20.1)]);
    }

    #[test]
    fn reads_the_scalar_styles() {
        for (body, want) in [
            ("Yes", "Yes"),
            ("No", "No"),
            ("On", "On"),
            ("123", "123"),
            ("null", "null"),
            ("a # comment", "a"),
            ("a#b: c", "a#b: c"),
            ("'it''s here: #1'", "it's here: #1"),
            ("\"tab\\there \\ud83d\\ude00\" # after", "tab\there \u{1F600}"),
            ("a long line that\n    was folded\n\n    twice", "a long line that was folded\ntwice"),
            ("'quoted and\n    folded  \n\n    over lines'", "quoted and folded\nover lines"),
            ("\"escaped \\\n    break and\n    \\ a space\"", "escaped break and  a space"),
            (">-\n    folded block\n    of text", "folded block of text"),
            ("|-\n    kept\n    apart", "kept\napart"),
            ("|\n    one", "one\n"),
            ("紙の舟よ", "紙の舟よ"),
        ] {
            assert_eq!(line(body), want, "{body:?}");
        }
        // Indented sequences, and CRLF.
        let f = text("lines:\r\n  - text: a b\r\n    start_ms: 5\r\n    words:\r\n      -\r\n        text: a\r\n        start_ms: 5\r\n      - text: b\r\n        start_ms: 9\r\n  - text: ''\r\n    start_ms: 7000\r\n    words: []\r\nlater:\r\n  k: v\r\n");
        assert_eq!(f[0].words.len(), 2);
        assert_eq!((f[1].text.as_str(), f[1].words.len()), ("", 0));
    }

    #[test]
    fn places_words_in_the_line() {
        let at = |text: &str, words: &[&str]| {
            let words: Vec<(String, f64)> = words.iter().map(|w| (w.to_string(), 1.0)).collect();
            place(text, &words).map(|w| w.iter().map(|w| w.at).collect::<Vec<_>>())
        };
        assert_eq!(at("the sea, the SEA", &["The ", "sea ", "the ", "sea"]), Some(vec![0, 4, 9, 13]));
        // Without spaces, and words written without them.
        assert_eq!(at("紙の舟よ", &["紙", "の", "舟よ"]), Some(vec![0, 1, 2]));
        assert_eq!(at("paper boats", &["paper", "boats"]), Some(vec![0, 6]));
        assert_eq!(at("paper boats", &["paper, ", " ", "boats!"]), Some(vec![0, 6]));
        assert_eq!(at("paper boats", &["paper", "ships"]), None);
        assert_eq!(at("paper boats", &["boats", "paper"]), None);
        assert_eq!(at("x", &[]), None);
    }

    #[test]
    fn lines_that_do_not_match_get_no_words() {
        let file = text(&SAMPLE.replace("    - {}\n", ""));
        // Same words, punctuation and case aside; another line at the same
        // time; the same line 2 s away.
        let mut l = parse_lrc("[00:10.30]yes paper boats\n[00:15.00]something else\n[00:22.00]it\u{2019}s 'so' \"On\" A\u{1F600}\n");
        attach(&mut l, &file);
        assert_eq!(l.lines[0].words.len(), 3);
        assert_eq!(l.lines[0].sung_end_s, Some(12.5));
        assert!(l.lines[1].words.is_empty() && l.lines[2].words.is_empty());
    }

    #[test]
    fn a_very_deep_block_line_is_read() {
        let pad = " ".repeat(70_000);
        for head in ["|", ">"] {
            let f = text(&format!("lines:\n- start_ms: 1\n  text: {head}\n    a\n{pad}b\n"));
            assert!(f[0].text.len() > 69_000 && f[0].text.ends_with("b\n"), "{head}");
        }
        // Spaces alone, as a blank row in the block.
        assert!(read(&format!("lines:\n- start_ms: 1\n  text: |\n    a\n{pad}\n    b\n")).is_some());
    }

    #[test]
    fn mangled_files_never_panic() {
        let sample = SAMPLE.replace("    - {}\n", "");
        let block = "lines:\n- text: |-\n    paper boats\n\n    go\n  start_ms: 10000\n  words:\n  - text: >2\n      paper\n    start_ms: 10000\n";
        let lrc = parse_lrc("[00:10.00]Yes, paper boats\n[00:10.50]paper boats go\n[00:20.00]it\u{2019}s 'so' \"On\" A\u{1F600}\n");
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        for i in 0..40_000 {
            let src = crate::lrc::mutate(if i % 2 == 0 { &sample } else { block }, &mut seed);
            if let Some(file) = read(&src) {
                attach(&mut lrc.clone(), &file);
            }
        }
    }

    fn file_line(text: &str, start_s: f64) -> FileLine {
        FileLine { text: text.into(), start_s, end_s: None, words: vec![(text.into(), start_s)] }
    }

    #[test]
    fn a_repeated_line_goes_to_the_repeat_nearest_in_time() {
        let mut l = parse_lrc("[00:10.000]go\n[00:10.800]go\n");
        attach(&mut l, &[file_line("go", 10.8)]);
        assert!(l.lines[0].words.is_empty());
        assert_eq!(l.lines[1].words[0].time_s, 10.8);
        // Both there, all 0.7 s late: both pair, in order.
        let mut l = parse_lrc("[00:10.000]go\n[00:10.800]go\n");
        attach(&mut l, &[file_line("go", 10.7), file_line("go", 11.5)]);
        assert_eq!((l.lines[0].words[0].time_s, l.lines[1].words[0].time_s), (10.7, 11.5));
        // Order is kept on both sides.
        assert_eq!(pair(&[("a", 1.0), ("b", 1.2)], &[("b", 1.0), ("a", 1.2)], 1.0).len(), 1);
        assert_eq!(pair(&[("", 1.0), ("a", 1.0)], &[("", 1.0), ("a", 1.0)], 1.0), vec![(1, 1)]);
    }

    /// A file line of these words.
    fn sung(words: &[(&str, f64)]) -> FileLine {
        let text = words.iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
        let start_s = words[0].1;
        FileLine { text, start_s, end_s: Some(words[words.len() - 1].1 + 0.5), words: words.iter().map(|&(t, s)| (t.to_string(), s)).collect() }
    }

    fn times(l: &Lyrics, i: usize) -> Vec<(usize, f64)> {
        l.lines[i].words.iter().map(|w| (w.at, w.time_s)).collect()
    }

    fn taken(src: &str, file: &[FileLine]) -> Lyrics {
        let before = parse_lrc(src);
        let mut l = before.clone();
        attach(&mut l, file);
        // Text and line times stay.
        assert!(before.lines.len() == l.lines.len() && before.lines.iter().zip(&l.lines).all(|(a, b)| a.text == b.text && a.time_s == b.time_s));
        l
    }

    #[test]
    fn lines_cut_otherwise_get_their_words_by_letters() {
        // One file line, two of ours.
        let file = [sung(&[("small", 10.0), ("green", 10.5), ("lamp", 12.0), ("glows", 12.5)])];
        let l = taken("[00:10.00]Small green\n[00:12.00]lamp glows\n", &file);
        assert_eq!(times(&l, 0), [(0, 10.0), (6, 10.5)]);
        assert_eq!(times(&l, 1), [(0, 12.0), (5, 12.5)]);
        // The file line ends with its last word, so only the second line's end is known.
        assert_eq!((l.lines[0].sung_end_s, l.lines[1].sung_end_s), (None, Some(13.0)));
        // Two file lines, one of ours.
        let file = [sung(&[("small", 10.0), ("green", 10.5)]), sung(&[("lamp", 12.0), ("glows", 12.5)])];
        let l = taken("[00:10.00]small green, (lamp) glows\n", &file);
        assert_eq!(times(&l, 0), [(0, 10.0), (6, 10.5), (14, 12.0), (20, 12.5)]);
        assert_eq!(l.lines[0].sung_end_s, Some(13.0));
    }

    #[test]
    fn words_spelled_otherwise_get_their_times() {
        // Written apart here and together there, and the other way round.
        let l = taken("[00:10.00]ku tanam padi\n", &[sung(&[("kutanam", 10.0), ("padi", 11.0)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (9, 11.0)]);
        let l = taken("[00:10.00]kutanam padi\n", &[sung(&[("ku", 10.0), ("tanam", 10.4), ("padi", 11.0)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (2, 10.4), (8, 11.0)]);
        // A letter left out at a word's start: its time is the word's.
        let l = taken("[00:10.00]blue sttone river\n", &[sung(&[("blue", 10.0), ("tone", 11.0), ("river", 12.0)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (5, 11.0), (12, 12.0)]);
        // A word of theirs that ours lacks is passed over.
        let l = taken("[00:10.00]seven paper lanterns\n", &[sung(&[("seven", 10.0), ("oh", 10.5), ("paper", 11.0), ("lanterns", 12.0)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (6, 11.0), (12, 12.0)]);
        // Japanese, a word to a character or two.
        let l = taken("[00:10.00]青い空\n[00:11.00]白\n", &[sung(&[("青", 10.0), ("い", 10.3), ("空", 10.6), ("白", 11.0)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (1, 10.3), (2, 10.6)]);
        // Too short to trust.
        assert!(l.lines[1].words.iter().all(|w| w.time_s == 11.0));
    }

    #[test]
    fn repeats_take_the_words_of_their_own_time() {
        let la: Vec<(&str, f64)> = (0..8).map(|i| ("la", 10.0 + f64::from(i))).collect();
        let l = taken("[00:12.00]la la\n[00:14.00]la la\n", &[sung(&la)]);
        assert_eq!(times(&l, 0), [(0, 12.0), (3, 13.0)]);
        assert_eq!(times(&l, 1), [(0, 14.0), (3, 15.0)]);
        // A word goes to one line.
        let l = taken("[00:10.00]one tin\n[00:10.50]one tin\n", &[sung(&[("one", 10.0), ("tin", 10.4)])]);
        assert_eq!(times(&l, 0), [(0, 10.0), (4, 10.4)]);
        assert!(l.lines[1].words.is_empty());
    }

    #[test]
    fn different_words_are_not_taken() {
        let none = |src: &str, file: &[FileLine]| assert!(taken(src, file).lines.iter().all(|x| x.words.is_empty()), "{src}");
        // Under four in five of ours, then of theirs.
        none("[00:10.00]small green lamp\n", &[sung(&[("small", 10.0), ("brown", 10.5), ("door", 11.0)])]);
        none("[00:10.00]red sun\n", &[sung(&[("red", 10.0), ("balloon", 10.4), ("sun", 11.0)])]);
        // Under three letters, and out of the line's time.
        none("[00:10.00]go\n", &[sung(&[("g", 10.0), ("o", 10.1)])]);
        none("[00:10.00]far shore\n", &[sung(&[("far", 40.0), ("shore", 41.0)])]);
        // The first word starts too long after the line.
        none("[00:10.00]far shore\n", &[sung(&[("far", 12.0), ("shore", 13.0)])]);
        // Words a paired line has are its own.
        let file = [sung(&[("far", 10.0), ("shore", 10.2)])];
        let l = taken("[00:10.00]far shore\n[00:10.40]far, shore\n", &file);
        assert_eq!(l.lines.iter().filter(|x| !x.words.is_empty()).count(), 1);
    }

    #[test]
    fn hostile_words_don_t_panic_or_take_long() {
        let odd = [
            sung(&[("İǅ", f64::MAX), ("ﬁ…", 0.0), ("", 1.0), ("  ", 2.0), ("é𝔘𝔫𝔦", -5.0), ("x", f64::NAN), ("青", f64::INFINITY)]),
            FileLine { text: String::new(), start_s: 9.0, end_s: Some(-1.0), words: vec![("abc".into(), 10.0), ("abc".into(), 3.0), ("abc".into(), 10.0)] },
        ];
        taken("[00:10.00]İǅ ﬁ abc 青\n[00:10.00]abc abc\n[00:01.00]é𝔘𝔫𝔦 abc\n[600:00.00]abcabc\n", &odd);
        taken("[offset:-600000]\n[00:00.00]abc abc abc\n", &odd);
        // The most lines, long ones, and as many words as fit, all at once.
        let src = format!("[00:10.00]{}\n", "ab".repeat(250)).repeat(5_000);
        let mut l = parse_lrc(&src);
        let file: Vec<FileLine> = (0..80).map(|_| FileLine { text: String::new(), start_s: 10.0, end_s: None, words: vec![("ba".into(), 10.0); 500] }).collect();
        let began = std::time::Instant::now();
        attach(&mut l, &file);
        let took = began.elapsed();
        assert!(took.as_millis() < if cfg!(debug_assertions) { 5_000 } else { 200 }, "{took:?}");
        // Lines as long as are looked through, none matching: the song's share
        // of the work runs out.
        let mut l = parse_lrc(&src);
        let file = [FileLine { text: String::new(), start_s: 10.0, end_s: None, words: vec![("zz".into(), 10.0); 250] }];
        let began = std::time::Instant::now();
        attach(&mut l, &file);
        let took = began.elapsed();
        assert!(took.as_millis() < if cfg!(debug_assertions) { 5_000 } else { 200 }, "{took:?}");
        // And short ones, each with words of its own.
        let src: String = (0..5_000).map(|i| format!("[{:02}:{:02}.00]abc def ghi\n", i / 60, i % 60)).collect();
        let mut l = parse_lrc(&src);
        let file: Vec<FileLine> = (0..5_000).map(|i| sung(&[("abcdef", f64::from(i)), ("ghij", f64::from(i) + 0.5)])).collect();
        let began = std::time::Instant::now();
        attach(&mut l, &file);
        let took = began.elapsed();
        assert!(took.as_millis() < if cfg!(debug_assertions) { 5_000 } else { 200 }, "{took:?}");
        assert!(l.lines.iter().filter(|x| !x.words.is_empty()).count() > 4_900);
    }

    #[test]
    fn thousands_of_lines_pair_quickly() {
        let began = std::time::Instant::now();
        let long = "la ".repeat(150);
        let (a, b): (Vec<String>, Vec<String>) = (0..5000).map(|i| (format!("{long}{i}a"), format!("{long}{i}b"))).unzip();
        fn at(v: &[String]) -> Vec<(&str, f64)> {
            v.iter().map(|t| (t.as_str(), 10.0)).collect()
        }
        assert!(pair(&at(&a), &at(&b), 1.0).is_empty());
        let same = vec![("go", 10.0); 5000];
        assert_eq!(pair(&same, &same, 1.0).len(), 5000);
        assert!(began.elapsed().as_secs() < 10);
    }

    #[test]
    fn hostile_and_cut_off_files_are_refused_without_a_panic() {
        for i in 0..=SAMPLE.len() {
            if SAMPLE.is_char_boundary(i) {
                let _ = read(&SAMPLE[..i]);
                let _ = read(&SAMPLE[i..]);
            }
        }
        for bad in [
            "",
            "lines: 5",
            "- a",
            "lines:\n- text: &a x\n  start_ms: 1\n",
            "lines:\n- text: [a, b]\n  start_ms: 1\n",
            "lines:\n- text: \"never closed\n  start_ms: 1\n",
            "lines:\n- text: \"\\uD800 alone\"\n  start_ms: 1\n",
            "lines:\n- text: 'a' b\n  start_ms: 1\n",
            "lines:\n- text: a\n  start_ms: soon\n",
        ] {
            assert!(read(bad).is_none(), "{bad:?}");
        }
        let deep: String = (0..200).map(|i| format!("{:i$}k:\n", "")).collect();
        assert!(read(&deep).is_none());
        assert!(read(&format!("lines:\n{}", "- ".repeat(10_000))).is_none());
        assert!(read(&"a: b\n".repeat(MAX_BYTES / 4)).is_none());
    }
}
