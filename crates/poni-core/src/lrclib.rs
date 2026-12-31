//! LRCLIB (https://lrclib.net) request building and response parsing.
//!
//! LRCLIB is a free, open lyrics database with an open API (no key; a
//! descriptive User-Agent is requested). HTTP itself lives in the Windows
//! crate; this module only builds URLs, cleans up messy media metadata and
//! picks the best record.

use crate::lrc::{has_offset, parse_lrc, to_lrc, Lyrics, Word};
use crate::lyricsfile;
use crate::urlenc::with_query;
use serde::{Deserialize, Serialize};

pub const API_BASE: &str = "https://lrclib.net/api";

/// Lyrics with fewer lines of text than this are stubs (a title, a lone
/// "♪"), not lyrics to show.
pub const MIN_LINES: usize = 4;

/// Synced lyrics stay in sync only when the record is about as long as what
/// plays; a music video with an intro or a radio edit would otherwise light
/// up the wrong lines.
pub const MAX_SYNC_DRIFT_S: f64 = 6.0;

/// Lowest [`match_score`] that counts as the same song.
pub const MIN_SCORE: i32 = 40;

/// Separators between artist and song in video titles: hyphen, en dash, em dash.
const SEPARATORS: [&str; 3] = [" - ", " \u{2013} ", " \u{2014} "];

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TrackQuery {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Whole seconds; 0 when unknown.
    pub duration_s: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LrclibRecord {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub track_name: String,
    #[serde(default)]
    pub artist_name: String,
    #[serde(default)]
    pub album_name: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub instrumental: bool,
    #[serde(default)]
    pub plain_lyrics: Option<String>,
    #[serde(default)]
    pub synced_lyrics: Option<String>,
    /// The same lyrics with every word's time, in YAML. Read as a reply comes
    /// in (`absorb_words` puts the words into `synced_lyrics`) and never kept.
    #[serde(default, skip_serializing, deserialize_with = "text_or_nothing")]
    pub lyricsfile: Option<String>,
}

/// A string, or nothing for anything else: an odd `lyricsfile` doesn't lose
/// the record.
fn text_or_nothing<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Some(s),
        _ => None,
    })
}

impl LrclibRecord {
    pub fn has_synced(&self) -> bool {
        self.synced_lyrics.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
    pub fn has_plain(&self) -> bool {
        self.plain_lyrics.as_deref().is_some_and(|s| !s.trim().is_empty())
    }
    /// Whether the synced lyrics have their words' times ([`Lyrics::has_words`]).
    pub fn has_words(&self) -> bool {
        self.synced_lyrics.as_deref().is_some_and(|s| parse_lrc(s).has_words())
    }
    /// Move the reply's `lyricsfile` word times into `synced_lyrics`, as
    /// enhanced LRC; the text and the lines' times stay as they were.
    fn absorb_words(&mut self) {
        let Some(file) = self.lyricsfile.take() else { return };
        let Some(src) = self.synced_lyrics.as_deref() else { return };
        // With an `[offset:]`, it isn't known whether the file's times have it.
        if has_offset(src) {
            return;
        }
        let Some(lines) = lyricsfile::read(&file) else { return };
        let mut l = parse_lrc(src);
        if l.synced && lines.iter().any(|x| !x.words.is_empty()) {
            lyricsfile::attach(&mut l, &lines);
            self.write_words(&l);
        }
    }
    /// Write `timed` as the synced lyrics, when it has words and reads back
    /// with the same text at the same times.
    fn write_words(&mut self, timed: &Lyrics) -> bool {
        let mut timed = timed.clone();
        timed.drop_late_words();
        if timed.lines.iter().all(|x| x.words.is_empty()) {
            return false;
        }
        self.rewrite(&timed)
    }
    /// Take the words' times out of the synced lyrics; without any, not a
    /// byte changes. A line starting with `[` keeps one at its own start
    /// ([`to_lrc`]), which fills like a guess. `false`: they couldn't be
    /// taken out, and nothing changed.
    #[must_use]
    pub fn drop_words(&mut self) -> bool {
        let Some(src) = self.synced_lyrics.as_deref() else { return true };
        let mut l = parse_lrc(src);
        if l.lines.iter().all(|x| x.words.is_empty()) {
            return true;
        }
        for line in &mut l.lines {
            line.words.clear();
            line.sung_end_s = None;
        }
        self.rewrite(&l)
    }
    /// Write `new` as the synced lyrics, when it reads back with the same text
    /// at the same times.
    fn rewrite(&mut self, new: &Lyrics) -> bool {
        let Some(src) = self.synced_lyrics.as_deref() else { return false };
        let out = to_lrc(new);
        let (old, new) = (parse_lrc(src), parse_lrc(&out));
        let same = old.synced == new.synced
            && old.lines.len() == new.lines.len()
            && old.lines.iter().zip(&new.lines).all(|(a, b)| a.text == b.text && (a.time_s - b.time_s).abs() < 0.001);
        if same {
            self.synced_lyrics = Some(out);
        }
        same
    }
    /// Synced lyrics with at least [`MIN_LINES`] timed lines of text.
    pub fn has_full_synced(&self) -> bool {
        self.synced_lyrics.as_deref().is_some_and(|s| {
            let l = parse_lrc(s);
            l.synced && l.text_lines() >= MIN_LINES && spans_song(&l, self.duration)
        })
    }
    /// Synced lyrics, enough lines of them, all in the song's first part
    /// ([`spans_song`]): a broken copy.
    pub fn squeezed(&self) -> bool {
        self.synced_lyrics.as_deref().is_some_and(|s| {
            let l = parse_lrc(s);
            l.synced && l.text_lines() >= MIN_LINES && !spans_song(&l, self.duration)
        })
    }
    /// Plain lyrics with at least [`MIN_LINES`] lines of text.
    pub fn has_full_plain(&self) -> bool {
        self.plain_lyrics.as_deref().is_some_and(|s| s.lines().filter(|l| !l.trim().is_empty()).count() >= MIN_LINES)
    }
    /// Lyrics written in another script than Latin: at least one line of text
    /// in five (synced lines if it has them, else plain) holds a letter that
    /// isn't Latin (Hangul, kana, Han, Cyrillic, Arabic, Thai, ...). A K-pop
    /// song with its English hook still counts; a translation does not.
    pub fn foreign_script(&self) -> bool {
        let text = if self.has_synced() { &self.synced_lyrics } else { &self.plain_lyrics };
        let (mut lines, mut foreign) = (0, 0);
        for l in parse_lrc(text.as_deref().unwrap_or("")).lines {
            if !l.text.trim().is_empty() {
                lines += 1;
                foreign += usize::from(l.text.chars().any(|c| c.is_alphabetic() && !is_latin(c)));
            }
        }
        lines > 0 && foreign * 5 >= lines
    }
}

/// A letter of the Latin script: ASCII, accented, IPA and the modifier
/// apostrophes, and the fullwidth forms.
fn is_latin(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(c, '\u{AA}'..='\u{2FF}' | '\u{1E00}'..='\u{1EFF}' | '\u{FF21}'..='\u{FF3A}' | '\u{FF41}'..='\u{FF5A}')
}

/// Whether synced lines reach far enough into a `record_s`-second song:
/// some copies on LRCLIB squeeze every line into the first minute (Dewa
/// 19's "Separuh Nafas": 28 lines by 0:58 of 3:42), so they race ahead and
/// end while the song plays on. Short or unknown lengths pass.
pub fn spans_song(l: &Lyrics, record_s: Option<f64>) -> bool {
    let Some(d) = record_s.filter(|d| *d >= 60.0) else { return true };
    let last = l.lines.iter().filter(|x| !x.text.trim().is_empty()).map(|x| x.time_s).fold(0.0, f64::max);
    last >= d * MIN_SPAN
}

/// How far into the song the last sung line must come, at least.
pub const MIN_SPAN: f64 = 0.4;

/// Whether lyrics timed for a `record_s`-second recording line up with a
/// `playing_s`-second track. Unknown lengths pass.
pub fn timing_fits(record_s: Option<f64>, playing_s: u32) -> bool {
    match record_s {
        Some(d) if d > 0.0 && playing_s > 0 => (d - playing_s as f64).abs() <= MAX_SYNC_DRIFT_S,
        _ => true,
    }
}

/// `/api/get` — exact signature match (title, artist, album, duration ±2 s).
pub fn get_url(q: &TrackQuery) -> String {
    let dur = if q.duration_s > 0 { q.duration_s.to_string() } else { String::new() };
    with_query(
        &format!("{API_BASE}/get"),
        &[("track_name", &q.title), ("artist_name", &q.artist), ("album_name", &q.album), ("duration", &dur)],
    )
}

/// `/api/search` — fuzzy fallback by title + artist.
pub fn search_url(q: &TrackQuery) -> String {
    with_query(&format!("{API_BASE}/search"), &[("track_name", &q.title), ("artist_name", &q.artist)])
}

pub fn parse_get(json: &str) -> Result<LrclibRecord, String> {
    let mut record: LrclibRecord = serde_json::from_str(json).map_err(|e| e.to_string())?;
    record.absorb_words();
    Ok(record)
}

/// The search hits worth ranking: LRCLIB's own best come first.
const MAX_HITS: usize = 50;

/// Search hits; one that can't be read (a null name, an id that isn't a
/// whole number) is passed over instead of failing the whole reply.
pub fn parse_search(json: &str) -> Result<Vec<LrclibRecord>, String> {
    let rows: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let hits = rows.into_iter().take(MAX_HITS).filter_map(|r| serde_json::from_value::<LrclibRecord>(r).ok());
    Ok(hits
        .map(|mut r| {
            r.absorb_words();
            r
        })
        .collect())
}

/// `/api/get/<id>`: one record by its id.
pub fn id_url(id: i64) -> String {
    format!("{API_BASE}/get/{id}")
}

/// Another copy's words are borrowed only when the two recordings are this
/// close in length, the lines start this close, and this share of the shown
/// lines is found in the other copy.
const BORROW_DRIFT_S: f64 = 2.0;
const BORROW_START_S: f64 = 1.0;
const BORROW_SHARE: f64 = 0.8;

/// Give `shown`'s lines that have no words those of `other`, another copy of
/// the same song with the same lines: the shown text and line times stay, the
/// words move with their line's start. `false` when nothing was taken.
pub fn borrow_words(shown: &mut LrclibRecord, other: &LrclibRecord) -> bool {
    let (Some(a), Some(b)) = (shown.duration, other.duration) else { return false };
    let q = TrackQuery { title: shown.track_name.clone(), artist: shown.artist_name.clone(), album: String::new(), duration_s: a.round().max(0.0) as u32 };
    if (a - b).abs() > BORROW_DRIFT_S || !same_song(&q, other) {
        return false;
    }
    let (Some(src), Some(from)) = (shown.synced_lyrics.as_deref(), other.synced_lyrics.as_deref()) else { return false };
    let (mut l, from) = (parse_lrc(src), parse_lrc(from));
    if !l.synced || !from.synced {
        return false;
    }
    fn at(x: &Lyrics) -> Vec<(&str, f64)> {
        x.lines.iter().map(|x| (x.text.as_str(), x.time_s)).collect()
    }
    let pairs = lyricsfile::pair(&at(&l), &at(&from), BORROW_START_S);
    if (pairs.len() as f64) < l.text_lines() as f64 * BORROW_SHARE {
        return false;
    }
    let mut took = false;
    for (i, j) in pairs {
        let theirs = &from.lines[j];
        if !l.lines[i].words.is_empty() || theirs.words.is_empty() {
            continue;
        }
        let shift = l.lines[i].time_s - theirs.time_s;
        // The same writing: the same places.
        if theirs.text == l.lines[i].text {
            let words = theirs.words.iter().map(|w| Word { at: w.at, time_s: (w.time_s + shift).max(0.0) }).collect();
            took |= l.lines[i].set_words(words, theirs.sung_end_s.map(|e| e + shift));
            continue;
        }
        // Their words, found again in the shown line's own writing.
        let chars: Vec<char> = theirs.text.chars().collect();
        let ends = theirs.words.iter().skip(1).map(|w| w.at).chain([chars.len()]);
        let words: Vec<(String, f64)> = theirs
            .words
            .iter()
            .zip(ends)
            .map(|(w, end)| (chars[w.at.min(end)..end].iter().collect(), (w.time_s + shift).max(0.0)))
            .collect();
        if let Some(words) = lyricsfile::place(&l.lines[i].text, &words) {
            took |= l.lines[i].set_words(words, theirs.sung_end_s.map(|e| e + shift));
        }
    }
    took && shown.write_words(&l)
}

/// Pick the best search hit: prefer synced lyrics, close duration and a
/// matching normalised title/artist. Stubs (see [`MIN_LINES`]) never win.
pub fn best_match<'a>(records: &'a [LrclibRecord], q: &TrackQuery) -> Option<&'a LrclibRecord> {
    records
        .iter()
        .filter_map(|r| {
            let synced = r.has_full_synced();
            if !(synced || r.has_full_plain() || r.instrumental) {
                return None;
            }
            match_score(q, &r.track_name, &r.artist_name, r.duration, synced).map(|s| (s, r))
        })
        .max_by_key(|(s, _)| *s)
        .filter(|(s, _)| *s >= MIN_SCORE)
        .map(|(_, r)| r)
}

/// Every search hit that [`best_match`] would accept, best first: the copies
/// to offer when the shown one has the wrong lyrics.
pub fn ranked<'a>(records: &'a [LrclibRecord], q: &TrackQuery) -> Vec<&'a LrclibRecord> {
    let mut hits: Vec<(i32, &LrclibRecord)> = records
        .iter()
        .filter_map(|r| {
            let synced = r.has_full_synced();
            if !(synced || r.has_full_plain() || r.instrumental) {
                return None;
            }
            match_score(q, &r.track_name, &r.artist_name, r.duration, synced).filter(|s| *s >= MIN_SCORE).map(|s| (s, r))
        })
        .collect();
    // Stable: equal scores keep LRCLIB's order, as `best_match` does.
    hits.sort_by_key(|(s, _)| std::cmp::Reverse(*s));
    let mut seen = Vec::new();
    hits.into_iter().filter(|(_, r)| r.id == 0 || !seen.contains(&r.id) && { seen.push(r.id); true }).map(|(_, r)| r).collect()
}

/// The song in its own language, when `shown` is in Latin letters but most
/// copies of the same song aren't: LRCLIB sometimes holds an English
/// translation under the same title, artist and length, and `/api/get`
/// answers with it. `shown` counts as one vote for Latin. A copy that would
/// lose full synced lyrics is never returned.
pub fn original<'a>(records: &'a [LrclibRecord], q: &TrackQuery, shown: &LrclibRecord) -> Option<&'a LrclibRecord> {
    if shown.instrumental || shown.foreign_script() {
        return None;
    }
    let (foreign, latin): (Vec<&LrclibRecord>, Vec<&LrclibRecord>) =
        ranked(records, q).into_iter().filter(|r| !r.instrumental && same_song(q, r)).partition(|r| r.foreign_script());
    let latin = 1 + latin.iter().filter(|r| r.id == 0 || r.id != shown.id).count();
    if foreign.len() <= latin {
        return None;
    }
    foreign.into_iter().find(|r| !shown.has_full_synced() || r.has_full_synced())
}

/// Strict enough to vote on a song's language, so covers and other songs
/// don't: the same title (also without a bracketed part, "Song (other name)"),
/// the artist's name when the query has one, and about the same length when
/// both are known.
fn same_song(q: &TrackQuery, r: &LrclibRecord) -> bool {
    let bare = |s: &str| fold(s.split(['(', '[']).next().unwrap_or(s));
    let title = fold(&r.track_name) == fold(&q.title) || !bare(&q.title).is_empty() && bare(&r.track_name) == bare(&q.title);
    let (want, have) = (fold(&primary_artist(&q.artist)), fold(&r.artist_name));
    let holds = |a: &str, b: &str| !b.is_empty() && format!(" {a} ").contains(&format!(" {b} "));
    let artist = want.is_empty() || holds(&have, &want) || holds(&want, &have);
    title && artist && timing_fits(r.duration, q.duration_s)
}

/// The copy to show next when `current` has the wrong lyrics: the best one
/// not tried yet (`tried`), else, all tried, the best other than `current`
/// (round again). The new list of tried ids comes with it; `None` when no
/// other copy exists.
pub fn next_copy<'a>(ranked: &[&'a LrclibRecord], current: i64, tried: &[i64]) -> Option<(&'a LrclibRecord, Vec<i64>)> {
    let mut tried = tried.to_vec();
    if current != 0 && !tried.contains(&current) {
        tried.push(current);
    }
    if let Some(r) = ranked.iter().find(|r| r.id != current && !tried.contains(&r.id)) {
        return Some((r, tried));
    }
    let r = ranked.iter().find(|r| r.id != current)?;
    Some((r, if current != 0 { vec![current] } else { Vec::new() }))
}

/// How well a candidate fits the query; `None` when the title doesn't match
/// at all. Title, artist, duration and synced lyrics add up; compare with
/// [`MIN_SCORE`].
pub fn match_score(q: &TrackQuery, title: &str, artist: &str, duration_s: Option<f64>, synced: bool) -> Option<i32> {
    let want_title = fold(&q.title);
    let want_artist = fold(&q.artist);
    let t = fold(title);
    let a = fold(artist);
    let mut score = 0i32;
    if t.is_empty() || want_title.is_empty() {
        return None;
    } else if t == want_title {
        score += 40;
    } else if t.contains(&want_title) || want_title.contains(&t) {
        score += 20;
    } else {
        return None;
    }
    if !want_artist.is_empty() {
        if a == want_artist {
            score += 30;
        } else if !a.is_empty() && (a.contains(&want_artist) || want_artist.contains(&a)) {
            score += 15;
        }
    }
    if q.duration_s > 0 {
        if let Some(d) = duration_s {
            let diff = (d - q.duration_s as f64).abs();
            if diff <= 2.0 {
                score += 25;
            } else if diff <= 6.0 {
                score += 10;
            } else if diff > 20.0 {
                score -= 30;
            }
        }
    }
    if synced {
        score += 20;
    }
    Some(score)
}

/// Lowercase, strip punctuation and collapse whitespace for comparisons.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Clean media metadata coming from players and browsers so it matches the
/// database: strips "(Official Video)", "[4K UPGRADE]", "M/V", "[Lyrics]",
/// "[Sub Thai]", "(Lirik dan Terjemahan)", "- Remastered 2011",
/// "VEVO"/" - Topic" channel suffixes, and splits
/// "Artist - Title" (or "Title – Artist") titles that browsers report with
/// the channel as artist.
pub fn normalize_query(q: &TrackQuery) -> TrackQuery {
    let mut artist = q.artist.trim().to_string();
    let mut title = q.title.trim().to_string();

    for suffix in [" - Topic", "VEVO", "Vevo", " Official"] {
        if let Some(stripped) = artist.strip_suffix(suffix) {
            artist = stripped.trim().to_string();
        }
    }

    // "Artist - Title" or "Title – Artist" in the title (YouTube/browser sessions).
    if let Some((left, right)) = split_title(&title) {
        if artist.is_empty() || names_artist(left, &artist) {
            (artist, title) = (strip_decorations(left), right.to_string());
        } else if is_artist(right, &artist) {
            (artist, title) = (strip_decorations(right), left.to_string());
        }
    }

    let title = clean_title(&title);
    let album = strip_decorations(&q.album);
    TrackQuery { title, artist, album, duration_s: q.duration_s }
}

/// A song name without upload noise, "feat." parts or wrapping quotes.
fn clean_title(s: &str) -> String {
    let mut title = strip_decorations(s);
    // Remove "feat." parts from the title; LRCLIB keys usually omit them.
    // ASCII-only matching keeps byte offsets valid for the original string
    // (`to_lowercase` changes the length of e.g. "İ" and the Kelvin sign).
    for marker in ["(feat.", "(ft.", "[feat.", "[ft.", "feat.", "ft.", "(with "] {
        if let Some(i) = find_marker(&title, marker) {
            title = title[..i].trim().to_string();
        }
    }
    unquote(&title)
}

/// The first credited artist ("A, B & C" → "A").
pub fn primary_artist(artist: &str) -> String {
    artist
        .split([',', '&', ';', '/'])
        .next()
        .unwrap_or(artist)
        .split(" x ")
        .next()
        .unwrap_or(artist)
        .trim()
        .to_string()
}

/// For a browser tab whose channel names neither side of "A - B" (a lyric
/// channel, a record label): the title read as "Artist - Song", the usual
/// order, then as "Song - Artist", to try in turn when the query as reported
/// finds nothing. Only for browser sessions: player titles like
/// "Song - Live" have no artist in them.
pub fn title_guesses(q: &TrackQuery) -> Vec<TrackQuery> {
    let Some((left, right)) = split_title(&q.title) else { return Vec::new() };
    [(left, right), (right, left)]
        .into_iter()
        .filter_map(|(artist, song)| {
            let artist = strip_decorations(artist);
            let title = clean_title(song);
            (!artist.is_empty() && !title.is_empty())
                .then(|| TrackQuery { title, artist, album: String::new(), duration_s: q.duration_s })
        })
        .collect()
}

/// The title split at its first artist/song separator.
fn split_title(title: &str) -> Option<(&str, &str)> {
    SEPARATORS
        .iter()
        .filter_map(|sep| title.find(sep).map(|i| (i, sep.len())))
        .min_by_key(|(i, _)| *i)
        .map(|(i, n)| (title[..i].trim(), title[i + n..].trim()))
        .filter(|(l, r)| !l.is_empty() && !r.is_empty())
}

/// Folded and without spaces: channel names are often "TheLanterns".
fn squash(s: &str) -> String {
    fold(s).replace(' ', "")
}

/// Whether the left side of "A - B" names `artist` (often the channel:
/// "TheLanternsVEVO", "The Lanterns Music").
fn names_artist(side: &str, artist: &str) -> bool {
    let (side, artist) = (squash(&strip_decorations(side)), squash(artist));
    !side.is_empty() && !artist.is_empty() && (artist.contains(&side) || side.contains(&artist))
}

/// Whether the right side of "A - B" is the artist itself, so the title is
/// "Song – Artist". Stricter than [`names_artist`]: "Song - Band Remix" by
/// "Band" stays one title.
fn is_artist(side: &str, artist: &str) -> bool {
    let (side, artist) = (squash(&strip_decorations(side)), squash(artist));
    !side.is_empty() && (side == artist || artist.starts_with(&side))
}

/// Words that mark a bracketed part ("(Official Video)", "[4K UPGRADE]") as
/// upload noise rather than part of the song's name.
const NOISE_WORDS: &[&str] = &[
    "official", "oficial", "officiel", "video", "videoclip", "lyric", "lyrics", "lirik", "visualizer", "visualiser",
    "audio", "hd", "hq", "4k", "8k", "mv", "explicit",
    // Lyrics, subtitles and translations on fan and label uploads: "[Sub Thai]",
    // "(Lirik dan Terjemahan)", "[Vietsub]", "(Legendado)", "(Letra)".
    "letra", "paroles", "testo", "romanized", "romaji", "sub", "subs", "subbed", "subtitle", "subtitles", "subtitled",
    "subtítulos", "engsub", "thaisub", "indosub", "subindo", "vietsub", "terjemahan", "translation", "translated",
    "legendado", "legendada", "subtitulado", "subtitulada", "traducida", "traducido", "traducción", "tradução",
    "traduction", "traduzione", "übersetzung",
];

/// The same tags where words aren't split by spaces, found anywhere in the
/// bracket: Thai "ซับไทย" (Thai subs), "แปลไทย" / "คำแปล" (translation),
/// "เนื้อเพลง" (lyrics); Korean "자막" (subtitles), "가사" (lyrics), "해석" /
/// "번역" (translation); Chinese and Japanese "字幕" / "中字" (subtitles),
/// "歌詞" / "歌词" (lyrics), "和訳" / "翻譯" / "翻译" (translation). Vietnamese
/// "lời bài hát" (lyrics) is a phrase.
const NOISE_PARTS: &[&str] = &[
    "ซับไทย", "แปลไทย", "คำแปล", "เนื้อเพลง", "자막", "가사", "해석", "번역", "字幕", "中字", "歌詞", "歌词", "和訳", "翻譯", "翻译",
    "lời bài hát",
];

/// Unbracketed tags at the end of a title ("GANGNAM STYLE M/V"). Single words
/// like "Video" are left alone: "Home Video" is a song. Longer tags come
/// before the tags they end with.
const NOISE_TAILS: &[&str] = &[
    " official music video",
    " official lyric video",
    " official video",
    " official audio",
    " official mv",
    " lyric video",
    " m/v",
    " mv",
    " lirik dan terjemahan",
    " lirik terjemahan",
    " lyrics + vietsub",
    " sub thai",
    " thai sub",
    " sub indo",
    " indo sub",
    " eng sub",
    " engsub",
    " thaisub",
    " indosub",
    " vietsub",
];

fn is_noise(inner: &str) -> bool {
    let f = fold(inner);
    // Thai tone marks aren't alphanumeric, so `fold` would split "เนื้อเพลง":
    // match the parts against the bracket as written.
    let lower = inner.to_lowercase();
    f.contains("remaster")
        || f == "m v"
        || f.split(' ').any(|w| NOISE_WORDS.contains(&w))
        || NOISE_PARTS.iter().any(|p| lower.contains(p))
}

fn strip_decorations(s: &str) -> String {
    let mut out = s.trim().to_string();
    // Bracketed noise anywhere: (Official Video), [Lyrics], (4K Remaster), …
    'groups: loop {
        for (open, close) in [('(', ')'), ('[', ']'), ('\u{3010}', '\u{3011}')] {
            let mut end = out.len();
            while let Some(a) = out[..end].rfind(open) {
                let inner_start = a + open.len_utf8();
                if let Some(len) = out[inner_start..].find(close) {
                    if is_noise(&out[inner_start..inner_start + len]) {
                        let rest = &out[inner_start + len + close.len_utf8()..];
                        out = format!("{} {}", out[..a].trim_end(), rest.trim_start()).trim().to_string();
                        continue 'groups;
                    }
                }
                end = a;
            }
        }
        break;
    }
    // "Song | Official Video".
    if let Some(i) = out.rfind(" | ") {
        if is_noise(&out[i + 3..]) {
            out = out[..i].trim().to_string();
        }
    }
    // Unbracketed tags at the end; never down to nothing.
    while let Some(rest) = NOISE_TAILS.iter().find_map(|t| strip_suffix_ascii_ci(&out, t)) {
        if rest.trim().is_empty() {
            break;
        }
        out = rest.trim().to_string();
    }
    // " - Remastered 2011" style suffixes. The separator is searched in `out`
    // itself so the index is valid for slicing it.
    if let Some(i) = out.rfind(" - ") {
        let tail = out[i + 3..].to_lowercase();
        if tail.contains("remaster") || tail.contains("live") && tail.contains("version") || tail.starts_with("mono") {
            out = out[..i].trim().to_string();
        }
    }
    out
}

/// `s` without a trailing ASCII `suffix`, compared case-insensitively.
fn strip_suffix_ascii_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    let at = s.len().checked_sub(suffix.len())?;
    (s.is_char_boundary(at) && s.as_bytes()[at..].eq_ignore_ascii_case(suffix.as_bytes())).then(|| &s[..at])
}

/// A song name wrapped in quotes ("'Paper Boats'", K-pop uploads) without them.
fn unquote(s: &str) -> String {
    for (open, close) in [('\'', '\''), ('"', '"'), ('\u{2018}', '\u{2019}'), ('\u{201C}', '\u{201D}'), ('\u{300C}', '\u{300D}')] {
        if let Some(inner) = s.strip_prefix(open).and_then(|r| r.strip_suffix(close)) {
            if !inner.trim().is_empty() && !inner.contains(close) {
                return inner.trim().to_string();
            }
        }
    }
    s.to_string()
}

/// Byte index of the first ASCII-case-insensitive occurrence of `needle` in
/// `hay`. Only ASCII letters are folded, so the index always lies on a char
/// boundary of `hay` and can be used to slice it.
pub fn find_ascii_ci(hay: &str, needle: &str) -> Option<usize> {
    find_ascii_ci_from(hay, needle, 0)
}

fn find_ascii_ci_from(hay: &str, needle: &str, from: usize) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() {
        return (from <= h.len()).then_some(from);
    }
    if n.len() > h.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Where a "feat." style `marker` starts in `title`, if it does so after some
/// text and at a word start ("Defeat." and "Left." are not markers).
fn find_marker(title: &str, marker: &str) -> Option<usize> {
    let mut from = 0;
    while let Some(i) = find_ascii_ci_from(title, marker, from) {
        let at_word_start = marker.starts_with(['(', '['])
            || title[..i].chars().next_back().is_some_and(|c| !c.is_alphanumeric());
        if i > 0 && at_word_start {
            return Some(i);
        }
        from = i + 1;
        // Step to the next char boundary (the match start is ASCII, so i + 1 is one).
        while from < title.len() && !title.is_char_boundary(from) {
            from += 1;
        }
    }
    None
}

/// FNV-1a 64-bit over the parts, as a file-name-safe string.
fn fnv_key(parts: &[String]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for b in part.bytes().chain(std::iter::once(0u8)) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{h:016x}")
}

/// Stable file-name-safe cache key for a song: artist and title, folded.
/// The length is left out on purpose: players report 0 s before they know
/// it, or a second off, and the song's cached lyrics (and a "Wrong lyrics?"
/// pick) must stay the same file. The length only scores and checks copies.
pub fn cache_key(q: &TrackQuery) -> String {
    fnv_key(&[fold(&q.artist), fold(&q.title)])
}

/// The key older versions used, with the whole seconds of the length. Only
/// for finding files written back then (see `cache_key`).
pub fn legacy_cache_key(q: &TrackQuery) -> String {
    fnv_key(&[fold(&q.artist), fold(&q.title), q.duration_s.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(title: &str, artist: &str, album: &str, d: u32) -> TrackQuery {
        TrackQuery { title: title.into(), artist: artist.into(), album: album.into(), duration_s: d }
    }

    #[test]
    fn lines_squeezed_into_the_start_aren_t_full_synced_lyrics() {
        let squeezed = "[00:04.41] Separuh nafasku
[00:14.74] Terbang bersama dirimu
[00:30.00] Saat kautinggalkanku
[00:45.00] Salahkanku
[00:58.01] ";
        let whole = "[00:04.41] Separuh nafasku
[01:14.74] Terbang bersama dirimu
[02:30.00] Saat kautinggalkanku
[03:05.00] Salahkanku
[03:30.00] ";
        let rec = |lrc: &str, d: Option<f64>| LrclibRecord { synced_lyrics: Some(lrc.into()), duration: d, ..Default::default() };
        assert!(!rec(squeezed, Some(222.0)).has_full_synced());
        assert!(rec(whole, Some(222.0)).has_full_synced());
        // A length LRCLIB doesn't know, or a short song: as before.
        assert!(rec(squeezed, None).has_full_synced());
        assert!(rec(squeezed, Some(50.0)).has_full_synced());
    }

    #[test]
    fn wrong_lyrics_steps_through_the_other_copies() {
        let whole = "[00:04.41] Separuh nafasku\n[01:14.74] Terbang bersama dirimu\n[02:30.00] Saat kautinggalkanku\n[03:05.00] Salahkanku\n";
        let squeezed = "[00:04.41] Separuh nafasku\n[00:14.74] Terbang bersama dirimu\n[00:30.00] Saat kautinggalkanku\n[00:45.00] Salahkanku\n";
        let rec = |id: i64, lrc: &str, d: f64| LrclibRecord {
            id,
            track_name: "Separuh Nafas".into(),
            artist_name: "Dewa 19".into(),
            duration: Some(d),
            synced_lyrics: Some(lrc.into()),
            plain_lyrics: Some(lrc.into()),
            ..Default::default()
        };
        let other_song = LrclibRecord { id: 9, track_name: "Kangen".into(), ..rec(9, whole, 222.0) };
        let found = [rec(1, squeezed, 222.0), rec(2, whole, 222.0), rec(3, whole, 226.0), rec(2, whole, 222.0), other_song];
        let query = q("Separuh Nafas", "Dewa 19", "", 222);
        let ranked = ranked(&found, &query);
        // Best first, each copy once, another song left out.
        assert_eq!(ranked.iter().map(|r| r.id).collect::<Vec<_>>(), [2, 3, 1]);
        // Showing 2: 3, then 1, then round again to 2.
        let (r, tried) = next_copy(&ranked, 2, &[]).unwrap();
        assert_eq!((r.id, tried.clone()), (3, vec![2]));
        let (r, tried) = next_copy(&ranked, 3, &tried).unwrap();
        assert_eq!((r.id, tried.clone()), (1, vec![2, 3]));
        let (r, tried) = next_copy(&ranked, 1, &tried).unwrap();
        assert_eq!((r.id, tried), (2, vec![1]));
        // A copy the search didn't return (from /api/get) counts as shown.
        assert_eq!(next_copy(&ranked, 7, &[]).map(|(r, _)| r.id), Some(2));
        // Only the copy shown: nothing else.
        assert!(next_copy(&ranked[..1], 2, &[]).is_none());
    }

    /// A copy of "Paper Boats" whose four lines are `lines`, synced or plain.
    fn copy(id: i64, lines: [&str; 4], synced: bool) -> LrclibRecord {
        let text = lines.iter().enumerate().map(|(i, l)| if synced { format!("[0{i}:30.00] {l}\n") } else { format!("{l}\n") }).collect::<String>();
        LrclibRecord {
            id,
            track_name: "Paper Boats".into(),
            artist_name: "The Lanterns".into(),
            duration: Some(201.0),
            synced_lyrics: synced.then(|| text.clone()),
            plain_lyrics: Some(text),
            ..Default::default()
        }
    }

    // Fixtures are original placeholder text, not real lyrics.
    const ENGLISH: [&str; 4] = ["first row", "second row", "third row", "fourth row"];
    const INDONESIAN: [&str; 4] = ["baris pertama", "baris kedua", "baris ketiga", "baris keempat"];
    const KOREAN: [&str; 4] = ["첫 번째 줄", "두 번째 줄", "oh yeah", "네 번째 줄"];

    #[test]
    fn reads_the_script_of_the_lines() {
        assert!(!copy(1, ENGLISH, true).foreign_script());
        assert!(!copy(1, ["Ça va, señor", "Đường ỡ", "ｆｕｌｌ ｗｉｄｔｈ", "aʼa ʻo 123 ♪"], true).foreign_script());
        assert!(copy(1, KOREAN, true).foreign_script());
        assert!(copy(1, KOREAN, false).foreign_script());
        for line in ["かみのふね", "紙の船", "Бумажный кораблик", "قارب ورقي", "เรือกระดาษ"] {
            // One line in five is enough, fewer isn't.
            let lines = |n: usize| LrclibRecord { plain_lyrics: Some(format!("{}{line}\n", "a row\n".repeat(n))), ..Default::default() };
            assert!(lines(4).foreign_script(), "{line}");
            assert!(!lines(5).foreign_script(), "{line}");
        }
        // LRC tags and empty lines aren't lines of the song.
        let tagged = LrclibRecord { synced_lyrics: Some("[ar:아티스트]\n[00:01.00]\n[00:02.00] row".into()), ..Default::default() };
        assert!(!tagged.foreign_script());
        assert!(!LrclibRecord::default().foreign_script());
    }

    #[test]
    fn most_copies_in_the_songs_own_script_replace_a_translation() {
        let query = q("Paper Boats", "The Lanterns", "", 201);
        let shown = copy(1, ENGLISH, true);
        let pick = |found: &[LrclibRecord], shown: &LrclibRecord| original(found, &query, shown).map(|r| r.id);
        // Two Korean copies against the one shown (also in the hits, counted once).
        let found = [shown.clone(), copy(2, KOREAN, true), copy(3, KOREAN, true)];
        assert_eq!(pick(&found, &shown), Some(2));
        // A tie, or more copies in Latin letters: it stays.
        assert_eq!(pick(&[copy(2, KOREAN, true)], &shown), None);
        assert_eq!(pick(&[copy(2, KOREAN, true), copy(3, KOREAN, true), copy(4, ENGLISH, true)], &shown), None);
        // A copy the hits don't hold still counts as one vote for Latin.
        assert_eq!(pick(&[copy(2, KOREAN, true)], &copy(9, ENGLISH, false)), None);
        // Synced is never given up for plain.
        assert_eq!(pick(&[copy(2, KOREAN, false), copy(3, KOREAN, false)], &shown), None);
        assert_eq!(pick(&[copy(2, KOREAN, false), copy(3, KOREAN, true)], &shown), Some(3));
        assert_eq!(pick(&[copy(2, KOREAN, false), copy(3, KOREAN, false)], &copy(1, ENGLISH, false)), Some(2));
        // Already in its own script, or instrumental: nothing to do.
        assert_eq!(pick(&found, &copy(2, KOREAN, true)), None);
        assert_eq!(pick(&found, &LrclibRecord { instrumental: true, ..shown.clone() }), None);
    }

    #[test]
    fn covers_and_other_songs_dont_vote_on_the_language() {
        let query = q("Paper Boats", "The Lanterns", "", 201);
        let shown = copy(1, ENGLISH, true);
        let pair = |edit: fn(&mut LrclibRecord)| {
            let mut found = [copy(2, KOREAN, true), copy(3, KOREAN, true)];
            found.iter_mut().for_each(edit);
            original(&found, &query, &shown).map(|r| r.id)
        };
        assert_eq!(pair(|r| r.artist_name = "Other Band".into()), None);
        assert_eq!(pair(|r| r.track_name = "Paper Boats and Kites".into()), None);
        assert_eq!(pair(|r| r.duration = Some(240.0)), None);
        // The same song under its other names.
        assert_eq!(pair(|r| r.track_name = "Paper Boats (종이배)".into()), Some(2));
        assert_eq!(pair(|r| r.artist_name = "The Lanterns (랜턴즈)".into()), Some(2));
        // Songs in English or Indonesian, whose copies agree, stay as they are.
        for lines in [ENGLISH, INDONESIAN] {
            assert!(original(&[copy(2, lines, true), copy(3, lines, true)], &query, &copy(1, lines, true)).is_none());
        }
    }

    #[test]
    fn builds_urls() {
        let u = get_url(&q("Paper Boats", "The Lanterns", "Harbor", 201));
        assert_eq!(
            u,
            "https://lrclib.net/api/get?track_name=Paper%20Boats&artist_name=The%20Lanterns&album_name=Harbor&duration=201"
        );
        let s = search_url(&q("Paper Boats", "", "", 0));
        assert_eq!(s, "https://lrclib.net/api/search?track_name=Paper%20Boats");
    }

    #[test]
    fn normalizes_browser_metadata() {
        let n = normalize_query(&q("The Lanterns - Paper Boats (Official Video)", "TheLanternsVEVO", "", 0));
        assert_eq!(n.artist, "The Lanterns");
        assert_eq!(n.title, "Paper Boats");
        let n = normalize_query(&q("Paper Boats - Remastered 2011", "The Lanterns", "", 0));
        assert_eq!(n.title, "Paper Boats");
        let n = normalize_query(&q("Paper Boats (feat. Someone)", "The Lanterns - Topic", "", 0));
        assert_eq!(n.title, "Paper Boats");
        assert_eq!(n.artist, "The Lanterns");
        // A hyphen in a real title with a non-matching artist stays put.
        let n = normalize_query(&q("Up - Down", "Other Band", "", 0));
        assert_eq!(n.title, "Up - Down");
    }

    #[test]
    fn normalizes_video_titles() {
        let n = |title: &str, channel: &str| {
            let n = normalize_query(&q(title, channel, "", 0));
            (n.artist, n.title)
        };
        let pair = |a: &str, t: &str| (a.to_string(), t.to_string());
        // Song first, en dash, extra tags.
        assert_eq!(n("Paper Boats (Official Music Video) [4K UPGRADE] \u{2013} The Lanterns", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("The Lanterns \u{2013} Paper Boats (Official Video Remastered)", "The Lanterns Official"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("The Lanterns \u{2014} Paper Boats", "TheLanternsVEVO"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("The Lanterns - Paper Boats (Official Video) (4K Remaster)", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(
            n("The Lanterns - Paper Boats ft. Someone [Official Video] Harbor Soundtrack", "The Lanterns Music"),
            pair("The Lanterns", "Paper Boats")
        );
        assert_eq!(n("LANTERNS - PAPER BOATS(\u{c885}\u{c774}\u{bc30}) M/V", "officiallanterns"), pair("LANTERNS", "PAPER BOATS(\u{c885}\u{c774}\u{bc30})"));
        assert_eq!(n("The Lanterns - 'Paper Boats' M/V", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("Paper Boats | Official Video", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        // Noise anywhere, not only in the last bracket; real parts stay.
        assert_eq!(n("Paper Boats (Official Video) (Live)", "The Lanterns").1, "Paper Boats (Live)");
        assert_eq!(
            n("Paper Boats (This Time for the Harbor) (The Official 2010 Harbor Song)", "The Lanterns").1,
            "Paper Boats (This Time for the Harbor)"
        );
        // Titles that only look like tags or "Song - Artist" stay whole.
        assert_eq!(n("Home Video", "Someone").1, "Home Video");
        assert_eq!(n("Official", "Someone").1, "Official");
        assert_eq!(n("Official Video", "Someone").1, "Official Video");
        assert_eq!(n("Paper Boats - Lanterns Remix", "Lanterns"), pair("Lanterns", "Paper Boats - Lanterns Remix"));
        assert_eq!(n("Paper Boats - Live", "The Lanterns"), pair("The Lanterns", "Paper Boats - Live"));
    }

    #[test]
    fn strips_subtitle_and_translation_tags() {
        let n = |title: &str, channel: &str| {
            let n = normalize_query(&q(title, channel, "", 0));
            (n.artist, n.title)
        };
        let pair = |a: &str, t: &str| (a.to_string(), t.to_string());
        assert_eq!(n("[Sub Thai] The Lanterns - Paper Boats", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("[THAISUB] Paper Boats - The Lanterns", "TheLanternsVEVO"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("Paper Boats - The Lanterns (ซับไทย)", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("The Lanterns - Paper Boats (Lirik dan Terjemahan)", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        assert_eq!(n("The Lanterns - Paper Boats | Lirik Terjemahan Indonesia", "The Lanterns"), pair("The Lanterns", "Paper Boats"));
        // A record label's channel names neither side: the tag goes, the
        // title stays whole for `title_guesses`.
        assert_eq!(
            n("[Sub Thai] Paper Boats - The Lanterns", "Harbor Music Thailand"),
            pair("Harbor Music Thailand", "Paper Boats - The Lanterns")
        );
        for title in [
            "Paper Boats (Lyrics + Vietsub)",
            "Paper Boats [Eng Sub]",
            "Paper Boats (Sub Español)",
            "Paper Boats (Legendado)",
            "Paper Boats (Letra)",
            "Paper Boats (แปลไทย)",
            "Paper Boats [เนื้อเพลง]",
            "Paper Boats [가사/해석]",
            "Paper Boats [한글자막]",
            "Paper Boats\u{3010}中字\u{3011}",
            "Paper Boats\u{3010}和訳\u{3011}",
            "Paper Boats (Lời bài hát)",
            // Unbracketed at the end.
            "Paper Boats Sub Indo",
            "Paper Boats Lyrics + Vietsub",
            "Paper Boats Lirik dan Terjemahan",
        ] {
            assert_eq!(n(title, "The Lanterns").1, "Paper Boats", "{title}");
        }
        // Words that only start like a tag, and tags outside brackets that
        // could be a song's name, stay.
        assert_eq!(n("Paper Boats (Submarine Mix)", "The Lanterns").1, "Paper Boats (Submarine Mix)");
        assert_eq!(n("Sub Rosa", "Someone").1, "Sub Rosa");
        assert_eq!(n("Vietsub", "Someone").1, "Vietsub");
    }

    #[test]
    fn reads_unknown_channel_titles_both_ways() {
        let read = |g: &TrackQuery| (g.artist.clone(), g.title.clone());
        let pair = |a: &str, t: &str| (a.to_string(), t.to_string());
        // A lyric-video channel names neither side: "Artist - Song" first.
        let n = normalize_query(&q("The Lanterns - Paper Boats (Lyrics)", "Lyric Channel", "", 180));
        assert_eq!(n.title, "The Lanterns - Paper Boats");
        let g = title_guesses(&n);
        assert_eq!(g.iter().map(read).collect::<Vec<_>>(), [pair("The Lanterns", "Paper Boats"), pair("Paper Boats", "The Lanterns")]);
        assert!(g.iter().all(|g| g.duration_s == 180 && g.album.is_empty()));
        // A record label's upload with the song first: the second reading finds it.
        let n = normalize_query(&q("[Sub Thai] Paper Boats - The Lanterns", "Harbor Music Thailand", "", 236));
        assert_eq!(read(&title_guesses(&n)[1]), pair("The Lanterns", "Paper Boats"));
        // Nothing to read as "A - B".
        assert!(title_guesses(&q("Paper Boats", "The Lanterns", "", 0)).is_empty());
        assert!(title_guesses(&q(" - Paper Boats", "", "", 0)).is_empty());
    }

    #[test]
    fn stubs_never_win() {
        let rec = |id: i64, synced: Option<&str>, plain: Option<&str>| LrclibRecord {
            id,
            track_name: "Paper Boats".into(),
            artist_name: "The Lanterns".into(),
            duration: Some(201.0),
            synced_lyrics: synced.map(Into::into),
            plain_lyrics: plain.map(Into::into),
            ..Default::default()
        };
        let full = "[00:01.00]one\n[01:00.00]two\n[02:00.00]three\n[03:00.00]four\n";
        let stub = rec(1, Some("[00:00.00]Paper Boats"), None);
        assert!(!stub.has_full_synced());
        let records = vec![stub.clone(), rec(2, Some(full), None)];
        assert_eq!(best_match(&records, &q("Paper Boats", "The Lanterns", "", 201)).unwrap().id, 2);
        assert!(best_match(&[stub], &q("Paper Boats", "The Lanterns", "", 201)).is_none());
        // Blank rows don't count as lines; plain-only records need text too.
        assert!(!rec(3, Some("[00:01.00]one\n[00:02.00]\n[00:03.00]\n[00:04.00]two"), None).has_full_synced());
        assert!(rec(4, None, Some("one\ntwo\n\nthree\nfour")).has_full_plain());
        assert!(!rec(5, None, Some("one\n\ntwo")).has_full_plain());
    }

    #[test]
    fn timing_fits_close_lengths_only() {
        assert!(timing_fits(Some(201.0), 205));
        assert!(timing_fits(Some(201.0), 195));
        assert!(!timing_fits(Some(201.0), 230));
        assert!(!timing_fits(Some(201.0), 180));
        // Unknown on either side: nothing to compare.
        assert!(timing_fits(None, 230));
        assert!(timing_fits(Some(201.0), 0));
        assert!(timing_fits(Some(0.0), 230));
    }

    #[test]
    fn non_ascii_case_folding_does_not_panic() {
        // "İ" lowercases to 3 bytes (from 2) and the Kelvin sign "K" to 1 byte
        // (from 3), so lowercase indexes do not fit the original string.
        let n = normalize_query(&q("İzmir - Çiçek", "Other", "", 0));
        assert_eq!(n.title, "İzmir - Çiçek");
        let n = normalize_query(&q("İİ - X", "", "", 0));
        assert_eq!((n.artist.as_str(), n.title.as_str()), ("İİ", "X"));
        let n = normalize_query(&q("İİ - X", "Someone", "", 0));
        assert_eq!(n.title, "İİ - X");
        let n = normalize_query(&q("Kelvin \u{212A} feat. Y", "Kelvin", "", 0));
        assert_eq!(n.title, "Kelvin \u{212A}");
        let n = normalize_query(&q("\u{212A}\u{212A}\u{212A} (Ft. Y)", "", "", 0));
        assert_eq!(n.title, "\u{212A}\u{212A}\u{212A}");
        let n = normalize_query(&q("GİTME (Official Video)", "Artist", "", 0));
        assert_eq!(n.title, "GİTME");
        let n = normalize_query(&q("GİTME - Remastered 2011", "Artist", "İİ (Official Audio)", 0));
        assert_eq!(n.title, "GİTME");
        assert_eq!(n.album, "İİ");
        assert_eq!(strip_decorations("İİ - X"), "İİ - X");
        assert_eq!(strip_decorations("İİ - Remastered"), "İİ");
        assert_eq!(strip_decorations("ÇİÇEK [Lyrics]"), "ÇİÇEK");
    }

    #[test]
    fn feat_markers_need_a_word_start() {
        assert_eq!(normalize_query(&q("Accept Defeat. Again", "A", "", 0)).title, "Accept Defeat. Again");
        assert_eq!(normalize_query(&q("Turn Left. Now", "A", "", 0)).title, "Turn Left. Now");
        assert_eq!(normalize_query(&q("Defeat. Song ft. B", "A", "", 0)).title, "Defeat. Song");
        assert_eq!(normalize_query(&q("Song FEAT. B", "A", "", 0)).title, "Song");
        assert_eq!(normalize_query(&q("Song [ft. B]", "A", "", 0)).title, "Song");
        assert_eq!(normalize_query(&q("Song (with B)", "A", "", 0)).title, "Song");
        assert_eq!(normalize_query(&q("feat. Only", "A", "", 0)).title, "feat. Only");
    }

    #[test]
    fn ascii_ci_find() {
        assert_eq!(find_ascii_ci("Song FEAT. x", "feat."), Some(5));
        assert_eq!(find_ascii_ci("İİ feat. x", "feat."), Some(5));
        assert_eq!(find_ascii_ci("\u{212A} ft.", "ft."), Some(4));
        assert_eq!(find_ascii_ci("abc", "abcd"), None);
        assert_eq!(find_ascii_ci("abc", ""), Some(0));
        // The Kelvin sign is not ASCII "k".
        assert_eq!(find_ascii_ci("\u{212A}", "k"), None);
    }

    #[test]
    fn primary_artist_split() {
        assert_eq!(primary_artist("A, B & C"), "A");
        assert_eq!(primary_artist("Solo"), "Solo");
    }

    #[test]
    fn parses_and_picks_best() {
        let json = r#"[
            {"id":1,"trackName":"Paper Boats","artistName":"The Lanterns","duration":240,"instrumental":false,"plainLyrics":"a\nb\nc\nd","syncedLyrics":null},
            {"id":2,"trackName":"Paper Boats","artistName":"The Lanterns","duration":201.5,"instrumental":false,"plainLyrics":"a\nb\nc\nd","syncedLyrics":"[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d"},
            {"id":3,"trackName":"Something Else","artistName":"The Lanterns","duration":201,"instrumental":false,"plainLyrics":"a\nb\nc\nd","syncedLyrics":"[00:01.00]a\n[00:02.00]b\n[00:03.00]c\n[00:04.00]d"}
        ]"#;
        let recs = parse_search(json).unwrap();
        let best = best_match(&recs, &q("Paper Boats", "The Lanterns", "", 201)).unwrap();
        assert_eq!(best.id, 2);
        assert!(best_match(&recs, &q("Nope", "Nobody", "", 0)).is_none());
    }

    #[test]
    fn parse_get_tolerates_missing_fields() {
        let r = parse_get(r#"{"id":7,"trackName":"T","artistName":"A"}"#).unwrap();
        assert_eq!(r.id, 7);
        assert!(!r.has_synced());
    }

    #[test]
    fn cache_key_is_stable_and_safe() {
        let a = cache_key(&q("Paper Boats", "The Lanterns", "x", 201));
        let b = cache_key(&q("paper boats!", "the lanterns", "y", 201));
        assert_eq!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn cache_key_ignores_the_length_but_the_old_one_does_not() {
        let (a, b, zero) = (q("Paper Boats", "The Lanterns", "x", 201), q("Paper Boats", "The Lanterns", "x", 202), q("Paper Boats", "The Lanterns", "x", 0));
        assert_eq!(cache_key(&a), cache_key(&b));
        assert_eq!(cache_key(&a), cache_key(&zero));
        assert_ne!(cache_key(&a), cache_key(&q("Paper Boats", "Other Band", "x", 201)));
        assert_ne!(cache_key(&a), legacy_cache_key(&a));
        assert_ne!(legacy_cache_key(&a), legacy_cache_key(&b));
        assert_ne!(legacy_cache_key(&a), legacy_cache_key(&zero));
        assert_eq!(legacy_cache_key(&a), legacy_cache_key(&q("paper boats!", "the lanterns", "y", 201)));
    }
}

#[cfg(test)]
mod word_tests {
    use super::*;

    // Test fixtures are original placeholder text, not real song lyrics.
    const SYNCED: &str = "[00:10.00]paper boats\n[00:20.00]\n[00:30.00]grey water\n[00:40.00]far shore\n[00:50.00]home again\n[02:00.00]home\n";
    const FILE: &str = "lines:\n\
        - text: paper boats\n  start_ms: 10000\n  words:\n  - text: 'paper '\n    start_ms: 10100\n  - text: boats\n    start_ms: 11000\n\
        - text: grey water\n  start_ms: 30000\n  words:\n  - text: 'grey '\n    start_ms: 30000\n  - text: water\n    start_ms: 33000\n\
        - text: far shore\n  start_ms: 40000\n  words:\n  - text: 'far '\n    start_ms: 40000\n  - text: shore\n    start_ms: 41000\n\
        - text: home again\n  start_ms: 50000\n  end_ms: 52000\n  words:\n  - text: 'home '\n    start_ms: 50000\n  - text: again\n    start_ms: 51000\n";

    fn record(synced: &str) -> LrclibRecord {
        LrclibRecord {
            id: 1,
            track_name: "Paper Boats".into(),
            artist_name: "The Lanterns".into(),
            duration: Some(201.0),
            synced_lyrics: Some(synced.into()),
            ..Default::default()
        }
    }

    fn reply(file: serde_json::Value) -> String {
        serde_json::json!({ "id": 1, "trackName": "Paper Boats", "artistName": "The Lanterns", "duration": 201.0, "syncedLyrics": SYNCED, "lyricsfile": file }).to_string()
    }

    fn assert_same_text(a: &str, b: &str) {
        let (a, b) = (parse_lrc(a), parse_lrc(b));
        assert_eq!(a.lines.len(), b.lines.len());
        assert!(a.lines.iter().zip(&b.lines).all(|(a, b)| a.text == b.text && (a.time_s - b.time_s).abs() < 0.001));
    }

    #[test]
    fn a_reply_s_words_go_into_the_synced_lyrics() {
        for r in [parse_get(&reply(FILE.into())).unwrap(), parse_search(&format!("[{}]", reply(FILE.into()))).unwrap().remove(0)] {
            let synced = r.synced_lyrics.as_deref().unwrap();
            assert!(r.lyricsfile.is_none() && r.has_words(), "{synced}");
            assert!(synced.contains("[00:10.000]<00:10.100>paper <00:11.000>boats"), "{synced}");
            assert!(synced.contains("<00:51.000>again<00:52.000>"), "{synced}");
            assert_same_text(synced, SYNCED);
            // The cache keeps no lyricsfile and reads back the same.
            let json = serde_json::to_string(&r).unwrap();
            assert!(!json.contains("lyricsfile"));
            assert_eq!(serde_json::from_str::<LrclibRecord>(&json).unwrap(), r);
        }
        // No lyricsfile, an odd one, or a broken one: the reply as it was.
        for file in [serde_json::Value::Null, 7.into(), serde_json::json!({}), "lines: [".into(), "lines: []".into()] {
            let r = parse_get(&reply(file)).unwrap();
            assert_eq!(r.synced_lyrics.as_deref(), Some(SYNCED));
            assert!(r.lyricsfile.is_none());
        }
    }

    #[test]
    fn late_words_don_t_keep_good_ones_out() {
        // Every line's last word comes after the next line has started.
        let late = "[00:10.00]<00:10.00>paper <00:31.00>boats\n[00:20.00]\n[00:30.00]<00:30.00>grey <00:41.00>water\n[00:40.00]<00:40.00>far <00:51.00>shore\n[00:50.00]<00:50.00>home <02:01.00>again\n[02:00.00]home\n";
        let mut shown = record(late);
        assert!(!shown.has_words());
        let donor = parse_get(&reply(FILE.into())).unwrap();
        assert!(borrow_words(&mut shown, &donor));
        assert!(shown.has_words());
        assert_same_text(shown.synced_lyrics.as_deref().unwrap(), SYNCED);
        // Nor are late words written from a reply.
        let file = FILE.replace("start_ms: 11000", "start_ms: 31000");
        let r = parse_get(&reply(file.into())).unwrap();
        assert!(!r.synced_lyrics.as_deref().unwrap().contains("<00:31.000>boats"), "{:?}", r.synced_lyrics);
    }

    #[test]
    fn words_found_by_letters_are_borrowed_too() {
        // The copy's lines cut otherwise than the file's, the first word of
        // one written apart, and a word it begins with said once before.
        let synced = "[00:10.00]pa per boats grey\n[00:30.00]water far\n[00:40.00]shore\n[00:50.00]home again\n";
        let donor = parse_get(&serde_json::json!({ "id": 1, "trackName": "Paper Boats", "artistName": "The Lanterns", "duration": 201.0, "syncedLyrics": synced,
            "lyricsfile": "lines:\n- text: paper boats\n  start_ms: 10000\n  words:\n  - text: 'paper '\n    start_ms: 10100\n  - text: boats\n    start_ms: 11000\n\
- text: grey water\n  start_ms: 12000\n  words:\n  - text: 'grey '\n    start_ms: 12000\n  - text: water\n    start_ms: 30000\n\
- text: far shore\n  start_ms: 31000\n  words:\n  - text: 'far '\n    start_ms: 31000\n  - text: shore\n    start_ms: 40000\n\
- text: home again\n  start_ms: 50000\n  words:\n  - text: 'home '\n    start_ms: 50000\n  - text: again\n    start_ms: 51000\n" }).to_string()).unwrap();
        let theirs = parse_lrc(donor.synced_lyrics.as_deref().unwrap());
        assert!(theirs.lines.iter().all(|l| !l.words.is_empty()), "{:?}", donor.synced_lyrics);
        assert_eq!(theirs.lines[0].words.iter().map(|w| w.at).collect::<Vec<_>>(), [0, 7, 13]);
        let mut shown = record(synced);
        assert!(borrow_words(&mut shown, &donor));
        assert_eq!(parse_lrc(shown.synced_lyrics.as_deref().unwrap()), theirs);
    }

    #[test]
    fn words_are_borrowed_from_a_copy_of_the_same_lines() {
        let donor = parse_get(&reply(FILE.into())).unwrap();
        // The same lines 0.4 s later, written a little otherwise.
        let later = "[00:10.40]Paper boats,\n[00:20.00]\n[00:30.40]Grey water\n[00:40.40]Far shore\n[00:50.40]Home again\n[02:00.00]home\n";
        let mut shown = record(later);
        assert!(borrow_words(&mut shown, &donor));
        assert_same_text(shown.synced_lyrics.as_deref().unwrap(), later);
        let l = parse_lrc(shown.synced_lyrics.as_deref().unwrap());
        assert_eq!(l.lines[0].words.iter().map(|w| w.at).collect::<Vec<_>>(), [0, 6]);
        assert!((l.lines[0].words[0].time_s - 10.5).abs() < 0.001);
        assert!((l.lines[4].sung_end_s.unwrap() - 52.4).abs() < 0.001);
        // Nothing new the second time.
        assert!(!borrow_words(&mut shown, &donor));

        let refused = |mut shown: LrclibRecord, donor: &LrclibRecord| {
            let before = shown.clone();
            assert!(!borrow_words(&mut shown, donor));
            assert_eq!(shown, before);
        };
        // Another song, artist or length.
        refused(LrclibRecord { track_name: "Paper Planes".into(), ..record(later) }, &donor);
        refused(LrclibRecord { artist_name: "Nobody".into(), ..record(later) }, &donor);
        refused(LrclibRecord { duration: Some(204.0), ..record(later) }, &donor);
        refused(LrclibRecord { duration: None, ..record(later) }, &donor);
        // Lines timed too far off, and too few of them alike.
        refused(record("[00:12.00]paper boats\n[00:32.00]grey water\n[00:42.00]far shore\n[00:52.00]home again\n"), &donor);
        refused(record("[00:10.00]paper boats\n[00:30.00]another row\n[00:40.00]more rows\n[00:50.00]home again\n"), &donor);
        // A donor without words.
        refused(record(later), &record(SYNCED));
    }

    #[test]
    fn word_times_drop_from_a_line_that_starts_like_a_tag() {
        use crate::lrc::Word;
        let mut r = LrclibRecord { synced_lyrics: Some("[00:10.000]<00:10.000>[Part: A]alpha\n[00:20.000]<00:20.000>beta <00:21.000>gamma\n".into()), ..Default::default() };
        assert!(r.drop_words());
        let l = parse_lrc(r.synced_lyrics.as_deref().unwrap());
        assert_eq!((l.lines[0].text.as_str(), l.lines[1].text.as_str()), ("[Part: A]alpha", "beta gamma"));
        assert!(l.lines[1].words.is_empty(), "the old times stayed: {:?}", r.synced_lyrics);
        assert_eq!(l.lines[0].words, [Word { at: 0, time_s: 10.0 }]);
        let once = r.clone();
        assert!(r.drop_words());
        assert_eq!(r, once);
    }

    #[test]
    fn word_times_drop_from_mangled_lyrics() {
        const SRC: &str = "[00:10.000]<00:10.000>[Part: A]alpha <00:11.000>beta<00:12.000>\n[00:13.000] a < b >\n[00:14.000]\n\n[00:15.000][00:40.000]<00:15.000>[x]gamma delta\n[00:20.000]<00:20.000>epsilon <00:21.000><zeta>\n";
        let mut seed = 0x2545_F491_4F6C_DD1D;
        for _ in 0..30_000 {
            let src = crate::lrc::mutate(SRC, &mut seed);
            let mut r = LrclibRecord { synced_lyrics: Some(src.clone()), ..Default::default() };
            assert!(r.drop_words(), "{src:?}");
            let (a, b) = (parse_lrc(&src), parse_lrc(r.synced_lyrics.as_deref().unwrap()));
            assert_eq!(a.lines.len(), b.lines.len(), "{src:?}");
            for (a, b) in a.lines.iter().zip(&b.lines) {
                assert!(a.text == b.text && (a.time_s - b.time_s).abs() < 0.001, "{src:?}");
                let kept = b.words.is_empty() || b.text.starts_with('[') && b.words.len() == 1 && b.words[0].at == 0 && (b.words[0].time_s - b.time_s).abs() < 0.001;
                assert!(kept && b.sung_end_s.is_none(), "old times stayed in {src:?}: {b:?}");
            }
        }
    }
}
