//! The screen tools' side of the app: their shortcuts, the overlay's answer
//! and the pop-up that says what was copied.

use super::*;
use crate::services::snip::{Mode as SnipMode, Outcome, Snip, NO_READER, NO_TEXT};
use poni_core::snip::{colour_text, preview};

impl App {
    /// The tools' combinations are Hihu's while Settings > Screen tools says so.
    pub(super) fn sync_snip_hotkeys(&mut self) {
        let s = &self.st.settings;
        let text = s.snip_text.then_some(s.snip_text_key);
        let colour = s.pick_colour.then_some(s.pick_colour_key);
        // A tool switched off takes its overlay with it.
        if let Some(open) = self.snip.as_ref() {
            if (open.mode == SnipMode::Text && text.is_none()) || (open.mode != SnipMode::Text && colour.is_none()) {
                open.cancel();
            }
        }
        if text != self.text_hotkey {
            if self.text_hotkey.take().is_some() {
                self.unregister(HOTKEY_TEXT);
            }
            if let Some(k) = text {
                if self.register(HOTKEY_TEXT, k.shift(), k.vk(), k.label(), 0) {
                    self.text_hotkey = Some(k);
                }
            }
        }
        if colour != self.colour_hotkey {
            if self.colour_hotkey.take().is_some() {
                self.unregister(HOTKEY_COLOUR);
            }
            if let Some(k) = colour {
                if self.register(HOTKEY_COLOUR, k.shift(), k.vk(), k.label(), 1) {
                    self.colour_hotkey = Some(k);
                }
            }
        }
        if text.is_none() {
            self.snip_hotkey_failed[0] = false;
        }
        if colour.is_none() {
            self.snip_hotkey_failed[1] = false;
        }
    }

    fn register(&mut self, id: i32, shift: bool, vk: u32, label: &str, slot: usize) -> bool {
        let mut mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        if shift {
            mods |= MOD_SHIFT;
        }
        match unsafe { RegisterHotKey(self.helper, id, mods, vk) } {
            Ok(()) => {
                if std::mem::take(&mut self.snip_hotkey_failed[slot]) {
                    pinfo!("screen tools: {label} is Hihu's now");
                }
                true
            }
            Err(e) => {
                if !std::mem::replace(&mut self.snip_hotkey_failed[slot], true) {
                    pwarn!("screen tools: {label} is taken by another app ({e})");
                }
                false
            }
        }
    }

    fn unregister(&self, id: i32) {
        unsafe {
            let _ = UnregisterHotKey(self.helper, id);
        }
    }

    pub(super) fn drop_snip_hotkeys(&mut self) {
        if self.text_hotkey.take().is_some() {
            self.unregister(HOTKEY_TEXT);
        }
        if self.colour_hotkey.take().is_some() {
            self.unregister(HOTKEY_COLOUR);
        }
    }

    /// As [`Self::retry_lock_hotkey`].
    pub(super) fn retry_snip_hotkeys(&mut self) {
        let s = &self.st.settings;
        if ((s.snip_text && self.text_hotkey.is_none()) || (s.pick_colour && self.colour_hotkey.is_none())) && self.selftest.is_none() {
            self.sync_snip_hotkeys();
        }
    }

    /// A tool's shortcut: its overlay, or with one already open, away with it.
    pub(super) fn toggle_snip(&mut self, text: bool) {
        if let Some(open) = self.snip.as_ref() {
            open.cancel();
            return;
        }
        if self.session_locked {
            return;
        }
        let mode = if text { SnipMode::Text } else { SnipMode::Colour(self.st.settings.colour_format) };
        let sink = self.sink.clone();
        self.snip = Snip::start(mode, move |outcome| sink.send(AppEvent::Snip(outcome)));
    }

    /// The overlay's answer: onto the clipboard (and into its history once),
    /// then the pop-up.
    pub(super) fn snip_done(&mut self, outcome: Outcome) {
        self.snip = None;
        self.st.now = clock::mono();
        // The overlay may have put the island under other windows.
        self.start_raises();
        let (kind, secs) = match outcome {
            Outcome::Cancelled => return,
            Outcome::Text(text) => {
                let words = preview(&text);
                if self.snip_copy(text) {
                    (HudKind::TextCopied { preview: words }, 2.5)
                } else {
                    (HudKind::SnipNote { note: "Couldn't copy: the clipboard is busy" }, 3.0)
                }
            }
            Outcome::Colour { rgb, format } => {
                let value = colour_text(rgb, format);
                if self.snip_copy(value.clone()) {
                    (HudKind::ColourCopied { rgb, value }, 2.5)
                } else {
                    (HudKind::SnipNote { note: "Couldn't copy: the clipboard is busy" }, 3.0)
                }
            }
            Outcome::NoText => (HudKind::SnipNote { note: NO_TEXT }, 2.5),
            Outcome::NoReader => (HudKind::SnipNote { note: NO_READER }, 4.0),
            Outcome::Failed => (HudKind::SnipNote { note: "Couldn't read the screen" }, 3.0),
        };
        self.st.show_hud(kind, secs);
        self.sync_fullscreen_hud();
        self.request_frame();
    }

    /// Put `text` on the clipboard, and into the history when that add-on is
    /// on: once, since the listener is told it was Hihu's own.
    fn snip_copy(&mut self, text: String) -> bool {
        // A picture still being read back mustn't replace it.
        self.clip_ticket += 1;
        if !services::clipboard::set_text(self.helper, &text) {
            return false;
        }
        if self.st.clipboard_on() {
            self.st.unix = clock::unix_now();
            self.st.clip.prune(self.st.unix, self.st.settings.clipboard_keep_s);
            self.st.clip.push(&text, self.st.unix);
            self.st.ui.clip_flash = None;
        }
        self.own_clip = Some(text);
        true
    }
}
