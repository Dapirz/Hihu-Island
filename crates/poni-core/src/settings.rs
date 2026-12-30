//! User settings, stored as JSON next to the data store.

use crate::pomodoro::PomodoroConfig;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdleStyle {
    /// Small pill with a clock and battery ring.
    Clock,
    /// Small blank pill (like a MacBook notch).
    Minimal,
    /// A friendly pair of blinking eyes.
    Eyes,
    /// Nothing visible until the cursor reaches the top edge.
    Hidden,
    /// A wider pill like a status bar: the date and time, the volume and
    /// the battery (the Pill theme; the other themes show the clock).
    Status,
}

/// When the resting island shows the battery (Settings > Island > Island at
/// rest), in the Clock and Status looks and in Diorama's picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdleBattery {
    /// As each look has it.
    #[default]
    On,
    /// As On, but nothing while it charges or is plugged in.
    Unplugged,
    /// Only at 20 % or less while it isn't charging.
    Low,
    Off,
}

/// How the island looks. Pages and live activities work the same in every theme.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    /// The plain black island. Files from before the fork dropped the Oyen
    /// theme (`"oyen"`) open as Classic.
    #[default]
    #[serde(alias = "oyen")]
    Classic,
    /// Smoke: Classic's island in translucent black, what's behind it
    /// showing through, with its own music layout (the art, the time and
    /// the bars over the line being sung and the song's progress).
    Smoke,
    /// Liquid glass: the island bends, frosts and tints what's under it.
    Glass,
    /// Pill: the island floats a little below the top edge as a black
    /// capsule, with its own layouts: the time and battery at rest, the song
    /// while music plays, a rounded card when it opens.
    Pill,
    /// Diorama: the Pill theme's floating island, and at rest a small
    /// window onto a pixel-art place that keeps the day's hours: a house, a
    /// tree, the sun and the moon on their way across, and a glass ball
    /// that rolls from the house to the tree when night falls
    /// (`crates/studio-diorama`). Everything else is Pill's.
    Diorama,
    /// Edge light: the Pill island with a thin ring round its edge that shows
    /// how far the song (or the timer, the volume, a countdown) has got.
    EdgeLight,
    /// Aurora: Classic's island, black at the top and fading into a deep
    /// shade of the song's cover at the bottom.
    Aurora,
}

/// The colour Aurora fades into while no song's cover tints it (Settings >
/// Island > Aurora's colour).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuroraColour {
    Teal,
    Magenta,
    Maroon,
    Ocean,
    /// Picked with `aurora_hue`, `aurora_vivid` and `aurora_depth`.
    Custom,
    /// The night's indigo, and what a value this version doesn't know reads
    /// as (`other` has to be the last variant).
    #[default]
    #[serde(other)]
    Indigo,
}

impl AuroraColour {
    /// In the order Settings shows them.
    pub const ALL: [AuroraColour; 6] = [AuroraColour::Indigo, AuroraColour::Teal, AuroraColour::Magenta, AuroraColour::Maroon, AuroraColour::Ocean, AuroraColour::Custom];

    /// As written on screen.
    pub fn label(self) -> &'static str {
        match self {
            AuroraColour::Indigo => "Indigo",
            AuroraColour::Teal => "Teal",
            AuroraColour::Magenta => "Magenta",
            AuroraColour::Maroon => "Maroon",
            AuroraColour::Ocean => "Ocean",
            AuroraColour::Custom => "Custom",
        }
    }
}

/// The keys that lock the island (Settings > Island). All hold Ctrl and Alt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockKey {
    #[serde(rename = "ctrl_alt_shift_i")]
    CtrlAltShiftI,
    #[serde(rename = "ctrl_alt_shift_l")]
    CtrlAltShiftL,
    #[serde(rename = "ctrl_alt_f12")]
    CtrlAltF12,
    /// Ctrl+Alt+I, and what a value this version doesn't know reads as
    /// (`other` has to be the last variant).
    #[default]
    #[serde(other, rename = "ctrl_alt_i")]
    CtrlAltI,
}

impl LockKey {
    pub const ALL: [LockKey; 4] = [LockKey::CtrlAltI, LockKey::CtrlAltShiftI, LockKey::CtrlAltShiftL, LockKey::CtrlAltF12];

    /// As written on screen.
    pub fn label(self) -> &'static str {
        match self {
            LockKey::CtrlAltI => "Ctrl+Alt+I",
            LockKey::CtrlAltShiftI => "Ctrl+Alt+Shift+I",
            LockKey::CtrlAltShiftL => "Ctrl+Alt+Shift+L",
            LockKey::CtrlAltF12 => "Ctrl+Alt+F12",
        }
    }

    /// Whether Shift is held with Ctrl and Alt.
    pub fn shift(self) -> bool {
        matches!(self, LockKey::CtrlAltShiftI | LockKey::CtrlAltShiftL)
    }

    /// The Windows virtual-key code of the last key.
    pub fn vk(self) -> u32 {
        match self {
            LockKey::CtrlAltI | LockKey::CtrlAltShiftI => 0x49,
            LockKey::CtrlAltShiftL => 0x4C,
            LockKey::CtrlAltF12 => 0x7B,
        }
    }
}

/// The keys that mute the microphone (Settings > Pop-ups). All hold Ctrl and
/// Alt, and none is one the island's lock or the script reader can take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MicKey {
    #[serde(rename = "ctrl_alt_shift_m")]
    CtrlAltShiftM,
    #[serde(rename = "ctrl_alt_f11")]
    CtrlAltF11,
    /// Ctrl+Alt+M, and what a value this version doesn't know reads as
    /// (`other` has to be the last variant).
    #[default]
    #[serde(other, rename = "ctrl_alt_m")]
    CtrlAltM,
}

impl MicKey {
    pub const ALL: [MicKey; 3] = [MicKey::CtrlAltM, MicKey::CtrlAltShiftM, MicKey::CtrlAltF11];

    /// As written on screen.
    pub fn label(self) -> &'static str {
        match self {
            MicKey::CtrlAltM => "Ctrl+Alt+M",
            MicKey::CtrlAltShiftM => "Ctrl+Alt+Shift+M",
            MicKey::CtrlAltF11 => "Ctrl+Alt+F11",
        }
    }

    /// Whether Shift is held with Ctrl and Alt.
    pub fn shift(self) -> bool {
        self == MicKey::CtrlAltShiftM
    }

    /// The Windows virtual-key code of the last key.
    pub fn vk(self) -> u32 {
        match self {
            MicKey::CtrlAltM | MicKey::CtrlAltShiftM => 0x4D,
            MicKey::CtrlAltF11 => 0x7A,
        }
    }
}

/// The keys that read text off the screen (Settings > Screen tools). All
/// hold Ctrl and Alt, and none is one the lock or the mute can take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextKey {
    #[serde(rename = "ctrl_alt_shift_t")]
    CtrlAltShiftT,
    #[serde(rename = "ctrl_alt_f9")]
    CtrlAltF9,
    /// Ctrl+Alt+T, and what a value this version doesn't know reads as
    /// (`other` has to be the last variant).
    #[default]
    #[serde(other, rename = "ctrl_alt_t")]
    CtrlAltT,
}

impl TextKey {
    pub const ALL: [TextKey; 3] = [TextKey::CtrlAltT, TextKey::CtrlAltShiftT, TextKey::CtrlAltF9];

    /// As written on screen.
    pub fn label(self) -> &'static str {
        match self {
            TextKey::CtrlAltT => "Ctrl+Alt+T",
            TextKey::CtrlAltShiftT => "Ctrl+Alt+Shift+T",
            TextKey::CtrlAltF9 => "Ctrl+Alt+F9",
        }
    }

    /// Whether Shift is held with Ctrl and Alt.
    pub fn shift(self) -> bool {
        self == TextKey::CtrlAltShiftT
    }

    /// The Windows virtual-key code of the last key.
    pub fn vk(self) -> u32 {
        match self {
            TextKey::CtrlAltT | TextKey::CtrlAltShiftT => 0x54,
            TextKey::CtrlAltF9 => 0x78,
        }
    }
}

/// The keys that pick a colour off the screen, as [`TextKey`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColourKey {
    #[serde(rename = "ctrl_alt_shift_c")]
    CtrlAltShiftC,
    #[serde(rename = "ctrl_alt_f10")]
    CtrlAltF10,
    #[default]
    #[serde(other, rename = "ctrl_alt_c")]
    CtrlAltC,
}

impl ColourKey {
    pub const ALL: [ColourKey; 3] = [ColourKey::CtrlAltC, ColourKey::CtrlAltShiftC, ColourKey::CtrlAltF10];

    /// As written on screen.
    pub fn label(self) -> &'static str {
        match self {
            ColourKey::CtrlAltC => "Ctrl+Alt+C",
            ColourKey::CtrlAltShiftC => "Ctrl+Alt+Shift+C",
            ColourKey::CtrlAltF10 => "Ctrl+Alt+F10",
        }
    }

    /// Whether Shift is held with Ctrl and Alt.
    pub fn shift(self) -> bool {
        self == ColourKey::CtrlAltShiftC
    }

    /// The Windows virtual-key code of the last key.
    pub fn vk(self) -> u32 {
        match self {
            ColourKey::CtrlAltC | ColourKey::CtrlAltShiftC => 0x43,
            ColourKey::CtrlAltF10 => 0x79,
        }
    }
}

/// How a picked colour is written when copied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColourFormat {
    #[serde(rename = "rgb")]
    Rgb,
    #[serde(rename = "hsl")]
    Hsl,
    #[default]
    #[serde(other, rename = "hex")]
    Hex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorChoice {
    Primary,
    /// The monitor under the cursor when Poni starts.
    Cursor,
}

/// Bumped when defaults change in a way existing files should pick up.
pub const SETTINGS_VERSION: u32 = 7;

fn version_zero() -> u32 {
    0
}

// Defaults that changed for new installs (no settings.json): a file written
// without one of these fields keeps what it had.
fn idle_battery_before() -> IdleBattery {
    IdleBattery::On
}

fn expanded_width_before() -> f32 {
    620.0
}

fn make_way_before() -> bool {
    false
}

/// An app that locks the island while it's in front (Settings > Island >
/// Lock in these apps): its program's file name, lowercase ("game.exe"),
/// and the name it gives itself, for the menu.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LockApp {
    pub key: String,
    pub name: String,
}

/// The narrowest the open island can be set (DIPs): the smallest step of 20
/// at which every page keeps all its buttons, none overlapping (the
/// self-test's `buttons-apart` and `header-buttons` checks).
pub const EXPANDED_WIDTH_MIN: f32 = 520.0;

/// How many audio outputs keep a lyrics shift of their own.
pub const DEVICE_OFFSETS: usize = 16;

/// One audio output's lyrics shift (`Settings::lyrics_device_offsets`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceOffset {
    /// Windows' endpoint id.
    pub id: String,
    pub ms: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Missing in files written before versioning (treated as 0).
    #[serde(default = "version_zero")]
    pub settings_version: u32,
    pub theme: Theme,
    pub idle_style: IdleStyle,
    /// What the Clock look shows at rest, and when the battery shows
    /// (`IdleBattery`). A file from before this field keeps the old default,
    /// On (new installs get Off).
    #[serde(default = "idle_battery_before")]
    pub idle_battery: IdleBattery,
    pub idle_time: bool,
    pub idle_date: bool,
    /// The next prayer and its time (while Prayer times is on).
    pub idle_prayer: bool,
    pub use_24h: bool,
    /// Delay before hover expands the island.
    pub hover_delay_ms: u32,
    /// Grace period after the cursor leaves before collapsing (0 = the
    /// island starts closing on the next frame).
    pub collapse_delay_ms: u32,
    /// Width of the expanded island in DIPs (bigger = roomier pages). A file
    /// without it keeps the old default, 620 (new installs get 560).
    #[serde(default = "expanded_width_before")]
    pub expanded_width: f32,
    pub hide_in_fullscreen: bool,
    /// Step aside over maximized windows: the resting island turned into the
    /// Hidden look's invisible strip while an app window reached the top of
    /// the screen under it. 0.2.4 and 0.2.5 did it by default and it read as
    /// the island vanishing, so it's gone from the menu and Settings and
    /// always off (`sanitized`); the Hidden idle look is the way to keep the
    /// top edge clear. The key stays so files from those versions still load.
    pub step_aside: bool,
    pub monitor: MonitorChoice,
    /// Where the island sits along the top edge once dragged there: its
    /// centre as a share of the monitor's width (0 the left edge, 1 the
    /// right), kept on screen ([`crate::spot`]). None: the middle.
    pub island_x: Option<f32>,
    /// Pressing the closed island and moving sideways doesn't drag it: it
    /// stays where it is (a game's clicks near the top edge moved it). The
    /// Position row in Settings still moves it.
    pub lock_position: bool,
    /// Ctrl+Alt+I locks the island and unlocks it: locked, it doesn't open
    /// and every click goes through it (a game's clicks near the top edge).
    pub lock_shortcut: bool,
    /// The combination that shortcut is (Ctrl+Alt+I unless picked).
    #[serde(default)]
    pub lock_key: LockKey,
    /// The island locks by itself while a full-screen app (a game, a
    /// video) is in front, and unlocks when it leaves.
    pub auto_lock_fullscreen: bool,
    /// The island locks by itself while one of these apps is in front,
    /// full-screen or not (a game in a borderless window).
    pub auto_lock_apps: Vec<LockApp>,
    /// The closed island's size, everything on it with it, in percent of
    /// its own (80..=150). The open island keeps `expanded_width`.
    pub island_scale_pct: u32,
    /// How opaque the Smoke theme's black is while the island is closed,
    /// in percent (30..=95). Open, it is at least 82 % so pages read.
    pub smoke_opacity_pct: u32,
    /// Aurora's colour without a song's cover.
    pub aurora_colour: AuroraColour,
    /// The Custom colour: its hue (degrees, 0..=359), how vivid (0..=100)
    /// and how deep (20..=100, a share of the brightest readable shade).
    pub aurora_hue: u32,
    pub aurora_vivid: u32,
    pub aurora_depth: u32,
    /// A colour picked by the date instead, another every day.
    pub aurora_daily: bool,
    /// Make way for the pointer: the closed island steps aside (flat into
    /// the top edge, see-through to clicks) when the pointer comes onto it,
    /// so a browser's tabs under it can be clicked, and opens only when the
    /// pointer is pushed up to the top edge. Back once the pointer leaves.
    /// A file without it keeps the old default, off (new installs get on).
    #[serde(default = "make_way_before")]
    pub make_way: bool,
    /// The open island's highlights, bars and lists glide as they change,
    /// whatever Windows' Animation effects say (battery saver still rests
    /// them). Off, they land at once. The Settings window's glides too.
    pub page_motion: bool,
    pub show_media_activity: bool,
    /// Frames a second for the closed island while music plays (the
    /// equalizer, the sung line): 0 = every refresh of the display, else the
    /// nearest whole share of its rate (60 on a 144 Hz display is every
    /// second refresh, 72 fps). Lower costs less CPU. 15..=240 when not 0.
    pub music_fps: u32,
    /// The Smoke theme's closed music island shows how far the song has
    /// played along its bottom.
    pub music_progress: bool,
    /// The closed music island in two rows (art, the time and the bars over
    /// the line being sung) in Classic, Smoke and Glass; off, one row.
    pub music_two_rows: bool,
    /// The closed island takes a dark shade of the song's cover while the
    /// song shows on it (Classic, Smoke, Pill).
    pub cover_tint: bool,
    /// The time in the middle of the two-row music island.
    pub music_clock: bool,
    /// The Clipboard add-on: how many entries it keeps (pinned ones aside,
    /// 5..=500) and for how long (seconds; None: until removed or pushed out).
    pub clipboard_max: u32,
    pub clipboard_keep_s: Option<u32>,
    /// ...and whether it keeps copied pictures too.
    pub clipboard_images: bool,
    /// The Screen time add-on: the days it keeps, 7 or 90.
    pub screen_keep_days: u32,
    /// Today's calendar: the Hijri months on it; Ramadan mode (Imsak and
    /// Berbuka on the countdown, the fasting days on the calendar); the
    /// Tasks add-on's tasks due on a day. All off: the red dates, their
    /// countdown and your events only.
    pub cal_hijri: bool,
    pub ramadan_mode: bool,
    pub cal_tasks: bool,
    /// A song without synced lyrics keeps its title on the closed island
    /// for as long as it plays (true), or shows it only for the moment a
    /// new track starts (false). Where the theme shows the song there
    /// (Smoke, Pill); Classic only ever shows it for that moment.
    pub song_title_stays: bool,
    /// How long (seconds) the closed island keeps showing a paused song
    /// before it rests as if nothing played: 0 at once, `None` for as long
    /// as the song stays paused. At most an hour.
    pub paused_linger_s: Option<u32>,
    /// Pause the song when the headphones it plays through go away, so it
    /// doesn't carry on through the speakers.
    pub pause_on_unplug: bool,
    /// The sung line on the closed island: its size (DIPs, 11..=18; 13 is
    /// the body text's) and whether it's bold (semibold) or regular.
    pub lyrics_size: u32,
    pub lyrics_bold: bool,
    pub lyrics: bool,
    /// The sung line fills with the cover's colour as it goes
    /// (`crate::karaoke`).
    pub lyrics_karaoke: bool,
    /// A browser's media sings on the closed island like any player's, when
    /// synced lyrics were found (off: it stays compact, lyrics on the Music
    /// page only).
    pub lyrics_browser: bool,
    /// Romanized "pronunciation" line under Japanese, Korean and Chinese lyrics.
    pub lyrics_pronunciation: bool,
    /// Shift synced lyrics: positive shows each line earlier (ms).
    pub lyrics_offset_ms: i32,
    /// A further shift for one audio output (some headphones lag), added to
    /// `lyrics_offset_ms` while Windows plays through it. Changed last, kept
    /// last; at most [`DEVICE_OFFSETS`], none at zero.
    pub lyrics_device_offsets: Vec<DeviceOffset>,
    pub hud_volume: bool,
    pub hud_power: bool,
    pub hud_bluetooth: bool,
    /// A pop-up naming the audio output when Windows switches to another.
    pub hud_output: bool,
    /// The volume keys change the volume through the island (2 % a press),
    /// so Windows' own volume flyout stays away.
    pub hud_volume_keys: bool,
    /// Pop-ups for Caps Lock, Num Lock and Scroll Lock, the keyboard's
    /// language when it switches, and the screen's brightness.
    pub hud_locks: bool,
    pub hud_language: bool,
    pub hud_brightness: bool,
    /// A pop-up when the microphone is muted or back on.
    pub hud_mic: bool,
    /// A global shortcut mutes the default microphone and unmutes it (off
    /// unless switched on: other apps lose the combination).
    pub mic_shortcut: bool,
    /// The combination that shortcut is (Ctrl+Alt+M unless picked).
    pub mic_key: MicKey,
    /// A global shortcut drags a box on the screen and copies the text in it
    /// (off unless switched on).
    pub snip_text: bool,
    pub snip_text_key: TextKey,
    /// A global shortcut picks a colour off the screen (off unless switched on).
    pub pick_colour: bool,
    pub pick_colour_key: ColourKey,
    pub colour_format: ColourFormat,
    /// A pop-up when an app turns the camera on, and when it goes off.
    pub hud_camera: bool,
    /// A dot on the closed island while an app uses the camera (green) or
    /// the microphone (orange), as a phone shows.
    pub privacy_dot: bool,
    /// The closed island opens only when clicked, not when the pointer
    /// rests on it (as Poni does).
    pub open_on_click: bool,
    /// While the island hides for a full-screen game or video, its pop-ups
    /// still show for their moment (and the volume keys stay taken over).
    pub hud_over_fullscreen: bool,
    /// Windows' own brightness pop-up is kept out of sight while the
    /// island shows brightness (experimental: Windows' window for it).
    pub hud_hide_windows_brightness: bool,
    pub sounds: bool,
    /// The free timer's end and event or task reminders (with `sounds` on).
    pub timer_sound: AlarmSound,
    pub reminder_sound: AlarmSound,
    /// Which of Windows' alarm tones rings, 1..=[`ALARM_TONES`].
    pub alarm_tone: u32,
    /// Ask GitHub for a newer release when the island opens, once a day at
    /// most (`crate::update`).
    pub update_check: bool,
    /// The island shows in screenshots, screen recordings and screen
    /// sharing. Off, Windows leaves it out (as it always does while the
    /// Glass theme or the Script page needs it out).
    pub show_in_capture: bool,
    /// Page shown first when expanding ("media", "today", "shelf", "tasks", "focus").
    pub start_page: String,
    /// Remember the last page instead of `start_page`.
    pub remember_page: bool,
    /// Tabs taken off the header's row in Settings, by page key: Music,
    /// Today, Shelf, Tasks and Focus can go, and Notifications, which is off
    /// while its key is here. Keys this version doesn't know are kept, so a
    /// newer Studio's choices survive a save.
    pub hidden_tabs: Vec<String>,
    /// The tab row's order, as arranged in Settings > Tabs (page keys);
    /// pages not in it follow in their own order. Empty: the app's order.
    pub tab_order: Vec<String>,
    pub pomodoro: PomodoroConfig,
    /// Add-ons switched on, by id (`poni_core::addons`). Ids this version
    /// doesn't know are kept, so a newer Poni's choices survive a save.
    pub addons: BTreeMap<String, bool>,
    /// The Prayer times add-on's choices.
    pub prayer: PrayerSettings,
    /// Notifications' choices: which apps the island shows, and
    /// whether who it's from and the message show at once.
    pub notifications: crate::notifications::NotificationSettings,
}

/// What plays when a prayer's time comes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrayerSound {
    /// The adzan recording (Subuh plays the tone: the recording isn't Subuh's adzan).
    Adzan,
    /// A short system tone.
    #[default]
    Tone,
    Silent,
}

/// How the free timer's end, or a reminder, sounds (Settings > General >
/// Alarm).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlarmSound {
    /// A short soft chime.
    Soft,
    /// Windows' alarm, looping until it's stopped (at most 2 minutes), and
    /// what a value this version doesn't know reads as (`other` has to be
    /// the last variant).
    #[default]
    #[serde(other)]
    Alarm,
}

/// The alarm tones Windows has (`Alarm01.wav` to `Alarm10.wav`).
pub const ALARM_TONES: u32 = 10;

/// Whose prayer times and Hijri dates the add-on follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrayerFollow {
    /// Kemenag RI: its times, and the government's Hijri calendar (MABIMS, isbat).
    #[default]
    Kemenag,
    /// Muhammadiyah: Majelis Tarjih's times (Subuh at 18°) for Indonesian
    /// places, and the Kalender Hijriah Global Tunggal (KHGT) everywhere.
    Muhammadiyah,
}

impl PrayerFollow {
    pub fn calendar(self) -> crate::hijri::Calendar {
        match self {
            PrayerFollow::Kemenag => crate::hijri::Calendar::Kemenag,
            PrayerFollow::Muhammadiyah => crate::hijri::Calendar::Khgt,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrayerSettings {
    /// The place the times are for: its id in the add-on's place list, or
    /// "w:lat,lng" for a city abroad. None until one is found or picked.
    pub place: Option<String>,
    /// That city abroad as its own few lines (`prayer::World::excerpt`): its
    /// name, country, point and clock, so its times need nothing online.
    pub world_place: Option<String>,
    /// Let Windows' location pick the nearest place, and pick again when the
    /// PC moves. Picking a place by hand turns this off.
    pub follow_location: bool,
    /// Work the times out at the person's own point (`point`) instead of the
    /// place's reference point. The name, clock, method and angles stay the
    /// place's either way.
    pub exact: bool,
    /// That point (latitude, longitude, degrees). It belongs to the chosen
    /// `place`: a place taken without a point clears it. Kept while `exact`
    /// is off, so switching it on again brings it back.
    #[serde(deserialize_with = "point_or_none")]
    pub point: Option<(f64, f64)>,
    pub sound: PrayerSound,
    /// Minutes before each prayer the island counts down (0 = no countdown).
    pub remind_before_min: u32,
    /// Minutes from each prayer's adzan to its iqomah, counted down on the
    /// closed island, in `prayer::Prayer::ALL`'s order (0 = none).
    pub iqomah_min: [u32; 5],
    /// Count down to Dzuhur's iqomah on Fridays too (off: Jumat has none).
    pub iqomah_friday: bool,
    /// Say when Subuh's time ends, at sunrise (Syuruq).
    pub syuruq: bool,
    /// And this many minutes before it (0 = only at sunrise).
    pub syuruq_before_min: u32,
    /// Pause music that is playing at a prayer's time, with Adzan or Tone
    /// (it stays paused).
    pub pause_music: bool,
    /// Kemenag's times and calendar, or Muhammadiyah's.
    pub follow: PrayerFollow,
}

/// A `point` that isn't two numbers reads as none, so the rest of the prayer
/// settings stay (the lenient loader would put all of them back).
fn point_or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<(f64, f64)>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(match value.as_array().map(Vec::as_slice) {
        Some([lat, lng]) => lat.as_f64().zip(lng.as_f64()),
        _ => None,
    })
}

impl PrayerSettings {
    /// The person's own point while Exact location is on, if it is one.
    pub fn exact_point(&self) -> Option<(f64, f64)> {
        self.point.filter(|&(lat, lng)| self.exact && crate::prayer::world::on_earth(lat, lng))
    }

    /// Each prayer's wait for its iqomah, as `prayer` counts it.
    pub fn iqomah_wait(&self) -> crate::prayer::IqomahWait {
        crate::prayer::IqomahWait { minutes: self.iqomah_min, friday: self.iqomah_friday }
    }

    /// Syuruq's minutes before sunrise, None while the reminder is off.
    pub fn syuruq_before(&self) -> Option<u32> {
        self.syuruq.then_some(self.syuruq_before_min)
    }
}

impl Default for PrayerSettings {
    fn default() -> Self {
        Self {
            place: None,
            world_place: None,
            follow_location: true,
            exact: false,
            point: None,
            sound: PrayerSound::Tone,
            remind_before_min: 10,
            iqomah_min: [10; 5],
            iqomah_friday: false,
            syuruq: false,
            syuruq_before_min: 10,
            pause_music: true,
            follow: PrayerFollow::Kemenag,
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            settings_version: SETTINGS_VERSION,
            theme: Theme::Classic,
            idle_style: IdleStyle::Clock,
            idle_battery: IdleBattery::Off,
            idle_time: true,
            idle_date: false,
            idle_prayer: false,
            use_24h: true,
            hover_delay_ms: 220,
            collapse_delay_ms: 0,
            expanded_width: 560.0,
            hide_in_fullscreen: true,
            step_aside: false,
            monitor: MonitorChoice::Primary,
            island_x: None,
            lock_position: false,
            lock_shortcut: true,
            lock_key: LockKey::default(),
            auto_lock_fullscreen: false,
            auto_lock_apps: Vec::new(),
            island_scale_pct: 100,
            smoke_opacity_pct: 55,
            aurora_colour: AuroraColour::Indigo,
            aurora_hue: 170,
            aurora_vivid: 80,
            aurora_depth: 80,
            aurora_daily: false,
            make_way: true,
            page_motion: true,
            show_media_activity: true,
            music_fps: 60,
            music_progress: true,
            music_two_rows: true,
            cover_tint: true,
            music_clock: true,
            clipboard_max: 25,
            screen_keep_days: 90,
            clipboard_keep_s: Some(86_400),
            clipboard_images: true,
            cal_hijri: false,
            ramadan_mode: false,
            cal_tasks: false,
            song_title_stays: true,
            paused_linger_s: Some(30),
            pause_on_unplug: true,
            lyrics_size: 13,
            lyrics_bold: true,
            lyrics: true,
            lyrics_karaoke: true,
            lyrics_browser: true,
            lyrics_pronunciation: true,
            lyrics_offset_ms: 0,
            lyrics_device_offsets: Vec::new(),
            hud_volume: true,
            hud_power: true,
            hud_bluetooth: true,
            hud_output: true,
            hud_volume_keys: true,
            hud_locks: true,
            hud_language: true,
            hud_brightness: true,
            hud_mic: true,
            mic_shortcut: false,
            mic_key: MicKey::default(),
            snip_text: false,
            snip_text_key: TextKey::default(),
            pick_colour: false,
            pick_colour_key: ColourKey::default(),
            colour_format: ColourFormat::default(),
            hud_camera: true,
            privacy_dot: false,
            open_on_click: false,
            hud_over_fullscreen: true,
            hud_hide_windows_brightness: true,
            sounds: true,
            timer_sound: AlarmSound::Alarm,
            reminder_sound: AlarmSound::Alarm,
            alarm_tone: 1,
            update_check: true,
            show_in_capture: true,
            start_page: "media".into(),
            remember_page: true,
            hidden_tabs: Vec::new(),
            tab_order: Vec::new(),
            pomodoro: PomodoroConfig::default(),
            addons: BTreeMap::new(),
            prayer: PrayerSettings::default(),
            notifications: crate::notifications::NotificationSettings::default(),
        }
    }
}

impl Settings {
    /// Is the add-on `id` switched on?
    pub fn addon_on(&self, id: &str) -> bool {
        self.addons.get(id).copied().unwrap_or_else(|| crate::addons::Addon::find(id).is_some_and(|a| a.on_by_default))
    }

    pub fn set_addon(&mut self, id: &str, on: bool) {
        self.addons.insert(id.to_string(), on);
    }

    /// Has the person never switched the add-on `id` on or off? An add-on
    /// that switches itself on when first needed (Japanese readings) does so
    /// only then: one switched off by hand stays off.
    pub fn addon_unset(&self, id: &str) -> bool {
        !self.addons.contains_key(id)
    }

    /// The lyrics shift kept for the audio output `id` (ms, 0: none).
    pub fn device_offset_ms(&self, id: &str) -> i32 {
        self.lyrics_device_offsets.iter().find(|d| d.id == id).map_or(0, |d| d.ms)
    }

    /// Keeps `ms` for the output `id`; zero forgets it, and past
    /// [`DEVICE_OFFSETS`] the one changed longest ago goes.
    pub fn set_device_offset_ms(&mut self, id: &str, ms: i32) {
        let list = &mut self.lyrics_device_offsets;
        list.retain(|d| d.id != id);
        if ms != 0 && !id.is_empty() {
            list.push(DeviceOffset { id: id.to_string(), ms: ms.clamp(-5000, 5000) });
        }
        let over = list.len().saturating_sub(DEVICE_OFFSETS);
        list.drain(..over);
    }

    /// Clamp values a user may have hand-edited into nonsense.
    pub fn sanitized(mut self) -> Self {
        // Only untouched old defaults move.
        // v2: hover opens after a 220 ms dwell (140 ms caught pointers on
        // their way to browser tabs).
        if self.settings_version < 2 && self.hover_delay_ms == 140 {
            self.hover_delay_ms = 220;
        }
        // v3: the island closes as soon as the pointer leaves it (the old
        // 380 ms grace read as lag; coming back while it closes reopens it).
        if self.settings_version < 3 && self.collapse_delay_ms == 380 {
            self.collapse_delay_ms = 0;
        }
        // v4: Clipboard history became an add-on, off by default (it left the
        // app after 0.2.8, and its old `clipboard_history` key is dropped on
        // the next save). A Clipboard start page opens Music.
        if self.settings_version < 4 && self.start_page == "clipboard" {
            self.start_page = "media".into();
        }
        // v5: Notifications left the add-ons (it's on wherever Windows lets the
        // copy read notifications, and its chip in Settings' tabs row switches
        // it off). One switched off by hand as an add-on stays off, as a hidden
        // tab. Its old key stays in the file, unread, as keys this version
        // doesn't know do.
        if self.settings_version < 5 && self.addons.get("notifications") == Some(&false) && !self.hidden_tabs.iter().any(|k| k == "notifications") {
            self.hidden_tabs.push("notifications".into());
        }
        // v6: Tasks, Focus and Notifications became add-ons (built in, on by
        // default), so every feature switch is on the Add-ons page. A tab
        // hidden before is that add-on switched off.
        if self.settings_version < 6 {
            // The old add-on key (before 0.2.24), unread since: only the
            // hidden tab says Notifications is off.
            self.addons.remove("notifications");
            for key in ["tasks", "focus", "notifications"] {
                if let Some(i) = self.hidden_tabs.iter().position(|k| k == key) {
                    self.hidden_tabs.remove(i);
                    self.addons.insert(key.to_string(), false);
                }
            }
        }
        // v7: Clipboard history is an add-on again (off by default). Files
        // from the 0.2.7/0.2.8 add-on may still say "clipboard": that key
        // went unread since and doesn't switch it on.
        if self.settings_version < 7 {
            self.addons.remove("clipboard");
        }
        self.settings_version = self.settings_version.max(SETTINGS_VERSION);
        // Step aside is no longer offered: the island stays over maximized windows.
        self.step_aside = false;
        self.hover_delay_ms = self.hover_delay_ms.min(2000);
        self.lyrics_offset_ms = self.lyrics_offset_ms.clamp(-5000, 5000);
        for d in &mut self.lyrics_device_offsets {
            d.ms = d.ms.clamp(-5000, 5000);
        }
        self.lyrics_device_offsets.retain(|d| d.ms != 0 && !d.id.is_empty());
        let over = self.lyrics_device_offsets.len().saturating_sub(DEVICE_OFFSETS);
        self.lyrics_device_offsets.drain(..over);
        self.lyrics_size = self.lyrics_size.clamp(11, 18);
        self.clipboard_max = self.clipboard_max.clamp(5, 500);
        if self.screen_keep_days != 7 {
            self.screen_keep_days = 90;
        }
        self.clipboard_keep_s = self.clipboard_keep_s.map(|s| s.clamp(60, 365 * 86_400));
        self.island_scale_pct = self.island_scale_pct.clamp(80, 150);
        self.smoke_opacity_pct = self.smoke_opacity_pct.clamp(30, 95);
        self.aurora_hue = self.aurora_hue.min(359);
        self.aurora_vivid = self.aurora_vivid.min(100);
        self.aurora_depth = self.aurora_depth.clamp(20, 100);
        self.paused_linger_s = self.paused_linger_s.map(|s| s.min(3600));
        if self.music_fps != 0 {
            self.music_fps = self.music_fps.clamp(15, 240);
        }
        self.collapse_delay_ms = self.collapse_delay_ms.min(5000);
        self.alarm_tone = self.alarm_tone.clamp(1, ALARM_TONES);
        if !self.expanded_width.is_finite() {
            self.expanded_width = 560.0;
        }
        self.expanded_width = self.expanded_width.clamp(EXPANDED_WIDTH_MIN, 900.0);
        self.island_x = self.island_x.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0));
        let p = &mut self.pomodoro;
        p.focus_min = p.focus_min.clamp(1, 180);
        p.short_break_min = p.short_break_min.clamp(1, 60);
        p.long_break_min = p.long_break_min.clamp(1, 120);
        p.long_every = p.long_every.min(12);
        self.prayer.remind_before_min = self.prayer.remind_before_min.min(60);
        // The point goes with its place, and only one on the Earth is one.
        if self.prayer.place.is_none() || self.prayer.point.is_some_and(|(lat, lng)| !crate::prayer::world::on_earth(lat, lng)) {
            self.prayer.point = None;
        }
        self.prayer.syuruq_before_min = self.prayer.syuruq_before_min.min(60);
        for m in &mut self.prayer.iqomah_min {
            *m = (*m).min(60);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_audio_output_keeps_its_own_lyrics_shift() {
        let mut s = Settings::default();
        assert_eq!(s.device_offset_ms("a"), 0);
        s.set_device_offset_ms("a", -200);
        s.set_device_offset_ms("b", 9000);
        assert_eq!((s.device_offset_ms("a"), s.device_offset_ms("b"), s.device_offset_ms("c")), (-200, 5000, 0));
        // Back to zero, or with no output known: nothing is kept.
        s.set_device_offset_ms("a", 0);
        s.set_device_offset_ms("", 100);
        assert_eq!(s.lyrics_device_offsets.len(), 1);
        // The one changed longest ago makes room.
        for i in 0..DEVICE_OFFSETS {
            s.set_device_offset_ms(&format!("d{i}"), 100);
        }
        assert_eq!((s.lyrics_device_offsets.len(), s.device_offset_ms("b"), s.device_offset_ms("d0")), (DEVICE_OFFSETS, 0, 100));
        // A hand-edited file is put in order.
        let s: Settings = serde_json::from_str(r#"{"lyrics_device_offsets":[{"id":"a","ms":0},{"id":"b","ms":-90000},{"ms":5}]}"#).unwrap();
        let s = s.sanitized();
        assert_eq!(s.lyrics_device_offsets, vec![DeviceOffset { id: "b".into(), ms: -5000 }]);
        assert!(s.hud_output && s.pause_on_unplug);
    }

    #[test]
    fn the_screen_tools_are_off_and_their_keys_are_their_own() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert!(!old.snip_text && !old.pick_colour);
        assert_eq!((old.snip_text_key, old.pick_colour_key, old.colour_format), (TextKey::CtrlAltT, ColourKey::CtrlAltC, ColourFormat::Hex));
        let mut taken: Vec<(bool, u32)> = LockKey::ALL.iter().map(|k| (k.shift(), k.vk())).collect();
        taken.extend(MicKey::ALL.iter().map(|k| (k.shift(), k.vk())));
        for k in TextKey::ALL.iter().map(|k| (k.shift(), k.vk(), k.label())).chain(ColourKey::ALL.iter().map(|k| (k.shift(), k.vk(), k.label()))) {
            assert!(!taken.contains(&(k.0, k.1)), "{}", k.2);
            taken.push((k.0, k.1));
        }
        for k in TextKey::ALL {
            assert_eq!(serde_json::from_str::<TextKey>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
        }
        for k in ColourKey::ALL {
            assert_eq!(serde_json::from_str::<ColourKey>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
        }
        let odd: Settings = serde_json::from_str(r#"{"snip_text_key":"win_t","pick_colour_key":"x","colour_format":"cmyk"}"#).unwrap();
        assert_eq!((odd.snip_text_key, odd.pick_colour_key, odd.colour_format), (TextKey::CtrlAltT, ColourKey::CtrlAltC, ColourFormat::Hex));
    }

    #[test]
    fn the_mic_shortcut_is_off_and_never_a_lock_combination() {
        let old: Settings = serde_json::from_str(r#"{"hud_mic":true}"#).unwrap();
        assert!(!old.mic_shortcut);
        assert_eq!(old.mic_key, MicKey::CtrlAltM);
        for k in MicKey::ALL {
            let back: MicKey = serde_json::from_str(&serde_json::to_string(&k).unwrap()).unwrap();
            assert_eq!(back, k);
            // Windows gives a combination to one registration only.
            assert!(LockKey::ALL.iter().all(|l| (l.shift(), l.vk()) != (k.shift(), k.vk())), "{}", k.label());
            // Alt+Shift+S is the script reader's; these all hold Ctrl.
            assert!(k.label().starts_with("Ctrl+Alt+"));
        }
        let odd: Settings = serde_json::from_str(r#"{"mic_key":"win_m"}"#).unwrap();
        assert_eq!(odd.mic_key, MicKey::CtrlAltM);
    }

    #[test]
    fn new_installs_start_narrow_with_only_the_time_and_make_way() {
        let new = Settings::default();
        assert_eq!((new.expanded_width, new.idle_battery, new.make_way), (560.0, IdleBattery::Off, true));
        assert_eq!((new.idle_time, new.idle_date, new.idle_prayer), (true, false, false));
        assert!(new.lyrics && new.lyrics_karaoke && new.lyrics_browser);
        // A file written without them keeps what it had.
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!((old.expanded_width, old.idle_battery, old.make_way), (620.0, IdleBattery::On, false));
        assert!(old.lyrics_browser);
        // What a new install writes reads back as it is.
        let back: Settings = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!((back.expanded_width, back.idle_battery, back.make_way), (560.0, IdleBattery::Off, true));
        let off = Settings { lyrics_browser: false, ..Settings::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!back.lyrics_browser);
    }

    #[test]
    fn a_file_from_before_the_alarm_and_the_update_check_gets_both() {
        let old: Settings = serde_json::from_str(r#"{"sounds":false}"#).unwrap();
        assert_eq!((old.timer_sound, old.reminder_sound, old.alarm_tone, old.update_check), (AlarmSound::Alarm, AlarmSound::Alarm, 1, true));
        assert!(!old.sounds);
        let picked: Settings = serde_json::from_str(r#"{"timer_sound":"soft","reminder_sound":"later","alarm_tone":99,"update_check":false}"#).unwrap();
        let picked = picked.sanitized();
        assert_eq!((picked.timer_sound, picked.reminder_sound, picked.alarm_tone, picked.update_check), (AlarmSound::Soft, AlarmSound::Alarm, 10, false));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&picked).unwrap()).unwrap();
        assert_eq!((back.timer_sound, back.alarm_tone, back.update_check), (AlarmSound::Soft, 10, false));
    }

    #[test]
    fn smooth_pages_is_on_unless_switched_off() {
        assert!(Settings::default().page_motion);
        let old: Settings = serde_json::from_str(r#"{"make_way":true}"#).unwrap();
        assert!(old.page_motion);
        let off = Settings { page_motion: false, ..Settings::default() };
        let back: Settings = serde_json::from_str(&serde_json::to_string(&off).unwrap()).unwrap();
        assert!(!back.page_motion);
    }

    #[test]
    fn partial_json_fills_defaults() {
        // An old file's "water" block (from the old Water page) is ignored.
        let s: Settings = serde_json::from_str(r#"{"idle_style":"eyes","water":{"goal_ml":1500}}"#).unwrap();
        assert_eq!(s.idle_style, IdleStyle::Eyes);
        assert_eq!(s.pomodoro.focus_min, 25);
    }

    #[test]
    fn lock_key_defaults_round_trips_and_ignores_unknown() {
        let old: Settings = serde_json::from_str(r#"{"lock_shortcut":true}"#).unwrap();
        assert_eq!(old.lock_key, LockKey::CtrlAltI);
        for k in LockKey::ALL {
            let mut s = Settings::default();
            s.lock_key = k;
            let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(back.lock_key, k);
        }
        let odd: Settings = serde_json::from_str(r#"{"lock_key":"ctrl_win_q"}"#).unwrap();
        assert_eq!(odd.lock_key, LockKey::CtrlAltI);
        assert_eq!(LockKey::CtrlAltF12.label(), "Ctrl+Alt+F12");
    }

    #[test]
    fn addons_are_off_until_switched_on_and_unknown_ones_survive() {
        let mut s = Settings::default();
        assert!(!s.addon_on("sholat"));
        s.set_addon("sholat", true);
        assert!(s.addon_on("sholat"));
        // A newer Poni's add-on stays in the file when this one saves it.
        let s: Settings = serde_json::from_str(r#"{"addons":{"sholat":true,"future":true}}"#).unwrap();
        assert!(s.addon_on("sholat"));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(back.addon_on("future"));
        // Files from before add-ons have none on.
        let old: Settings = serde_json::from_str(r#"{"settings_version":3}"#).unwrap();
        assert!(old.addons.is_empty());
    }

    #[test]
    fn an_addon_switched_off_by_hand_is_no_longer_unset() {
        let mut s = Settings::default();
        assert!(s.addon_unset("ja"));
        s.set_addon("ja", true);
        assert!(!s.addon_unset("ja"));
        s.set_addon("ja", false);
        assert!(!s.addon_unset("ja"), "off by hand: the person's word, kept");
        assert!(!s.addon_on("ja"));
        // It survives a save and a load.
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(!back.addon_unset("ja"));
    }

    #[test]
    fn prayer_defaults_follow_location_with_a_tone_ten_minutes_before() {
        let p = Settings::default().prayer;
        assert_eq!((p.place, p.follow_location, p.sound, p.remind_before_min, p.pause_music), (None, true, PrayerSound::Tone, 10, true));
        let s: Settings = serde_json::from_str(r#"{"prayer":{"place":"jakarta","sound":"adzan","remind_before_min":600}}"#).unwrap();
        let s = s.sanitized();
        assert_eq!((s.prayer.place.as_deref(), s.prayer.sound, s.prayer.remind_before_min), (Some("jakarta"), PrayerSound::Adzan, 60));
        assert!(s.prayer.follow_location);
        assert_eq!(s.prayer.follow, PrayerFollow::Kemenag, "settings from before the choice follow Kemenag");
        assert_eq!(s.prayer.iqomah_min, [10; 5], "settings from before iqomah wait ten minutes");
        let m: Settings = serde_json::from_str(r#"{"prayer":{"follow":"muhammadiyah"}}"#).unwrap();
        assert_eq!(m.prayer.follow, PrayerFollow::Muhammadiyah);
        assert!(serde_json::to_string(&m).unwrap().contains(r#""follow":"muhammadiyah""#));
    }

    #[test]
    fn exact_location_is_off_until_switched_on_and_its_point_goes_with_the_place() {
        let p = Settings::default().prayer;
        assert_eq!((p.exact, p.point), (false, None));
        let old: Settings = serde_json::from_str(r#"{"prayer":{"place":"jakarta"}}"#).unwrap();
        assert_eq!((old.prayer.exact, old.prayer.point), (false, None), "settings from before it read as before");

        let text = r#"{"prayer":{"place":"jakarta","exact":true,"point":[-6.1754,106.8272]}}"#;
        let s: Settings = serde_json::from_str(text).unwrap();
        let s = s.sanitized();
        assert_eq!(s.prayer.exact_point(), Some((-6.1754, 106.8272)));
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.prayer, s.prayer);
        // Off, the point is kept and not used.
        let mut off = s.clone();
        off.prayer.exact = false;
        assert_eq!((off.sanitized().prayer.point, back.prayer.point), (Some((-6.1754, 106.8272)), Some((-6.1754, 106.8272))));

        // A point that isn't one goes alone: the other choices stay.
        for bad in [r#""here""#, "true", "7", "[1]", "[1,2,3]", r#"["a","b"]"#, "{}", "null", "[95.0,10.0]", "[1.0,200.0]"] {
            let text = format!(r#"{{"prayer":{{"place":"jakarta","exact":true,"sound":"adzan","point":{bad}}}}}"#);
            let s: Settings = serde_json::from_str::<Settings>(&text).unwrap().sanitized();
            assert_eq!((s.prayer.point, s.prayer.exact_point()), (None, None), "{bad}");
            assert_eq!((s.prayer.place.as_deref(), s.prayer.exact, s.prayer.sound), (Some("jakarta"), true, PrayerSound::Adzan), "{bad}");
        }
        // Without a place there's nothing for a point to belong to.
        let s: Settings = serde_json::from_str(r#"{"prayer":{"exact":true,"point":[-6.1754,106.8272]}}"#).unwrap();
        assert_eq!(s.sanitized().prayer.point, None);
    }

    #[test]
    fn auroras_colour_reads_back_and_old_files_are_indigo() {
        let read = |text: &str| serde_json::from_str::<Settings>(text).unwrap().sanitized();
        let old = read(r#"{"theme":"aurora"}"#);
        assert_eq!((old.aurora_colour, old.aurora_hue, old.aurora_vivid, old.aurora_depth, old.aurora_daily), (AuroraColour::Indigo, 170, 80, 80, false));
        for (name, colour) in ["indigo", "teal", "magenta", "maroon", "ocean", "custom"].iter().zip(AuroraColour::ALL) {
            assert_eq!(read(&format!(r#"{{"aurora_colour":"{name}"}}"#)).aurora_colour, colour);
            let written = serde_json::to_string(&Settings { aurora_colour: colour, ..Settings::default() }).unwrap();
            assert!(written.contains(&format!(r#""aurora_colour":"{name}""#)), "{written}");
        }
        assert_eq!(read(r#"{"aurora_colour":"chartreuse","aurora_daily":true}"#).aurora_colour, AuroraColour::Indigo);
        let far = read(r#"{"aurora_hue":900,"aurora_vivid":500,"aurora_depth":1}"#);
        assert_eq!((far.aurora_hue, far.aurora_vivid, far.aurora_depth), (359, 100, 20));
    }

    #[test]
    fn theme_defaults_to_classic() {
        // Files written before themes existed keep the black island.
        let s: Settings = serde_json::from_str(r#"{"idle_style":"eyes"}"#).unwrap();
        assert_eq!(s.theme, Theme::Classic);
        let s: Settings = serde_json::from_str(r#"{"theme":"oyen"}"#).unwrap();
        assert_eq!(s.theme, Theme::Classic, "the Oyen theme is gone; its files open as Classic");
        let s: Settings = serde_json::from_str(r#"{"theme":"glass"}"#).unwrap();
        assert_eq!(s.theme, Theme::Glass);
        let s: Settings = serde_json::from_str(r#"{"theme":"pill"}"#).unwrap();
        assert_eq!(s.theme, Theme::Pill);
        let s: Settings = serde_json::from_str(r#"{"theme":"diorama"}"#).unwrap();
        assert_eq!(s.theme, Theme::Diorama);
        let s: Settings = serde_json::from_str(r#"{"theme":"edge_light"}"#).unwrap();
        assert_eq!(s.theme, Theme::EdgeLight);
        let s: Settings = serde_json::from_str(r#"{"theme":"aurora"}"#).unwrap();
        assert_eq!(s.theme, Theme::Aurora);
    }

    #[test]
    fn every_theme_is_written_by_its_name_and_read_back() {
        // No `_` arm: a theme added to the enum stops this compiling until
        // it has its name here, and then the loop below asks for it.
        let name = |t: Theme| match t {
            Theme::Classic => "classic",
            Theme::Smoke => "smoke",
            Theme::Glass => "glass",
            Theme::Pill => "pill",
            Theme::Diorama => "diorama",
            Theme::EdgeLight => "edge_light",
            Theme::Aurora => "aurora",
        };
        for theme in [Theme::Classic, Theme::Smoke, Theme::Glass, Theme::Pill, Theme::Diorama, Theme::EdgeLight, Theme::Aurora] {
            let s = Settings { theme, ..Settings::default() };
            let j = serde_json::to_string(&s).unwrap();
            assert!(j.contains(&format!(r#""theme":"{}""#, name(theme))), "{theme:?}: {j}");
            let back: Settings = serde_json::from_str(&j).unwrap();
            assert_eq!(back, s, "{theme:?}");
            // It survives the clean-up a loaded file goes through.
            assert_eq!(back.sanitized().theme, theme);
        }
        // A theme this version doesn't know is not read as another one: the
        // file doesn't parse, and `store::load_json` sets it aside for its
        // backup (or the defaults), as it does a damaged file.
        assert!(serde_json::from_str::<Settings>(r#"{"theme":"snowglobe"}"#).is_err());
    }

    #[test]
    fn music_fps_defaults_to_60_and_keeps_to_its_range() {
        // Files from before the setting keep the old 60.
        let s: Settings = serde_json::from_str(r#"{"lyrics":true}"#).unwrap();
        assert_eq!(s.sanitized().music_fps, 60);
        let fps = |v: u32| Settings { music_fps: v, ..Default::default() }.sanitized().music_fps;
        assert_eq!((fps(0), fps(30), fps(5), fps(1000)), (0, 30, 15, 240));
    }

    #[test]
    fn lyric_style_and_progress_default_to_how_they_were() {
        let s: Settings = serde_json::from_str(r#"{"lyrics":true}"#).unwrap();
        let s = s.sanitized();
        assert_eq!((s.music_progress, s.lyrics_size, s.lyrics_bold), (true, 13, true));
        let big = Settings { lyrics_size: 40, ..Default::default() }.sanitized();
        assert_eq!(big.lyrics_size, 18);
    }

    #[test]
    fn a_paused_song_lingers_30_s_unless_told_otherwise() {
        let s: Settings = serde_json::from_str(r#"{"lyrics":true}"#).unwrap();
        assert_eq!(s.sanitized().paused_linger_s, Some(30));
        let keep: Settings = serde_json::from_str(r#"{"paused_linger_s":null}"#).unwrap();
        assert_eq!(keep.sanitized().paused_linger_s, None);
        let long = Settings { paused_linger_s: Some(99999), ..Default::default() }.sanitized();
        assert_eq!(long.paused_linger_s, Some(3600));
    }

    #[test]
    fn the_closed_island_keeps_its_size_unless_told() {
        let s: Settings = serde_json::from_str(r#"{"lyrics":true}"#).unwrap();
        assert_eq!(s.sanitized().island_scale_pct, 100);
        let tiny = Settings { island_scale_pct: 10, ..Default::default() }.sanitized();
        assert_eq!(tiny.island_scale_pct, 80);
    }

    #[test]
    fn sanitize_clamps() {
        let s = Settings { expanded_width: 5000.0, hover_delay_ms: 99999, ..Default::default() }.sanitized();
        assert_eq!(s.expanded_width, 900.0);
        assert_eq!(s.hover_delay_ms, 2000);
        // A file from when it could be narrower comes up at the narrowest.
        let narrow = Settings { expanded_width: 480.0, ..Default::default() }.sanitized();
        assert_eq!(narrow.expanded_width, EXPANDED_WIDTH_MIN);
    }

    #[test]
    fn migrates_old_hover_default_once() {
        let s: Settings = serde_json::from_str(r#"{"hover_delay_ms":140}"#).unwrap();
        assert_eq!(s.settings_version, 0);
        let s = s.sanitized();
        assert_eq!((s.hover_delay_ms, s.settings_version), (220, SETTINGS_VERSION));
        // A user's own choice is kept, and a current file isn't touched.
        let s: Settings = serde_json::from_str(r#"{"hover_delay_ms":90}"#).unwrap();
        assert_eq!(s.sanitized().hover_delay_ms, 90);
        let s: Settings = serde_json::from_str(r#"{"settings_version":2,"hover_delay_ms":140}"#).unwrap();
        assert_eq!(s.sanitized().hover_delay_ms, 140);
    }

    #[test]
    fn files_with_clipboard_history_still_load_and_drop_it() {
        // Files from 0.2.8 and before hold the key: it's ignored, and gone after a save.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":4,"clipboard_history":true,"theme":"oyen"}"#).unwrap().sanitized();
        assert_eq!(s.theme, Theme::Classic);
        assert!(!serde_json::to_string(&s).unwrap().contains("clipboard_history"));
        // Nor does an old add-on key switch today's Clipboard on.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":6,"addons":{"clipboard":true}}"#).unwrap().sanitized();
        assert!(!s.addon_on("clipboard"));
        assert_eq!((s.clipboard_max, s.clipboard_keep_s), (25, Some(86_400)));
        // A Clipboard start page from before 0.2.7 opens Music.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":3,"start_page":"clipboard"}"#).unwrap().sanitized();
        assert_eq!((s.start_page.as_str(), s.settings_version), ("media", SETTINGS_VERSION));
    }

    #[test]
    fn migrates_old_collapse_grace_once() {
        // Files from 0.1.7 and earlier hold the old 380 ms grace.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":2,"collapse_delay_ms":380}"#).unwrap().sanitized();
        assert_eq!((s.collapse_delay_ms, s.settings_version), (0, SETTINGS_VERSION));
        let s = serde_json::from_str::<Settings>(r#"{"collapse_delay_ms":380,"hover_delay_ms":140}"#).unwrap().sanitized();
        assert_eq!((s.collapse_delay_ms, s.hover_delay_ms), (0, 220));
        // A grace the user chose is kept, a current file isn't touched, and 0 stays 0.
        let s: Settings = serde_json::from_str(r#"{"settings_version":2,"collapse_delay_ms":600}"#).unwrap();
        assert_eq!(s.sanitized().collapse_delay_ms, 600);
        let s: Settings = serde_json::from_str(r#"{"settings_version":3,"collapse_delay_ms":380}"#).unwrap();
        assert_eq!(s.sanitized().collapse_delay_ms, 380);
        assert_eq!(Settings::default().sanitized().collapse_delay_ms, 0);
        // A file from a newer Poni keeps its version.
        let s: Settings = serde_json::from_str(r#"{"settings_version":9}"#).unwrap();
        assert_eq!(s.sanitized().settings_version, 9);
    }

    #[test]
    fn the_island_sits_in_the_middle_until_dragged() {
        assert_eq!(Settings::default().island_x, None);
        // Files from before the drag, and hand-edited ones, stay on screen.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4}"#).unwrap();
        assert_eq!(old.sanitized().island_x, None);
        let far: Settings = serde_json::from_str(r#"{"island_x":3.5}"#).unwrap();
        assert_eq!(far.sanitized().island_x, Some(1.0));
        let moved: Settings = serde_json::from_str(r#"{"island_x":0.8}"#).unwrap();
        assert_eq!(moved.sanitized().island_x, Some(0.8));
    }

    #[test]
    fn the_island_never_steps_aside() {
        assert!(!Settings::default().step_aside);
        // 0.2.4 and 0.2.5 saved Step aside, their default: the island stays now.
        let old: Settings = serde_json::from_str(r#"{"settings_version":3,"step_aside":true}"#).unwrap();
        assert!(!old.sanitized().step_aside);
    }

    #[test]
    fn notifications_switched_off_as_an_add_on_stays_off() {
        // Until 0.2.24 Notifications was an add-on, off by default; then a tab
        // (v5); now an add-on again, on by default (v6). Switched off by hand
        // in either, it stays off.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":4,"addons":{"notifications":false,"sholat":true}}"#).unwrap().sanitized();
        assert!(!s.addon_on("notifications"));
        assert!(s.hidden_tabs.is_empty());
        assert!(s.addon_on("sholat"));
        // Switched on, or never touched: on, like everyone's.
        for file in [r#"{"settings_version":4,"addons":{"notifications":true}}"#, r#"{"settings_version":4}"#] {
            let s = serde_json::from_str::<Settings>(file).unwrap().sanitized();
            assert!(s.hidden_tabs.is_empty() && s.addon_on("notifications"), "{file}");
        }
        // In v5 the old key went unread: a stale one doesn't switch it off.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":5,"addons":{"notifications":false}}"#).unwrap().sanitized();
        assert!(s.addon_on("notifications"));
    }

    #[test]
    fn tabs_hidden_before_are_their_add_ons_switched_off() {
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":5,"hidden_tabs":["today","tasks","focus","notifications"]}"#).unwrap().sanitized();
        assert_eq!(s.hidden_tabs, ["today"]);
        for id in ["tasks", "focus", "notifications"] {
            assert!(!s.addon_on(id), "{id}");
        }
        // Never hidden: on, as for everyone who never switched them off.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":5}"#).unwrap().sanitized();
        for id in ["tasks", "focus", "notifications"] {
            assert!(s.addon_on(id), "{id}");
        }
        // Once only: a v6 file's switches are the add-ons'.
        let s = serde_json::from_str::<Settings>(r#"{"settings_version":6,"addons":{"tasks":false}}"#).unwrap().sanitized();
        assert!(!s.addon_on("tasks") && s.addon_on("focus"));
    }

    #[test]
    fn every_tab_shows_until_hidden() {
        assert!(Settings::default().hidden_tabs.is_empty());
        // Files from before, and a newer Studio's tab, which stays hidden
        // when this one saves the file.
        let old: Settings = serde_json::from_str(r#"{"settings_version":4}"#).unwrap();
        assert!(old.hidden_tabs.is_empty());
        let s: Settings = serde_json::from_str(r#"{"hidden_tabs":["today","future"]}"#).unwrap();
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.hidden_tabs, ["today", "future"]);
    }

    #[test]
    fn what_rests_on_the_island_reads_back_and_old_files_show_the_usual() {
        let old: Settings = serde_json::from_str(r#"{"idle_style":"eyes"}"#).unwrap();
        assert_eq!((old.idle_battery, old.idle_time, old.idle_date, old.idle_prayer), (IdleBattery::On, true, false, false));
        for battery in [IdleBattery::On, IdleBattery::Unplugged, IdleBattery::Low, IdleBattery::Off] {
            let s = Settings { idle_battery: battery, idle_time: false, idle_date: true, idle_prayer: true, ..Settings::default() };
            let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
            assert_eq!(back.sanitized(), s);
        }
        assert_eq!(serde_json::to_string(&IdleBattery::Unplugged).unwrap(), r#""unplugged""#);
    }

    #[test]
    fn roundtrip() {
        let s = Settings::default();
        let j = serde_json::to_string_pretty(&s).unwrap();
        let back: Settings = serde_json::from_str(&j).unwrap();
        assert_eq!(s, back);
    }
}
