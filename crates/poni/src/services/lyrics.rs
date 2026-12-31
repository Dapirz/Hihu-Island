//! Synced lyrics from LRCLIB (https://lrclib.net), with a disk cache.
//!
//! LRCLIB is a free, open lyrics database (no key). One worker thread does
//! all the work; [`LyricsService::request`] only swaps the queued job and
//! returns. The latest request wins: a newer track replaces any queued job,
//! aborts the running lookup at its next step, and results for a track that
//! is no longer the newest are dropped.
//!
//! Lookup for a track:
//! 1. clean the metadata (`lrclib::normalize_query`);
//! 2. the disk cache `lyrics\<cache_key>.json` (hits, and misses for 3 days
//!    unless a better lookup has shipped since: `CacheEntry::LOOKUP`);
//! 3. `/api/get` with title, artist, album and duration;
//! 4. `/api/get` without the album;
//! 5. `/api/search` by title + primary artist, then `lrclib::best_match`
//!    (also after a 5xx from `/api/get`; a miss then is retried, not cached);
//! 6. for a browser tab, `/api/search` again reading the title as
//!    "Artist - Song", then as "Song - Artist" (`lrclib::title_guesses`).
//!    A 5xx from one search doesn't stop the next.
//!
//! A plain-only answer doesn't end steps 3-6: it is kept while the later
//! steps look for a synced copy of the song.
//!
//! A song's own language comes first (`lrclib::original`): when what was
//! found is in Latin letters but most copies of the song aren't, one of those
//! is taken. A search's own hits are checked as they come. An answer from
//! `/api/get` is shown at once and then checked with one search
//! (`Worker::check_again`), once per song: the cache marks it unchecked
//! until that search worked. Cached synced hits from before the check are
//! checked the same way. "Wrong lyrics?" picks are never swapped for it.
//!
//! Word times (LRCLIB's `lyricsfile`, kept as enhanced LRC in the record):
//! a synced hit without them takes them from another copy of the same lines
//! (`lrclib::borrow_words`), from a search's own hits as they come, else in
//! that same check, which asks `/api/get/<id>` when the search doesn't list
//! the copy shown. The shown text and line times never change for it. A song
//! still without them is checked again after 30 days. Word times cached from
//! before lookup 6 are dropped in that check and taken anew.
//!
//! Synced lyrics whose recording is much longer or shorter than what plays
//! (a music video's intro, a radio edit) are shown unsynced.
//!
//! Politeness: at least 1 s between requests, `429 Retry-After` honoured for
//! every later request, a descriptive User-Agent, and at most a couple of
//! delayed retries after network errors.

use crate::events::{AppEvent, EventSink, LyricsResult};
use crate::services::http::{self, Client, FetchError, MtaGuard};
use crate::state::MediaSession;
use poni_core::lrclib::{self, LrclibRecord, TrackQuery};
use poni_core::nowplaying;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pure::{borrow_from, duration_secs, is_fresh, lyrics_for, needs_check, prune_victims, rechecked, retry_delay, usable, CacheEntry};

// LRCLIB asks apps to say who they are.
const USER_AGENT: &str = concat!("HihuIsland/", env!("CARGO_PKG_VERSION"), " (+https://github.com/Dapirz/Hihu-Island)");
pub const SOURCE: &str = "LRCLIB";
/// Minimum gap between two requests to LRCLIB.
const MIN_GAP: Duration = Duration::from_secs(1);
/// 429 without a usable `Retry-After`.
const DEFAULT_BACKOFF: Duration = Duration::from_secs(60);
/// Upper bound for any server-requested back-off.
const MAX_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// Waits up to this long happen inline; longer ones fail the lookup now and
/// retry it later, so the UI isn't left on "loading".
const MAX_INLINE_WAIT: Duration = Duration::from_secs(10);
/// Delayed retries after transient failures (while the track is still current).
const MAX_RETRIES: u32 = 2;
/// Cache size bounds: prune to `CACHE_KEEP` files once over `CACHE_MAX`.
const CACHE_MAX: usize = 2000;
const CACHE_KEEP: usize = 1600;
/// Re-check the cache size after this many writes (long-running sessions).
const PRUNE_EVERY_WRITES: u32 = 200;

const MSG_BUSY: &str = "LRCLIB is busy right now";
const MSG_TIMEOUT: &str = "LRCLIB didn't answer in time";
const MSG_UNREACHABLE: &str = "Can't reach LRCLIB";
/// "LRCLIB error 503": its HTTP status follows.
const MSG_HTTP: &str = "LRCLIB error";
/// Under the lyrics when "Wrong lyrics?" found nothing else.
const OTHER_NONE: &str = "No other copy";
const OTHER_FAILED: &str = "Try again later";

/// A lookup that failed with `msg` failed on LRCLIB's side: it was busy,
/// didn't answer in time, couldn't be reached or had a server error. The
/// service asks again later on its own; nothing was wrong with the song or
/// with this copy.
#[cfg(test)]
pub fn lrclib_trouble(msg: &str) -> bool {
    [MSG_BUSY, MSG_TIMEOUT, MSG_UNREACHABLE].contains(&msg) || msg.strip_prefix(MSG_HTTP).and_then(|s| s.trim().parse::<u16>().ok()).is_some_and(|s| s >= 500)
}

pub struct LyricsService {
    shared: Arc<Shared>,
}

impl LyricsService {
    pub fn start(sink: EventSink) -> io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("poni-lyrics".into())
            .spawn(move || worker_main(worker, sink))
            .map_err(|e| io::Error::other(format!("could not start the lyrics thread: {e}")))?;
        Ok(Self { shared })
    }

    /// Queue a lookup for `s` and return immediately (UI thread safe). The
    /// answer arrives as `AppEvent::Lyrics` with `s.track_key`.
    pub fn request(&self, s: &MediaSession) {
        self.queue(s, false);
    }

    /// The lyrics shown for `s` are wrong: look for another LRCLIB copy of
    /// the song. The answer is `LyricsResult::Found` with it, or `Kept`.
    pub fn other_copy(&self, s: &MediaSession) {
        self.queue(s, true);
    }

    fn queue(&self, s: &MediaSession, other: bool) {
        fn clip(s: &str) -> String {
            s.chars().take(300).collect()
        }
        let job = Job {
            track_key: s.track_key.clone(),
            // A page may name itself anything, at any length: the lookup
            // works on a title's worth (the guessing is quadratic in it).
            query: TrackQuery {
                title: clip(&s.title),
                artist: clip(&s.artist),
                album: clip(&s.album),
                duration_s: duration_secs(s.timeline.duration_s),
            },
            browser: nowplaying::is_browser(&s.app_id),
            attempt: 0,
            other,
        };
        {
            let mut q = self.shared.lock();
            q.newest_key = job.track_key.clone();
            q.pending = Some(job);
            q.retry = None;
        }
        self.shared.cv.notify_all();
    }
}

impl Drop for LyricsService {
    fn drop(&mut self) {
        // The worker exits at its next wait; a request in flight finishes
        // (bounded by the HTTP timeout) on its own. Never join from the UI thread.
        self.shared.lock().shutdown = true;
        self.shared.cv.notify_all();
    }
}

// ------------------------------------------------------------------ queue

#[derive(Clone, Debug)]
struct Job {
    track_key: String,
    query: TrackQuery,
    /// A browser tab: the title is a video title ("Artist - Song").
    browser: bool,
    /// 0 for a fresh request, n for the n-th delayed retry.
    attempt: u32,
    /// Asked for another copy than the one shown ("Wrong lyrics?").
    other: bool,
}

#[derive(Default)]
struct Queue {
    /// The next job; a new request replaces it (latest wins).
    pending: Option<Job>,
    /// A delayed retry of the current track, run once its time comes.
    retry: Option<(Instant, Job)>,
    /// Track key of the newest request; anything else is stale.
    newest_key: String,
    shutdown: bool,
}

#[derive(Default)]
struct Shared {
    q: Mutex<Queue>,
    cv: Condvar,
}

impl Shared {
    /// The queue holds plain data, so a panic elsewhere can't leave it
    /// inconsistent: recover from poisoning instead of panicking.
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.q.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn wait_for<'a>(&self, g: MutexGuard<'a, Queue>, timeout: Option<Duration>) -> MutexGuard<'a, Queue> {
        match timeout {
            Some(d) => match self.cv.wait_timeout(g, d) {
                Ok((g, _)) => g,
                Err(p) => p.into_inner().0,
            },
            None => self.cv.wait(g).unwrap_or_else(|p| p.into_inner()),
        }
    }
}

// ----------------------------------------------------------------- worker

/// Why a lookup stopped without an answer.
enum Halt {
    /// Superseded by a newer track, or shutting down: say nothing.
    Abandoned,
    /// Show `msg`; retry at `retry_at` while the track is still current.
    Failed { msg: String, retry_at: Option<Instant> },
}

enum Fetched {
    /// `unchecked`: `/api/get`'s own answer, not yet held against the other
    /// copies' language.
    Found { record: LrclibRecord, unchecked: bool },
    Missing,
}

/// A record shown, to be held against the other copies' language and asked
/// for its words' times.
struct Check {
    path: PathBuf,
    query: TrackQuery,
    record: LrclibRecord,
    /// The copies turned down ("Wrong lyrics?"): a pick keeps its copy.
    tried: Vec<i64>,
    /// `record` is from the cache of a lookup that got some word times wrong
    /// ([`CacheEntry::old_words`]).
    old_words: bool,
}

fn worker_main(shared: Arc<Shared>, sink: EventSink) {
    // Declared first so it is dropped last, after the worker's HttpClient.
    let _com = MtaGuard::new();
    let cache_dir = crate::paths::lyrics_cache_dir();
    prune_cache(&cache_dir);
    let mut w = Worker { shared, sink, cache_dir, client: None, last_request: None, blocked_until: None, writes: 0, check: None };
    while let Some(job) = w.next_job() {
        w.process(job);
    }
}

struct Worker {
    shared: Arc<Shared>,
    sink: EventSink,
    cache_dir: PathBuf,
    /// Created on first use; reused so connections are pooled.
    client: Option<Client>,
    /// When the last request to LRCLIB finished.
    last_request: Option<Instant>,
    /// No requests before this (server asked us to back off).
    blocked_until: Option<Instant>,
    /// Cache writes since the last prune.
    writes: u32,
    /// The check still owed once the lyrics are delivered.
    check: Option<Check>,
}

impl Worker {
    /// Sleep until there is work: a queued job or a delayed retry that is
    /// due; `None` on shutdown.
    fn next_job(&self) -> Option<Job> {
        let mut q = self.shared.lock();
        loop {
            if q.shutdown {
                return None;
            }
            if let Some(job) = q.pending.take() {
                return Some(job);
            }
            let timeout = match &q.retry {
                Some((at, _)) => {
                    let now = Instant::now();
                    if *at <= now {
                        return q.retry.take().map(|(_, job)| job);
                    }
                    Some(*at - now)
                }
                None => None,
            };
            q = self.shared.wait_for(q, timeout);
        }
    }

    fn is_current(&self, job: &Job) -> bool {
        let q = self.shared.lock();
        !q.shutdown && q.newest_key == job.track_key
    }

    fn deliver(&self, job: &Job, result: LyricsResult) {
        if self.is_current(job) {
            self.sink.send(AppEvent::Lyrics { track_key: job.track_key.clone(), result });
        }
    }

    fn process(&mut self, job: Job) {
        let res = if job.other { self.other_copy(&job) } else { self.lookup(&job) };
        match res {
            Ok(result) => self.send(&job, result),
            Err(Halt::Abandoned) => {}
            // The lyrics shown stay; asked again by hand, not retried.
            Err(Halt::Failed { .. }) if job.other => self.deliver(&job, LyricsResult::Kept(OTHER_FAILED.into())),
            Err(Halt::Failed { msg, retry_at }) => {
                self.deliver(&job, LyricsResult::Error(msg));
                if let Some(at) = retry_at {
                    self.schedule_retry(job, at);
                }
                return;
            }
        }
        if let Some(check) = self.check.take() {
            // A failure says nothing: the lyrics stay, and the check is
            // still owed.
            let _ = self.check_again(&job, check);
        }
    }

    fn send(&self, job: &Job, mut result: LyricsResult) {
        if let LyricsResult::Found { lyrics, ruby, wants_ja_readings, .. } = &mut result {
            // Readings for Japanese / Korean / Chinese lines, worked out
            // here so the UI thread never waits on the analyzer.
            let read = super::romanize::pronounce(lyrics);
            (*ruby, *wants_ja_readings) = (read.ruby, read.wants_ja_readings);
        }
        self.deliver(job, result);
    }

    /// The lyrics are on screen: one search, the song's own language instead
    /// if most copies have it (`lrclib::original`), and word times if the
    /// copy kept has none. A request queued meanwhile goes first; the song is
    /// then checked when next asked for.
    fn check_again(&mut self, job: &Job, check: Check) -> Result<(), Halt> {
        if self.shared.lock().pending.is_some() {
            return Ok(());
        }
        let Check { path, query, record, tried, old_words } = check;
        let mut server_failed = None;
        let hits = self.search_all(job, &query, &mut server_failed)?;
        // "Wrong lyrics?" asked while asking: that pick decides.
        let overtaken = |w: &Self| w.shared.lock().pending.as_ref().is_some_and(|j| j.other);
        if server_failed.is_some() || overtaken(self) {
            return Ok(());
        }
        let found = lrclib::original(&hits, &query, &record).filter(|_| tried.is_empty()).cloned();
        if let Some(r) = &found {
            crate::pinfo!("lyrics {}: copy {} in the song's own language instead of {}", lrclib::cache_key(&query), r.id, record.id);
        }
        // Old words that can't be dropped: nothing stored, still owed.
        let Some(mut keep) = rechecked(&record, found, &hits, &query, old_words) else { return Ok(()) };
        // The search doesn't list the copy kept: it may have words by now.
        if !keep.has_words() && keep.id != 0 && !hits.iter().any(|r| r.id == keep.id) {
            let resp = self.call(job, &lrclib::id_url(keep.id))?;
            match resp.status {
                200 => match lrclib::parse_get(&resp.body) {
                    Ok(own) => {
                        lrclib::borrow_words(&mut keep, &own);
                    }
                    Err(e) => return Err(self.bad_reply(job, "/api/get/<id>", &e)),
                },
                400 | 404 => {}
                s => return Err(self.http_error(job, s)),
            }
            if overtaken(self) {
                return Ok(());
            }
        }
        let changed = keep != record;
        if changed && keep.has_words() {
            crate::pinfo!("lyrics {}: words timed", lrclib::cache_key(&query));
        }
        self.store(&path, &CacheEntry { tried, ..CacheEntry::new(Some(keep.clone()), crate::clock::unix_now()) });
        if changed {
            self.send(job, to_result(Some(&keep), job, SOURCE));
        }
        Ok(())
    }

    fn schedule_retry(&self, job: Job, at: Instant) {
        if job.attempt >= MAX_RETRIES {
            return;
        }
        let mut q = self.shared.lock();
        if q.shutdown || q.newest_key != job.track_key || q.pending.is_some() {
            return;
        }
        q.retry = Some((at, Job { attempt: job.attempt + 1, ..job }));
        // The worker itself is the only waiter and it is not waiting right
        // now, so no notify is needed.
    }

    fn lookup(&mut self, job: &Job) -> Result<LyricsResult, Halt> {
        let q = lrclib::normalize_query(&job.query);
        if q.title.trim().is_empty() {
            // Nothing to search for; answer so the UI doesn't sit on "loading".
            return Ok(LyricsResult::NotFound);
        }
        self.lookup_lrclib(job, &q)
    }

    fn lookup_lrclib(&mut self, job: &Job, q: &TrackQuery) -> Result<LyricsResult, Halt> {
        let key = lrclib::cache_key(q);
        let (path, cached) = read_cache_for(&self.cache_dir, q);
        if let Some(entry) = &cached {
            if is_fresh(entry, crate::clock::unix_now()) {
                if let Some(record) = entry.record.as_ref().filter(|_| needs_check(entry, crate::clock::unix_now())) {
                    let old_words = entry.old_words();
                    self.check = Some(Check { path: path.clone(), query: q.clone(), record: record.clone(), tried: entry.tried.clone(), old_words });
                }
                return Ok(to_result(entry.record.as_ref(), job, SOURCE));
            }
        }
        let tried = cached.as_ref().map(|e| e.tried.clone()).unwrap_or_default();
        match self.fetch(job, q, tried.is_empty()) {
            Ok(Fetched::Found { record, unchecked }) => {
                crate::pinfo!(
                    "lyrics {key}: {}",
                    if record.instrumental {
                        "instrumental"
                    } else if record.has_words() {
                        "synced, words timed"
                    } else if record.has_synced() {
                        "synced, lines only"
                    } else {
                        "plain"
                    }
                );
                let now = crate::clock::unix_now();
                if unchecked {
                    self.store(&path, &CacheEntry { tried: tried.clone(), ..CacheEntry::unchecked(record.clone(), now) });
                    self.check = Some(Check { path, query: q.clone(), record: record.clone(), tried, old_words: false });
                } else {
                    self.store(&path, &CacheEntry { tried, ..CacheEntry::new(Some(record.clone()), now) });
                }
                Ok(to_result(Some(&record), job, SOURCE))
            }
            Ok(Fetched::Missing) => {
                crate::pinfo!("lyrics {key}: not on LRCLIB");
                self.store(&path, &CacheEntry { tried, ..CacheEntry::new(None, crate::clock::unix_now()) });
                Ok(LyricsResult::NotFound)
            }
            Err(Halt::Failed { msg, retry_at }) => match cached.as_ref().and_then(|e| e.record.as_ref()) {
                // An expired hit beats an error.
                Some(record) => Ok(to_result(Some(record), job, SOURCE)),
                None => Err(Halt::Failed { msg, retry_at }),
            },
            Err(Halt::Abandoned) => Err(Halt::Abandoned),
        }
    }

    /// "Wrong lyrics?": the next LRCLIB copy of the song, best first, then
    /// round again (`lrclib::next_copy`). The pick and the copies turned
    /// down are cached, so the song keeps them.
    fn other_copy(&mut self, job: &Job) -> Result<LyricsResult, Halt> {
        let q = lrclib::normalize_query(&job.query);
        if q.title.trim().is_empty() {
            return Ok(LyricsResult::Kept(OTHER_NONE.into()));
        }
        let key = lrclib::cache_key(&q);
        let (path, cached) = read_cache_for(&self.cache_dir, &q);
        let current = cached.as_ref().and_then(|e| e.record.as_ref()).map_or(0, |r| r.id);
        let tried = cached.as_ref().map(|e| e.tried.clone()).unwrap_or_default();
        let mut searches = vec![q.clone()];
        if job.browser {
            searches.extend(lrclib::title_guesses(&q));
        }
        let mut found = Vec::new();
        let mut server_failed = None;
        for sq in &searches {
            found.extend(self.search_all(job, sq, &mut server_failed)?);
        }
        let ranked = lrclib::ranked(&found, &q);
        match lrclib::next_copy(&ranked, current, &tried) {
            Some((record, tried)) => {
                crate::pinfo!("lyrics {key}: copy {} instead of {current} ({} turned down)", record.id, tried.len());
                let mut record = record.clone();
                borrow_from(&mut record, &found, &q);
                self.store(&path, &CacheEntry { tried, ..CacheEntry::new(Some(record.clone()), crate::clock::unix_now()) });
                Ok(to_result(Some(&record), job, SOURCE))
            }
            None => match server_failed {
                Some(h) => Err(h),
                None => Ok(LyricsResult::Kept(OTHER_NONE.into())),
            },
        }
    }

    fn store(&mut self, path: &Path, entry: &CacheEntry) {
        write_cache(path, entry);
        self.writes += 1;
        if self.writes >= PRUNE_EVERY_WRITES {
            self.writes = 0;
            prune_cache(&self.cache_dir);
        }
    }

    /// `language`: prefer copies in the song's own language.
    fn fetch(&mut self, job: &Job, q: &TrackQuery, language: bool) -> Result<Fetched, Halt> {
        // Set when /api/get or a search failed on LRCLIB's side. The other
        // lookups still run, but a miss is then no longer a sure "no lyrics"
        // and isn't cached.
        let mut server_failed = None;
        // Plain lyrics found on the way. One signature can hold a plain-only
        // copy while another copy of the song is synced, so the looser
        // lookups still run before settling for these.
        let mut plain: Option<LrclibRecord> = None;
        // /api/get needs an artist; try the full signature, then without album.
        if !q.artist.is_empty() {
            let mut urls = vec![lrclib::get_url(q)];
            if !q.album.is_empty() {
                urls.push(lrclib::get_url(&TrackQuery { album: String::new(), ..q.clone() }));
            }
            for url in urls {
                let resp = self.call(job, &url)?;
                match resp.status {
                    200 => match lrclib::parse_get(&resp.body) {
                        Ok(record) if complete(&record) => {
                            let unchecked = !record.instrumental && (language && !record.foreign_script() || !record.has_words());
                            return Ok(Fetched::Found { record, unchecked });
                        }
                        Ok(record) if usable(&record) => {
                            plain.get_or_insert(record);
                        }
                        Ok(_) => {}
                        Err(e) => return Err(self.bad_reply(job, "/api/get", &e)),
                    },
                    // No such signature: try the next, looser one.
                    404 => {}
                    // LRCLIB rejected the query shape (e.g. no duration); the
                    // album-less /api/get would be rejected too, so search.
                    400 => break,
                    // A signature LRCLIB doesn't hold sends it to outside
                    // sources, which can answer 503 while busy; the search
                    // only reads its own database and usually still works.
                    s if s >= 500 => {
                        server_failed = Some(self.http_error(job, s));
                        break;
                    }
                    s => return Err(self.http_error(job, s)),
                }
            }
        }
        let mut searches = vec![q.clone()];
        // A browser tab whose channel isn't the artist (a lyric-video
        // channel, a record label): read the title as "Artist - Song", then
        // as "Song - Artist", and search again.
        if job.browser {
            searches.extend(lrclib::title_guesses(q));
        }
        for sq in &searches {
            // `/api/get`'s plain answer may be the translation too.
            let hits = self.search_all(job, sq, &mut server_failed)?;
            if let Some(better) = plain.as_ref().filter(|_| language).and_then(|p| lrclib::original(&hits, sq, p)) {
                plain = Some(better.clone());
            }
            // The best usable match, in the song's own language.
            if let Some(best) = lrclib::best_match(&hits, sq).filter(|r| usable(r)) {
                let mut record = lrclib::original(&hits, sq, best).filter(|_| language).unwrap_or(best).clone();
                borrow_from(&mut record, &hits, sq);
                if complete(&record) {
                    return Ok(Fetched::Found { record, unchecked: false });
                }
                plain.get_or_insert(record);
            }
        }
        match plain {
            Some(record) => Ok(Fetched::Found { record, unchecked: false }),
            None => server_failed.map_or(Ok(Fetched::Missing), Err),
        }
    }

    /// `/api/search`'s hits for `q`, by title + primary artist. A 5xx is
    /// noted in `server_failed` and counts as no hits here: LRCLIB can answer
    /// 503 to a search it holds nothing for (a video title read the wrong
    /// way) while the next reading of the title works.
    fn search_all(&mut self, job: &Job, q: &TrackQuery, server_failed: &mut Option<Halt>) -> Result<Vec<LrclibRecord>, Halt> {
        let search = TrackQuery {
            title: q.title.clone(),
            artist: lrclib::primary_artist(&q.artist),
            album: String::new(),
            duration_s: q.duration_s,
        };
        let resp = self.call(job, &lrclib::search_url(&search))?;
        match resp.status {
            200 => match lrclib::parse_search(&resp.body) {
                Ok(records) => Ok(records),
                Err(e) => Err(self.bad_reply(job, "/api/search", &e)),
            },
            400 | 404 => Ok(Vec::new()),
            s if s >= 500 => {
                let failed = self.http_error(job, s);
                server_failed.get_or_insert(failed);
                Ok(Vec::new())
            }
            s => Err(self.http_error(job, s)),
        }
    }

    /// One paced request. 429s set the shared back-off; a short one is waited
    /// out and the request repeated once.
    fn call(&mut self, job: &Job, url: &str) -> Result<http::Response, Halt> {
        for _ in 0..2 {
            self.pace(job)?;
            let client = match self.client.take() {
                Some(c) => c,
                None => Client::new(USER_AGENT).map_err(|e| {
                    crate::pwarn!("lyrics: {e}");
                    Halt::Failed { msg: "Lyrics are unavailable".into(), retry_at: Some(Instant::now() + retry_delay(job.attempt)) }
                })?,
            };
            let res = client.get(url, http::DEFAULT_TIMEOUT);
            self.client = Some(client);
            self.last_request = Some(Instant::now());
            match res {
                Ok(r) if r.status == 429 => {
                    let wait = r.retry_after_s.map(Duration::from_secs).unwrap_or(DEFAULT_BACKOFF).min(MAX_BACKOFF);
                    crate::pwarn!("lyrics: LRCLIB rate limit, backing off {} s", wait.as_secs());
                    self.blocked_until = Some(Instant::now() + wait);
                    // `pace` waits a short back-off out, or fails with a retry.
                }
                Ok(r) => return Ok(r),
                Err(e) => {
                    crate::pwarn!("lyrics: request failed: {e}");
                    let msg = match e {
                        FetchError::Timeout => MSG_TIMEOUT,
                        FetchError::Network(_) => MSG_UNREACHABLE,
                        FetchError::Other(_) => "Lyrics are unavailable",
                    };
                    return Err(Halt::Failed { msg: msg.into(), retry_at: Some(Instant::now() + retry_delay(job.attempt)) });
                }
            }
        }
        Err(self.busy())
    }

    /// Wait for the rate limit / back-off. Aborts when the job goes stale or
    /// the service stops; fails (with a retry) when the wait would be long.
    fn pace(&self, job: &Job) -> Result<(), Halt> {
        let mut until = self.last_request.map(|t| t + MIN_GAP);
        if let Some(b) = self.blocked_until {
            until = Some(until.map_or(b, |u| u.max(b)));
        }
        let Some(until) = until else {
            return if self.is_current(job) { Ok(()) } else { Err(Halt::Abandoned) };
        };
        if until.saturating_duration_since(Instant::now()) > MAX_INLINE_WAIT {
            return Err(self.busy());
        }
        let mut q = self.shared.lock();
        loop {
            if q.shutdown || q.newest_key != job.track_key {
                return Err(Halt::Abandoned);
            }
            let now = Instant::now();
            if now >= until {
                return Ok(());
            }
            q = self.shared.wait_for(q, Some(until - now));
        }
    }

    fn busy(&self) -> Halt {
        let at = self.blocked_until.unwrap_or_else(Instant::now).max(Instant::now() + MIN_GAP);
        Halt::Failed { msg: MSG_BUSY.into(), retry_at: Some(at) }
    }

    fn http_error(&self, job: &Job, status: u16) -> Halt {
        crate::pwarn!("lyrics: LRCLIB answered HTTP {status}");
        // Server trouble is worth a later retry; other client errors are not.
        let retry_at = (status >= 500).then(|| Instant::now() + retry_delay(job.attempt));
        Halt::Failed { msg: format!("{MSG_HTTP} {status}"), retry_at }
    }

    /// A 200 that isn't LRCLIB JSON (captive portal, proxy page, API change):
    /// never cache it as a miss.
    fn bad_reply(&self, job: &Job, endpoint: &str, err: &str) -> Halt {
        crate::pwarn!("lyrics: unreadable {endpoint} reply: {err}");
        Halt::Failed {
            msg: "Unexpected reply from LRCLIB".into(),
            retry_at: Some(Instant::now() + retry_delay(job.attempt)),
        }
    }
}

/// A record that answers the lookup for good: synced lyrics, or a definite
/// "instrumental".
fn complete(r: &LrclibRecord) -> bool {
    r.instrumental || r.has_full_synced()
}

fn to_result(record: Option<&LrclibRecord>, job: &Job, source: &str) -> LyricsResult {
    if record.is_some_and(|r| r.instrumental) {
        return LyricsResult::Instrumental;
    }
    match record.and_then(|r| lyrics_for(r, job.query.duration_s)) {
        Some(lyrics) => LyricsResult::Found { lyrics, source: source.into(), ruby: Vec::new(), wants_ja_readings: false },
        None => LyricsResult::NotFound,
    }
}

// ------------------------------------------------------------------ cache

fn read_cache(path: &Path) -> Option<CacheEntry> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            crate::pwarn!("lyrics cache: cannot read {}: {e}", path.display());
            // Invalid UTF-8 means a damaged file; anything else may be transient.
            if e.kind() == io::ErrorKind::InvalidData {
                let _ = fs::remove_file(path);
            }
            return None;
        }
    };
    match serde_json::from_str::<CacheEntry>(&text) {
        Ok(entry) if entry.v == CacheEntry::VERSION => {
            touch(path);
            Some(entry)
        }
        Ok(_) => None,
        Err(e) => {
            crate::pwarn!("lyrics cache: dropping unreadable {}: {e}", path.display());
            let _ = fs::remove_file(path);
            None
        }
    }
}

/// The cache file of a song and what it holds.
/// A file under the name older versions gave it (the key then included the
/// song's length in seconds) is renamed to the new one the first time it is
/// found, with its `tried` list and pick.
fn read_cache_for(dir: &Path, q: &TrackQuery) -> (PathBuf, Option<CacheEntry>) {
    let path = dir.join(format!("{}.json", lrclib::cache_key(q)));
    if let Some(entry) = read_cache(&path) {
        return (path, Some(entry));
    }
    if path.exists() {
        return (path, None);
    }
    let old = dir.join(format!("{}.json", lrclib::legacy_cache_key(q)));
    if fs::rename(&old, &path).is_ok() {
        let entry = read_cache(&path);
        return (path, entry);
    }
    (path, None)
}

/// A hit counts as use: bump the file's modified time so `prune_cache`
/// (oldest first) drops songs nobody plays any more, not the favourites.
/// Runs on the lyrics worker; errors are ignored.
fn touch(path: &Path) {
    let _ = fs::File::options().write(true).open(path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
}

fn write_cache(path: &Path, entry: &CacheEntry) {
    if let Err(e) = poni_core::store::write_json_atomic(path, entry) {
        crate::pwarn!("lyrics cache: cannot write {}: {e}", path.display());
    }
}

/// Remove leftovers of interrupted writes and of the Apple Music lyrics an
/// older copy cached (`am-*.json`), and keep the folder bounded (oldest
/// entries go first).
fn prune_cache(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with("am-") {
            let _ = fs::remove_file(&path);
            continue;
        }
        match path.extension().and_then(|e| e.to_str()) {
            Some("tmp") => {
                let _ = fs::remove_file(&path);
            }
            Some("json") => {
                let modified = entry.metadata().and_then(|m| m.modified()).ok();
                files.push((modified, path));
            }
            _ => {}
        }
    }
    let victims = prune_victims(files, CACHE_MAX, CACHE_KEEP);
    if !victims.is_empty() {
        crate::pinfo!("lyrics cache: pruning {} old entries", victims.len());
    }
    for path in victims {
        let _ = fs::remove_file(path);
    }
}

/// OS-free helpers (unit-tested on any host).
mod pure {
    use poni_core::lrc::{parse_lrc, LyricLine, Lyrics};
    use poni_core::lrclib::{self, timing_fits, LrclibRecord, TrackQuery, MIN_LINES};
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    /// Misses are re-checked after 3 days (LRCLIB grows every day).
    pub const NEGATIVE_TTL_S: i64 = 3 * 24 * 3600;
    /// Plain-only hits are re-checked after 30 days in case synced lyrics appeared.
    pub const PLAIN_TTL_S: i64 = 30 * 24 * 3600;

    /// One file in the lyrics cache.
    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    pub struct CacheEntry {
        /// Format version.
        #[serde(default)]
        pub v: u32,
        /// The lookup that wrote it ([`CacheEntry::LOOKUP`]); 0 in files from
        /// before it was recorded.
        #[serde(default)]
        pub lookup: u32,
        /// Unix seconds when LRCLIB was asked.
        pub fetched_at: i64,
        /// The matched record; `None` records a miss.
        #[serde(default)]
        pub record: Option<LrclibRecord>,
        /// LRCLIB ids of the copies turned down with "Wrong lyrics?" (the
        /// record is the one picked instead). Not written while empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pub tried: Vec<i64>,
    }

    impl CacheEntry {
        pub const VERSION: u32 = 1;
        /// Raised whenever the lookup learns to find songs it used to miss
        /// (2: subtitle tags and "Song - Artist" video titles), so misses
        /// from an older lookup are asked again instead of kept for 3 days
        /// (3: lines squeezed into the song's start; 4: a synced hit is held
        /// against the language of the song's other copies, `needs_check`;
        /// 5: words' times; 6: words paired and rounded rightly, so older
        /// ones are fetched anew, `rechecked`; 7: a hit still to be checked is
        /// told apart from an older one's word times; 8: lines cut or spelled
        /// otherwise get their words by their letters, so older words are
        /// fetched anew; 9: and a hit still to be checked is told apart).
        pub const LOOKUP: u32 = 9;
        /// The first lookup whose words' times are as good as this one's.
        pub const WORDS: u32 = 8;

        pub fn new(record: Option<LrclibRecord>, now: i64) -> Self {
            Self { v: Self::VERSION, lookup: Self::LOOKUP, fetched_at: now, record, tried: Vec::new() }
        }

        /// A hit still to be held against the other copies' language: written
        /// as the lookup before this one, so it is checked when next played
        /// if the check doesn't happen now.
        pub fn unchecked(record: LrclibRecord, now: i64) -> Self {
            Self { lookup: Self::LOOKUP - 1, ..Self::new(Some(record), now) }
        }

        /// Whether the record's word times are from a lookup that got some
        /// wrong.
        pub fn old_words(&self) -> bool {
            self.lookup < Self::WORDS
        }
    }

    // An unchecked hit (`LOOKUP - 1`) mustn't read as having old words.
    const _: () = assert!(CacheEntry::WORDS < CacheEntry::LOOKUP);

    /// Whether `e` can be used without asking LRCLIB again.
    pub fn is_fresh(e: &CacheEntry, now: i64) -> bool {
        if let Some(r) = &e.record {
            // A "Wrong lyrics?" pick is never replaced by a lookup.
            if !e.tried.is_empty() {
                return true;
            }
            // Synced lyrics and instrumental flags don't go stale.
            // Lines squeezed into the song's start, from a lookup that didn't
            // check for that: look again now.
            if r.squeezed() && e.lookup < CacheEntry::LOOKUP {
                return false;
            }
            if r.has_synced() || r.instrumental {
                return true;
            }
        } else if e.lookup < CacheEntry::LOOKUP {
            // A miss from a lookup that knew fewer ways to find the song.
            return false;
        }
        let age = now - e.fetched_at;
        if age < -24 * 3600 {
            // Written "in the future": the clock was wrong; don't trust it.
            return false;
        }
        let ttl = if e.record.is_some() { PLAIN_TTL_S } else { NEGATIVE_TTL_S };
        age < ttl
    }

    /// Whether a cached hit that is shown as it is still owes the background
    /// check: synced, and from before the check (or one that didn't get
    /// through), or without word times for [`PLAIN_TTL_S`].
    pub fn needs_check(e: &CacheEntry, now: i64) -> bool {
        e.record.as_ref().is_some_and(|r| {
            r.has_synced() && !r.instrumental && (e.lookup < CacheEntry::LOOKUP || now - e.fetched_at > PLAIN_TTL_S && !r.has_words())
        })
    }

    /// Give a synced record without word times those of the copies in `hits`:
    /// its own first, then the best.
    pub fn borrow_from(record: &mut LrclibRecord, hits: &[LrclibRecord], q: &TrackQuery) {
        if record.instrumental || !record.has_synced() {
            return;
        }
        let id = record.id;
        let own = hits.iter().filter(|r| id != 0 && r.id == id);
        for other in own.chain(lrclib::ranked(hits, q)) {
            if record.has_words() {
                break;
            }
            lrclib::borrow_words(record, other);
        }
    }

    /// What the check keeps: the copy `found` to take its place, else the one
    /// shown, with words borrowed from the search's `hits` if it has none.
    /// `old_words`: the shown one's are an older lookup's, so they go first;
    /// `None` when they can't (times no rewrite reads back).
    pub fn rechecked(record: &LrclibRecord, found: Option<LrclibRecord>, hits: &[LrclibRecord], q: &TrackQuery, old_words: bool) -> Option<LrclibRecord> {
        let mut keep = match found {
            Some(found) => found,
            None => {
                let mut shown = record.clone();
                if old_words && !shown.drop_words() {
                    return None;
                }
                shown
            }
        };
        if !keep.has_words() {
            borrow_from(&mut keep, hits, q);
        }
        Some(keep)
    }

    /// Whether a record answers the lookup (lyrics or a definite "instrumental").
    pub fn usable(r: &LrclibRecord) -> bool {
        r.instrumental || lyrics_from_record(r).is_some()
    }

    /// The lyrics to show for a record: synced when available, else plain.
    /// `None` for instrumentals and records without real text (fewer than
    /// `MIN_LINES` lines: a title, a lone "♪").
    pub fn lyrics_from_record(r: &LrclibRecord) -> Option<Lyrics> {
        if r.instrumental {
            return None;
        }
        let synced = r.synced_lyrics.as_deref().filter(|s| !s.trim().is_empty()).map(parse_lrc);
        if let Some(l) = &synced {
            if l.synced && l.text_lines() >= MIN_LINES {
                return synced;
            }
        }
        if let Some(text) = r.plain_lyrics.as_deref().filter(|s| !s.trim().is_empty()) {
            let l = trim_blank_edges(Lyrics::plain(text));
            if l.text_lines() >= MIN_LINES {
                return Some(l);
            }
        }
        // "Synced" text without usable timestamps still reads as plain lyrics.
        synced.map(trim_blank_edges).filter(|l| l.text_lines() >= MIN_LINES)
    }

    /// The lyrics to show while a `playing_s`-second track plays. Synced
    /// lyrics stay synced only when the record is about as long; otherwise
    /// (a music video's intro, a radio edit) they would light up the wrong
    /// lines, so they're shown unsynced.
    pub fn lyrics_for(r: &LrclibRecord, playing_s: u32) -> Option<Lyrics> {
        let l = lyrics_from_record(r)?;
        if !l.synced || (timing_fits(r.duration, playing_s) && poni_core::lrclib::spans_song(&l, r.duration)) {
            return Some(l);
        }
        if let Some(text) = r.plain_lyrics.as_deref() {
            let plain = trim_blank_edges(Lyrics::plain(text));
            if plain.text_lines() >= MIN_LINES {
                return Some(plain);
            }
        }
        let lines = l.lines.into_iter().map(|x| LyricLine::new(0.0, x.text)).collect();
        Some(trim_blank_edges(Lyrics { lines, synced: false }))
    }

    /// Drop blank rows at the start and end of unsynced lyrics (blank rows
    /// in between are stanza breaks and stay).
    fn trim_blank_edges(mut l: Lyrics) -> Lyrics {
        if !l.synced {
            while l.lines.last().is_some_and(|x| x.text.trim().is_empty()) {
                l.lines.pop();
            }
            let lead = l.lines.iter().take_while(|x| x.text.trim().is_empty()).count();
            l.lines.drain(..lead);
        }
        l
    }

    /// Whole seconds for LRCLIB's duration match; 0 when unknown.
    pub fn duration_secs(d: f64) -> u32 {
        if d.is_finite() && d > 0.5 {
            d.round().min(u32::MAX as f64) as u32
        } else {
            0
        }
    }

    /// Delay before the n-th delayed retry (0-based attempt that just failed).
    pub fn retry_delay(attempt: u32) -> Duration {
        Duration::from_secs(if attempt == 0 { 30 } else { 120 })
    }

    /// Which cache files to delete: none while `files.len() <= max`, else the
    /// oldest ones (unknown times first) down to `keep`.
    pub fn prune_victims(mut files: Vec<(Option<SystemTime>, PathBuf)>, max: usize, keep: usize) -> Vec<PathBuf> {
        if files.len() <= max {
            return Vec::new();
        }
        files.sort_by_key(|(t, _)| *t);
        let excess = files.len() - keep.min(files.len());
        files.into_iter().take(excess).map(|(_, p)| p).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // Fixtures are original placeholder text, not real lyrics.
        fn rec(synced: Option<&str>, plain: Option<&str>, instrumental: bool) -> LrclibRecord {
            LrclibRecord {
                id: 1,
                track_name: "Paper Boats".into(),
                artist_name: "The Lanterns".into(),
                album_name: None,
                duration: Some(201.0),
                instrumental,
                plain_lyrics: plain.map(Into::into),
                synced_lyrics: synced.map(Into::into),
                lyricsfile: None,
            }
        }

        // Spread over the song, as real lyrics are (squeezed into its start, they would not count as synced).
        const SYNCED: &str = "[00:01.00]first row\n[01:04.50]second row\n[02:08.00]third row\n[02:52.00]fourth row\n";
        const PLAIN: &str = "first row\nsecond row\nthird row\nfourth row";

        #[test]
        fn prefers_synced_then_plain() {
            let r = rec(Some(SYNCED), Some(PLAIN), false);
            let l = lyrics_from_record(&r).unwrap();
            assert!(l.synced);
            assert_eq!(l.lines.len(), 4);
            assert!((l.lines[1].time_s - 64.5).abs() < 1e-9);

            let r = rec(None, Some("\n\nfirst row\n\nsecond row\nthird row\nfourth row\n\n"), false);
            let l = lyrics_from_record(&r).unwrap();
            assert!(!l.synced);
            let rows: Vec<&str> = l.lines.iter().map(|x| x.text.as_str()).collect();
            assert_eq!(rows, vec!["first row", "", "second row", "third row", "fourth row"]);

            // Blank or stub synced text falls back to plain.
            let r = rec(Some("   "), Some(PLAIN), false);
            assert!(!lyrics_from_record(&r).unwrap().synced);
            let r = rec(Some("[00:00.00]Paper Boats"), Some(PLAIN), false);
            assert!(!lyrics_from_record(&r).unwrap().synced);
            // "Synced" text without timestamps still shows as plain lyrics.
            let r = rec(Some(PLAIN), None, false);
            let l = lyrics_from_record(&r).unwrap();
            assert!(!l.synced);
            assert_eq!(l.lines[0].text, "first row");
        }

        #[test]
        fn instrumental_empty_and_stub_records_have_no_lyrics() {
            assert!(lyrics_from_record(&rec(Some(SYNCED), None, true)).is_none());
            assert!(usable(&rec(None, None, true)));
            assert!(lyrics_from_record(&rec(None, None, false)).is_none());
            assert!(!usable(&rec(None, Some("  \n "), false)));
            assert!(usable(&rec(None, Some(PLAIN), false)));
            // Fewer than MIN_LINES lines of text: a stub, not lyrics.
            assert!(!usable(&rec(None, Some("only row"), false)));
            assert!(!usable(&rec(Some("[00:00.00]Paper Boats"), None, false)));
        }

        #[test]
        fn synced_only_when_the_lengths_match() {
            // rec() is 201 s long.
            let r = rec(Some(SYNCED), Some(PLAIN), false);
            assert!(lyrics_for(&r, 203).unwrap().synced);
            assert!(lyrics_for(&r, 0).unwrap().synced);
            // A music video 40 s longer: the plain text, unsynced.
            let l = lyrics_for(&r, 241).unwrap();
            assert!(!l.synced);
            assert_eq!(l.lines.len(), 4);
            // Without plain text, the synced rows lose their times.
            let l = lyrics_for(&rec(Some(SYNCED), None, false), 160).unwrap();
            assert!(!l.synced);
            assert!(l.lines.iter().all(|x| x.time_s == 0.0));
            assert_eq!(l.lines[3].text, "fourth row");
        }

        #[test]
        fn freshness_rules() {
            let now = 1_800_000_000;
            let day = 24 * 3600;
            let miss = CacheEntry::new(None, now - 2 * day);
            assert!(is_fresh(&miss, now));
            let miss = CacheEntry::new(None, now - 3 * day);
            assert!(!is_fresh(&miss, now));
            let synced = CacheEntry::new(Some(rec(Some("[00:01.00]x"), None, false)), now - 900 * day);
            assert!(is_fresh(&synced, now));
            // Lines squeezed into the song's start, cached by an older lookup:
            // looked up again at once; by this one, kept.
            let squeezed = "[00:01.00]one\n[00:02.00]two\n[00:03.00]three\n[00:04.00]four\n";
            let old = CacheEntry { lookup: CacheEntry::LOOKUP - 1, ..CacheEntry::new(Some(rec(Some(squeezed), Some(PLAIN), false)), now - 3600) };
            assert!(!is_fresh(&old, now));
            let new = CacheEntry::new(Some(rec(Some(squeezed), Some(PLAIN), false)), now - 3600);
            assert!(is_fresh(&new, now));
            let old_full = CacheEntry { lookup: CacheEntry::LOOKUP - 1, ..CacheEntry::new(Some(rec(Some(SYNCED), None, false)), now - 900 * day) };
            assert!(is_fresh(&old_full, now));
            let instrumental = CacheEntry::new(Some(rec(None, None, true)), now - 900 * day);
            assert!(is_fresh(&instrumental, now));
            let plain = CacheEntry::new(Some(rec(None, Some("row"), false)), now - 10 * day);
            assert!(is_fresh(&plain, now));
            let plain = CacheEntry::new(Some(rec(None, Some("row"), false)), now - 31 * day);
            assert!(!is_fresh(&plain, now));
            // Timestamps far in the future are distrusted.
            let future = CacheEntry::new(None, now + 2 * day);
            assert!(!is_fresh(&future, now));
            // Misses from an older lookup are asked again; its hits stay.
            let old_miss = CacheEntry { lookup: CacheEntry::LOOKUP - 1, ..CacheEntry::new(None, now - day) };
            assert!(!is_fresh(&old_miss, now));
            let old_synced = CacheEntry { lookup: 0, ..CacheEntry::new(Some(rec(Some("[00:01.00]x"), None, false)), now - day) };
            assert!(is_fresh(&old_synced, now));
        }

        const WORDS: &str = "[00:01.000]<00:01.000>first <00:02.000>row\n[01:04.500]<01:04.500>second <01:05.000>row\n[02:08.000]third row\n[02:52.000]<02:52.000>fourth row\n";

        #[test]
        fn a_picked_copy_is_never_looked_up_again() {
            let now = 1_800_000_000;
            let day = 24 * 3600;
            let squeezed = "[00:01.00]one\n[00:02.00]two\n[00:03.00]three\n[00:04.00]four\n";
            for record in [rec(Some(squeezed), Some(PLAIN), false), rec(None, Some(PLAIN), false)] {
                let old = CacheEntry { lookup: 0, ..CacheEntry::new(Some(record), now - 900 * day) };
                assert!(!is_fresh(&old, now));
                assert!(is_fresh(&CacheEntry { tried: vec![7], ..old }, now));
            }
        }

        #[test]
        fn old_unchecked_or_wordless_hits_are_checked() {
            let now = 1_800_000_000;
            let day = 24 * 3600;
            let hit = || Some(rec(Some(SYNCED), Some(PLAIN), false));
            let old = |record| CacheEntry { lookup: 4, ..CacheEntry::new(record, now - 3600) };
            // Shown at once, and checked.
            assert!(is_fresh(&old(hit()), now));
            assert!(needs_check(&old(hit()), now));
            assert!(needs_check(&CacheEntry::unchecked(rec(Some(SYNCED), None, false), now), now));
            assert!(is_fresh(&CacheEntry::unchecked(rec(Some(SYNCED), None, false), now), now));
            // A pick and a song in its own script too, for their words.
            assert!(needs_check(&CacheEntry { tried: vec![7], ..old(hit()) }, now));
            assert!(needs_check(&old(Some(rec(Some("[00:01.00]첫 번째 줄\n"), None, false))), now));
            // Instrumental, plain or a miss: nothing to check.
            assert!(!needs_check(&old(Some(rec(None, None, true))), now));
            assert!(!needs_check(&old(Some(rec(None, Some(PLAIN), false))), now));
            assert!(!needs_check(&old(None), now));
            // Checked: again only without words, and only after 30 days.
            assert!(!needs_check(&CacheEntry::new(hit(), now - 29 * day), now));
            assert!(needs_check(&CacheEntry::new(hit(), now - 31 * day), now));
            assert!(needs_check(&CacheEntry { tried: vec![7], ..CacheEntry::new(hit(), now - 31 * day) }, now));
            assert!(!needs_check(&CacheEntry::new(Some(rec(Some(WORDS), None, false)), now - 900 * day), now));
        }

        #[test]
        fn words_come_from_the_hits_and_the_text_stays() {
            let q = TrackQuery { title: "Paper Boats".into(), artist: "The Lanterns".into(), album: String::new(), duration_s: 201 };
            let bare = rec(Some(SYNCED), Some(PLAIN), false);
            let timed = LrclibRecord { id: 2, ..rec(Some(WORDS), Some(PLAIN), false) };
            let mut shown = bare.clone();
            borrow_from(&mut shown, std::slice::from_ref(&bare), &q);
            assert_eq!(shown, bare);
            borrow_from(&mut shown, &[bare.clone(), timed], &q);
            assert!(shown.has_words() && shown.id == 1);
            let words = |l: &Lyrics| l.lines.iter().map(|x| x.words.len()).collect::<Vec<_>>();
            let l = lyrics_from_record(&shown).unwrap();
            assert_eq!(words(&l), [2, 2, 0, 1]);
            assert!(l.lines.iter().zip(&parse_lrc(SYNCED).lines).all(|(a, b)| a.text == b.text && a.time_s == b.time_s));
        }

        #[test]
        fn words_from_an_older_lookup_are_fetched_anew() {
            let now = 1_800_000_000;
            // Words timed wrongly by an older lookup: still checked.
            let cached = |lookup| CacheEntry { lookup, ..CacheEntry::new(Some(rec(Some(WORDS), Some(PLAIN), false)), now - 3600) };
            assert!(is_fresh(&cached(5), now) && needs_check(&cached(5), now));
            assert!(!needs_check(&cached(CacheEntry::LOOKUP), now));
        }

        #[test]
        fn an_unchecked_hit_keeps_its_word_times() {
            let now = 1_800_000_000;
            let q = TrackQuery { title: "Paper Boats".into(), artist: "The Lanterns".into(), album: String::new(), duration_s: 201 };
            let timed = rec(Some(WORDS), Some(PLAIN), false);
            // Fetched just now, and the check after it didn't get through.
            let entry = CacheEntry::unchecked(timed.clone(), now);
            assert!(needs_check(&entry, now));
            assert!(!entry.old_words(), "its words are this build's own");
            // The check's hit of the same id has no words: they stay.
            let bare = rec(Some(SYNCED), Some(PLAIN), false);
            assert_eq!(rechecked(&timed, None, &[bare], &q, entry.old_words()), Some(timed.clone()));
            // Only words from before lookup 8 are dropped.
            let at = |lookup| CacheEntry { lookup, ..CacheEntry::new(Some(timed.clone()), now) };
            assert!(at(7).old_words() && !at(8).old_words() && !at(9).old_words());
            // Words from lookup 7 are still shown, then fetched anew.
            assert!(is_fresh(&at(7), now) && needs_check(&at(7), now));
        }

        #[test]
        fn old_words_are_replaced_and_nothing_else() {
            let q = TrackQuery { title: "Paper Boats".into(), artist: "The Lanterns".into(), album: String::new(), duration_s: 201 };
            let right = rec(Some(WORDS), Some(PLAIN), false);
            // The same words, each timed half a second late.
            let wrong = rec(Some(&WORDS.replace(".000>", ".500>")), Some(PLAIN), false);
            assert!(wrong.has_words() && wrong.synced_lyrics != right.synced_lyrics);
            let check = |record, found, hits, old| rechecked(record, found, hits, &q, old).unwrap();
            let keep = check(&wrong, None, std::slice::from_ref(&right), true);
            assert_eq!(keep, right);
            assert_ne!(keep, wrong);
            // The same words again: nothing to send.
            assert_eq!(check(&right, None, std::slice::from_ref(&right), true), right);
            // Words this lookup wrote stay.
            assert_eq!(check(&wrong, None, std::slice::from_ref(&right), false), wrong);
            // No source any more: the lines without words.
            let bare = check(&wrong, None, &[], true);
            assert!(!bare.has_words() && bare.id == wrong.id && bare.plain_lyrics == wrong.plain_lyrics);
            let (a, b) = (parse_lrc(bare.synced_lyrics.as_deref().unwrap()), parse_lrc(wrong.synced_lyrics.as_deref().unwrap()));
            assert!(a.lines.len() == b.lines.len() && a.lines.iter().zip(&b.lines).all(|(a, b)| a.text == b.text && a.time_s == b.time_s && a.words.is_empty()));
            // Without words there is nothing to drop, not a byte of it.
            let plain = rec(Some(SYNCED), Some(PLAIN), false);
            assert_eq!(check(&plain, None, &[], true), plain);
            // A copy just found keeps its own.
            assert_eq!(check(&wrong, Some(right.clone()), &[], true), right);
            // An offset that puts the line past the last stamp there is: its
            // old words can't be dropped, so nothing is kept as checked.
            let stuck = rec(Some("[offset:-600000]\n[600:00.00]<600:00.00>row\n"), None, false);
            assert_eq!(rechecked(&stuck, None, &[], &q, true), None);
        }

        #[test]
        fn cache_entry_roundtrips() {
            let e = CacheEntry::new(Some(rec(Some("[00:01.00]x"), Some("x"), false)), 42);
            let json = serde_json::to_string(&e).unwrap();
            let back: CacheEntry = serde_json::from_str(&json).unwrap();
            assert_eq!(back, e);
            // Files from before the lookup was recorded read as lookup 0.
            let miss: CacheEntry = serde_json::from_str(r#"{"v":1,"fetched_at":7,"record":null}"#).unwrap();
            assert_eq!(miss, CacheEntry { lookup: 0, ..CacheEntry::new(None, 7) });
            let hit: CacheEntry = serde_json::from_str(r#"{"v":1,"lookup":4,"fetched_at":7,"record":{"id":3,"syncedLyrics":"[00:01.00]x"}}"#).unwrap();
            assert_eq!(hit.record.unwrap().synced_lyrics.as_deref(), Some("[00:01.00]x"));
        }

        #[test]
        fn durations_round_or_zero() {
            assert_eq!(duration_secs(201.4), 201);
            assert_eq!(duration_secs(201.5), 202);
            assert_eq!(duration_secs(0.0), 0);
            assert_eq!(duration_secs(0.4), 0);
            assert_eq!(duration_secs(-3.0), 0);
            assert_eq!(duration_secs(f64::NAN), 0);
            assert_eq!(duration_secs(f64::INFINITY), 0);
        }

        #[test]
        fn retry_backoff_grows() {
            assert!(retry_delay(1) > retry_delay(0));
        }

        #[test]
        fn prunes_oldest_first() {
            use std::time::UNIX_EPOCH;
            let at = |s: u64| Some(UNIX_EPOCH + Duration::from_secs(s));
            let files = vec![
                (at(30), PathBuf::from("c")),
                (at(10), PathBuf::from("a")),
                (None, PathBuf::from("unknown")),
                (at(20), PathBuf::from("b")),
            ];
            assert!(prune_victims(files.clone(), 4, 2).is_empty());
            assert_eq!(prune_victims(files, 3, 2), vec![PathBuf::from("unknown"), PathBuf::from("a")]);
        }
    }
}

#[cfg(test)]
mod trouble_tests {
    use super::*;

    #[test]
    fn only_lrclibs_own_trouble_counts_as_lrclibs() {
        for msg in [MSG_BUSY, MSG_TIMEOUT, MSG_UNREACHABLE, "LRCLIB error 500", "LRCLIB error 503"] {
            assert!(lrclib_trouble(msg), "{msg}");
        }
        // A missing song, a refused request or a reply we can't read is ours to look at.
        for msg in ["LRCLIB error 404", "LRCLIB error 429", "LRCLIB error", "Unexpected reply from LRCLIB", "Lyrics are unavailable", ""] {
            assert!(!lrclib_trouble(msg), "{msg}");
        }
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    use std::sync::mpsc::channel;

    /// Run by hand (`--ignored --nocapture`): the real lookup against LRCLIB,
    /// with an empty cache, printing what would be delivered.
    #[test]
    #[ignore = "asks LRCLIB"]
    fn the_songs_own_language_comes_first() {
        let dir = std::env::temp_dir().join(format!("hihu-lyrics-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = channel();
        let sink = EventSink::new(tx, crate::events::SendHwnd::new(Default::default()));
        let shared = Arc::new(Shared::default());
        let mut w = Worker { shared, sink, cache_dir: dir.clone(), client: None, last_request: None, blocked_until: None, writes: 0, check: None };
        // As a player would report them: album and length.
        for (title, artist, album, duration_s) in [("Love Options", "BESTie", "Love Options", 194), ("Yellow", "Coldplay", "Parachutes", 269), ("Separuh Nafas", "Dewa 19", "Bintang Lima", 222)] {
            let q = TrackQuery { title: title.into(), artist: artist.into(), album: album.into(), duration_s };
            let job = Job { track_key: title.into(), query: q, browser: false, attempt: 0, other: false };
            w.shared.lock().newest_key = job.track_key.clone();
            w.process(job);
            println!("== {artist} - {title} ({duration_s} s)");
            for ev in rx.try_iter() {
                if let AppEvent::Lyrics { result: LyricsResult::Found { lyrics, .. }, .. } = ev {
                    let first: Vec<&str> = lyrics.lines.iter().map(|l| l.text.as_str()).filter(|t| !t.is_empty()).skip(3).take(3).collect();
                    let hangul = lyrics.lines.iter().filter(|l| l.text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))).count();
                    println!("  delivered: synced={} lines={} hangul={hangul} {first:?}", lyrics.synced, lyrics.lines.len());
                } else {
                    println!("  delivered: not lyrics");
                }
            }
            let cached = read_cache_for(&dir, &w_query(title, artist)).1.expect("cached");
            println!("  cached: id={} lookup={}", cached.record.map_or(0, |r| r.id), cached.lookup);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn w_query(title: &str, artist: &str) -> TrackQuery {
        TrackQuery { title: title.into(), artist: artist.into(), ..Default::default() }
    }
}

#[cfg(test)]
mod migrate_tests {
    use super::*;

    fn q(d: u32) -> TrackQuery {
        TrackQuery { title: "Paper Boats".into(), artist: "The Lanterns".into(), album: String::new(), duration_s: d }
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("hihu-lyrics-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_old_duration_named_file_moves_to_the_new_name_with_its_picks() {
        let dir = scratch("old");
        let old = dir.join(format!("{}.json", lrclib::legacy_cache_key(&q(213))));
        let entry = CacheEntry { tried: vec![7, 9], ..CacheEntry::new(None, 100) };
        write_cache(&old, &entry);
        // Asked with the length it was saved under: found, and renamed.
        let (path, found) = read_cache_for(&dir, &q(213));
        assert_eq!(path, dir.join(format!("{}.json", lrclib::cache_key(&q(0)))));
        assert_eq!(found.unwrap().tried, vec![7, 9]);
        assert!(!old.exists());
        assert!(path.exists());
        // Next time it is simply there, whatever the length (also none).
        assert!(read_cache_for(&dir, &q(0)).1.is_some());
        assert_eq!(read_cache_for(&dir, &q(214)).1.unwrap().tried, vec![7, 9]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pruning_drops_the_old_apple_music_copies_only() {
        let dir = scratch("apple");
        let (old, kept) = (dir.join(format!("am-{}.json", lrclib::cache_key(&q(213)))), dir.join(format!("{}.json", lrclib::cache_key(&q(213)))));
        write_cache(&old, &CacheEntry::new(None, 100));
        write_cache(&kept, &CacheEntry::new(None, 100));
        prune_cache(&dir);
        assert!(!old.exists());
        assert!(kept.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
