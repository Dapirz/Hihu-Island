//! The Clipboard history add-on: its listener and its file.

use super::*;
use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;

/// Clipboard saves: one write at a time, and the newest request wins.
static CLIP_WRITE: Mutex<()> = Mutex::new(());
static CLIP_LATEST: AtomicU64 = AtomicU64::new(0);
/// The newest request that reached the disk, and whether a save failed since
/// the last try (tried again on the next minute, and on the way out).
static CLIP_DONE: AtomicU64 = AtomicU64::new(0);
pub(super) static CLIP_FAILED: AtomicBool = AtomicBool::new(false);

impl App {
    /// The Clipboard add-on came on (or was on at start): its saved history
    /// back, and its listener on a thread of its own.
    pub(super) fn clipboard_on(&mut self) {
        let path = paths::clipboard_path();
        let read = services::secret::try_load(&path).map_err(|e| e.to_string()).and_then(|j| match j {
            Some(j) => serde_json::from_str(&j).map_err(|e| e.to_string()),
            None => Ok(Vec::new()),
        });
        self.clip_writable = true;
        self.clip_gc_seen = (u64::MAX, 0);
        // Only a history that was read says which picture files are left over.
        let known = read.is_ok();
        let mut items: Vec<poni_core::cliphist::ClipItem> = read.unwrap_or_else(|e| {
            // The next copy would save over it, pins and all: moved aside
            // first, and where it can't be, nothing is saved this run.
            match poni_core::store::move_aside(&path) {
                Ok(aside) => pwarn!("clipboard: can't read the saved history ({e}); moved to {}", aside.display()),
                Err(why) => {
                    self.clip_writable = false;
                    pwarn!("clipboard: can't read the saved history ({e}) or move it aside ({why}); not saving over it");
                }
            }
            Vec::new()
        });
        // A picture whose file is gone goes too.
        let read_count = items.len();
        items.retain(|it| it.image.as_ref().is_none_or(|i| poni_core::cliphist::valid_id(&i.id) && services::clipboard::picture_path(&i.id).is_file()));
        let lost = items.len() != read_count;
        let s = &self.st.settings;
        self.st.clip = poni_core::cliphist::ClipHistory::from_items(items, s.clipboard_max as usize);
        self.clip_saved = if lost { u64::MAX } else { self.st.clip.rev() };
        // After noting what's saved: copies that expired since leave the file too.
        self.st.clip.prune(self.st.unix, s.clipboard_keep_s);
        self.clip_files = self.st.clip.image_ids().map(str::to_string).collect();
        if known {
            // Before the listener, whose new files the history doesn't name yet.
            services::clipboard::sweep_pictures(&self.clip_files);
        }
        self.clip_schedule();
        if self.clip_listener.is_none() {
            let pictures = self.st.settings.clipboard_images;
            self.clip_listener = match services::clipboard::ClipboardHistory::start(self.sink.clone(), true, self.helper, pictures) {
                Ok(l) => {
                    pinfo!("clipboard: watching for copies ({} kept)", self.st.clip.len());
                    Some(l)
                }
                Err(e) => {
                    pwarn!("clipboard: can't watch for copies: {e}");
                    None
                }
            };
        }
    }

    /// The Clipboard add-on went off: nothing watches the clipboard, and
    /// the history goes, in memory and on disk.
    pub(super) fn clipboard_off(&mut self) {
        if let Some(l) = self.clip_listener.take() {
            l.stop();
            pinfo!("clipboard: stopped watching");
        }
        self.st.clip = poni_core::cliphist::ClipHistory::new(self.st.settings.clipboard_max as usize);
        self.clip_saved = self.st.clip.rev();
        pages::clipboard::forget_undo();
        self.drop_clip_thumbs();
        self.clip_files.clear();
        self.clip_ticket += 1;
        // The listener is stopped, so no worker writes after this.
        services::clipboard::sweep_pictures(&Default::default());
        self.st.ui.clip_flash = None;
        self.st.ui.clip_scroll = 0.0;
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_CLIP_EXPIRE);
        }
        // A save still in flight must not bring the file back: it is no
        // longer the latest, and the delete waits for any write in progress.
        CLIP_LATEST.fetch_add(1, Ordering::SeqCst);
        let _turn = CLIP_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        let path = paths::clipboard_path();
        // A history moved aside as unreadable goes too.
        let copies = poni_core::store::other_copies(&path);
        for p in std::iter::once(path).chain(copies) {
            if let Err(e) = services::secret::delete(&p) {
                pwarn!("clipboard: couldn't delete the saved history ({e})");
            }
        }
    }

    /// A copied picture's files are written: into the history, unless it was
    /// switched off meanwhile or pinned pictures leave no room.
    pub(super) fn clip_captured(&mut self, image: poni_core::cliphist::ClipImage, at_unix: i64) {
        let id = image.id.clone();
        if self.st.clipboard_on() && self.st.settings.clipboard_images && services::clipboard::picture_path(&id).is_file() {
            self.st.unix = clock::unix_now();
            self.st.clip.prune(self.st.unix, self.st.settings.clipboard_keep_s);
            if self.st.clip.push_image(image, at_unix) {
                self.clip_files.insert(id);
                self.st.ui.clip_flash = None;
                self.request_frame();
                return;
            }
        }
        services::clipboard::delete_pictures(vec![id]);
    }

    /// A picture row was clicked: read it back, off the UI thread.
    pub(super) fn clip_copy(&mut self, id: String) {
        if self.selftest.is_some() {
            return;
        }
        self.clip_ticket += 1;
        self.clip_seq = unsafe { GetClipboardSequenceNumber() };
        services::clipboard::copy_picture(id, self.clip_ticket, self.sink.clone());
    }

    /// ...and it's read: onto the clipboard, unless something was copied or
    /// picked since.
    pub(super) fn clip_ready(&mut self, ticket: u64, png: &[u8], dib: &[u8]) {
        if ticket == self.clip_ticket && unsafe { GetClipboardSequenceNumber() } == self.clip_seq && self.st.clipboard_on() {
            services::clipboard::set_picture(self.helper, png, dib);
        }
    }

    /// Delete the files of pictures that neither the history nor its Undo
    /// holds any more. Looks only after a change to either.
    pub(super) fn clip_gc(&mut self) {
        let seen = (self.st.clip.rev(), pages::clipboard::undo_stamp());
        if seen == self.clip_gc_seen || self.clip_files.is_empty() || self.selftest.is_some() {
            return;
        }
        self.clip_gc_seen = seen;
        let undo = pages::clipboard::undo_ids();
        let live: std::collections::HashSet<&str> = self.st.clip.image_ids().chain(undo.iter().map(String::as_str)).collect();
        let dead: Vec<String> = self.clip_files.iter().filter(|id| !live.contains(id.as_str())).cloned().collect();
        for id in &dead {
            self.clip_files.remove(id);
        }
        services::clipboard::delete_pictures(dead);
    }

    /// The thumbnails and their copies on the graphics card.
    pub(super) fn drop_clip_thumbs(&mut self) {
        for img in std::mem::take(&mut self.st.clip_thumbs).into_values().flatten() {
            self.gfx.forget_image(&img);
        }
    }

    /// Set the one-shot timer for the moment the first unpinned copy
    /// expires (at most 6 hours ahead, then set again), only while the
    /// add-on is on and copies are kept for a time.
    pub(super) fn clip_schedule(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, TIMER_CLIP_EXPIRE);
        }
        if !self.st.clipboard_on() || self.selftest.is_some() {
            return;
        }
        let Some(at) = self.st.clip.next_expiry(self.st.settings.clipboard_keep_s) else { return };
        let wait_ms = (at - clock::unix_now() + 1) * 1000;
        unsafe {
            SetTimer(self.hwnd, TIMER_CLIP_EXPIRE, wait_ms.clamp(1000, AGENDA_MAX_WAIT_MS) as u32, None);
        }
    }

    /// Save the history (sealed) when it changed since the last save, off
    /// the UI thread. Each frame; a write only after a copy, a pin, a removal.
    pub(super) fn save_clipboard_if_changed(&mut self) {
        self.clip_gc();
        if !self.st.clipboard_on() || self.st.clip.rev() == self.clip_saved || self.selftest.is_some() {
            return;
        }
        self.clip_saved = self.st.clip.rev();
        self.clip_schedule();
        if !self.clip_writable {
            return;
        }
        let Ok(json) = serde_json::to_string(&self.st.clip.items()) else { return };
        let path = paths::clipboard_path();
        // One save at a time, newest snapshot wins: a save that is no longer
        // the latest request when its turn comes writes nothing.
        let ticket = CLIP_LATEST.fetch_add(1, Ordering::SeqCst) + 1;
        let spawned = std::thread::Builder::new().name("poni-clip-save".into()).spawn(move || {
            let _turn = CLIP_WRITE.lock().unwrap_or_else(|e| e.into_inner());
            if CLIP_LATEST.load(Ordering::SeqCst) != ticket {
                return;
            }
            match services::secret::save(&path, &json) {
                Ok(()) => CLIP_DONE.store(ticket, Ordering::SeqCst),
                Err(e) => {
                    CLIP_FAILED.store(true, Ordering::SeqCst);
                    pwarn!("clipboard: couldn't save the history ({e})");
                }
            }
        });
        if let Err(e) = spawned {
            CLIP_FAILED.store(true, Ordering::SeqCst);
            pwarn!("clipboard: no thread to save on: {e}");
        }
    }

    /// On the way out: the history written right here when its newest save
    /// isn't known to be on disk (still under way, or failed).
    pub(super) fn flush_clipboard(&mut self) {
        if !self.st.clipboard_on() || !self.clip_writable || self.selftest.is_some() {
            return;
        }
        if self.st.clip.rev() == self.clip_saved && CLIP_DONE.load(Ordering::SeqCst) == CLIP_LATEST.load(Ordering::SeqCst) {
            return;
        }
        let Ok(json) = serde_json::to_string(&self.st.clip.items()) else { return };
        // Saves still waiting their turn stand down; one writing is waited for.
        let ticket = CLIP_LATEST.fetch_add(1, Ordering::SeqCst) + 1;
        let _turn = CLIP_WRITE.lock().unwrap_or_else(|e| e.into_inner());
        match services::secret::save(&paths::clipboard_path(), &json) {
            Ok(()) => {
                CLIP_DONE.store(ticket, Ordering::SeqCst);
                self.clip_saved = self.st.clip.rev();
            }
            Err(e) => pwarn!("clipboard: couldn't save the history ({e})"),
        }
    }
}
