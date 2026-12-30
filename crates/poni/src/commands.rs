//! Side effects requested by pages; executed by the app after each frame.

use crate::pages::PageKind;

#[derive(Clone, Debug, PartialEq)]
pub enum MediaCmd {
    PlayPause,
    /// Pause, never a toggle (the headphones went away).
    Pause,
    Next,
    Prev,
    /// Seek to absolute position in seconds.
    Seek(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// Gentle chime (timer finished, reminder).
    Chime,
}

/// Requests for Notifications (`services::notifications`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyCmd {
    /// Ask Windows to let the island read notifications (its question).
    Ask,
    /// Look again at what Windows allows: the page opened, and the person
    /// may have changed it in Windows' settings meanwhile.
    Check,
    /// Open Windows' settings for which apps may read notifications.
    OpenWindowsSettings,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Media(MediaCmd),
    /// Fetch these apps' icons for the Screen time page (key, program path).
    ScreenIcons(Vec<(String, String)>),
    /// Read the Screen time days older than the last seven for the page.
    ScreenHistory,
    /// Put this text on the clipboard (a Clipboard page row), without
    /// recording it again.
    CopyText(String),
    /// Put this kept picture (by id) on the clipboard (a Clipboard page row).
    CopyClip(String),
    /// Load these pictures' thumbnails for the Clipboard page.
    ClipThumbs(Vec<String>),
    /// Open a file/folder with its default handler.
    OpenPath(String),
    /// Show a file in Explorer.
    RevealPath(String),
    /// Begin an OLE drag of these paths out of the island.
    DragOut(Vec<String>),
    /// Request a thumbnail for a shelf item (async; arrives as `AppEvent::ShelfThumb`).
    LoadThumb(String),
    /// The Script page's Paste: the clipboard's text, line breaks kept,
    /// becomes the script.
    ScriptPaste,
    /// Drop keyboard focus.
    BlurText,
    /// Persist `AppState::store` soon.
    SaveStore,
    /// Persist `AppState::settings` now (after a page toggled a setting).
    SaveSettings,
    /// Apply `AppState::settings` now and write them shortly after the last
    /// change (a slider being dragged).
    SaveSettingsSoon,
    /// Open the Settings window, or bring it forward (the gear, Windows).
    OpenSettings,
    SetPage(PageKind),
    /// Keep the island open even when the cursor leaves.
    SetPinned(bool),
    Play(Sound),
    /// Settings: hear an alarm tone once.
    PreviewTone(u32),
    /// Settings > About > Check now.
    CheckUpdate,
    /// Open a URL in the default browser.
    OpenUrl(String),
    /// The song's lyrics are wrong: show another LRCLIB copy of it.
    OtherLyrics,
    /// Start with Windows on or off (the Settings page's switch).
    SetAutostart(bool),
    /// Get one of Prayer times' online city files ("ed", "near/55_-5"; the
    /// answer: `AppEvent::Cities`).
    GetCities(String),
    /// Prayer times > Use my location: ask Windows where the PC is now.
    Locate,
    /// Notifications.
    Notify(NotifyCmd),
    /// Open where a recent notification goes: its app (AppUserModelID) or
    /// the address its toast opens (its id; `shell::open_notification`).
    OpenApp(String, u32),
    /// Settings > Island > Lock in these apps: the menu of apps.
    PickLockApps,
    /// Settings > Island > Lock with: the menu of key combinations.
    PickLockKey,
    /// Settings > Pop-ups > Mute shortcut: the menu of key combinations.
    PickMicKey,
    /// Settings > Screen tools: the menus of key combinations.
    PickTextKey,
    PickColourKey,
    /// The Music page's cover: bring the playing app (its AppUserModelID) to
    /// the front; the song's title picks among its windows.
    OpenPlayer { app_id: String, title: String },
    /// Settings > Tabs: the Opens on menu.
    PickStartPage,
    /// Run the installer's Notifications setup script (the "Set up" button).
    NotifySetup,
    /// Settings > About > Backup: write one, or put the newest one back.
    BackupExport,
    BackupImport,
}
