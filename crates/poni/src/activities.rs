//! What the collapsed island shows: idle pill, live activities (media,
//! timer, the minutes before a prayer, downloads), HUD
//! pop-ups (volume, charging, Bluetooth) and notices.
//!
//! What comes up while something runs is a row under it, one at most: a
//! ringing alarm, a notice or a notification's card, else a pop-up, else the
//! countdown before a prayer (or Imsak, or an iqomah), else the timer under a
//! song that sings ([`Activity::LyricsTimer`]).
//!
//! Collapsed pills are sized to their content: Windows has no camera
//! cut-out to work around, so empty black would only cover the browser tabs.

use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::pages::{self, PageKind};
use crate::state::{AppState, HudKind, InlineAction, Notice};
use crate::ui::{wid, PillStyle, Ui, PILL_SMALL};
use poni_core::datetime::{fmt_clock, fmt_countdown, fmt_duration};
use poni_core::geom::{clamp01, palette, Color, Point, Rect};
use poni_core::pomodoro::Phase;
use poni_core::settings::{IdleStyle, Theme};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Media,
    Timer,
    /// Music with a timer or the stopwatch, the song not singing: one small
    /// pill, the cover and the time.
    MediaTimer,
    /// The same while the song sings (`pill::lyric::sings`): the music keeps
    /// its whole island and its lines, the timer a thin row under it.
    LyricsTimer,
    /// Prayer times: the minutes before the next prayer.
    Prayer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HudTag {
    Volume,
    Charging,
    Bluetooth,
    LowBattery,
    Lock,
    Language,
    Brightness,
    /// The screen tools: what they copied, or why nothing.
    Snip,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Activity(Activity),
    Hud(HudTag),
    Notice,
    Expanded(PageKind),
    /// Stepped aside (`AppState::aside`): an app window sits under where
    /// the island rests (a maximized browser's tabs), so what would rest
    /// there (the clock, the song) waits as the Hidden look's invisible
    /// strip until the pointer reaches the top edge.
    Aside,
}

/// A paused player keeps its pill this long before the island goes idle, so
/// a short pause doesn't morph the island away and back.
/// The media pill, and its width while it peeks at a new track's title.
const MEDIA_W: f32 = 120.0;
const MEDIA_PEEK_W: f32 = 300.0;
/// After a peek ends its text may still draw this long, so it fades out with
/// the narrowing pill instead of vanishing. Outside this window the title
/// never shows (other morphs and the hover lift also widen the pill).
const PEEK_TAIL: f64 = 1.0;
/// The one neutral track under every progress ring.
const RING_TRACK: Color = Color::white(0.14);
/// Right padding of HUD content (the left icons sit 16 DIPs in).
const HUD_PAD: f32 = 16.0;
/// Bolt icon box and its visible extent (the path spans x 5..19 of 24).
pub(crate) const BOLT: f32 = 11.0;
pub(crate) const BOLT_INSET: f32 = BOLT * 5.0 / 24.0;
pub(crate) const BOLT_VISIBLE: f32 = BOLT * 14.0 / 24.0;
/// Gap between the idle clock and its battery badge.
const BADGE_GAP: f32 = 6.0;
/// The countdown before a prayer: the moon, then "Maghrib 10 min" (152,
/// its words' room), then its OK.
const PRAYER_W: f32 = 152.0 + PRAYER_OK_ROOM;
/// What the longest countdowns' words need on top of it.
const PRAYER_LONG_EXTRA: f32 = 8.0;
/// The countdown's OK: a small grey pill concentric with the 32 DIP pill's
/// right end, as a notice's Hide is with the notice's. It puts the
/// countdown away until the prayer's time (`AppState::prayer_countdown_ok`).
pub(crate) const PRAYER_OK_ID: &str = "prayer.ok";
const PRAYER_OK_W: f32 = 40.0;
const PRAYER_OK_H: f32 = 24.0;
const PRAYER_OK_INSET: f32 = (32.0 - PRAYER_OK_H) / 2.0;
/// What the OK takes at the pill's right end, from where the words end.
pub(crate) const PRAYER_OK_ROOM: f32 = 12.0 + PRAYER_OK_W + PRAYER_OK_INSET;
/// Modes with the same key share content (no cross-fade between them).
pub fn content_key(m: &Mode) -> u32 {
    match m {
        Mode::Idle => 1,
        // A timer's row comes and goes under the song: the words stay put.
        Mode::Activity(Activity::Media | Activity::LyricsTimer) => 2,
        Mode::Activity(Activity::Timer) => 3,
        Mode::Activity(Activity::MediaTimer) => 4,
        Mode::Activity(Activity::Prayer) => 5,
        Mode::Hud(t) => 10 + *t as u32,
        Mode::Notice => 20,
        Mode::Expanded(_) => 30,
        Mode::Aside => 40,
    }
}

fn hud_tag(k: &HudKind) -> HudTag {
    match k {
        HudKind::Volume { .. } => HudTag::Volume,
        // A name after a glyph, as the keyboard's language is.
        HudKind::Output { .. } => HudTag::Language,
        HudKind::Charging { .. } => HudTag::Charging,
        HudKind::Bluetooth { .. } => HudTag::Bluetooth,
        HudKind::LowBattery { .. } => HudTag::LowBattery,
        HudKind::Lock { .. } => HudTag::Lock,
        HudKind::Language { .. } => HudTag::Language,
        HudKind::Brightness { .. } => HudTag::Brightness,
        HudKind::Mic { .. } | HudKind::NoMic => HudTag::Lock,
        HudKind::Camera { .. } => HudTag::Language,
        HudKind::TextCopied { .. } | HudKind::ColourCopied { .. } | HudKind::SnipNote { .. } => HudTag::Snip,
    }
}

/// When a paused session's lingering pill ends (`None` while playing,
/// when nothing is lingering, or when it lingers for as long as the song
/// stays paused: Settings > Music and lyrics > After pausing).
fn media_grace_end(st: &AppState) -> Option<f64> {
    let m = st.media.as_ref()?;
    if m.is_playing() {
        return None;
    }
    let linger = st.settings.paused_linger_s?;
    st.media_paused_at.map(|t| t + f64::from(linger))
}

/// A song paused while the island watched stays on it for as long as it
/// stays paused (the After pausing setting's Keep).
fn paused_keeps(st: &AppState) -> bool {
    st.settings.paused_linger_s.is_none() && st.media_paused_at.is_some()
}

/// The prayer coming up and the minutes left, while its countdown runs and
/// its OK wasn't clicked.
pub fn prayer_countdown(st: &AppState) -> Option<(poni_core::prayer::Prayer, i64)> {
    if !st.prayer_on() {
        return None;
    }
    st.prayer_countdown_due().map(|(m, left)| (m.prayer, left))
}

/// The countdown's words: "Dzuhur in 1:59" (minutes and seconds left;
/// past an hour, "1:02:03").
pub fn prayer_line(st: &AppState) -> Option<String> {
    // Ramadan mode: Imsak first, while it's near; Maghrib is Berbuka. After
    // a prayer's adzan, its iqomah.
    let (name, at) = match (st.imsak_due(), prayer_countdown(st)) {
        (Some(at), _) => ("Imsak".to_string(), at),
        (None, Some((prayer, _))) => {
            let name = if prayer == poni_core::prayer::Prayer::Maghrib && st.in_ramadan() { "Berbuka".to_string() } else { prayer.name().to_string() };
            (name, prayer_countdown_at(st)?)
        }
        (None, None) => ("Iqomah".to_string(), st.iqomah_due()?.1),
    };
    let left = (at - st.prayer_now()).max(0);
    let clock = if left >= 3600 { format!("{}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60) } else { format!("{}:{:02}", left / 60, left % 60) };
    Some(format!("{name} in {clock}"))
}

/// The Timer activity is the stopwatch's: it runs or is paused, and no
/// countdown is under way (a countdown takes the island first).
pub fn stopwatch_shows(st: &AppState) -> bool {
    st.stopwatch.is_active() && !st.pomodoro.is_active()
}

pub fn current_activity(st: &AppState) -> Option<Activity> {
    // The few minutes before a prayer (or Imsak, or an iqomah) come first:
    // they don't come back. What else runs stays above their row
    // (`prayer_top`).
    if prayer_countdown(st).is_some() || st.imsak_due().is_some() || st.iqomah_due().is_some() {
        return Some(Activity::Prayer);
    }
    other_activity(st)
}

/// What rests on the closed island besides a prayer countdown.
fn other_activity(st: &AppState) -> Option<Activity> {
    let media = st.settings.show_media_activity
        && st.media.as_ref().is_some_and(|m| !m.is_blip() && (m.is_playing() || paused_keeps(st) || media_grace_end(st).is_some_and(|end| st.now < end)));
    let timer = st.pomodoro.is_active() || st.stopwatch.is_active();
    match (media, timer) {
        // For the whole song, its intro, breaks and pauses too, as `sings` is.
        (true, true) if crate::pill::lyric::sings(st) => Some(Activity::LyricsTimer),
        (true, true) => Some(Activity::MediaTimer),
        (true, false) => Some(Activity::Media),
        (false, true) => Some(Activity::Timer),
        _ => None,
    }
}

/// What stays above a pop-up's, a card's or a countdown's row: what else
/// runs, but a song that sings keeps the top to itself (the timer's row gives
/// way to the other one, and is back after it).
fn above_a_row(st: &AppState) -> Option<Activity> {
    other_activity(st).map(|a| if a == Activity::LyricsTimer { Activity::Media } else { a })
}

pub fn collapsed_mode(st: &AppState) -> Mode {
    // A notice that stays (a new version's) waits under a volume or
    // brightness change, and shows again after. So does the adzan's, which
    // lasts as long as the recording: the pop-ups weren't seen all that time.
    // A ringing alarm's doesn't wait: its Stop is always there to press.
    let waits = st.notice.as_ref().is_some_and(|n| (n.stays() && !st.alarm.ringing()) || n.inline == Some(InlineAction::StopAdzan)) && st.hud.is_some();
    if st.notice.is_some() && !waits {
        Mode::Notice
    } else if let Some(h) = &st.hud {
        Mode::Hud(hud_tag(&h.kind))
    } else if st.aside && !new_song_peek(st) {
        // What rests waits out of the way; what just happened (the pop-ups
        // and notices above, a new song's title) still drops down.
        Mode::Aside
    } else {
        resting_mode(st)
    }
}

/// What rests on the closed island when nothing pops up: a live activity,
/// else the idle look. Stepping aside asks where this one would sit.
pub fn resting_mode(st: &AppState) -> Mode {
    current_activity(st).map_or(Mode::Idle, Mode::Activity)
}

/// A new song's title is showing for its few seconds (`st.ui.peek_until`).
fn new_song_peek(st: &AppState) -> bool {
    st.now < st.ui.peek_until && matches!(current_activity(st), Some(Activity::Media | Activity::MediaTimer | Activity::LyricsTimer))
}

/// What sits beside the idle clock: a bolt while charging, the percentage
/// when the battery runs low. Nothing otherwise (no ring: it read as a spinner).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockBadge {
    Charging,
    Low(u8),
}

pub(crate) fn clock_badge(st: &AppState) -> Option<ClockBadge> {
    // The battery the resting island shows (Settings > Island).
    let (percent, _) = crate::pill::idle::battery_state(st)?;
    if st.power.charging {
        Some(ClockBadge::Charging)
    } else if percent <= 20 {
        Some(ClockBadge::Low(percent))
    } else {
        None
    }
}

/// The island's size for `m`: what the theme lays out, times the closed
/// island's scale (Settings > Island > Size when closed) while closed.
/// How long a prayer's moment glows round the island's edge.
pub const GLOW_S: f64 = 4.0;
/// The glow's colour: a warm orange, whatever the theme.
const GLOW: Color = Color::hex(0xFF9F0A);

thread_local! {
    /// The prayer countdown last seen (its moment) and when it first showed,
    /// so it glows for its first seconds.
    static COUNTDOWN_SEEN: std::cell::Cell<(i64, f64)> = const { std::cell::Cell::new((i64::MIN, 0.0)) };
}

/// A pop-up (volume, brightness, Caps Lock, the keyboard's language, the
/// microphone, the camera, charging, Bluetooth, the island's lock) or one
/// of the app's own notices (a prayer's adzan or iqomah, Focus, a
/// reminder) never takes the place of what runs (music, the timer, a
/// meeting being recorded): that stays on top, and the pop-up comes as a
/// row under it, as another app's notification card does. What runs and
/// how big it is on its own; None when nothing runs (the pop-up is the
/// island) or for a notification's card, which stacks its own way. A
/// prayer countdown gives its row to the pop-up and comes back after, and so
/// does the timer's under a song that sings.
pub fn popup_top(m: &Mode, st: &AppState) -> Option<(Mode, Geom)> {
    match m {
        Mode::Hud(_) => {}
        Mode::Notice if !notice_card(st) => {}
        _ => return None,
    }
    let top = Mode::Activity(above_a_row(st)?);
    Some((top, base_geom(&top, st)))
}

thread_local! {
    /// The privacy dots' room on the island being drawn ([`dot_room`]): only
    /// what sits at the dots' height keeps clear of it; rows under it, bars
    /// along the island and the glow take the island's whole width.
    static ROOM: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) };
    /// The last row drawn under what runs (the self-test checks it).
    static ROW: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
}

/// How much of the body handed to a theme's drawing is short of the island's
/// right end, for the privacy dots.
pub(crate) fn room() -> f32 {
    ROOM.get()
}

pub(crate) fn last_row() -> Option<Rect> {
    ROW.get()
}

/// Let the countdown's glow start over (the self-test's pictures of it).
pub(crate) fn restart_glow() {
    COUNTDOWN_SEEN.set((i64::MIN, 0.0));
}

/// How much white the rows under what runs add to the island's ground, how
/// opaque they are, and how light they may get: past this, dim words on them
/// would drop under 3.6:1.
const ROW_MIX: f32 = 0.12;
const ROW_ALPHA: f32 = 0.95;
const ROW_MAX_LUMINANCE: f32 = 0.104;

/// The most white (up to [`ROW_MIX`]) `ground` takes and stays dark enough.
fn row_mix(ground: Color) -> f32 {
    let light = |k: f32| crate::aurora::relative_luminance(Color::lerp(ground, Color::white(1.0), k));
    if light(ROW_MIX) <= ROW_MAX_LUMINANCE {
        return ROW_MIX;
    }
    let (mut lo, mut hi) = (0.0, ROW_MIX);
    for _ in 0..12 {
        let mid = (lo + hi) / 2.0;
        if light(mid) <= ROW_MAX_LUMINANCE {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

/// What fills a row under what runs on the island's `ground` (at its bottom,
/// where Aurora's is lightest), and whether the ground is so light that the
/// row also needs a rim to stand out. On Aurora's gradient it is white laid
/// over, so it follows the gradient and is lighter than it everywhere; else
/// the ground made lighter, nearly opaque (grey on black).
fn row_paint(theme: Theme, ground: Color) -> (Color, bool) {
    let k = row_mix(ground);
    let capped = k < ROW_MIX;
    if theme == Theme::Aurora {
        (Color::white(k * ROW_ALPHA), capped)
    } else {
        let c = Color::lerp(ground, Color::white(1.0), k);
        (Color::rgba(c.r, c.g, c.b, ROW_ALPHA), capped)
    }
}

/// The row under what runs (a pop-up, a countdown, a notification's card,
/// the timer under a song).
fn fill_row(ui: &mut Ui, theme: Theme, r: Rect, radius: f32) {
    ROW.set(Some(r));
    let (fill, rim) = row_paint(theme, ui.c.ground_at(r.bottom()));
    ui.c.fill_rrect(r, radius, fill);
    if rim {
        ui.c.stroke_rrect(r, radius - 0.5, Color::white(0.14), 1.0);
    }
}

/// The colours of the countdown's moon and words. As a row under a song it
/// takes the cover's: the moon its accent, the words white. Else both blue.
pub(crate) fn prayer_colours(st: &AppState) -> (Color, Color) {
    let song = matches!(prayer_top(st), Some((Mode::Activity(Activity::Media | Activity::MediaTimer), _)));
    let fits = st.settings.cover_tint && !matches!(st.settings.theme, Theme::Glass | Theme::Diorama);
    if song && fits {
        (st.media_accent(), palette::TEXT)
    } else {
        (st.accent, st.accent)
    }
}

/// The pop-up's row under what runs: as big as the pop-up on its own in
/// this theme, inside the island's edge.
fn popup_geom(m: &Mode, st: &AppState, top: Geom) -> Geom {
    let row = base_geom(m, st);
    Geom::new(top.w.max(row.w + 2.0 * CARD_INSET), top.h + row.h + CARD_INSET, 24.0)
}

/// Where what runs draws, `h` tall, at the top of an island with a row under
/// it. Edge light steps it in a little: a card's corners are rounder than the
/// pill the content was laid out for, and its cover would touch the ring.
fn stacked_top(st: &AppState, body: Rect, h: f32) -> Rect {
    match st.settings.theme {
        Theme::EdgeLight => Rect::new(body.x + 2.0, body.y + 1.0, body.w - 4.0, h),
        _ => Rect::new(body.x, body.y, body.w, h),
    }
}

/// What runs, then the pop-up's row under it on a card like a
/// notification's, drawn as the theme draws the pop-up alone.
fn draw_popup_stacked(ui: &mut Ui, st: &mut AppState, m: &Mode, top: (Mode, Geom), body: Rect) {
    let (rest, g) = top;
    draw_mode(ui, st, &rest, stacked_top(st, body, g.h));
    let row_h = (body.h - g.h - CARD_INSET).max(0.0);
    let row = Rect::new(body.x + CARD_INSET, body.y + g.h, body.w - 2.0 * CARD_INSET, row_h);
    fill_row(ui, st.settings.theme, row, (row.h / 2.0).min(22.0));
    if crate::pill::draw(ui, st, m, row) {
        return;
    }
    match m {
        Mode::Hud(_) => draw_hud(ui, st, row),
        _ => draw_notice(ui, st, row),
    }
}

/// Since when the island glows for a prayer (its countdown's first
/// seconds, or its moment's notice), while it still does.
fn glow_since(m: &Mode, st: &AppState) -> Option<f64> {
    if matches!(m, Mode::Notice) && st.now < st.ui.glow_until {
        return Some(st.ui.glow_until - GLOW_S);
    }
    if *m == Mode::Activity(Activity::Prayer) {
        let at = prayer_countdown_at(st)?;
        let (seen, since) = COUNTDOWN_SEEN.get();
        let since = if seen == at { since } else { st.now };
        COUNTDOWN_SEEN.set((at, since));
        return (st.now - since < GLOW_S).then_some(since);
    }
    None
}

/// The countdown's moment (unix seconds), while it shows.
fn prayer_countdown_at(st: &AppState) -> Option<i64> {
    if let Some(at) = st.imsak_due() {
        return Some(at);
    }
    st.prayer_countdown_due()
        .map(|(m, _)| m.at)
        .or_else(|| st.iqomah_due().map(|(_, at)| at))
}

/// The glow: an orange edge round the island's sides and bottom that
/// breathes, then fades out by [`GLOW_S`]. Floating (Pill, Diorama, Edge
/// light), it goes round the top too: the island doesn't hang from the edge
/// there. `r` is its corner radius at the body's edge.
fn draw_glow(ui: &mut Ui, st: &AppState, body: Rect, r: f32, since: f64) {
    let t = (ui.now - since).max(0.0);
    if t >= GLOW_S {
        return;
    }
    let breathe = 0.6 + 0.4 * (t * std::f64::consts::TAU * 0.9).cos() as f32;
    let fade = (((GLOW_S - t) / 0.8).min(1.0) as f32).max(0.0);
    let a = breathe * fade;
    let floating = crate::pill::on(st.settings.theme);
    ui.c.clip(body);
    // Soft outside in: wide and faint, then the bright edge.
    for (inset, width, k) in [(5.0, 8.0, 0.12), (2.5, 4.0, 0.3), (1.0, 2.0, 1.0)] {
        let above = if floating { -inset } else { 40.0 };
        let e = Rect::new(body.x + inset, body.y - above, body.w - 2.0 * inset, body.h + above - inset);
        ui.c.stroke_rrect(e, (r - inset).max(2.0), GLOW.with_alpha(a * k), width);
    }
    ui.c.unclip();
    ui.request_anim();
}

pub fn geom(m: &Mode, st: &AppState) -> Geom {
    let mut g = match popup_top(m, st) {
        Some((_, top)) => popup_geom(m, st, top),
        None => base_geom(m, st),
    };
    // The ping's graph under it.
    if ping_graph(m, st) {
        g = Geom::new(g.w.max(GRAPH_MIN_W), g.h + GRAPH_H, g.r.min(20.0));
    }
    // Room for the privacy dots at the right end.
    g.w += dot_room(m, st);
    let k = collapsed_scale(m, st);
    if k == 1.0 {
        g
    } else {
        Geom::new(g.w * k, g.h * k, g.r * k)
    }
}

/// How much bigger (or smaller) the closed island draws `m` than its own
/// layout: the setting while closed, 1 open, and 1 for the strips at the
/// top edge (the Hidden look, stepped aside), which only catch the pointer.
pub fn collapsed_scale(m: &Mode, st: &AppState) -> f32 {
    let strip = matches!(m, Mode::Aside) || (*m == Mode::Idle && st.settings.idle_style == IdleStyle::Hidden);
    if matches!(m, Mode::Expanded(_)) || strip {
        1.0
    } else {
        st.settings.island_scale_pct as f32 / 100.0
    }
}

/// A new install's closed island, until it has been opened: how to open it,
/// in place of the clock (or whatever rests there), in every theme.
fn hint_geom(st: &AppState, text: &str) -> Geom {
    // About 7 DIPs a letter of the body's semibold, and air at both ends.
    let w = (text.chars().count() as f32 * 7.0 + 32.0).ceil();
    let w = (w / 2.0).ceil() * 2.0;
    if crate::pill::on(st.settings.theme) {
        Geom::new(w, 32.0, 16.0)
    } else {
        Geom::new(w, 30.0, 14.0)
    }
}

fn base_geom(m: &Mode, st: &AppState) -> Geom {
    if let Some(text) = st.open_hint().filter(|_| *m == Mode::Idle) {
        return hint_geom(st, text);
    }
    if let Some(g) = crate::pill::geom(m, st) {
        return g;
    }
    match m {
        Mode::Idle => match crate::idle_row::style(st) {
            IdleStyle::Clock | IdleStyle::Status if crate::idle_row::on(st) => crate::idle_row::geom(st),
            // The status bar is the Pill theme's; the other themes show the clock.
            IdleStyle::Clock | IdleStyle::Status => {
                let base = if st.settings.use_24h { 84.0 } else { 104.0 };
                let badge = match clock_badge(st) {
                    Some(ClockBadge::Charging) => 22.0,
                    Some(ClockBadge::Low(_)) => 34.0,
                    None => 0.0,
                };
                let ping = match net_slot_w(st) {
                    0.0 => 0.0,
                    w => w + PING_ROOM - PING_W,
                };
                Geom::new(base + badge + ping, 30.0, 14.0)
            }
            IdleStyle::Minimal => Geom::new(150.0, 26.0, 12.0),
            IdleStyle::Eyes => Geom::new(118.0, 30.0, 14.0),
            IdleStyle::Hidden => hidden_strip(),
        },
        Mode::Activity(Activity::Media) if crate::smoke::two_rows(st) => crate::smoke::media_geom(st),
        Mode::Activity(Activity::Media) => {
            // A song with synced lyrics sings its line here, as in the Pill
            // theme: the pill is as wide as its words (`pill::media`), and
            // two rows tall when they have readings, the line over them.
            let w = if crate::pill::lyric::sings(st) {
                crate::pill::media::fit_w()
            } else if st.now < st.ui.peek_until {
                MEDIA_PEEK_W
            } else {
                MEDIA_W
            };
            if crate::pill::lyric::reads(st) {
                Geom::new(w, crate::pill::media::H_READS, 22.0)
            } else {
                Geom::new(w, 32.0, 15.0)
            }
        }
        Mode::Activity(Activity::Timer) if stopwatch_shows(st) => {
            // Wider once the time has hours.
            let long = fmt_duration(st.stopwatch.elapsed(st.now)).len() > 5;
            Geom::new(if long { 184.0 } else { 168.0 }, 32.0, 15.0)
        }
        Mode::Activity(Activity::Timer) => {
            // "MM:SS" until the countdown needs another digit.
            let long = fmt_countdown(st.pomodoro.remaining(st.now)).len() > 5;
            Geom::new(if long { 112.0 } else { 96.0 }, 32.0, 15.0)
        }
        Mode::Activity(Activity::MediaTimer) => Geom::new(132.0, 32.0, 15.0),
        // The song's own island, as wide as its line, and the row under it.
        Mode::Activity(Activity::LyricsTimer) => with_row(base_geom(&Mode::Activity(Activity::Media), st)),
        // Under what else runs, as a row like a notification's card;
        // alone, a pill of its own.
        Mode::Activity(Activity::Prayer) => match prayer_top(st) {
            Some((_, g)) => with_row(Geom::new(g.w.max(prayer_w(st) + 2.0 * CARD_INSET), g.h, g.r)),
            None => Geom::new(prayer_w(st), 32.0, 15.0),
        },
        Mode::Hud(HudTag::Volume) => Geom::new(316.0, 40.0, 19.0),
        Mode::Hud(HudTag::Charging) | Mode::Hud(HudTag::LowBattery) => Geom::new(300.0, 40.0, 19.0),
        Mode::Hud(HudTag::Bluetooth) => Geom::new(336.0, 46.0, 22.0),
        Mode::Hud(HudTag::Lock) => Geom::new(240.0, 40.0, 19.0),
        Mode::Hud(HudTag::Language) => Geom::new(300.0, 40.0, 19.0),
        Mode::Hud(HudTag::Brightness) => Geom::new(316.0, 40.0, 19.0),
        Mode::Hud(HudTag::Snip) => Geom::new(380.0, 40.0, 19.0),
        Mode::Notice if notice_card(st) => card_geom(st),
        // A second pill ("10 min" beside Stop or Done) takes its own room, so
        // the words keep theirs, as in the Pill theme.
        Mode::Notice => Geom::new(if st.notice.as_ref().is_some_and(|n| n.also.is_some()) { 460.0 } else { 372.0 }, 52.0, 24.0),
        Mode::Expanded(p) => {
            let h = pages::HEADER_H + pages::content_height(*p, st) + pages::PAD;
            Geom::new(st.settings.expanded_width, h.round(), 30.0)
        }
        // The strip the island steps aside to: as wide as where it rests,
        // so pushing up anywhere over it opens it.
        Mode::Aside => {
            let rest = geom(&resting_mode(st), st);
            Geom::new(rest.w.max(hidden_strip().w), hidden_strip().h, hidden_strip().r)
        }
    }
}

/// An island `top` with a countdown's or the timer's row under it.
fn with_row(top: Geom) -> Geom {
    Geom::new(top.w, top.h + PRAYER_ROW_H + CARD_INSET, 24.0)
}

/// Where that row is, under a top `top_h` tall.
fn row_under(body: Rect, top_h: f32) -> Rect {
    Rect::new(body.x + CARD_INSET, body.y + top_h, body.w - 2.0 * CARD_INSET, PRAYER_ROW_H)
}

/// The countdown pill's width: the longest words ("Maghrib in 10:00",
/// "Berbuka in …", "Iqomah in …") don't fit the usual one and were cut.
fn prayer_w(st: &AppState) -> f32 {
    let long = prayer_line(st).is_some_and(|l| ["Maghrib", "Berbuka", "Iqomah"].iter().any(|w| l.starts_with(w)));
    PRAYER_W + if long { PRAYER_LONG_EXTRA } else { 0.0 }
}

/// What's on top of the closed island in `m`: the activity alone, or the one
/// a pop-up, a notification's card, a prayer countdown's or the timer's row
/// is under.
pub fn top_activity(m: &Mode, st: &AppState) -> Option<Activity> {
    let top = match m {
        Mode::Activity(Activity::Prayer) => prayer_top(st).map_or(*m, |(t, _)| t),
        Mode::Activity(Activity::LyricsTimer) => Mode::Activity(Activity::Media),
        Mode::Notice if notice_card(st) => card_top(st)?.0,
        Mode::Notice | Mode::Hud(_) => popup_top(m, st)?.0,
        _ => *m,
    };
    match top {
        Mode::Activity(a) => Some(a),
        _ => None,
    }
}

/// The song shows on the closed island in `m`: alone, or above a pop-up,
/// a notification's card, a prayer countdown's row or the timer's.
pub fn song_shows(m: &Mode, st: &AppState) -> bool {
    matches!(top_activity(m, st), Some(Activity::Media | Activity::MediaTimer))
}

/// The island takes the song's colours in `m` (the cover's shade, Edge light's
/// ring): [`song_shows`], and on an open page as the closed island resting
/// behind it would, so opening or closing never changes the colour.
pub fn song_colours(m: &Mode, st: &AppState) -> bool {
    match m {
        Mode::Expanded(_) => song_shows(&resting_mode(st), st),
        _ => song_shows(m, st),
    }
}

/// The cover's colour the island should take in `m` ([`song_colours`]):
/// none with Cover's colour off, and none in Glass (the screen behind), Diorama
/// (its picture) and Edge light (its ground stays black).
pub fn cover_colour(m: &Mode, st: &AppState) -> Option<Color> {
    let fits = st.settings.cover_tint && !matches!(st.settings.theme, Theme::Glass | Theme::Diorama | Theme::EdgeLight);
    st.media.as_ref().and_then(|m| m.art_color).filter(|_| fits && song_colours(m, st))
}

/// The Hidden idle look's island, which a stepped-aside island takes too: a
/// strip at the top edge, drawn invisible, that catches the pointer there.
fn hidden_strip() -> Geom {
    Geom::new(150.0, 5.0, 2.5)
}

/// Needs continuous ambient frames (near 60 fps): animated equalizer while music plays.
/// A paused (lingering) pill is static.
pub fn is_live(m: &Mode, st: &AppState) -> bool {
    // A pop-up under what runs: that keeps moving.
    if let Some((top, _)) = popup_top(m, st) {
        return is_live(&top, st);
    }
    if let Some(live) = crate::pill::is_live(m, st) {
        return live;
    }
    // A notification card: what rests above it keeps moving.
    if *m == Mode::Notice {
        return card_live(st);
    }
    // So does what runs above a prayer countdown's row.
    if *m == Mode::Activity(Activity::Prayer) {
        return prayer_top(st).is_some_and(|(top, _)| is_live(&top, st));
    }
    // And the song above the timer's row (the row steps on the second).
    if *m == Mode::Activity(Activity::LyricsTimer) {
        return is_live(&Mode::Activity(Activity::Media), st);
    }
    let Some(media) = st.media.as_ref() else { return false };
    match m {
        // On battery saver the bars stand still, so no frames are spent on them.
        // The small music-and-timer pill has no bars: its seconds and ring
        // step on the timer's one-shot wakes.
        Mode::Activity(Activity::Media) => media.is_playing() && !st.power.saver,
        _ => false,
    }
}

/// Next time the collapsed content changes on its own: eye blinks, a paused
/// pill giving way to idle, the title peek ending. One-shot wakes, so the
/// app stays at zero CPU in between.
pub fn next_wake(m: &Mode, st: &AppState) -> Option<f64> {
    let now = st.now;
    let mut next: Option<f64> = None;
    let mut consider = |t: f64| {
        if t > now {
            next = Some(next.map_or(t, |n: f64| n.min(t)));
        }
    };
    if *m == Mode::Idle && st.settings.idle_style == IdleStyle::Eyes && !crate::pill::diorama::shows(st) && st.open_hint().is_none() {
        // (The Diorama theme rests as its picture, which has no eyes to blink.)
        let phase = now % BLINK_PERIOD;
        consider(if phase < BLINK_LEN { now - phase + BLINK_LEN } else { now - phase + BLINK_PERIOD });
    }
    // (On an open page too: the song's colours go when its linger ends.)
    if let Some(end) = media_grace_end(st) {
        consider(end);
    }
    // What runs above a pop-up's row changes on its own as before.
    if let Some(t) = popup_top(m, st).and_then(|(top, _)| next_wake(&top, st)) {
        consider(t);
    }
    // The stopwatch's next second (a countdown's comes from the app).
    if matches!(m, Mode::Activity(Activity::Timer | Activity::MediaTimer | Activity::LyricsTimer)) && stopwatch_shows(st) {
        if let Some(s) = st.stopwatch.next_second_boundary(now) {
            consider(now + s + 0.005);
        }
    }
    // A new song's peek ends (stepped aside, the island goes back then). No
    // frames run for the small music-and-timer pill, so it wakes for that too.
    if *m == Mode::Activity(Activity::MediaTimer) {
        consider(st.ui.peek_until);
    }
    if *m == Mode::Activity(Activity::Media) {
        consider(st.ui.peek_until);
        // The next sung line: the equalizer's frames stop while paused or
        // on battery saver.
        if let Some(t) = crate::pill::lyric::next_wake(st) {
            consider(t);
        }
    }
    if let Some(t) = crate::pill::next_wake(m, st) {
        consider(t);
    }
    // The song above the timer's row changes on its own as alone.
    if *m == Mode::Activity(Activity::LyricsTimer) {
        if let Some(t) = next_wake(&Mode::Activity(Activity::Media), st) {
            consider(t);
        }
    }
    // The prayer countdown's seconds: the next one; and what changes on
    // its own above its row.
    if *m == Mode::Activity(Activity::Prayer) {
        consider(now + 1.0 - (now.fract()).min(0.99));
        if let Some(t) = prayer_top(st).and_then(|(top, _)| next_wake(&top, st)) {
            consider(t);
        }
    }
    // A notification card: what rests above it changes on its own as before.
    if *m == Mode::Notice && notice_card(st) {
        if let Some(t) = card_top(st).and_then(|(rest, _)| next_wake(&rest, st)) {
            consider(t);
        }
    }
    next
}

const BLINK_PERIOD: f64 = 5.5;
const BLINK_LEN: f64 = 0.14;

/// The privacy dots: this big, this far apart, in room of their own at the
/// island's right end (the island grows by it).
const DOT_D: f32 = 6.0;
const DOT_GAP: f32 = 4.0;
const DOT_END: f32 = 12.0;
/// The colours phones use: green for the camera, orange for the microphone.
const CAMERA_DOT: Color = Color::rgba(0.20, 0.82, 0.35, 1.0);
const MIC_DOT: Color = Color::rgba(1.0, 0.62, 0.04, 1.0);

/// How much wider the closed island is for the privacy dots (0: none show).
pub fn dot_room(m: &Mode, st: &AppState) -> f32 {
    if !st.settings.privacy_dot || matches!(m, Mode::Expanded(_) | Mode::Aside) {
        return 0.0;
    }
    match u8::from(st.camera_in_use) + u8::from(st.mic_in_use) {
        0 => 0.0,
        n => f32::from(n) * (DOT_D + DOT_GAP) + DOT_END - DOT_GAP,
    }
}

/// The closed island showing `m` in `body`, with the privacy dots at its
/// right end: the microphone's, then the camera's outermost, level with
/// the first row.
pub fn draw(ui: &mut Ui, st: &mut AppState, m: &Mode, body: Rect) {
    let room = dot_room(m, st);
    ROOM.set(room);
    ROW.set(None);
    draw_mode(ui, st, m, body);
    ROOM.set(0.0);
    if room > 0.0 {
        let cy = body.y + body.h.min(32.0) / 2.0;
        let mut x = body.right() - DOT_END - DOT_D;
        for (on, col) in [(st.camera_in_use, CAMERA_DOT), (st.mic_in_use, MIC_DOT)] {
            if on {
                ui.c.fill_rrect(Rect::new(x, cy - DOT_D / 2.0, DOT_D, DOT_D), DOT_D / 2.0, col);
                x -= DOT_D + DOT_GAP;
            }
        }
    }
    // A prayer's glow goes round the whole island (the dots, a row and the
    // ping's graph included), drawn once, here.
    let since = glow_since(m, st).or_else(|| popup_top(m, st).and_then(|(rest, _)| glow_since(&rest, st)));
    let Some(since) = since else { return };
    if st.settings.theme == Theme::EdgeLight {
        // On the ring, on its corners.
        let g = geom(m, st);
        // A capsule stays one while it morphs or lifts under the pointer.
        let r = if g.r >= g.h / 2.0 - 1.0 { body.h / 2.0 } else { g.r / collapsed_scale(m, st) };
        // `draw_glow` sets its bright line a DIP in: a DIP out, it lands
        // on the ring itself instead of doubling the edge inside it.
        draw_glow(ui, st, body.inset(-1.0, -1.0), r, since);
    } else {
        draw_glow(ui, st, body, (body.h / 2.0).min(24.0), since);
    }
}

fn draw_mode(ui: &mut Ui, st: &mut AppState, m: &Mode, body: Rect) {
    if ping_graph(m, st) {
        let top = Rect::new(body.x, body.y, body.w, (body.h - GRAPH_H).max(0.0));
        st.ui.ping_graph = false;
        draw_mode(ui, st, m, top);
        st.ui.ping_graph = true;
        draw_ping_graph(ui, st, Rect::new(body.x, top.bottom(), body.w, GRAPH_H));
        return;
    }
    if let Some(top) = popup_top(m, st) {
        draw_popup_stacked(ui, st, m, top, body);
        return;
    }
    // Rows under what runs take the whole width; what's on its own keeps
    // clear of the privacy dots.
    let own = Rect::new(body.x, body.y, body.w - room(), body.h);
    let stacked = match m {
        Mode::Activity(Activity::Prayer) => prayer_top(st).is_some(),
        Mode::Activity(Activity::LyricsTimer) => true,
        _ => false,
    };
    if let Some(text) = st.open_hint().filter(|_| *m == Mode::Idle) {
        ui.c.text(text, own, &TextStyle::body().weight(Weight::Semibold).color(Color::white(1.0)).center());
        return;
    }
    if !stacked && crate::pill::draw(ui, st, m, own) {
        return;
    }
    match m {
        Mode::Idle => draw_idle(ui, st, own),
        Mode::Activity(Activity::Prayer) if stacked => draw_prayer_stacked(ui, st, body),
        Mode::Activity(Activity::LyricsTimer) => draw_timer_stacked(ui, st, body),
        Mode::Activity(a) => draw_activity(ui, st, *a, own),
        Mode::Hud(_) => draw_hud(ui, st, own),
        Mode::Notice if notice_card(st) => draw_notice(ui, st, body),
        Mode::Notice => draw_notice(ui, st, own),
        Mode::Expanded(_) | Mode::Aside => {}
    }
}

/// Snap a DIP coordinate to the device-pixel grid (crisp small outlines at
/// 100 % and 150 %).
fn snap(ui: &Ui, v: f32) -> f32 {
    let s = ui.c.scale().max(0.1);
    (v * s).round() / s
}

/// The Ping add-on's time beside the closed island's clock: the room the
/// island grows by, the slot it's set in ("999 ms" fits), and how far in
/// from the island's round end.
const PING_ROOM: f32 = 52.0;
const PING_W: f32 = 44.0;
const PING_INSET: f32 = 12.0;

/// The ping's time and its graph take the pointer: resting on them shows
/// the graph instead of opening the island.
pub(crate) const PING_ID: &str = "ping";
/// The graph's row under the closed island, and the island at least this
/// wide while it shows.
const GRAPH_H: f32 = 46.0;
const GRAPH_MIN_W: f32 = 220.0;

/// Where the ping's time was drawn: it takes the pointer (`PING_ID`).
pub(crate) fn ping_spot(ui: &mut Ui, r: Rect) {
    ui.interact(wid(PING_ID), r.inset(-4.0, 0.0), crate::ui::CursorKind::Arrow);
}

/// The last minute's graph shows under `m`.
fn ping_graph(m: &Mode, st: &AppState) -> bool {
    st.ui.ping_graph && st.ping_label().is_some() && !matches!(m, Mode::Expanded(_) | Mode::Aside)
}

/// The graph: "avg 24 · max 61 · loss 0%" over a bar per echo, as tall as
/// its round trip (the top is 100 ms or the slowest, whichever is more),
/// each in the ping's colours; a lost one a short red mark at the bottom.
fn draw_ping_graph(ui: &mut Ui, st: &AppState, row: Rect) {
    ping_spot(ui, row);
    let pad = 14.0;
    let words = match st.ping_stats() {
        Some((avg, max, lost)) => format!("avg {avg} ms \u{b7} max {max} \u{b7} loss {lost}%"),
        None => "Waiting for 8.8.8.8".to_string(),
    };
    let ws = TextStyle::caption().tabular().color(Color::white(0.6));
    ui.c.text(&words, Rect::new(row.x + pad, row.y, row.w - 2.0 * pad, 16.0), &ws.center());
    let plot = Rect::new(row.x + pad, row.y + 18.0, row.w - 2.0 * pad, row.h - 18.0 - 8.0);
    let n = AppState::PING_HISTORY as f32;
    let step = plot.w / n;
    let bar = (step - 1.0).max(1.0);
    let top = st.ping_history.iter().flatten().copied().max().unwrap_or(0).max(100) as f32;
    ui.c.fill_rrect(Rect::new(plot.x, plot.bottom(), plot.w, 1.0), 0.5, Color::white(0.12));
    // The newest at the right end.
    let skip = AppState::PING_HISTORY - st.ping_history.len();
    for (i, e) in st.ping_history.iter().enumerate() {
        let x = plot.x + (skip + i) as f32 * step;
        let (h, col) = match e {
            Some(ms) => ((*ms as f32 / top * plot.h).max(1.5), if *ms < 60 { palette::GREEN } else if *ms < 150 { palette::YELLOW } else { palette::RED }),
            None => (3.0, palette::RED),
        };
        ui.c.fill_rrect(Rect::new(x, plot.bottom() - h, bar, h), (bar / 2.0).min(1.0), col.with_alpha(if e.is_some() { 0.9 } else { 1.0 }));
    }
}

/// What the closed island shows of the network add-ons, in order: the Net
/// speed add-on's "↓1.2M ↑40K", then the ping's time.
pub(crate) fn net_parts(st: &AppState) -> Vec<(String, Color)> {
    let mut v = Vec::new();
    if let Some(s) = st.net_speed_label() {
        v.push((s, Color::white(0.72)));
    }
    if let Some(p) = st.ping_label() {
        v.push(p);
    }
    v
}

/// Between the speed and the ping.
const NET_GAP: f32 = 8.0;
/// The slots they keep (as wide as "↓999K ↑999K" and "999 ms"), so the
/// island doesn't change width with the numbers.
const SPEED_W: f32 = 76.0;

/// How wide the network group's slot is (0 when neither add-on shows).
pub(crate) fn net_slot_w(st: &AppState) -> f32 {
    let speed = st.net_speed_label().is_some();
    let ping = st.ping_label().is_some();
    (if speed { SPEED_W } else { 0.0 }) + (if speed && ping { NET_GAP } else { 0.0 }) + (if ping { PING_W } else { 0.0 })
}

/// How wide the network group is as written.
pub(crate) fn net_w(ui: &mut Ui, st: &AppState) -> f32 {
    let parts = net_parts(st);
    let w: f32 = parts.iter().map(|(s, c)| ui.c.measure(s, &ping_style(*c), 300.0).0).sum();
    w + NET_GAP * parts.len().saturating_sub(1) as f32
}

/// Write the network group in `r`: from its left edge, or ending at its
/// right one (`right`). The ping takes the pointer (`ping_spot`).
pub(crate) fn draw_net(ui: &mut Ui, st: &AppState, r: Rect, right: bool) {
    let mut x = if right { r.right() - net_w(ui, st) } else { r.x };
    for (s, c) in net_parts(st) {
        let style = ping_style(c);
        let w = ui.c.measure(&s, &style, 300.0).0;
        let at = Rect::new(x, r.y, w + 2.0, r.h);
        ui.c.text(&s, at, &style);
        if s.ends_with(" ms") {
            ping_spot(ui, at);
        }
        x += w + NET_GAP;
    }
}

/// The ping's time: small, in the colour of how long it took.
pub(crate) fn ping_style(col: Color) -> TextStyle {
    TextStyle::footnote().weight(Weight::Semibold).tabular().color(col)
}

fn draw_idle(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let cy = body.center().y;
    match crate::idle_row::style(st) {
        IdleStyle::Clock | IdleStyle::Status if crate::idle_row::on(st) => crate::idle_row::draw(ui, st, body),
        IdleStyle::Clock | IdleStyle::Status => {
            // The Ping add-on's time at the right end; the clock in the rest.
            let body = match net_slot_w(st) {
                0.0 => body,
                w => {
                    let r = Rect::new(body.right() - PING_INSET - w, body.y, w, body.h);
                    draw_net(ui, st, r, true);
                    Rect::new(body.x, body.y, (r.x - body.x).max(0.0), body.h)
                }
            };
            let time = fmt_clock(&st.local, st.settings.use_24h);
            let ts = TextStyle::body().weight(Weight::Semibold).tabular();
            let Some(badge) = clock_badge(st) else {
                ui.c.text(&time, body, &ts.center());
                return;
            };
            // Badge + gap + time, centred as one group.
            let (tw, _) = ui.c.measure(&time, &ts, 400.0);
            let pct_ts = TextStyle::footnote().weight(Weight::Semibold).tabular().color(palette::RED);
            let (bw, pct) = match badge {
                ClockBadge::Charging => (BOLT_VISIBLE, String::new()),
                ClockBadge::Low(p) => {
                    let s = format!("{p}%");
                    (ui.c.measure(&s, &pct_ts, 100.0).0, s)
                }
            };
            let x0 = body.center().x - (bw + BADGE_GAP + tw) / 2.0;
            match badge {
                ClockBadge::Charging => {
                    let r = Rect::new(x0 - BOLT_INSET, cy - BOLT / 2.0, BOLT, BOLT);
                    ui.c.icon(Icon::Bolt, r, palette::GREEN);
                }
                ClockBadge::Low(_) => ui.c.text(&pct, Rect::new(x0, body.y, bw + 2.0, body.h), &pct_ts),
            }
            ui.c.text(&time, Rect::new(x0 + bw + BADGE_GAP, body.y, tw + 2.0, body.h), &ts);
        }
        IdleStyle::Eyes => {
            // Eyes glance toward the cursor while hovering.
            let look = ui.input.mouse.map(|p| ((p.x - body.center().x) / body.w).clamp(-0.5, 0.5) * 6.0).unwrap_or(0.0);
            draw_eyes(ui, st, body.center().x, cy, look);
        }
        IdleStyle::Minimal | IdleStyle::Hidden => {}
    }
}

/// The Eyes look's pair of eyes, centred on (`cx`, `cy`) and turned `look`
/// DIPs sideways, blinking on their own wake ([`next_wake`]). A Mac's notch
/// draws them beside the camera (`mac/notch.rs`).
pub fn draw_eyes(ui: &mut Ui, st: &AppState, cx: f32, cy: f32, look: f32) {
    let blink = (st.now % BLINK_PERIOD) < BLINK_LEN;
    for dx in [-11.0f32, 11.0] {
        let c = Point::new(cx + dx + look, cy);
        let h = if blink { 2.5 } else { 11.0 };
        ui.c.fill_rrect(Rect::from_center(c, 6.5, h), 3.25, Color::white(0.95));
    }
}

/// The bars' heights when they stand still on battery saver (as the Pill
/// theme's `BARS_STILL`), so a frame drawn there isn't caught mid-motion.
const BARS_STILL: [f32; 4] = [0.45, 0.85, 0.3, 0.65];

/// Little equalizer (4 bars): animated while playing, low and static when
/// paused; `moving` false (battery saver) holds them still instead.
pub(crate) fn equalizer(ui: &mut Ui, r: Rect, color: Color, playing: bool, moving: bool, t: f64) {
    let n = 4;
    let gap = 2.5;
    let bw = (r.w - gap * (n as f32 - 1.0)) / n as f32;
    for i in 0..n {
        let phase = t * (5.0 + i as f64 * 1.3) + i as f64 * 1.7;
        let amp = match (playing, moving) {
            (true, true) => 0.35 + 0.65 * (0.5 + 0.5 * phase.sin()) as f32,
            (true, false) => BARS_STILL[i],
            _ => 0.25,
        };
        let h = (r.h * amp).max(3.0);
        let x = r.x + i as f32 * (bw + gap);
        ui.c.fill_rrect(Rect::new(x, r.center().y - h / 2.0, bw, h), bw / 2.0, color);
    }
}

/// Album art (or a note glyph), dimmed while the player is paused.
pub(crate) fn art_or_icon(ui: &mut Ui, st: &AppState, r: Rect, playing: bool) {
    let art = st.media.as_ref().and_then(|m| m.art.as_ref());
    ui.c.with_alpha(if playing { 1.0 } else { 0.55 }, |c| match art {
        Some(art) => c.image(art, r, 6.0),
        None => {
            c.fill_rrect(r, 6.0, palette::SURFACE_HOVER);
            c.icon(Icon::Music, r.inset(4.0, 4.0), palette::TEXT_DIM);
        }
    });
}

pub(crate) fn phase_color(p: Phase) -> Color {
    match p {
        Phase::Focus => palette::ORANGE,
        Phase::ShortBreak | Phase::LongBreak => palette::GREEN,
        Phase::Timer => palette::BLUE,
    }
}

fn countdown_style(col: Color, paused: bool) -> TextStyle {
    TextStyle::body().weight(Weight::Semibold).tabular().color(if paused { palette::TEXT_DIM } else { col })
}

/// Alpha of the title peek: it grows with the pill (so the growing body
/// never cuts the text) and only around a peek.
fn peek_alpha(st: &AppState, w: f32) -> f32 {
    let p = st.ui.peek_until;
    if p <= 0.0 || st.now >= p + PEEK_TAIL {
        return 0.0;
    }
    clamp01((w - MEDIA_W) / (MEDIA_PEEK_W - MEDIA_W))
}

/// "Title · artist" between `x0` and `x1`, title first; the artist only
/// when there is room for more than an ellipsis.
fn draw_peek(ui: &mut Ui, st: &AppState, x0: f32, x1: f32, body: Rect, alpha: f32) {
    let Some(m) = st.media.as_ref() else { return };
    let (main, rest) = if m.title.trim().is_empty() { (m.artist.trim(), "") } else { (m.title.trim(), m.artist.trim()) };
    let avail = x1 - x0;
    if main.is_empty() || avail < 20.0 {
        return;
    }
    let title_st = TextStyle::body().weight(Weight::Semibold);
    let artist_st = TextStyle::body().color(palette::TEXT_DIM);
    ui.c.with_alpha(alpha, |c| {
        let (tw, _) = c.measure(main, &title_st, 10_000.0);
        if tw >= avail {
            c.text(main, Rect::new(x0, body.y, avail, body.h), &title_st);
            return;
        }
        c.text(main, Rect::new(x0, body.y, tw + 2.0, body.h), &title_st);
        let room = avail - tw;
        if !rest.is_empty() && room >= 32.0 {
            c.text(&format!(" \u{b7} {rest}"), Rect::new(x0 + tw, body.y, room, body.h), &artist_st);
        }
    });
}

/// Music, collapsed: the album art on the left, the equalizer on the right, and between them the line being sung while the song
/// has synced lyrics, as in the Pill theme (`pill::media::middle`: the line,
/// with its reading in Latin letters under it when it has one, or the title
/// in the intro and a new track's peek, three dots in a break), else a new track's
/// title for a moment. In the menu bar's line of a MacBook with a
/// notch the camera takes the middle, so there it draws no words (`words`
/// false): a sung line hangs below the notch instead (`mac/notch.rs`).
pub fn draw_music(ui: &mut Ui, st: &mut AppState, body: Rect, words: bool) {
    let cy = body.center().y;
    let art = Rect::new(body.x + 12.0, cy - 11.0, 22.0, 22.0);
    let playing = st.media.as_ref().is_some_and(|m| m.is_playing());
    art_or_icon(ui, st, art, playing);
    let eq = Rect::new(body.right() - 34.0, cy - 8.0, 20.0, 16.0);
    let sings = words && crate::pill::lyric::sings(st);
    let alpha = if sings { 1.0 } else { peek_alpha(st, body.w) };
    equalizer(ui, eq, st.media_accent(), playing, !st.power.saver, st.now);
    if sings {
        use crate::pill::media::{middle, PAUSED_TEXT, TEXT_CLEAR};
        middle(ui, st, body, art.right() + TEXT_CLEAR, eq.x - TEXT_CLEAR, if playing { 1.0 } else { PAUSED_TEXT }, crate::pill::media::SONG_W);
    } else if alpha > 0.01 {
        draw_peek(ui, st, art.right() + 10.0, eq.x - 10.0, body, alpha);
    }
}

fn draw_activity(ui: &mut Ui, st: &mut AppState, a: Activity, body: Rect) {
    let cy = body.center().y;
    let art = Rect::new(body.x + 12.0, cy - 11.0, 22.0, 22.0);
    let playing = st.media.as_ref().is_some_and(|m| m.is_playing());
    match a {
        Activity::Media if crate::smoke::two_rows(st) => crate::smoke::draw_media(ui, st, body),
        Activity::Media => draw_music(ui, st, body, true),
        Activity::Timer if stopwatch_shows(st) => {
            let paused = !st.stopwatch.is_running();
            let glyph = Rect::new(body.x + 12.0, cy - 9.0, 18.0, 18.0);
            ui.c.icon(if paused { Icon::Pause } else { Icon::Timer }, glyph, if paused { palette::TEXT_DIM } else { palette::BLUE });
            let label = TextStyle::body().weight(Weight::Semibold).color(palette::TEXT_DIM);
            ui.c.text("Stopwatch", Rect::new(body.x + 38.0, body.y, 80.0, body.h), &label);
            let text = fmt_duration(st.stopwatch.elapsed(st.now));
            ui.c.text(&text, Rect::new(body.right() - 14.0 - 72.0, body.y, 72.0, body.h), &countdown_style(palette::BLUE, paused).right());
        }
        Activity::Timer => {
            // Ring (with the phase glyph) on the left, digits right after it.
            let p = &st.pomodoro;
            timer_ring(ui, st, Point::new(body.x + 12.0 + 9.0, cy));
            let text = fmt_countdown(p.remaining(st.now));
            ui.c.text(&text, Rect::new(body.x + 40.0, body.y, 64.0, body.h), &countdown_style(phase_color(p.phase), !p.is_running()));
        }
        Activity::Prayer => {
            // The moon, the minutes and OK only, even about the middle: the
            // moon sits in a slot as wide as OK's, as far in from the left
            // end as OK is from the right, and the words centre between.
            let Some(text) = prayer_line(st) else { return };
            let (moon, col) = prayer_colours(st);
            let slot = Rect::new(body.x + PRAYER_OK_INSET, cy - PRAYER_OK_H / 2.0, PRAYER_OK_W, PRAYER_OK_H);
            ui.c.icon(Icon::Moon, Rect::from_center(slot.center(), 16.0, 16.0), moon);
            let ts = TextStyle::body().weight(Weight::Semibold).tabular().color(col).center();
            let end = draw_prayer_ok(ui, body);
            let start = slot.right() + 12.0;
            ui.c.text(&text, Rect::new(start, body.y, (end - start).max(0.0), body.h), &ts);
        }
        Activity::MediaTimer => {
            // Art on the left; the ring sits right next to its countdown.
            art_or_icon(ui, st, art, playing);
            let watch = stopwatch_shows(st);
            let p = &st.pomodoro;
            let col = if watch { palette::BLUE } else { phase_color(p.phase) };
            let paused = if watch { !st.stopwatch.is_running() } else { !p.is_running() };
            let text = if watch { fmt_duration(st.stopwatch.elapsed(st.now)) } else { fmt_countdown(p.remaining(st.now)) };
            let ts = countdown_style(col, paused);
            let (tw, _) = ui.c.measure(&text, &ts, 200.0);
            let right = body.right() - 14.0;
            ui.c.text(&text, Rect::new(right - 64.0, body.y, 64.0, body.h), &ts.right());
            let c = Point::new(right - tw - 6.0 - 7.0, cy);
            if watch {
                // Nothing to fill: the stopwatch's glyph in the ring's place.
                ui.c.icon(if paused { Icon::Pause } else { Icon::Timer }, Rect::from_center(c, 14.0, 14.0), if paused { palette::TEXT_DIM } else { col });
            } else {
                ui.c.ring(c, 7.0, 2.2, p.progress(st.now), RING_TRACK, col);
            }
        }
        // Two parts, over the whole island (`draw_timer_stacked`).
        Activity::LyricsTimer => {}
    }
}

/// The focus timer's (or free timer's) ring, 18 across, centred on `c`, with
/// the pause bars or the break's cup in it.
fn timer_ring(ui: &mut Ui, st: &AppState, c: Point) {
    let p = &st.pomodoro;
    let col = phase_color(p.phase);
    ui.c.ring(c, 9.0, 2.4, p.progress(st.now), RING_TRACK, col);
    let glyph = Rect::from_center(c, 9.0, 9.0);
    if !p.is_running() {
        ui.c.icon(Icon::Pause, glyph, palette::TEXT_DIM);
    } else if p.phase.is_break() {
        ui.c.icon(Icon::Coffee, glyph, col);
    }
}

/// The song that sings, whole, then the timer's row under it on a card like
/// the countdown's. Nothing on the row takes the pointer: the island opens
/// from it as from the song.
fn draw_timer_stacked(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let song = Mode::Activity(Activity::Media);
    let g = base_geom(&song, st);
    draw_mode(ui, st, &song, stacked_top(st, body, g.h));
    // Fading out after the timer ended: no row of zeroes.
    if !st.pomodoro.is_active() && !st.stopwatch.is_active() {
        return;
    }
    let row = row_under(body, g.h);
    fill_row(ui, st.settings.theme, row, row.h / 2.0);
    if crate::pill::on(st.settings.theme) {
        crate::pill::live::draw_row(ui, st, row);
    } else {
        draw_timer_row(ui, st, row);
    }
}

/// Between the row's ring (or glyph) and its time.
const ROW_GAP: f32 = 8.0;

/// `time` with every digit a 0: what its slot is measured from, so nothing
/// moves with the seconds.
pub(crate) fn time_slot(time: &str) -> String {
    time.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

/// The timer's ring and the time left, or the stopwatch's glyph and the time
/// gone, centred in `row` as one.
fn draw_timer_row(ui: &mut Ui, st: &AppState, row: Rect) {
    const MARK: f32 = 18.0;
    let watch = stopwatch_shows(st);
    let p = &st.pomodoro;
    let paused = if watch { !st.stopwatch.is_running() } else { !p.is_running() };
    let col = if watch { palette::BLUE } else { phase_color(p.phase) };
    let text = if watch { fmt_duration(st.stopwatch.elapsed(st.now)) } else { fmt_countdown(p.remaining(st.now)) };
    // The words' own colour: blue is hard to read on a tinted island. The
    // ring and the glyph keep theirs.
    let ts = countdown_style(palette::TEXT, paused);
    let tw = ui.c.measure(&time_slot(&text), &ts, 200.0).0.ceil();
    let x0 = row.center().x - (MARK + ROW_GAP + tw) / 2.0;
    let c = Point::new(x0 + MARK / 2.0, row.center().y);
    if watch {
        ui.c.icon(if paused { Icon::Pause } else { Icon::Timer }, Rect::from_center(c, MARK, MARK), if paused { palette::TEXT_DIM } else { col });
    } else {
        timer_ring(ui, st, c);
    }
    ui.c.text(&text, Rect::new(x0 + MARK + ROW_GAP, row.y, tw + 2.0, row.h), &ts);
}

/// The countdown's OK in the right end of its pill `body` (the app acts on
/// it at mouse-down, as on a notice's inline pill). Returns where the words
/// end.
pub(crate) fn draw_prayer_ok(ui: &mut Ui, body: Rect) -> f32 {
    let r = Rect::new(body.right() - PRAYER_OK_INSET - PRAYER_OK_W, body.center().y - PRAYER_OK_H / 2.0, PRAYER_OK_W, PRAYER_OK_H);
    ui.pill(wid(PRAYER_OK_ID), r, "OK", None, PillStyle::Utility);
    body.right() - PRAYER_OK_ROOM
}

fn draw_hud(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let Some(hud) = st.hud.clone() else { return };
    let cy = body.center().y;
    let icon_r = Rect::new(body.x + 16.0, cy - 10.0, 20.0, 20.0);
    let label_st = TextStyle::body().weight(Weight::Semibold);
    match hud.kind {
        HudKind::Volume { level, muted } => {
            let icon = if muted || level <= 0.001 {
                Icon::VolumeMute
            } else if level < 0.5 {
                Icon::VolumeLow
            } else {
                Icon::Volume
            };
            let value = if muted { "Muted".to_string() } else { format!("{}", (level * 100.0).round() as i32) };
            level_row(ui, st, body, icon, "Volume", if muted { 0.0 } else { level }, &value);
        }
        HudKind::Output { name, headphones } => {
            ui.c.icon(if headphones { Icon::Headphones } else { Icon::Volume }, icon_r, palette::TEXT);
            ui.c.text(&name, Rect::new(body.x + 46.0, body.y, body.w - 46.0 - HUD_PAD, body.h), &label_st);
        }
        HudKind::Camera { on, app } => {
            let color = if on { palette::GREEN } else { palette::TEXT_DIM };
            ui.c.icon(Icon::Camera, icon_r, color);
            let label = if on { "Camera on" } else { "Camera off" };
            let lw = ui.c.measure(label, &label_st, 200.0).0;
            ui.c.text(label, Rect::new(body.x + 46.0, body.y, lw + 2.0, body.h), &label_st.color(if on { palette::GREEN } else { palette::TEXT }));
            if !app.is_empty() {
                let x = body.x + 46.0 + lw + 10.0;
                ui.c.text(&app, Rect::new(x, body.y, (body.right() - HUD_PAD - x).max(0.0), body.h), &TextStyle::body().color(palette::TEXT_DIM).right());
            }
        }
        HudKind::Mic { muted } => {
            let color = if muted { palette::RED } else { palette::TEXT };
            ui.c.icon(Icon::Mic, icon_r, color);
            if muted {
                ui.c.line(Point::new(icon_r.x + 2.0, icon_r.y + 2.0), Point::new(icon_r.right() - 2.0, icon_r.bottom() - 2.0), color, 1.8);
            }
            ui.c.text("Microphone", Rect::new(body.x + 46.0, body.y, 140.0, body.h), &label_st);
            let (word, wc) = if muted { ("Muted", palette::RED) } else { ("On", st.accent) };
            ui.c.text(word, Rect::new(body.right() - HUD_PAD - 56.0, body.y, 56.0, body.h), &label_st.color(wc).right());
        }
        HudKind::NoMic => {
            ui.c.icon(Icon::Mic, icon_r, palette::TEXT_DIM);
            ui.c.text("Microphone", Rect::new(body.x + 46.0, body.y, 140.0, body.h), &label_st);
            ui.c.text("Not found", Rect::new(body.right() - HUD_PAD - 80.0, body.y, 80.0, body.h), &label_st.color(palette::TEXT_DIM).right());
        }
        HudKind::TextCopied { preview } => {
            ui.c.icon(Icon::Clipboard, icon_r, palette::TEXT);
            let x = body.x + 46.0;
            let label = "Text copied";
            let lw = ui.c.measure(label, &label_st, 200.0).0;
            ui.c.text(label, Rect::new(x, body.y, lw + 2.0, body.h), &label_st);
            let px = x + lw + 12.0;
            ui.c.text(&preview, Rect::new(px, body.y, (body.right() - HUD_PAD - px).max(0.0), body.h), &TextStyle::body().color(palette::TEXT_DIM).right());
        }
        HudKind::ColourCopied { rgb: [r, g, b], value } => {
            // The hairline keeps a black swatch visible on the black island.
            let c = Point::new(icon_r.center().x, cy);
            ui.c.fill_circle(c, 10.0, Color::white(0.35));
            ui.c.fill_circle(c, 9.0, Color::hex(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)));
            ui.c.text("Colour copied", Rect::new(body.x + 46.0, body.y, 120.0, body.h), &label_st);
            let x = body.x + 46.0 + 120.0;
            ui.c.text(&value, Rect::new(x, body.y, (body.right() - HUD_PAD - x).max(0.0), body.h), &label_st.tabular().color(palette::TEXT_DIM).right());
        }
        HudKind::SnipNote { note } => {
            ui.c.icon(Icon::Clipboard, icon_r, palette::TEXT_DIM);
            ui.c.text(note, Rect::new(body.x + 46.0, body.y, (body.w - 46.0 - HUD_PAD).max(0.0), body.h), &label_st);
        }
        HudKind::Lock { key, on } => {
            ui.c.icon(Icon::Keyboard, icon_r, palette::TEXT);
            ui.c.text(key, Rect::new(body.x + 46.0, body.y, 140.0, body.h), &label_st);
            let (word, color) = if on { ("On", st.accent) } else { ("Off", palette::TEXT_DIM) };
            ui.c.text(word, Rect::new(body.right() - HUD_PAD - 48.0, body.y, 48.0, body.h), &label_st.color(color).right());
        }
        HudKind::Language { name } => {
            ui.c.icon(Icon::Keyboard, icon_r, palette::TEXT);
            ui.c.text(&name, Rect::new(body.x + 46.0, body.y, body.w - 46.0 - HUD_PAD, body.h), &label_st);
        }
        HudKind::Brightness { percent } => {
            level_row(ui, st, body, Icon::Sun, "Brightness", percent as f32 / 100.0, &percent.to_string());
        }
        HudKind::Charging { percent, plugged } => {
            let (icon, color, label) = if plugged { (Icon::Bolt, palette::GREEN, "Charging") } else { (Icon::Battery, palette::TEXT, "On battery") };
            ui.c.icon(icon, icon_r, color);
            ui.c.text(label, Rect::new(body.x + 46.0, body.y, 140.0, body.h), &label_st);
            battery_badge(ui, body.right() - HUD_PAD, cy, percent, color);
        }
        HudKind::LowBattery { percent } => {
            ui.c.icon(Icon::Battery, icon_r, palette::RED);
            ui.c.text("Low battery", Rect::new(body.x + 46.0, body.y, 140.0, body.h), &label_st);
            battery_badge(ui, body.right() - HUD_PAD, cy, percent, palette::RED);
        }
        HudKind::Bluetooth { name, connected, battery, audio } => {
            let c = Point::new(body.x + 30.0, cy);
            ui.c.fill_circle(c, 15.0, if connected { palette::BLUE } else { Color::white(0.16) });
            let glyph = if connected { palette::ON_ACCENT } else { palette::TEXT };
            ui.c.icon(if audio { Icon::Headphones } else { Icon::Bluetooth }, Rect::from_center(c, 17.0, 17.0), glyph);
            let text_x = body.x + 54.0;
            let text_right = match battery {
                Some(b) => battery_badge(ui, body.right() - HUD_PAD, cy, b, if b <= 20 { palette::RED } else { palette::GREEN }) - 12.0,
                None => body.right() - HUD_PAD,
            };
            let tw = text_right - text_x;
            ui.c.text(&name, Rect::new(text_x, cy - 17.0, tw, 18.0), &label_st);
            ui.c.text(
                if connected { "Connected" } else { "Disconnected" },
                Rect::new(text_x, cy + 1.0, tw, 16.0),
                &TextStyle::footnote().color(palette::TEXT_DIM),
            );
        }
    }
}

/// One frame of a level bar gliding from `cur` to `target`: where it is now,
/// and whether it is still on its way. Edge light's ring follows the same
/// glide (`edge::target`).
pub(crate) fn level_glide(cur: f32, target: f32) -> (f32, bool) {
    if (cur - target).abs() > 0.002 {
        (cur + (target - cur) * 0.32, true)
    } else {
        (target, false)
    }
}

/// A level pop-up's row, as Poni lays it out: the glyph and its name on the
/// left (dim), a short bar on the right that glides to the new level, and
/// the value at the end.
fn level_row(ui: &mut Ui, st: &mut AppState, body: Rect, icon: Icon, name: &str, target: f32, value: &str) {
    const BAR_W: f32 = 128.0;
    const VALUE_W: f32 = 44.0;
    let cy = body.center().y;
    ui.c.icon(icon, Rect::new(body.x + HUD_PAD, cy - 9.0, 18.0, 18.0), palette::TEXT_DIM);
    let value_r = Rect::new(body.right() - HUD_PAD - VALUE_W, body.y, VALUE_W, body.h);
    let bar = Rect::new(value_r.x - 10.0 - BAR_W, cy - 3.0, BAR_W, 6.0);
    let name_x = body.x + HUD_PAD + 28.0;
    ui.c.text(name, Rect::new(name_x, body.y, (bar.x - 12.0 - name_x).max(0.0), body.h), &TextStyle::body().weight(Weight::Medium).color(palette::TEXT_DIM));
    // The bar glides to new levels; the number is exact at once.
    let (shown, gliding) = level_glide(st.ui.hud_level, target);
    if gliding {
        ui.request_anim();
    }
    st.ui.hud_level = shown;
    ui.c.fill_rrect(bar, 3.0, palette::TRACK);
    if shown > 0.0 {
        // Classic fills the level in white; a look with its own accent in it.
        let fill = match ui.c.look().accent {
            Some(a) => a,
            None => Color::white(0.95),
        };
        ui.c.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * shown).max(6.0), bar.h), 3.0, fill);
    }
    ui.c.text(value, value_r, &TextStyle::body().weight(Weight::Semibold).tabular().right());
}

/// A small drawn battery and the percentage, right-aligned to `right` and
/// centred on `cy`. Returns the badge's left edge.
fn battery_badge(ui: &mut Ui, right: f32, cy: f32, percent: u8, color: Color) -> f32 {
    let ts = TextStyle::body().weight(Weight::Semibold).tabular();
    let label = format!("{percent}%");
    let (tw, _) = ui.c.measure(&label, &ts, 100.0);
    let tx = right - tw;
    ui.c.text(&label, Rect::new(tx, cy - 10.0, tw + 2.0, 20.0), &ts);
    // 20x10 outline, a 1.5x4 nub on the right, 6 DIPs before the number.
    let x = snap(ui, tx - 6.0 - 1.5 - 20.0);
    let y = snap(ui, cy - 5.0);
    ui.c.stroke_rrect(Rect::new(x, y, 20.0, 10.0), 3.0, palette::TEXT_DIM, 1.3);
    ui.c.fill_rrect(Rect::new(x + 20.0, y + 3.0, 1.5, 4.0), 0.75, palette::TEXT_DIM);
    let p = (percent as f32 / 100.0).clamp(0.0, 1.0);
    if p > 0.0 {
        ui.c.fill_rrect(Rect::new(x + 2.0, y + 2.0, (16.0 * p).max(3.0), 6.0), 1.5, color);
    }
    x
}

/// The inline action already happened: the pill shows a check until the
/// notice leaves (the app gives it 0.6 s more).
fn inline_done(st: &AppState, a: InlineAction) -> bool {
    match a {
        InlineAction::StartFocus => st.pomodoro.is_active(),
        // Oyenza: the sum is in place once Show took it.
        InlineAction::ShowAmount => st.notice.as_ref().is_some_and(|n| n.reveal.is_none()),
        InlineAction::StopAdzan => !st.prayer.adzan,
        // Done once clicked: the app puts the check in the notice's icon.
        // Hide and Open take the notice away at once.
        InlineAction::Hide | InlineAction::Open => false,
        // Done once clicked, as Start: the notice's icon turns into a check.
        InlineAction::TaskDone(_) | InlineAction::Snooze | InlineAction::StopAlarm => st.notice.as_ref().is_some_and(|n| n.icon == Icon::Check),
    }
}

/// Another app's notification arrives as a card under what the island
/// shows at rest (the song, a timer, a prayer's countdown, a download, the
/// clock), which keeps going above it; with nothing showing at rest (the
/// Hidden and Minimal looks) the card is the island. The app's logo, its
/// name and "now", who it's from in bold and the message under it, and the
/// Show or Open pill. The app's own notices (Focus, prayer times…) keep
/// their one-row look.
pub fn notice_card(st: &AppState) -> bool {
    st.notice.as_ref().is_some_and(|n| card_app(n).is_some())
}

/// The app a notice is a card for: another app's notification (it opens
/// that app).
fn card_app(n: &Notice) -> Option<&str> {
    match &n.action {
        Some(crate::state::NoticeAction::OpenApp(id, _)) => Some(id.as_str()),
        _ => None,
    }
}

/// The card: as wide as what rests above it, and at least this; this tall,
/// with this much room around it inside the island.
const CARD_MIN_W: f32 = 380.0;
const CARD_MAX_W: f32 = 560.0;
const CARD_H: f32 = 64.0;
const CARD_INSET: f32 = 8.0;
const CARD_R: f32 = 14.0;
const CARD_LOGO: f32 = 40.0;

/// What rests above the card, and how tall it is (None: nothing shows at rest).
fn card_top(st: &AppState) -> Option<(Mode, Geom)> {
    // A prayer countdown gives its row to the card for as long as it shows,
    // and comes back after it.
    // The timer's row under a song that sings gives way the same way.
    let rest = match resting_mode(st) {
        Mode::Activity(Activity::Prayer | Activity::LyricsTimer) => above_a_row(st).map_or(Mode::Idle, Mode::Activity),
        r => r,
    };
    let empty = rest == Mode::Idle && matches!(crate::idle_row::style(st), IdleStyle::Hidden | IdleStyle::Minimal);
    (!empty).then(|| (rest, base_geom(&rest, st)))
}

/// The prayer countdown's row: as tall as its own pill.
const PRAYER_ROW_H: f32 = 32.0;

/// What runs above a prayer countdown's row (music, the timer, a meeting
/// being recorded), and how big it is on its own; None when nothing else
/// runs (the countdown is a pill of its own). A song that sings is there
/// alone, without the timer. The same in every theme: the Pill and Diorama
/// ones draw the top and the row their own way.
fn prayer_top(st: &AppState) -> Option<(Mode, Geom)> {
    let top = Mode::Activity(above_a_row(st)?);
    Some((top, base_geom(&top, st)))
}

/// The prayer countdown is a row under what else runs (`prayer_top`).
pub fn prayer_stacked(st: &AppState) -> bool {
    prayer_top(st).is_some()
}

/// What else runs, then the countdown's row under it: the moon, the words
/// and OK on a card like a notification's.
fn draw_prayer_stacked(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let Some((top, g)) = prayer_top(st) else { return };
    draw_mode(ui, st, &top, stacked_top(st, body, g.h));
    let row = row_under(body, g.h);
    fill_row(ui, st.settings.theme, row, row.h / 2.0);
    // The Pill and Diorama themes: their own prayer pill as the row.
    if !(crate::pill::on(st.settings.theme) && crate::pill::live::draw(ui, st, Activity::Prayer, row)) {
        draw_activity(ui, st, Activity::Prayer, row);
    }
}

fn card_geom(st: &AppState) -> Geom {
    let top = card_top(st);
    // Music on top keeps its own width, up to the widest it gets: a long sung
    // line isn't clipped by the card under it.
    let max = match top {
        Some((Mode::Activity(Activity::Media), _)) => crate::pill::media::MAX_W,
        _ => CARD_MAX_W,
    };
    let w = top.map_or(CARD_MIN_W, |(_, g)| g.w).clamp(CARD_MIN_W, max);
    let top_h = top.map_or(CARD_INSET, |(_, g)| g.h);
    Geom::new(w, top_h + CARD_H + CARD_INSET, 24.0)
}

/// Is what rests above a notification card moving on its own (the bars)?
fn card_live(st: &AppState) -> bool {
    notice_card(st) && card_top(st).is_some_and(|(m, _)| is_live(&m, st))
}

fn draw_card_notice(ui: &mut Ui, st: &mut AppState, n: &Notice, body: Rect) {
    let top = card_top(st);
    let top_h = top.map_or(CARD_INSET, |(_, g)| g.h);
    if let Some((rest, _)) = top {
        draw_mode(ui, st, &rest, stacked_top(st, body, top_h));
    }
    let card = Rect::new(body.x + CARD_INSET, body.y + top_h, body.w - 2.0 * CARD_INSET, CARD_H);
    // Nearly opaque, whatever the island's own black (Smoke's lets the
    // screen through): the message reads over anything behind it. On black
    // it is a grey, so the look repaints it with the text: light glass gets
    // a light card under its dark ink, not a dark one.
    fill_row(ui, st.settings.theme, card, CARD_R);
    // Who wrote, as their own picture when the toast has one (a round
    // photo, the app's logo then small by its name); else the app's logo,
    // or the notice's own icon on a soft disc until it comes.
    let logo = Rect::new(card.x + 12.0, card.center().y - CARD_LOGO / 2.0, CARD_LOGO, CARD_LOGO);
    let app_logo = card_app(n).and_then(|id| st.notify_logos.get(id)).cloned();
    let photo = st.notice_photo.clone();
    match (&photo, &app_logo) {
        (Some(p), _) => ui.c.image(p, logo, CARD_LOGO / 2.0),
        (None, Some(img)) => ui.c.image(img, logo, 10.0),
        (None, None) => {
            ui.c.fill_rrect(logo, 10.0, n.color.with_alpha(0.22));
            ui.c.icon(n.icon, Rect::from_center(logo.center(), 20.0, 20.0), n.color);
        }
    }
    let inline = n.inline.map(|a| {
        let (label, icon, color) = inline_look(st, n, a);
        let w = ui.pill_width(label, icon.is_some(), true).max(if icon.is_some() { 76.0 } else { 0.0 });
        let r = Rect::new(card.right() - 12.0 - w, card.center().y - PILL_SMALL / 2.0, w, PILL_SMALL);
        (a, label, icon, color, r)
    });
    // Who it's from in bold and the message under it; a notification
    // without a sender (or with who it's from hidden) has the app's name
    // as its title, and then the message is the bold line.
    let (app, bold, dim) = if n.title_dim.is_empty() { (n.title.as_str(), n.subtitle.as_str(), "") } else { (n.title_dim.as_str(), n.title.as_str(), n.subtitle.as_str()) };
    let tx = logo.right() + 12.0;
    let text_right = inline.as_ref().map_or(card.right() - 14.0, |(.., r)| r.x - 12.0);
    let tw = (text_right - tx).max(0.0);
    let small = TextStyle::caption().color(palette::TEXT_DIM);
    let now_w = ui.c.measure("now", &small, 100.0).0.ceil();
    // With the sender's photo, the app's logo goes small before its name.
    let badge = if photo.is_some() { app_logo.as_ref() } else { None };
    let head_x = match badge {
        Some(img) => {
            ui.c.image(img, Rect::new(tx, card.y + 9.5, 12.0, 12.0), 3.0);
            tx + 17.0
        }
        None => tx,
    };
    let head = Rect::new(head_x, card.y + 8.0, (tw - now_w - 8.0 - (head_x - tx)).max(0.0), 15.0);
    ui.c.text(app, head, &small);
    ui.c.text("now", Rect::new(tx + tw - now_w, card.y + 8.0, now_w + 1.0, 15.0), &small);
    let (bold_y, dim_y) = if dim.is_empty() { (card.y + 28.0, 0.0) } else { (card.y + 24.0, card.y + 42.0) };
    ui.c.text(bold, Rect::new(tx, bold_y, tw, 18.0), &TextStyle::body().weight(Weight::Semibold));
    if !dim.is_empty() {
        ui.c.text(dim, Rect::new(tx, dim_y, tw, 16.0), &TextStyle::footnote().color(palette::TEXT_DIM));
    }
    // The card is the notice's button (the app handles it on mouse-down); the
    // inline pill is registered after it so it wins the hit test.
    ui.button(wid("notice"), card);
    if let Some((a, label, icon, color, r)) = inline {
        if inline_done(st, a) {
            ui.c.fill_rrect(r, r.h / 2.0, color.with_alpha(0.20));
            ui.c.icon(Icon::Check, Rect::from_center(r.center(), 14.0, 14.0), color);
        } else {
            let style = if icon.is_some() { PillStyle::Primary(color) } else { PillStyle::Utility };
            ui.pill(wid("notice.act"), r, label, icon, style);
        }
    }
}

fn draw_notice(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let Some(n) = st.notice.clone() else { return };
    if notice_card(st) {
        draw_card_notice(ui, st, &n, body);
        return;
    }
    let cy = body.center().y;
    // Disc and inline pill keep the same 16 DIP inset from the ends.
    let c = Point::new(body.x + 32.0, cy);
    ui.c.fill_circle(c, 16.0, n.color.with_alpha(0.22));
    ui.c.icon(n.icon, Rect::from_center(c, 18.0, 18.0), n.color);

    let inline = n.inline.map(|a| {
        let (label, icon, color) = inline_look(st, &n, a);
        let w = ui.pill_width(label, icon.is_some(), true).max(if icon.is_some() { 76.0 } else { 0.0 });
        let r = Rect::new(body.right() - 16.0 - w, cy - PILL_SMALL / 2.0, w, PILL_SMALL);
        (a, label, icon, color, r)
    });

    // A second pill left of the first (a reminder's Snooze beside Done).
    let also = n.also.zip(inline.as_ref().map(|(.., r)| *r)).map(|(a, first)| {
        let (label, icon, color) = inline_look(st, &n, a);
        let w = ui.pill_width(label, icon.is_some(), true);
        (a, label, icon, color, Rect::new(first.x - 6.0 - w, cy - PILL_SMALL / 2.0, w, PILL_SMALL))
    });

    let tx = c.x + 16.0 + 10.0;
    let text_right = also.as_ref().or(inline.as_ref()).map_or(body.right() - 22.0, |(.., r)| r.x - 12.0);
    let tw = (text_right - tx).max(0.0);
    notice_title(ui, &n, Rect::new(tx, cy - 18.0, tw, 20.0), TextStyle::headline());
    ui.c.text(&n.subtitle, Rect::new(tx, cy + 1.0, tw, 16.0), &TextStyle::footnote().color(palette::TEXT_DIM));

    // The whole notice is a button (handled on mouse-down by the app); the
    // inline pill is registered after it so it wins the hit test.
    ui.button(wid("notice"), body);
    if let Some((a, label, icon, color, r)) = inline {
        if inline_done(st, a) {
            ui.c.fill_rrect(r, r.h / 2.0, color.with_alpha(0.20));
            ui.c.icon(Icon::Check, Rect::from_center(r.center(), 14.0, 14.0), color);
        } else {
            let style = if icon.is_some() { PillStyle::Primary(color) } else { PillStyle::Utility };
            ui.pill(wid("notice.act"), r, label, icon, style);
        }
    }
    if let Some((a, label, icon, _, r)) = also {
        if !inline_done(st, a) {
            ui.pill(wid(NOTICE_ALSO_ID), r, label, icon, PillStyle::Utility);
        }
    }
}

/// The notice's second pill (beside its inline one).
pub const NOTICE_ALSO_ID: &str = "notice.also";

/// An inline action's label, icon and colour. Hide is a plain grey pill
/// beside the notice's own words (no icon, no colour), as in Screen Studio.
pub(crate) fn inline_look(st: &AppState, n: &Notice, a: InlineAction) -> (&'static str, Option<Icon>, Color) {
    match a {
        // Orange for focus; a break starts in its own green.
        InlineAction::StartFocus => ("Start", Some(Icon::Play), phase_color(st.pomodoro.phase)),
        InlineAction::ShowAmount => ("Show", Some(Icon::Eye), n.color),
        InlineAction::StopAdzan | InlineAction::StopAlarm => ("Stop", Some(Icon::Stop), n.color),
        // Another app's notification: open that app.
        InlineAction::Open => ("Open", Some(Icon::Open), n.color),
        InlineAction::Hide => ("Hide", None, palette::TEXT_DIM),
        InlineAction::TaskDone(_) => ("Done", Some(Icon::Check), n.color),
        InlineAction::Snooze => ("10 min", Some(Icon::Clock), palette::TEXT_DIM),
    }
}

/// Space between a notice's title and its dimmer words.
const TITLE_DIM_GAP: f32 = 5.0;

/// A notice's title in `r`, then its dimmer words after it on the line
/// (`title_dim`: the version after "Update available") while they fit.
pub(crate) fn notice_title(ui: &mut Ui, n: &Notice, r: Rect, style: TextStyle) {
    text_with_dim(ui, &n.title, &n.title_dim, r, style);
}

/// `text` in `r`, then `dim` after it on the line in a dimmer colour while
/// it fits (also the Update sheet's title in Settings).
pub(crate) fn text_with_dim(ui: &mut Ui, text: &str, dim: &str, r: Rect, style: TextStyle) {
    if dim.is_empty() {
        ui.c.text(text, r, &style);
        return;
    }
    let w = ui.c.measure(text, &style, r.w.max(1.0)).0.ceil().min(r.w);
    ui.c.text(text, Rect::new(r.x, r.y, w + 1.0, r.h), &style);
    let x = r.x + w + TITLE_DIM_GAP;
    if r.right() > x {
        ui.c.text(dim, Rect::new(x, r.y, r.right() - x, r.h), &style.color(palette::TEXT_DIM));
    }
}

/// How wide [`notice_title`] draws the title and its dimmer words.
pub(crate) fn notice_title_width(ui: &mut Ui, n: &Notice, style: &TextStyle) -> f32 {
    text_with_dim_width(ui, &n.title, &n.title_dim, style)
}

/// How wide [`text_with_dim`] draws `text` and `dim` with room to spare.
pub(crate) fn text_with_dim_width(ui: &mut Ui, text: &str, dim: &str, style: &TextStyle) -> f32 {
    let w = ui.c.measure(text, style, 2000.0).0;
    if dim.is_empty() {
        w
    } else {
        w.ceil() + TITLE_DIM_GAP + ui.c.measure(dim, style, 2000.0).0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{LyricsState, LyricsStatus, MediaSession};

    /// WCAG contrast of white at `alpha` over `bg`.
    fn contrast(alpha: f32, bg: Color) -> f32 {
        let l = crate::aurora::relative_luminance;
        let (a, b) = (l(Color::lerp(bg, Color::white(1.0), alpha)), l(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// A running stopwatch wakes on its seconds, only where it shows; a
    /// paused one, or one behind a countdown, asks for nothing.
    #[test]
    fn the_stopwatch_wakes_only_while_it_shows() {
        let mut st = AppState::new(Settings::default(), Store::default());
        st.now = 100.0;
        let m = Mode::Activity(Activity::Timer);
        st.stopwatch.start(99.75, st.local);
        let wake = next_wake(&m, &st).expect("its next second");
        assert!((wake - 100.755).abs() < 1e-6, "{wake}");
        assert_eq!(next_wake(&Mode::Idle, &st), None);
        st.pomodoro.start(st.now);
        assert_eq!(next_wake(&m, &st), None, "the countdown shows, and the app wakes for it");
        st.pomodoro.reset();
        st.stopwatch.pause(st.now);
        assert_eq!(next_wake(&m, &st), None);
    }

    #[test]
    fn rows_follow_the_ground_and_words_on_them_stay_readable() {
        // On black it is the grey it always was.
        let (black, rim) = row_paint(Theme::Classic, palette::ISLAND);
        assert_eq!((black, rim), (Color::rgba(0.12, 0.12, 0.12, 0.95), false));
        // aurora.rs's covers.
        let covers = [0xFFFFFF, 0xFFFF00, 0x000000, 0x101010, 0xFF0000, 0x00FF00, 0x0000FF, 0xFF00FF, 0x00FFFF].map(Color::hex);
        for cover in covers {
            // The flat themes' shade (`app::music::tinted`, 24 %), Aurora's deepest.
            let flat = Color::lerp(palette::ISLAND, cover, 0.24);
            for (theme, ground) in [(Theme::Classic, flat), (Theme::Smoke, flat), (Theme::Pill, flat), (Theme::Aurora, crate::aurora::deep(crate::aurora::NIGHT, (cover, 1.0)))] {
                let (fill, rim) = row_paint(theme, ground);
                let seen = Color::lerp(ground, Color::rgba(fill.r, fill.g, fill.b, 1.0), fill.a);
                assert!(contrast(1.0, seen) >= 6.0 && contrast(0.62, seen) >= 3.6, "{theme:?} {cover:?}: {} {}", contrast(1.0, seen), contrast(0.62, seen));
                // Lighter than the ground, or, where it may hardly be, rimmed.
                assert!(crate::aurora::relative_luminance(seen) >= crate::aurora::relative_luminance(ground), "{theme:?} {cover:?}");
                assert!(rim || contrast_of(seen, ground) >= 1.15, "{theme:?} {cover:?}: {}", contrast_of(seen, ground));
            }
        }
    }

    fn contrast_of(a: Color, b: Color) -> f32 {
        let l = crate::aurora::relative_luminance;
        (l(a).max(l(b)) + 0.05) / (l(a).min(l(b)) + 0.05)
    }
    use poni_core::lrc::parse_lrc;
    use poni_core::settings::Settings;
    use poni_core::store::Store;
    use poni_core::timeline::Timeline;

    /// Music playing 12 s into a song, with these lyrics found for it.
    fn playing(lrc: Option<&str>) -> AppState {
        let mut st = AppState::new(Settings::default(), Store::default());
        // The one-row music pill (two rows is `smoke`'s layout, tested there).
        st.settings.music_two_rows = false;
        let key = MediaSession::make_track_key("Paper Boats", "The Lanterns", "");
        st.media = Some(MediaSession {
            app_id: "Spotify.exe".into(),
            app_name: "Spotify".into(),
            title: "Paper Boats".into(),
            artist: "The Lanterns".into(),
            album: String::new(),
            art: None,
            art_color: None,
            timeline: Timeline::new(12.0, 200.0, 0.0, true),
            can_prev: true,
            can_next: true,
            can_play_pause: true,
            can_seek: true,
            track_key: key.clone(),
        });
        if let Some(l) = lrc {
            st.lyrics = LyricsState { track_key: key, status: LyricsStatus::Found, lyrics: Some(parse_lrc(l)), source: "Sample".into(), ..Default::default() };
        }
        st
    }

    #[test]
    fn an_open_page_takes_the_colours_of_the_closed_island_behind_it() {
        let page = Mode::Expanded(PageKind::Tasks);
        let same = |st: &AppState| {
            assert_eq!(cover_colour(&page, st), cover_colour(&resting_mode(st), st));
            let closed = song_colours(&resting_mode(st), st);
            assert_eq!(song_colours(&page, st), closed);
            closed
        };
        let mut st = playing(None);
        let cover = Color::hex(0xD85A30);
        st.media.as_mut().unwrap().art_color = Some(cover);
        assert!(same(&st));
        assert_eq!(cover_colour(&page, &st), Some(cover));
        // Cover's colour off: none, open or closed (the ring still follows).
        st.settings.cover_tint = false;
        assert!(same(&st));
        assert_eq!(cover_colour(&page, &st), None);
        st.settings.cover_tint = true;
        for theme in [Theme::Glass, Theme::Diorama, Theme::EdgeLight] {
            st.settings.theme = theme;
            assert_eq!(cover_colour(&page, &st), None, "{theme:?}");
        }
        st.settings.theme = Theme::Aurora;
        // Paused: still the song's while it lingers, not after.
        st.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, false);
        st.settings.paused_linger_s = Some(5);
        st.media_paused_at = Some(st.now);
        assert!(same(&st));
        st.now += 6.0;
        assert!(!same(&st));
        st.media = None;
        assert!(!same(&st));
    }

    #[test]
    fn the_bars_rest_on_battery_saver() {
        let mut st = playing(None);
        assert!(is_live(&Mode::Activity(Activity::Media), &st));
        st.power.saver = true;
        assert!(!is_live(&Mode::Activity(Activity::Media), &st), "no frames for bars that stand still");
        st.power.saver = false;
        assert!(is_live(&Mode::Activity(Activity::Media), &st));
    }

    #[test]
    fn karaoke_asks_for_no_frames_or_wakes_of_its_own() {
        use poni_core::settings::Theme;
        let lrc = "[00:10.00]Paper lanterns on the line\n[00:30.00]Count the windows one by one\n";
        let modes = [Mode::Activity(Activity::Media), Mode::Activity(Activity::MediaTimer), Mode::Activity(Activity::LyricsTimer), Mode::Idle];
        // Playing, paused and on battery saver, in the themes with their own music island.
        for theme in [Theme::Classic, Theme::Pill, Theme::Diorama, Theme::EdgeLight] {
            for (playing_now, saver) in [(true, false), (false, false), (true, true)] {
                let mut st = playing(Some(lrc));
                st.settings.theme = theme;
                st.power.saver = saver;
                if !playing_now {
                    st.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, false);
                    st.media_paused_at = Some(0.0);
                }
                st.now = 0.1;
                let pacing = |st: &mut AppState, on: bool| {
                    st.settings.lyrics_karaoke = on;
                    modes.map(|m| (is_live(&m, st), next_wake(&m, st)))
                };
                assert_eq!(pacing(&mut st, true), pacing(&mut st, false), "{theme:?}, playing {playing_now}, saver {saver}");
                // Where the line fills, the bars' frames are running already.
                st.settings.lyrics_karaoke = true;
                if playing_now && crate::pill::lyric::fill_colour(&st, false).is_some() {
                    assert!(is_live(&modes[0], &st), "{theme:?}");
                }
                // Battery saver: no fill at all.
                assert_eq!(crate::pill::lyric::fill_colour(&st, false).is_some(), !saver);
            }
        }
    }

    #[test]
    fn music_with_the_timer_draws_no_frames_but_wakes_for_a_peek() {
        let mut st = playing(None);
        let m = Mode::Activity(Activity::MediaTimer);
        assert!(!is_live(&m, &st), "nothing moves on it but the seconds");
        st.ui.peek_until = st.now + 3.0;
        assert_eq!(next_wake(&m, &st), Some(st.now + 3.0));
    }

    const LINES: &str = "[00:10.00]Paper lanterns on the line\n[00:14.00]Count the windows\n[00:18.00]\n[00:40.00]One by one\n";

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Song {
        Sings,
        NoLyrics,
        Off,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Clock {
        Free,
        Focus,
        Watch,
        Paused,
        Off,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Comes {
        Nothing,
        Prayer,
        Iqomah,
        PopUp,
        Card,
        Alarm,
    }

    /// The closed island's top and the row under it, as they are drawn.
    fn stack(st: &AppState) -> (Option<Activity>, &'static str) {
        let m = collapsed_mode(st);
        let row = match m {
            Mode::Notice if notice_card(st) => "card",
            Mode::Notice if popup_top(&m, st).is_some() => "alarm",
            Mode::Hud(_) if popup_top(&m, st).is_some() => "pop-up",
            Mode::Activity(Activity::Prayer) if prayer_stacked(st) => "prayer",
            Mode::Activity(Activity::LyricsTimer) => "timer",
            _ => "",
        };
        (top_activity(&m, st), row)
    }

    fn arrange(song: Song, clock: Clock, comes: Comes) -> AppState {
        let mut st = match comes {
            // Eight minutes before Ashar, or a minute after it.
            Comes::Prayer => before_ashar(8 * 60).0,
            Comes::Iqomah => before_ashar(-60).0,
            _ => playing(None),
        };
        let lyrics = playing(Some(LINES)).lyrics;
        match song {
            Song::Sings => st.lyrics = lyrics,
            Song::NoLyrics => st.lyrics = LyricsState::default(),
            Song::Off => st.media = None,
        }
        match clock {
            Clock::Free => st.pomodoro.start_timer(st.now, 5),
            Clock::Focus => st.pomodoro.start(st.now),
            Clock::Watch => st.stopwatch.start(st.now, st.local),
            Clock::Paused => {
                st.pomodoro.start(st.now);
                st.pomodoro.pause(st.now + 1.0);
            }
            Clock::Off => {}
        }
        match comes {
            Comes::PopUp => st.hud = Some(crate::state::Hud { kind: HudKind::Volume { level: 0.5, muted: false }, until: st.now + 2.0 }),
            Comes::Card => st.notify(Icon::Bell, palette::GREEN, "Budi", "Halo", 5.0, Some(crate::state::NoticeAction::OpenApp("Chat".into(), 1))),
            Comes::Alarm => {
                st.notify(Icon::Timer, palette::ORANGE, "Timer done", "5 min", 60.0, None);
                st.set_notice_inline(InlineAction::StopAlarm);
            }
            _ => {}
        }
        st
    }

    /// Every song, clock and arrival together: never more than two rows, and
    /// a song that sings is the top of them.
    #[test]
    fn the_top_and_the_one_row_under_it() {
        for song in [Song::Sings, Song::NoLyrics, Song::Off] {
            for clock in [Clock::Free, Clock::Focus, Clock::Watch, Clock::Paused, Clock::Off] {
                for comes in [Comes::Nothing, Comes::Prayer, Comes::Iqomah, Comes::PopUp, Comes::Card, Comes::Alarm] {
                    let st = arrange(song, clock, comes);
                    let timed = clock != Clock::Off;
                    let running = match (song, timed) {
                        (Song::Off, true) => Some(Activity::Timer),
                        (Song::Off, false) => None,
                        // Only a song that sings gets the top with a timer.
                        (Song::Sings, _) => Some(Activity::Media),
                        (Song::NoLyrics, true) => Some(Activity::MediaTimer),
                        (Song::NoLyrics, false) => Some(Activity::Media),
                    };
                    let row = match comes {
                        Comes::Nothing if song == Song::Sings && timed => "timer",
                        Comes::Nothing => "",
                        // Alone, the card still sits under the resting clock.
                        Comes::Card => "card",
                        _ if running.is_none() => "",
                        Comes::Prayer | Comes::Iqomah => "prayer",
                        Comes::PopUp => "pop-up",
                        Comes::Alarm => "alarm",
                    };
                    // With nothing running, the countdown is its own pill.
                    let top = match comes {
                        Comes::Prayer | Comes::Iqomah => running.or(Some(Activity::Prayer)),
                        _ => running,
                    };
                    assert_eq!(stack(&st), (top, row), "{song:?} {clock:?} {comes:?}");
                    // As tall as its top and that one row, never a third.
                    let m = collapsed_mode(&st);
                    if !row.is_empty() && row != "card" {
                        let one = top.map(|a| geom(&Mode::Activity(a), &st).h).expect("a top");
                        let under = if matches!(m, Mode::Hud(_) | Mode::Notice) { base_geom(&m, &st).h } else { PRAYER_ROW_H };
                        assert_eq!(geom(&m, &st).h, one + under + CARD_INSET, "{song:?} {clock:?} {comes:?}");
                    }
                }
            }
        }
    }

    /// The timer's row takes nothing from the island above it: the same top
    /// and height through the intro, a line, a break and a pause, in every
    /// theme.
    #[test]
    fn a_song_s_stack_holds_through_its_intro_breaks_and_pauses() {
        for theme in [Theme::Classic, Theme::Smoke, Theme::Glass, Theme::Aurora, Theme::Pill, Theme::EdgeLight, Theme::Diorama] {
            let mut st = arrange(Song::Sings, Clock::Focus, Comes::Nothing);
            st.settings.theme = theme;
            let song = Mode::Activity(Activity::Media);
            let mut first = None;
            // The intro, a line, the break after 18 s; playing, then paused.
            for (pos, on) in [(2.0, true), (12.0, true), (25.0, true), (41.0, true), (25.0, false), (12.0, false)] {
                st.media.as_mut().unwrap().timeline = Timeline::new(pos, 200.0, 0.0, on);
                st.media_paused_at = (!on).then_some(st.now);
                let m = collapsed_mode(&st);
                assert_eq!(m, Mode::Activity(Activity::LyricsTimer), "{theme:?} at {pos}, playing {on}");
                let (g, top) = (geom(&m, &st), geom(&song, &st));
                assert_eq!((g.w, g.h), (top.w, top.h + PRAYER_ROW_H + CARD_INSET), "{theme:?} at {pos}");
                assert_eq!(g.h, *first.get_or_insert(g.h), "{theme:?} at {pos}, playing {on}");
                assert!(song_shows(&m, &st));
            }
        }
    }

    /// The song above the row draws and wakes as it does alone; the
    /// stopwatch's seconds wake the island too.
    #[test]
    fn the_row_under_a_song_adds_no_frames_of_its_own() {
        let m = Mode::Activity(Activity::LyricsTimer);
        let song = Mode::Activity(Activity::Media);
        let mut st = arrange(Song::Sings, Clock::Focus, Comes::Nothing);
        for (on, saver) in [(true, false), (true, true), (false, false)] {
            st.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, on);
            st.media_paused_at = (!on).then_some(st.now);
            st.power.saver = saver;
            assert_eq!(is_live(&m, &st), on && !saver);
            assert_eq!(next_wake(&m, &st), next_wake(&song, &st), "the app wakes for the countdown's second itself");
        }
        // Paused song, running stopwatch: its next second.
        st.pomodoro.reset();
        st.now = 100.0;
        st.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, false);
        st.media_paused_at = Some(st.now);
        st.stopwatch.start(99.75, st.local);
        assert_eq!(collapsed_mode(&st), m);
        let wake = next_wake(&m, &st).expect("its next second");
        assert!((wake - 100.755).abs() < 1e-6, "{wake}");
        assert_eq!(time_slot("1:02:59"), "0:00:00");
    }

    #[test]
    fn the_countdown_widens_only_for_the_longest_words() {
        use poni_core::prayer::Prayer;
        let pill = Mode::Activity(Activity::Prayer);
        let (mut st, times) = before_ashar(8 * 60);
        st.media = None;
        assert_eq!(geom(&pill, &st).w, PRAYER_W, "Ashar");
        st.prayer.clock_shift = times.maghrib - 9 * 60 - st.unix;
        assert_eq!(prayer_countdown(&st).map(|p| p.0), Some(Prayer::Maghrib));
        assert_eq!(geom(&pill, &st).w, PRAYER_W + PRAYER_LONG_EXTRA);
    }

    #[test]
    fn a_site_s_notification_sound_is_not_music() {
        let mut st = playing(None);
        assert_eq!(current_activity(&st), Some(Activity::Media));
        let m = st.media.as_mut().unwrap();
        m.title = "web.whatsapp.com".into();
        m.artist.clear();
        assert_eq!(current_activity(&st), None, "a site's name and no artist");
        let mut st = playing(None);
        st.media.as_mut().unwrap().timeline = Timeline::new(0.5, 3.0, 0.0, true);
        // A 3 s track with its artist (an intro) is music; with none, a sound.
        assert_eq!(current_activity(&st), Some(Activity::Media), "a short track by its artist");
        st.media.as_mut().unwrap().artist.clear();
        assert_eq!(current_activity(&st), None, "a 3 s sound");
    }

    #[test]
    fn music_sings_its_line_in_every_theme_while_the_song_has_synced_lyrics() {
        let media = Mode::Activity(Activity::Media);
        // No lyrics: Classic's compact pill, art and bars.
        assert_eq!(geom(&media, &playing(None)).w, MEDIA_W);
        // Synced lyrics: as wide as its words (what `pill::media` measured).
        let sung = playing(Some("[00:10.00]Paper lanterns on the line\n[00:14.00]Count the windows\n"));
        assert!(crate::pill::lyric::sings(&sung));
        assert_eq!(geom(&media, &sung).w, crate::pill::media::fit_w());
        // Lyrics switched off, or words without timings: compact again.
        let mut off = playing(Some("[00:10.00]Paper lanterns on the line\n"));
        off.settings.lyrics = false;
        assert_eq!(geom(&media, &off).w, MEDIA_W);
        assert_eq!(geom(&media, &playing(Some("plain words\nno stamps\n"))).w, MEDIA_W);
        // Paused, a singing pill keeps its size (the title shows after a while).
        let mut paused = sung;
        paused.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, false);
        assert!(crate::pill::lyric::sings(&paused));
    }

    #[test]
    fn a_browser_s_media_and_a_song_without_lyrics_keep_the_island_compact() {
        let media = Mode::Activity(Activity::Media);
        let lrc = "[00:10.00]Paper lanterns on the line\n[00:14.00]Count the windows\n";
        // A browser's tab with lyrics found, Lyrics from browsers off: no
        // line on the closed island.
        let mut tab = playing(Some(lrc));
        tab.media.as_mut().unwrap().app_id = "Brave".into();
        tab.settings.lyrics_browser = false;
        assert!(!crate::pill::lyric::sings(&tab), "a browser never sings closed");
        assert_eq!(geom(&media, &tab).w, MEDIA_W);
        // Two rows: a song without lyrics (or a browser's) is one row, only as
        // wide as the art, the time and the bars, far narrower than a line.
        for mut st in [playing(None), tab] {
            st.settings.music_two_rows = true;
            // Set to show the title only when a new track starts (the user's choice).
            st.settings.song_title_stays = false;
            st.ui.peek_until = f64::NEG_INFINITY;
            let g = geom(&media, &st);
            assert!(g.w <= 160.0 && g.h == 34.0, "{} x {}", g.w, g.h);
        }
        // A browser's stays compact even set to show a song's title all along.
        let mut tab = playing(Some(lrc));
        tab.media.as_mut().unwrap().app_id = "Brave".into();
        tab.settings.lyrics_browser = false;
        tab.settings.music_two_rows = true;
        tab.settings.song_title_stays = true;
        tab.ui.peek_until = f64::NEG_INFINITY;
        assert_eq!(geom(&media, &tab).h, 34.0, "one row for a browser");
        // An app's song that sings still gets its two rows.
        let mut sung = playing(Some(lrc));
        sung.settings.music_two_rows = true;
        assert!(crate::pill::lyric::sings(&sung));
        assert!(geom(&media, &sung).h >= 48.0);
    }

    #[test]
    fn a_browser_s_synced_song_sings_like_any_player_s() {
        let media = Mode::Activity(Activity::Media);
        let lrc = "[00:10.00]Paper lanterns on the line\n[00:14.00]Count the windows\n";
        for two_rows in [false, true] {
            let mut app = playing(Some(lrc));
            app.settings.music_two_rows = two_rows;
            let mut tab = playing(Some(lrc));
            tab.settings.music_two_rows = two_rows;
            tab.media.as_mut().unwrap().app_id = "Brave".into();
            assert!(tab.settings.lyrics_browser && crate::pill::lyric::sings(&tab));
            let (a, b) = (geom(&media, &app), geom(&media, &tab));
            assert_eq!((a.w, a.h), (b.w, b.h), "two rows: {two_rows}");
            // Paused, it keeps its size, as a player's does.
            tab.media.as_mut().unwrap().timeline = Timeline::new(12.0, 200.0, 0.0, false);
            assert!(crate::pill::lyric::sings(&tab));
        }
        // A browser's clip under a minute stays compact; a player's sings.
        let clip = |app: &str| {
            let mut st = playing(Some(lrc));
            let m = st.media.as_mut().unwrap();
            m.app_id = app.into();
            m.timeline = Timeline::new(12.0, 30.0, 0.0, true);
            st
        };
        assert!(!crate::pill::lyric::sings(&clip("Brave")));
        assert_eq!(geom(&media, &clip("Brave")).w, MEDIA_W);
        assert!(crate::pill::lyric::sings(&clip("Spotify.exe")));
        // Without synced lyrics it stays compact, title only at a new song.
        let mut plain = playing(Some("plain words\nno stamps\n"));
        plain.media.as_mut().unwrap().app_id = "Brave".into();
        plain.settings.song_title_stays = true;
        plain.ui.peek_until = f64::NEG_INFINITY;
        assert!(!crate::pill::lyric::sings(&plain) && !crate::pill::media::shows_song(&plain));
    }

    #[test]
    fn music_with_readings_is_two_rows_tall_in_every_theme() {
        use poni_core::romanize::Ruby;
        use poni_core::settings::Theme;
        let media = Mode::Activity(Activity::Media);
        let mut st = playing(Some("[00:10.00]紙の舟よ\n[00:14.00]Paper boats\n"));
        assert_eq!(geom(&media, &st).h, 32.0, "no readings: one row");
        st.lyrics.ruby = vec![vec![Ruby { text: "紙の舟よ".into(), roman: "kami no fune yo".into() }], Vec::new()];
        for theme in [Theme::Classic, Theme::Glass, Theme::Pill, Theme::Diorama, Theme::EdgeLight, Theme::Aurora] {
            st.settings.theme = theme;
            assert_eq!(geom(&media, &st).h, crate::pill::media::H_READS, "{theme:?}: the line over its reading");
        }
        // Readings switched off: one row again, as for a song without them.
        st.settings.lyrics_pronunciation = false;
        assert_eq!(geom(&media, &st).h, 32.0);
    }

    /// Prayer times on in Kota Jakarta with a song singing its line, the
    /// prayer clock `secs` before today's Ashar; and today's times there.
    fn before_ashar(secs: i64) -> (AppState, poni_core::prayer::DayTimes) {
        use poni_core::addons::{Status, PRAYER_TIMES};
        let mut st = playing(Some("[00:10.00]Paper lanterns on the line\n[00:14.00]Count the windows\n"));
        st.addons.insert(PRAYER_TIMES.id, Status::Ready);
        let list = poni_core::prayer::PlaceList::parse(
            r#"{"places":[{"id":"jakarta","label":"Kota Jakarta","kind":"kota","prov":"DKI Jakarta","lat":-6.1833,"lng":106.8333,"tz":"Asia/Jakarta"}]}"#,
        )
        .expect("the place");
        st.prayer.place = list.find("jakarta").cloned();
        st.prayer.places = Some(std::sync::Arc::new(list));
        let site = st.prayer_site().expect("its site");
        let times = poni_core::prayer::day_times(&site, site.local_day(st.unix)).expect("today's times");
        st.prayer.clock_shift = times.ashar - secs - st.unix;
        (st, times)
    }

    #[test]
    fn ok_on_the_prayer_countdown_gives_the_island_back_until_that_prayer() {
        use poni_core::prayer::Prayer;
        let (mut st, times) = before_ashar(8 * 60);
        // The countdown comes before the song...
        assert_eq!(prayer_countdown(&st), Some((Prayer::Ashar, 8)));
        assert_eq!(collapsed_mode(&st), Mode::Activity(Activity::Prayer));
        // ...until OK: the song and its line again, until Ashar.
        assert_eq!(st.prayer_countdown_ok().map(|m| (m.prayer, m.at)), Some((Prayer::Ashar, times.ashar)));
        assert_eq!(prayer_countdown(&st), None);
        assert_eq!(collapsed_mode(&st), Mode::Activity(Activity::Media));
        st.prayer.clock_shift += 7 * 60;
        assert_eq!(prayer_countdown(&st), None, "a minute before Ashar");
        // Maghrib counts down as ever.
        st.prayer.clock_shift = times.maghrib - 5 * 60 - st.unix;
        assert_eq!(prayer_countdown(&st), Some((Prayer::Maghrib, 5)));
        assert_eq!(collapsed_mode(&st), Mode::Activity(Activity::Prayer));
    }

    #[test]
    fn ok_with_no_countdown_running_puts_nothing_away() {
        let (mut st, _) = before_ashar(30 * 60);
        assert_eq!(prayer_countdown(&st), None);
        assert_eq!(st.prayer_countdown_ok(), None);
        assert_eq!(st.prayer.countdown_ok, None);
        // Ashar's countdown still comes in its time.
        st.prayer.clock_shift += 25 * 60;
        assert_eq!(prayer_countdown(&st).map(|(p, _)| p), Some(poni_core::prayer::Prayer::Ashar));
    }

    #[test]
    fn a_notice_that_stays_waits_under_a_volume_change() {
        let mut st = AppState::new(Settings::default(), Store::default());
        st.notify(Icon::Bell, palette::GREEN, "Update available", "", f64::INFINITY, None);
        assert!(st.notice.as_ref().is_some_and(|n| n.stays()));
        assert_eq!(collapsed_mode(&st), Mode::Notice);
        st.hud = Some(crate::state::Hud { kind: HudKind::Volume { level: 0.5, muted: false }, until: st.now + 2.0 });
        assert_eq!(collapsed_mode(&st), Mode::Hud(HudTag::Volume));
        st.hud = None;
        assert_eq!(collapsed_mode(&st), Mode::Notice, "and back once it's gone");
        // A notice with a time limit still shows over it.
        st.notify(Icon::Bell, palette::GREEN, "Saved", "", 5.0, None);
        st.hud = Some(crate::state::Hud { kind: HudKind::Volume { level: 0.5, muted: false }, until: st.now + 2.0 });
        assert_eq!(collapsed_mode(&st), Mode::Notice);
        // The adzan's lasts as long as its recording: it waits too.
        st.notify(Icon::Moon, palette::GREEN, "Adzan Ashar", "", 200.0, None);
        st.set_notice_inline(InlineAction::StopAdzan);
        assert_eq!(collapsed_mode(&st), Mode::Hud(HudTag::Volume));
        st.hud = None;
        assert_eq!(collapsed_mode(&st), Mode::Notice);
    }

    #[test]
    fn stepped_aside_what_rests_waits_and_what_happens_still_shows() {
        let media = Mode::Activity(Activity::Media);
        let mut idle = AppState::new(Settings::default(), Store::default());
        assert_eq!(collapsed_mode(&idle), Mode::Idle);
        idle.aside = true;
        assert_eq!(collapsed_mode(&idle), Mode::Aside);
        assert_eq!(resting_mode(&idle), Mode::Idle, "where it would rest doesn't change");
        // The strip is the Hidden look's, whatever the idle look.
        assert_eq!(geom(&Mode::Aside, &idle), hidden_strip());
        idle.settings.idle_style = IdleStyle::Hidden;
        assert_eq!(geom(&Mode::Idle, &idle), geom(&Mode::Aside, &idle));

        let mut song = playing(Some("[00:10.00]Paper lanterns on the line\n"));
        song.aside = true;
        assert_eq!(collapsed_mode(&song), Mode::Aside);
        assert_eq!(resting_mode(&song), media);
        // A new song's title drops down for its few seconds, then waits again.
        song.ui.peek_until = song.now + 3.0;
        assert_eq!(collapsed_mode(&song), media);
        song.now += 3.0;
        assert_eq!(collapsed_mode(&song), Mode::Aside);
        // Pop-ups and notices show over the window as before.
        song.hud = Some(crate::state::Hud { kind: HudKind::Volume { level: 0.5, muted: false }, until: song.now + 2.0 });
        assert_eq!(collapsed_mode(&song), Mode::Hud(HudTag::Volume));
        // Nothing moving on the strip: no frames while it waits.
        song.hud = None;
        assert!(!is_live(&Mode::Aside, &song));
        assert!(is_live(&media, &song));
    }

    #[test]
    fn diorama_rests_as_its_picture_and_is_pill_in_everything_else() {
        use poni_core::settings::Theme;
        let state = |theme| {
            let mut st = AppState::new(Settings { theme, ..Settings::default() }, Store::default());
            st.power.has_battery = false;
            st
        };
        let (mut pill, mut diorama) = (state(Theme::Pill), state(Theme::Diorama));
        // Every look but Hidden is the picture, as long as a notch and 38
        // tall where Pill's capsules are 32 and 24: with the time for the
        // clock (and the status bar, which is Pill's), alone for Minimal
        // (and Eyes).
        for (look, w) in [(IdleStyle::Clock, 190.0), (IdleStyle::Status, 190.0), (IdleStyle::Minimal, 190.0), (IdleStyle::Eyes, 190.0)] {
            diorama.settings.idle_style = look;
            let g = geom(&Mode::Idle, &diorama);
            assert_eq!((g.w, g.h, g.r), (w, 38.0, 19.0), "{look:?}");
            assert!(!is_live(&Mode::Idle, &diorama), "{look:?}: nothing moves at rest");
        }
        pill.settings.idle_style = IdleStyle::Minimal;
        assert_eq!(geom(&Mode::Idle, &pill).h, 24.0);
        // No blink to wake for where the eyes are the picture.
        assert_eq!(next_wake(&Mode::Idle, &diorama), None);
        // Hidden stays Pill's, and so does everything live or open.
        pill.settings.idle_style = IdleStyle::Hidden;
        diorama.settings.idle_style = IdleStyle::Hidden;
        assert_eq!(geom(&Mode::Idle, &diorama), geom(&Mode::Idle, &pill));
        for m in [
            Mode::Activity(Activity::Timer),
            Mode::Hud(HudTag::Volume),
            Mode::Notice,
            Mode::Expanded(PageKind::Settings),
            Mode::Aside,
        ] {
            assert_eq!(geom(&m, &diorama), geom(&m, &pill), "{m:?}");
        }
    }
}
