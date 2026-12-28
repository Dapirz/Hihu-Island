//! Clipboard history (the Clipboard add-on): the text copied lately,
//! newest first, with pinned entries that never leave by themselves.
//!
//! How many entries it keeps and for how long are settings
//! (`Settings::clipboard_max`, `Settings::clipboard_keep_s`). The app saves
//! the history sealed for the Windows account (`services::secret`), so it
//! outlives a restart for as long as it's set to keep entries.
//!
//! A copied picture is an entry with an empty text and a [`ClipImage`]: its
//! pixels live in files of their own (sealed too), named by `id`.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

pub const DEFAULT_CAP: usize = 25;
pub const MAX_CHARS: usize = 20_000;
/// Pictures kept, and their files' bytes in all; pinned ones count.
pub const MAX_IMAGES: usize = 20;
pub const MAX_IMAGE_BYTES: u64 = 100 * 1024 * 1024;
/// The biggest side a saved picture may claim (a hand edit can't ask for
/// more; the capture refuses larger ones).
const MAX_SIDE: u32 = 1 << 20;

/// A picture in the history: what its row needs, without the pixels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipImage {
    /// Unique per capture; names its files.
    pub id: String,
    /// Of the content, so the same picture copied again moves to the front.
    pub hash: String,
    pub w: u32,
    pub h: u32,
    /// Its files' size on disk.
    pub bytes: u64,
}

/// Whether `id` can name a file: hex digits only, so a hand edit can't
/// reach outside the clips folder.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub text: String,
    pub at_unix: i64,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<ClipImage>,
}

impl ClipItem {
    /// The same entry (Undo). Every picture's text is empty, so pictures go
    /// by their id.
    pub fn same_entry(&self, other: &ClipItem) -> bool {
        match (&self.image, &other.image) {
            (Some(a), Some(b)) => a.id == b.id,
            (None, None) => self.text == other.text && self.at_unix == other.at_unix,
            _ => false,
        }
    }

    /// The same thing copied: equal text, or an equal picture.
    pub fn same_content(&self, other: &ClipItem) -> bool {
        match (&self.image, &other.image) {
            (Some(a), Some(b)) => a.hash == b.hash,
            (None, None) => self.text == other.text,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ClipHistory {
    items: VecDeque<ClipItem>,
    cap: usize,
    /// Bumped on every change, so the app knows when to save.
    rev: u64,
}

impl Default for ClipHistory {
    fn default() -> Self {
        Self::new(DEFAULT_CAP)
    }
}

impl ClipHistory {
    pub fn new(cap: usize) -> Self {
        Self { items: VecDeque::new(), cap: cap.max(1), rev: 0 }
    }

    /// The history from saved entries (newest first), kept to `cap`.
    pub fn from_items(items: Vec<ClipItem>, cap: usize) -> Self {
        let items = items.into_iter().filter_map(|mut it| match it.image.as_ref() {
            Some(im) => {
                let ok = valid_id(&im.id) && (1..=MAX_SIDE).contains(&im.w) && (1..=MAX_SIDE).contains(&im.h);
                it.text.clear();
                ok.then_some(it)
            }
            None => (!it.text.trim().is_empty()).then_some(it),
        });
        let mut h = Self { items: items.collect(), cap: cap.max(1), rev: 0 };
        h.evict();
        h
    }

    /// A change counter: different after any change since it was read.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Keep at most `cap` entries (pinned ones aside), dropping the oldest.
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap.max(1);
        if self.evict() {
            self.rev += 1;
        }
    }

    /// Drop the oldest unpinned entries beyond the cap; true when any went.
    /// Pinned ones don't take a place: with as many pins as the cap, a new
    /// copy would go the moment it came.
    fn evict(&mut self) -> bool {
        let mut gone = self.evict_images();
        while self.items.iter().filter(|it| !it.pinned).count() > self.cap {
            match self.items.iter().rposition(|it| !it.pinned) {
                Some(i) => {
                    self.items.remove(i);
                    gone = true;
                }
                None => break,
            }
        }
        gone
    }

    /// Drop the oldest unpinned pictures while there are too many, or too
    /// many bytes of them; true when any went. A pinned one never goes.
    fn evict_images(&mut self) -> bool {
        let mut gone = false;
        loop {
            let (n, bytes) = self.image_totals(false);
            if n <= MAX_IMAGES && bytes <= MAX_IMAGE_BYTES {
                return gone;
            }
            let Some(i) = self.items.iter().rposition(|it| !it.pinned && it.image.is_some()) else { return gone };
            self.items.remove(i);
            gone = true;
        }
    }

    /// Pictures and their bytes, all of them or the pinned ones.
    fn image_totals(&self, pinned_only: bool) -> (usize, u64) {
        self.items
            .iter()
            .filter(|it| !pinned_only || it.pinned)
            .filter_map(|it| it.image.as_ref())
            .fold((0, 0u64), |(n, b), im| (n + 1, b.saturating_add(im.bytes)))
    }

    /// Record a copied picture. The same picture copied before moves to the
    /// front (with the new files, keeping its pin). False when pinned
    /// pictures leave no room for it: it isn't kept, and nothing else changes.
    pub fn push_image(&mut self, image: ClipImage, now_unix: i64) -> bool {
        if !valid_id(&image.id) {
            return false;
        }
        let same = self.items.iter().position(|it| it.image.as_ref().is_some_and(|i| i.hash == image.hash));
        let pinned = same.is_some_and(|i| self.items[i].pinned);
        let (mut n, mut bytes) = self.image_totals(true);
        if let Some(old) = same.filter(|_| pinned).and_then(|i| self.items[i].image.as_ref()) {
            // Its own old place is free again.
            n -= 1;
            bytes -= old.bytes;
        }
        if n + 1 > MAX_IMAGES || bytes.saturating_add(image.bytes) > MAX_IMAGE_BYTES {
            return false;
        }
        if let Some(i) = same {
            self.items.remove(i);
        }
        self.items.push_front(ClipItem { text: String::new(), at_unix: now_unix, pinned, image: Some(image) });
        self.evict();
        self.rev += 1;
        true
    }

    /// The ids of the pictures in the history.
    pub fn image_ids(&self) -> impl Iterator<Item = &str> {
        self.items.iter().filter_map(|it| it.image.as_ref().map(|i| i.id.as_str()))
    }

    /// Drop unpinned entries copied more than `keep_s` seconds before
    /// `now_unix` (None: keep them for good). True when any went.
    pub fn prune(&mut self, now_unix: i64, keep_s: Option<u32>) -> bool {
        let Some(keep) = keep_s else { return false };
        let before = self.items.len();
        self.items.retain(|it| it.pinned || now_unix - it.at_unix <= i64::from(keep));
        let gone = self.items.len() != before;
        if gone {
            self.rev += 1;
        }
        gone
    }

    /// The unix time the first unpinned copy expires (the moment `prune`
    /// would drop it); None when copies are kept for good or none can expire.
    pub fn next_expiry(&self, keep_s: Option<u32>) -> Option<i64> {
        let keep = i64::from(keep_s?);
        self.items.iter().filter(|it| !it.pinned).map(|it| it.at_unix + keep + 1).min()
    }

    /// Record a copy. Blank text is ignored; a repeat moves to the front.
    pub fn push(&mut self, text: &str, now_unix: i64) -> bool {
        if text.trim().is_empty() {
            return false;
        }
        let text: String = if text.chars().count() > MAX_CHARS { text.chars().take(MAX_CHARS).collect() } else { text.to_string() };
        let mut pinned = false;
        if let Some(i) = self.items.iter().position(|it| it.image.is_none() && it.text == text) {
            pinned = self.items.remove(i).map(|it| it.pinned).unwrap_or(false);
        }
        self.items.push_front(ClipItem { text, at_unix: now_unix, pinned, image: None });
        self.evict();
        self.rev += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&ClipItem> {
        self.items.get(i)
    }

    pub fn iter(&self) -> impl Iterator<Item = &ClipItem> {
        self.items.iter()
    }

    /// Every entry, newest first (for saving).
    pub fn items(&self) -> Vec<ClipItem> {
        self.items.iter().cloned().collect()
    }

    pub fn remove(&mut self, i: usize) -> Option<ClipItem> {
        let it = self.items.remove(i);
        if it.is_some() {
            self.rev += 1;
        }
        it
    }

    /// Put `item` back at `i` (Undo), or at the end past the last.
    pub fn insert(&mut self, i: usize, item: ClipItem) {
        let i = i.min(self.items.len());
        self.items.insert(i, item);
        self.evict_images();
        self.rev += 1;
    }

    /// Put a whole list in place (Undo), newest first, kept to the cap.
    pub fn replace(&mut self, items: Vec<ClipItem>) {
        self.items = items.into();
        self.evict();
        self.rev += 1;
    }

    pub fn toggle_pin(&mut self, i: usize) {
        if let Some(it) = self.items.get_mut(i) {
            it.pinned = !it.pinned;
            self.evict_images();
            self.rev += 1;
        }
    }

    /// Clear everything except pinned items.
    pub fn clear(&mut self) {
        self.items.retain(|it| it.pinned);
        self.rev += 1;
    }

    /// Forget every entry holding `secret` (a token the app read off the
    /// clipboard). True when any went.
    pub fn forget(&mut self, secret: &str) -> bool {
        if secret.is_empty() {
            return false;
        }
        let before = self.items.len();
        self.items.retain(|it| !it.text.contains(secret));
        let gone = self.items.len() != before;
        if gone {
            self.rev += 1;
        }
        gone
    }
}

/// Single-line preview: whitespace runs collapsed, truncated with an ellipsis.
pub fn preview(text: &str, max_chars: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        collapsed
    } else {
        let mut s: String = collapsed.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_expiry_is_the_earliest_unpinned() {
        let mut h = ClipHistory::new(5);
        assert_eq!(h.next_expiry(Some(60)), None);
        h.push("a", 100);
        h.push("b", 200);
        assert_eq!(h.next_expiry(None), None);
        assert_eq!(h.next_expiry(Some(60)), Some(161));
        // Pinned copies never expire: pin "a" and only "b" counts.
        h.toggle_pin(1);
        assert_eq!(h.next_expiry(Some(60)), Some(261));
        h.toggle_pin(0);
        assert_eq!(h.next_expiry(Some(60)), None);
        // The moment it names is the moment prune drops the copy.
        h.toggle_pin(0);
        assert!(!h.clone().prune(260, Some(60)));
        assert!(h.clone().prune(261, Some(60)));
    }

    #[test]
    fn push_dedupes_and_caps() {
        let mut h = ClipHistory::new(3);
        assert!(!h.push("   ", 0));
        h.push("a", 1);
        h.push("b", 2);
        h.push("a", 3);
        assert_eq!(h.len(), 2);
        assert_eq!(h.get(0).unwrap().text, "a");
        h.push("c", 4);
        h.push("d", 5);
        assert_eq!(h.len(), 3);
        assert_eq!(h.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), vec!["d", "c", "a"]);
    }

    #[test]
    fn pinned_survive_eviction_and_clear() {
        let mut h = ClipHistory::new(2);
        h.push("keep", 0);
        h.toggle_pin(0);
        h.push("x", 1);
        h.push("y", 2);
        assert!(h.iter().any(|i| i.text == "keep"));
        h.clear();
        assert_eq!(h.len(), 1);
    }

    #[test]
    fn pins_take_no_place_from_new_copies() {
        let mut h = ClipHistory::new(2);
        for (i, t) in ["a", "b"].iter().enumerate() {
            h.push(t, i as i64);
            h.toggle_pin(0);
        }
        for (i, t) in ["x", "y", "z"].iter().enumerate() {
            h.push(t, 10 + i as i64);
        }
        assert_eq!(h.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), vec!["z", "y", "b", "a"]);
    }

    #[test]
    fn old_entries_go_but_pinned_ones_stay() {
        let mut h = ClipHistory::new(10);
        h.push("old", 0);
        h.push("pinned old", 0);
        h.toggle_pin(0);
        h.push("new", 3_000);
        let rev = h.rev();
        assert!(h.prune(4_000, Some(3_600)));
        assert_ne!(h.rev(), rev);
        assert_eq!(h.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), vec!["new", "pinned old"]);
        // Kept for good: nothing goes.
        assert!(!h.prune(1_000_000, None));
    }

    #[test]
    fn a_smaller_cap_drops_the_oldest_and_saved_entries_come_back() {
        let mut h = ClipHistory::new(5);
        for (i, t) in ["a", "b", "c", "d"].iter().enumerate() {
            h.push(t, i as i64);
        }
        h.set_cap(2);
        assert_eq!(h.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), vec!["d", "c"]);
        let json = serde_json::to_string(&h.items()).unwrap();
        let back = ClipHistory::from_items(serde_json::from_str(&json).unwrap(), 5);
        assert_eq!(back.items(), h.items());
    }

    #[test]
    fn a_token_read_off_the_clipboard_is_forgotten() {
        let mut h = ClipHistory::new(5);
        h.push("hello", 0);
        h.push("token abc123", 1);
        assert!(h.forget("abc123"));
        assert_eq!(h.len(), 1);
    }

    fn pic(id: u32, hash: &str, bytes: u64) -> ClipImage {
        ClipImage { id: format!("{id:x}"), hash: hash.into(), w: 100, h: 50, bytes }
    }

    fn ids(h: &ClipHistory) -> Vec<&str> {
        h.image_ids().collect()
    }

    #[test]
    fn pictures_survive_saving_and_hostile_ids_dont() {
        let mut h = ClipHistory::new(10);
        h.push("words", 1);
        assert!(h.push_image(pic(1, "a", 10), 2));
        let json = serde_json::to_string(&h.items()).unwrap();
        let back = ClipHistory::from_items(serde_json::from_str(&json).unwrap(), 10);
        assert_eq!(back.items(), h.items());
        // Old files have no `image` key, and an id can't climb out of the folder.
        let old: Vec<ClipItem> = serde_json::from_str(r#"[{"text":"hi","at_unix":1}]"#).unwrap();
        assert_eq!(old[0].image, None);
        let bad = r#"[{"text":"","at_unix":1,"image":{"id":"..\\x","hash":"h","w":1,"h":1,"bytes":1}},
            {"text":"","at_unix":1,"image":{"id":"ab","hash":"h","w":0,"h":1,"bytes":1}},{"text":" ","at_unix":1}]"#;
        assert!(ClipHistory::from_items(serde_json::from_str(bad).unwrap(), 10).is_empty());
    }

    #[test]
    fn the_same_picture_moves_to_the_front_and_keeps_its_pin() {
        let mut h = ClipHistory::new(10);
        h.push_image(pic(1, "a", 10), 1);
        h.push_image(pic(2, "b", 10), 2);
        h.toggle_pin(1);
        assert!(h.push_image(pic(3, "a", 10), 3));
        assert_eq!(ids(&h), ["3", "2"]);
        assert!(h.get(0).unwrap().pinned);
    }

    #[test]
    fn pictures_stay_within_their_limits() {
        let mut h = ClipHistory::new(100);
        for i in 0..MAX_IMAGES as u32 + 3 {
            h.push_image(pic(i, &format!("h{i}"), 10), i64::from(i));
        }
        assert_eq!(h.image_ids().count(), MAX_IMAGES);
        assert_eq!(h.image_ids().last(), Some("3"));
        // Too many bytes: the oldest go, the newest stays.
        let mut h = ClipHistory::new(100);
        for i in 1..=4 {
            h.push_image(pic(i, &format!("h{i}"), MAX_IMAGE_BYTES * 2 / 5), i64::from(i));
        }
        assert_eq!(ids(&h), ["4", "3"]);
        // Text takes no picture's place.
        h.push("words", 9);
        assert_eq!(h.len(), 3);
        // A pinned one is never pushed out; when pins fill the room, the new
        // picture isn't kept and nothing else goes.
        h.toggle_pin(1);
        h.toggle_pin(2);
        let rev = h.rev();
        assert!(!h.push_image(pic(5, "h5", MAX_IMAGE_BYTES * 2 / 5), 10));
        assert_eq!((h.rev(), ids(&h)), (rev, vec!["4", "3"]));
        // The pinned picture copied again replaces itself.
        assert!(h.push_image(pic(6, "h4", MAX_IMAGE_BYTES * 2 / 5), 11));
        assert_eq!(ids(&h), ["6", "3"]);
    }

    #[test]
    fn pictures_follow_the_cap_the_keep_time_and_undo() {
        let mut h = ClipHistory::new(1);
        h.push_image(pic(1, "a", 10), 0);
        h.push_image(pic(2, "b", 10), 100);
        assert_eq!(ids(&h), ["2"]);
        assert!(h.prune(200, Some(60)));
        assert!(h.is_empty());
        // Putting a list back keeps to the limits too.
        let mut h = ClipHistory::new(100);
        let many = (0..30).map(|i| ClipItem { text: String::new(), at_unix: 0, pinned: false, image: Some(pic(i, "x", 1)) });
        h.replace(many.collect());
        assert_eq!(h.len(), MAX_IMAGES);
        h.insert(0, ClipItem { text: String::new(), at_unix: 0, pinned: false, image: Some(pic(99, "y", 1)) });
        assert_eq!(h.len(), MAX_IMAGES);
    }

    #[test]
    fn pictures_are_told_apart_by_id_not_by_their_empty_text() {
        let mut h = ClipHistory::new(10);
        h.push_image(pic(1, "a", 10), 5);
        h.push_image(pic(2, "b", 10), 5);
        let (a, b) = (h.get(0).unwrap().clone(), h.get(1).unwrap().clone());
        assert!(a.same_entry(&a) && a.same_content(&a));
        assert!(!a.same_entry(&b) && !a.same_content(&b));
        // Forgetting a secret leaves pictures alone.
        assert!(!h.forget("x"));
        assert_eq!(h.len(), 2);
    }

    #[test]
    fn preview_collapses() {
        assert_eq!(preview("  hello\n\n  world  ", 50), "hello world");
        assert_eq!(preview("abcdefgh", 5), "abcd…");
    }
}
