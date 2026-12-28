//! Focus page: a Pomodoro timer, a free timer and a stopwatch, one view
//! at a time, picked in the control on top.
//!
//! Focus and Timer. Left: a large progress ring in the phase colour with the countdown inside
//! (and the wall-clock end time while running). Right: a neutral segmented
//! control to pick the phase while idle (a plain status line while a session
//! runs), Start/Pause/Resume as the page's one primary action plus Reset and
//! Skip, and today's completed sessions with the long-break cycle as dots.
//!
//! The stopwatch is its time, big, over its buttons.
//!
//! The countdown (and the stopwatch) repaint once per second through the app's
//! wake timer; the only continuous animations here are a short ring "rewind"
//! when the phase is reset, skipped or switched, and a segmented control's
//! selection gliding.

use crate::gfx::{ts, TextStyle, Weight};
use crate::icons::Icon;
use crate::state::{AppState, InlineAction, NoticeAction};
use crate::ui::{wid, wid_n, PillStyle, Ui, PILL_GAP, PILL_REGULAR, PILL_SMALL};
use poni_core::datetime::{fmt_clock, fmt_countdown, fmt_duration, LocalDateTime};
use poni_core::geom::{lerp, palette, Color, Point, Rect};
use poni_core::pomodoro::{Phase, PhaseEnded, RunState};
use poni_core::stopwatch::{fmt_minutes, step_timer, timer_len};
use std::cell::Cell;

/// Under the views' control: the ring's height, which every view keeps to,
/// so switching never changes the island's height.
const BODY_H: f32 = 144.0;
const TOP_H: f32 = PILL_SMALL;
const TOP_GAP: f32 = 10.0;
const RING_R: f32 = 54.0;
const RING_W: f32 = 7.0;
/// The neutral track under every progress ring.
const RING_TRACK: Color = Color::white(0.14);
/// Gap between the ring and the controls column.
const COLUMN_GAP: f32 = 30.0;
/// Phase picker / status line, then the buttons, then the stats line.
const CHIP_H: f32 = PILL_SMALL;
const BUTTON_H: f32 = PILL_REGULAR;
const STATS_H: f32 = 16.0;
/// Vertical gap between the rows of the controls column.
const ROW_GAP: f32 = 10.0;
/// The free timer's preset lengths, minutes.
const QUICK_MIN: [u32; 4] = [5, 15, 25, 50];
/// The length fields: their − and + buttons and the number between.
const STEP_D: f32 = 24.0;
const FIELD_W: f32 = 58.0;
const FIELD_GAP: f32 = 14.0;
/// The primary capsule never gets narrower than this (it doesn't resize between Start/Pause/Resume).
const TOGGLE_MIN_W: f32 = 112.0;
/// Segmented control: selection inset inside the track, label padding, name→minutes gap.
const SEG_INSET: f32 = 2.0;
const SEG_PAD: f32 = 12.0;
const SEG_NUM_GAP: f32 = 5.0;
/// Duration of the selection glide in the segmented control.
const SEG_GLIDE_S: f64 = 0.22;
/// Duration of the ring's rewind / colour change after a reset, skip or phase switch.
const RING_TWEEN_S: f64 = 0.45;
/// When the page hasn't been drawn for this long, show the current state without tweening.
const STALE_S: f64 = 1.0;
/// Keep this many days of focus statistics.
const KEEP_STATS_DAYS: i64 = 366;

pub fn phase_color(p: Phase) -> Color {
    match p {
        Phase::Focus => palette::ORANGE,
        Phase::ShortBreak | Phase::LongBreak => palette::GREEN,
        Phase::Timer => palette::BLUE,
    }
}

/// The page's three views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Focus,
    Timer,
    Stopwatch,
}

impl View {
    const ALL: [View; 3] = [View::Focus, View::Timer, View::Stopwatch];

    fn label(self) -> &'static str {
        match self {
            View::Focus => "Focus",
            View::Timer => "Timer",
            View::Stopwatch => "Stopwatch",
        }
    }

    /// As data.json keeps it.
    fn key(self) -> &'static str {
        match self {
            View::Focus => "focus",
            View::Timer => "timer",
            View::Stopwatch => "stopwatch",
        }
    }

    fn from_key(k: &str) -> Self {
        Self::ALL.into_iter().find(|v| v.key() == k).unwrap_or_default()
    }
}

/// The view shown: the one picked while the page is open, else the one the
/// page opens on.
pub fn view(st: &AppState) -> View {
    st.ui.focus_view.unwrap_or_else(|| opening_view(st))
}

/// The view last picked, unless something runs and that isn't it.
fn opening_view(st: &AppState) -> View {
    let last = View::from_key(&st.store.focus_view);
    let countdown = st.pomodoro.is_active().then(|| if st.pomodoro.phase == Phase::Timer { View::Timer } else { View::Focus });
    let watch = st.stopwatch.is_active().then_some(View::Stopwatch);
    if countdown == Some(last) || watch == Some(last) {
        return last;
    }
    countdown.or(watch).unwrap_or(last)
}

/// Show `v`, and open on it from now.
fn pick(st: &mut AppState, v: View) {
    st.ui.focus_view = Some(v);
    if st.store.focus_view != v.key() {
        st.store.focus_view = v.key().into();
        st.save();
    }
}

/// What the ring showed last frame, so a backwards jump (reset, skip, a
/// finished phase) or a colour change can be tweened instead of snapping.
#[derive(Clone, Copy)]
struct RingTween {
    last_draw: f64,
    last_target: f32,
    last_color: Color,
    shown: f32,
    shown_color: Color,
    from: f32,
    from_color: Color,
    start: f64,
}

impl RingTween {
    const fn new() -> Self {
        Self {
            last_draw: f64::NEG_INFINITY,
            last_target: 0.0,
            last_color: palette::ORANGE,
            shown: 0.0,
            shown_color: palette::ORANGE,
            from: 0.0,
            from_color: palette::ORANGE,
            start: f64::NEG_INFINITY,
        }
    }
}

/// The segmented control's selection (x, width), gliding between segments.
#[derive(Clone, Copy)]
struct SegTween {
    last_draw: f64,
    target: (f32, f32),
    from: (f32, f32),
    shown: (f32, f32),
    start: f64,
}

impl SegTween {
    const fn new() -> Self {
        Self { last_draw: f64::NEG_INFINITY, target: (0.0, 0.0), from: (0.0, 0.0), shown: (0.0, 0.0), start: f64::NEG_INFINITY }
    }
}

thread_local! {
    static RING: Cell<RingTween> = const { Cell::new(RingTween::new()) };
    /// The views' control's selection, and the Focus view's phases'.
    static SEG: [Cell<SegTween>; 2] = const { [Cell::new(SegTween::new()), Cell::new(SegTween::new())] };
    /// (end of the running phase, its wall-clock minute of the day) for "until HH:MM".
    static END_MINUTE: Cell<(f64, f64, i64)> = const { Cell::new((f64::NAN, 0.0, 0)) };
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Progress and colour to draw this frame, plus whether a tween is running.
fn ring_state(now: f64, target: f32, color: Color) -> (f32, Color, bool) {
    let mut a = RING.with(Cell::get);
    if now - a.last_draw > STALE_S {
        a.start = f64::NEG_INFINITY;
    } else if target + 0.01 < a.last_target || color != a.last_color {
        a.from = a.shown;
        a.from_color = a.shown_color;
        a.start = now;
    }
    let t = ((now - a.start) / RING_TWEEN_S).clamp(0.0, 1.0) as f32;
    let (p, c, moving) = if t < 1.0 {
        let e = ease_out_cubic(t);
        (lerp(a.from, target, e), Color::lerp(a.from_color, color, e), true)
    } else {
        (target, color, false)
    };
    a.last_draw = now;
    a.last_target = target;
    a.last_color = color;
    a.shown = p;
    a.shown_color = c;
    RING.with(|r| r.set(a));
    (p, c, moving)
}

/// Selection (x, width) to draw this frame, plus whether it is still gliding.
fn seg_state(slot: usize, now: f64, target: (f32, f32)) -> ((f32, f32), bool) {
    let mut s = SEG.with(|c| c[slot].get());
    if now - s.last_draw > STALE_S {
        s.start = f64::NEG_INFINITY;
    } else if target != s.target {
        s.from = s.shown;
        s.start = now;
    }
    let t = ((now - s.start) / SEG_GLIDE_S).clamp(0.0, 1.0) as f32;
    let (shown, moving) = if t < 1.0 {
        let e = ease_out_cubic(t);
        ((lerp(s.from.0, target.0, e), lerp(s.from.1, target.1, e)), true)
    } else {
        (target, false)
    };
    s.last_draw = now;
    s.target = target;
    s.shown = shown;
    SEG.with(|c| c[slot].set(s));
    (shown, moving)
}

pub fn height(_st: &AppState) -> f32 {
    TOP_H + TOP_GAP + BODY_H
}

/// When the page next changes by itself: the stopwatch's next second (the
/// countdown's comes from the app's timer, open or closed).
pub fn next_wake(st: &AppState) -> Option<f64> {
    if view(st) != View::Stopwatch {
        return None;
    }
    st.stopwatch.next_second_boundary(st.now).map(|s| st.now + s)
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    // Picked on the first draw and held, so stopping what runs doesn't
    // change the view under the pointer.
    let shown = view(st);
    st.ui.focus_view = Some(shown);
    draw_views(ui, st, area, shown);
    let body = Rect::new(area.x, area.y + TOP_H + TOP_GAP, area.w, BODY_H);
    match shown {
        View::Focus => draw_focus(ui, st, body),
        View::Timer => draw_timer(ui, st, body),
        View::Stopwatch => draw_stopwatch(ui, st, body),
    }
}

/// Focus / Timer / Stopwatch, centred on top.
fn draw_views(ui: &mut Ui, st: &mut AppState, area: Rect, shown: View) {
    let items = View::ALL.map(|v| (v.label(), None));
    let w = segments_width(ui, &items);
    let x = (area.x + (area.w - w) / 2.0).round();
    let sel = View::ALL.iter().position(|v| *v == shown).unwrap_or(0);
    if let Some(i) = segments(ui, st.now, 0, "focus.view", Point::new(x, area.y), &items, sel) {
        pick(st, View::ALL[i]);
    }
}

/// The ring with `text` in it and `label` under that, its outer edge on the
/// left of `body`. Returns its centre.
fn draw_ring(ui: &mut Ui, st: &AppState, body: Rect, progress: f32, color: Color, paused: bool, text: &str, label: &str, label_color: Color) -> Point {
    let rc = Point::new(body.x + RING_R + RING_W / 2.0, body.y + body.h / 2.0);
    let (progress, ring_color, tweening) = ring_state(st.now, progress, color);
    if tweening {
        ui.request_anim();
    }
    let arc_color = if paused { ring_color.mul_alpha(0.55) } else { ring_color };
    ui.c.ring(rc, RING_R, RING_W, progress, RING_TRACK, arc_color);

    // Over 99 minutes the countdown gets hours; step down so it fits the
    // ring. Every size keeps the digits' baseline about 2 DIP below the centre.
    let (size, digits_cy) = match text.len() {
        0..=5 => (ts::DISPLAY, rc.y - 10.0),
        6..=7 => (24.0, rc.y - 8.0),
        _ => (21.0, rc.y - 7.0),
    };
    let digits = TextStyle::new(size).weight(Weight::Semibold).tabular().center().color(if paused { palette::TEXT_DIM } else { palette::TEXT });
    ui.c.text(text, Rect::new(rc.x - 50.0, digits_cy - 20.0, 100.0, 40.0), &digits);
    ui.c.text(label, Rect::new(rc.x - 48.0, rc.y + 6.0, 96.0, 16.0), &TextStyle::footnote().color(label_color).center());
    rc
}

/// The ring for the countdown under way (or the phase waiting to start).
fn draw_countdown_ring(ui: &mut Ui, st: &AppState, body: Rect) -> Point {
    let now = st.now;
    let phase = st.pomodoro.phase;
    let color = phase_color(phase);
    let paused = st.pomodoro.is_active() && !st.pomodoro.is_running();
    let remaining = st.pomodoro.remaining(now);
    let (label, label_color) = if paused {
        ("Paused".to_string(), color)
    } else if st.pomodoro.is_running() {
        (format!("until {}", end_clock(st, remaining)), palette::TEXT_DIM)
    } else {
        (phase.label().to_string(), palette::TEXT_DIM)
    };
    draw_ring(ui, st, body, st.pomodoro.progress(now), color, paused, &fmt_countdown(remaining), &label, label_color)
}

/// Where the controls column starts and how wide it is, beside the ring.
fn column(body: Rect, rc: Point) -> (f32, f32) {
    let x0 = rc.x + RING_R + RING_W / 2.0 + COLUMN_GAP;
    (x0, (body.right() - x0).max(0.0))
}

/// The countdown's status line: what runs and how long.
fn status_line(ui: &mut Ui, st: &AppState, r: Rect) {
    let phase = st.pomodoro.phase;
    let minutes = (st.pomodoro.phase_duration(phase) / 60.0).round() as u32;
    let status = format!("{} \u{b7} {}", phase.label(), fmt_minutes(minutes));
    ui.c.text(&status, r, &TextStyle::body().weight(Weight::Semibold).color(palette::TEXT_DIM));
}

/// Start/Pause/Resume, then Reset (Stop for a free timer) and, with `skip`,
/// Skip.
fn draw_buttons(ui: &mut Ui, st: &mut AppState, x0: f32, y: f32, col_w: f32, skip: bool) {
    let now = st.now;
    let running = st.pomodoro.is_running();
    let active = st.pomodoro.is_active();
    let color = phase_color(st.pomodoro.phase);
    let (toggle_label, toggle_icon) = if running {
        ("Pause", Icon::Pause)
    } else if active {
        ("Resume", Icon::Play)
    } else {
        ("Start", Icon::Play)
    };
    // The primary keeps one width for all three labels; squeeze everything on narrow islands.
    let mut toggle_w = ["Start", "Pause", "Resume"].iter().map(|l| ui.pill_width(l, true, false)).fold(TOGGLE_MIN_W, f32::max);
    // A free timer is stopped, not rewound, and has nothing to skip to.
    let timer = st.pomodoro.phase == Phase::Timer;
    let (reset_label, reset_icon) = if timer { ("Stop", Icon::Stop) } else { ("Reset", Icon::Reset) };
    let mut reset_w = ui.pill_width("Reset", true, false);
    let mut skip_w = if skip { ui.pill_width("Skip", true, false) } else { 0.0 };
    let gaps = if skip { 2.0 } else { 1.0 } * PILL_GAP;
    let need = toggle_w + reset_w + skip_w + gaps;
    if need > col_w && need > gaps {
        let k = ((col_w - gaps) / (need - gaps)).clamp(0.6, 1.0);
        toggle_w = (toggle_w * k).floor();
        reset_w = (reset_w * k).floor();
        skip_w = (skip_w * k).floor();
    }
    let toggle_r = Rect::new(x0, y, toggle_w, BUTTON_H);
    if ui.pill(wid("focus.toggle"), toggle_r, toggle_label, Some(toggle_icon), PillStyle::Primary(color)).clicked {
        st.pomodoro.toggle(now);
    }
    let reset_r = Rect::new(toggle_r.right() + PILL_GAP, y, reset_w, BUTTON_H);
    if active {
        if ui.pill(wid("focus.reset"), reset_r, reset_label, Some(reset_icon), PillStyle::Neutral).clicked {
            st.pomodoro.reset();
        }
    } else {
        disabled_pill(ui, reset_r, "Reset", Icon::Reset);
    }
    if !skip {
        return;
    }
    let skip_r = Rect::new(reset_r.right() + PILL_GAP, y, skip_w, BUTTON_H);
    if timer {
        disabled_pill(ui, skip_r, "Skip", Icon::Next);
    } else if ui.pill(wid("focus.skip"), skip_r, "Skip", Some(Icon::Next), PillStyle::Neutral).clicked {
        // A skipped phase is not a completed session, so no stats or notice.
        let _ = st.pomodoro.skip(now);
    }
}

fn draw_focus(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let rc = draw_countdown_ring(ui, st, body);
    // ---- Controls column, centred on the ring.
    let (x0, col_w) = column(body, rc);
    let col_h = CHIP_H + ROW_GAP + BUTTON_H + ROW_GAP + STATS_H;
    let chips_y = (rc.y - col_h / 2.0).round();
    let buttons_y = chips_y + CHIP_H + ROW_GAP;
    let stats_y = buttons_y + BUTTON_H + ROW_GAP;

    if st.pomodoro.is_active() {
        // Switching is only possible while idle, so a running session shows
        // what it is instead of a row of dead chips.
        status_line(ui, st, Rect::new(x0, chips_y, col_w, CHIP_H));
    } else {
        draw_phases(ui, st, x0, chips_y);
    }
    draw_buttons(ui, st, x0, buttons_y, col_w, true);
    draw_stats(ui, st, Rect::new(x0, stats_y, col_w, STATS_H));
}

fn draw_timer(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let own = st.pomodoro.phase == Phase::Timer && st.pomodoro.is_active();
    let len = timer_len(st.store.timer_min);
    let rc = if own {
        draw_countdown_ring(ui, st, body)
    } else {
        let text = fmt_countdown(f64::from(len) * 60.0);
        draw_ring(ui, st, body, 0.0, phase_color(Phase::Timer), false, &text, "Timer", palette::TEXT_DIM)
    };
    let (x0, col_w) = column(body, rc);
    if own {
        let col_h = CHIP_H + ROW_GAP + BUTTON_H;
        let y = (rc.y - col_h / 2.0).round();
        status_line(ui, st, Rect::new(x0, y, col_w, CHIP_H));
        draw_buttons(ui, st, x0, y + CHIP_H + ROW_GAP, col_w, false);
        return;
    }
    let y = (rc.y - (CHIP_H + ROW_GAP + CHIP_H + ROW_GAP + BUTTON_H) / 2.0).round();

    // ---- Hours and minutes.
    let mut x = x0;
    for (hours, value, unit) in [(true, len / 60, "h"), (false, len % 60, "min")] {
        let slot = u64::from(hours);
        let minus = Rect::new(x, y + (CHIP_H - STEP_D) / 2.0, STEP_D, STEP_D);
        let plus = Rect::new(minus.right() + FIELD_W, minus.y, STEP_D, STEP_D);
        let mut by = 0;
        if ui.icon_button(wid_n("focus.timer.minus", slot), minus, Icon::Minus, palette::TEXT_DIM, 12.0).clicked {
            by = -1;
        }
        if ui.icon_button(wid_n("focus.timer.plus", slot), plus, Icon::Plus, palette::TEXT_DIM, 12.0).clicked {
            by = 1;
        }
        let wheel = ui.wheel_in(Rect::new(minus.x, y, plus.right() - minus.x, CHIP_H));
        if wheel != 0.0 {
            by += wheel.signum() as i32;
        }
        let field = Rect::new(minus.right() + 2.0, y, FIELD_W - 4.0, CHIP_H);
        ui.c.fill_rrect(field, 8.0, palette::SURFACE);
        ui.c.text(&format!("{value} {unit}"), field, &TextStyle::body().weight(Weight::Semibold).tabular().center());
        if by != 0 {
            st.store.timer_min = step_timer(len, hours, by);
            st.save();
        }
        x = plus.right() + FIELD_GAP;
    }

    // ---- The presets.
    let mut x = x0;
    let pills_y = y + CHIP_H + ROW_GAP;
    for (i, min) in QUICK_MIN.into_iter().enumerate() {
        let label = format!("{min} min");
        let w = ui.pill_width(&label, false, true);
        let style = if min == len { PillStyle::UtilityAccent(phase_color(Phase::Timer)) } else { PillStyle::Neutral };
        if ui.pill(wid_n("focus.quick", i as u64), Rect::new(x, pills_y, w, CHIP_H), &label, None, style).clicked {
            st.store.timer_min = min;
            st.save();
        }
        x += w + PILL_GAP;
    }

    // ---- Start, and when it would end (or why it can't start).
    let start_y = pills_y + CHIP_H + ROW_GAP;
    let start = Rect::new(x0, start_y, ui.pill_width("Start", true, false).max(TOGGLE_MIN_W), BUTTON_H);
    let busy = st.pomodoro.is_active();
    if busy {
        disabled_pill(ui, start, "Start", Icon::Play);
    } else if ui.pill(wid("focus.timer.start"), start, "Start", Some(Icon::Play), PillStyle::Primary(phase_color(Phase::Timer))).clicked {
        let len = timer_len(st.store.timer_min);
        st.pomodoro.start_timer(st.now, len);
        pick(st, View::Timer);
    }
    let note = if busy {
        "A focus session is running".to_string()
    } else {
        let l = &st.local;
        let secs = u32::from(l.hour) * 3600 + u32::from(l.minute) * 60 + u32::from(l.second) + len * 60;
        let m = secs / 60 % (24 * 60);
        let t = LocalDateTime { hour: (m / 60) as u8, minute: (m % 60) as u8, second: 0, ..st.local };
        format!("Ends at {}", fmt_clock(&t, st.settings.use_24h))
    };
    let nx = start.right() + 14.0;
    ui.c.text(&note, Rect::new(nx, start_y, (body.right() - nx).max(0.0), BUTTON_H), &TextStyle::footnote().color(palette::TEXT_DIM));
}

fn draw_stopwatch(ui: &mut Ui, st: &mut AppState, body: Rect) {
    let now = st.now;
    let (running, active) = (st.stopwatch.is_running(), st.stopwatch.is_active());
    let color = phase_color(Phase::Timer);
    let y = body.y + 8.0;
    let time = fmt_duration(st.stopwatch.elapsed(now));
    let digits = TextStyle::new(46.0).weight(Weight::Semibold).tabular().center().color(if active && !running { palette::TEXT_DIM } else { palette::TEXT });
    ui.c.text(&time, Rect::new(body.x, y, body.w, 58.0), &digits);
    let note = match st.stopwatch.started {
        Some(t) if running => format!("Started at {}", fmt_clock(&t, st.settings.use_24h)),
        Some(t) => format!("Paused \u{b7} started at {}", fmt_clock(&t, st.settings.use_24h)),
        None => "Stopwatch".to_string(),
    };
    ui.c.text(&note, Rect::new(body.x, y + 60.0, body.w, 16.0), &TextStyle::footnote().color(palette::TEXT_DIM).center());

    let toggle_label = if running {
        "Pause"
    } else if active {
        "Resume"
    } else {
        "Start"
    };
    let toggle_w = ["Start", "Pause", "Resume"].iter().map(|l| ui.pill_width(l, true, false)).fold(TOGGLE_MIN_W, f32::max);
    let reset_w = ui.pill_width("Reset", true, false);
    let x = (body.x + (body.w - toggle_w - PILL_GAP - reset_w) / 2.0).round();
    let by = y + 92.0;
    let toggle = Rect::new(x, by, toggle_w, BUTTON_H);
    let icon = if running { Icon::Pause } else { Icon::Play };
    if ui.pill(wid("focus.watch.toggle"), toggle, toggle_label, Some(icon), PillStyle::Primary(color)).clicked {
        st.stopwatch.toggle(now, st.local);
        pick(st, View::Stopwatch);
    }
    let reset = Rect::new(toggle.right() + PILL_GAP, by, reset_w, BUTTON_H);
    if active {
        if ui.pill(wid("focus.watch.reset"), reset, "Reset", Some(Icon::Reset), PillStyle::Neutral).clicked {
            st.stopwatch.reset();
        }
    } else {
        disabled_pill(ui, reset, "Reset", Icon::Reset);
    }
}

/// Wall-clock time when the running phase ends ("13:20" / "1:20 PM"). The
/// minute is worked out once per run (keyed on its monotonic end), so a
/// whole-second wall clock can't make it flicker near a minute boundary; and
/// again when the wall clock is set or changes zone.
fn end_clock(st: &AppState, remaining: f64) -> String {
    let key = match st.pomodoro.run {
        RunState::Running { ends_at } => ends_at,
        _ => f64::NAN,
    };
    let l = &st.local;
    let day = poni_core::datetime::days_from_civil(l.year, l.month, l.day) as f64;
    // How far the wall clock is from the monotonic one: steady but for a second's rounding.
    let ahead = day * 86_400.0 + l.hour as f64 * 3600.0 + l.minute as f64 * 60.0 + l.second as f64 - st.now;
    let (cached_key, cached_ahead, cached_min) = END_MINUTE.with(Cell::get);
    let m = if cached_key == key && (ahead - cached_ahead).abs() < 30.0 {
        cached_min
    } else {
        let secs = l.hour as f64 * 3600.0 + l.minute as f64 * 60.0 + l.second as f64 + remaining.max(0.0);
        let m = ((secs / 60.0).floor() as i64).rem_euclid(24 * 60);
        END_MINUTE.with(|c| c.set((key, ahead, m)));
        m
    };
    let t = LocalDateTime { hour: (m / 60) as u8, minute: (m % 60) as u8, second: 0, ..st.local };
    fmt_clock(&t, st.settings.use_24h)
}

/// A segment's name and, after it, a small number.
type Segment<'a> = (&'a str, Option<String>);

/// Each segment's width, and its name's.
fn segment_widths(ui: &mut Ui, items: &[Segment]) -> Vec<(f32, f32)> {
    let name_st = TextStyle::body().weight(Weight::Semibold);
    let num_st = TextStyle::footnote().tabular();
    items
        .iter()
        .map(|(name, num)| {
            let nw = ui.c.measure(name, &name_st, 200.0).0;
            let mw = num.as_ref().map_or(0.0, |n| SEG_NUM_GAP + ui.c.measure(n, &num_st, 100.0).0);
            ((SEG_PAD + nw + mw + SEG_PAD).ceil(), nw)
        })
        .collect()
}

fn segments_width(ui: &mut Ui, items: &[Segment]) -> f32 {
    segment_widths(ui, items).iter().map(|w| w.0).sum::<f32>() + 2.0 * SEG_INSET
}

/// A neutral segmented control at `at`: one track, the selected segment
/// lifted in white, no phase colour (the Start capsule is the only tinted
/// control). Returns the segment clicked.
fn segments(ui: &mut Ui, now: f64, slot: usize, id: &str, at: Point, items: &[Segment], sel: usize) -> Option<usize> {
    let name_st = TextStyle::body().weight(Weight::Semibold);
    let num_st = TextStyle::footnote().tabular();
    // Share the baseline: ascent is ~81 % of the line height for Segoe UI,
    // so a centred line's baseline sits 0.31 line-heights below the centre.
    let name_lh = ui.c.measure("F", &name_st, 100.0).1;
    let num_lh = ui.c.measure("2", &num_st, 100.0).1;
    let num_dy = 0.31 * (name_lh - num_lh);

    let y = at.y;
    let inner_h = CHIP_H - 2.0 * SEG_INSET;
    let mut x = at.x + SEG_INSET;
    let cells: Vec<(Rect, f32)> = segment_widths(ui, items)
        .into_iter()
        .map(|(w, nw)| {
            let cell = (Rect::new(x, y + SEG_INSET, w, inner_h), nw);
            x += w;
            cell
        })
        .collect();
    let track = Rect::new(at.x, y, x + SEG_INSET - at.x, CHIP_H);
    ui.c.fill_rrect(track, CHIP_H / 2.0, palette::SURFACE);

    let ((sx, sw), gliding) = seg_state(slot, now, (cells[sel].0.x, cells[sel].0.w));
    if gliding {
        ui.request_anim();
    }
    ui.c.fill_rrect(Rect::new(sx, y + SEG_INSET, sw, inner_h), inner_h / 2.0, Color::white(0.16));

    let mut picked = None;
    for (i, ((name, num), (r, nw))) in items.iter().zip(cells.iter()).enumerate() {
        let name_c = if i == sel {
            palette::TEXT
        } else {
            let resp = ui.button(wid_n(id, i as u64), Rect::new(r.x, y, r.w, CHIP_H));
            if resp.clicked {
                picked = Some(i);
            }
            if resp.pressed || resp.hovered {
                ui.c.fill_rrect(*r, inner_h / 2.0, Color::white(if resp.pressed { 0.10 } else { 0.06 }));
                palette::TEXT
            } else {
                palette::TEXT_DIM
            }
        };
        let tx = r.x + SEG_PAD;
        ui.c.text(name, Rect::new(tx, y, nw + 2.0, CHIP_H), &name_st.color(name_c));
        if let Some(num) = num {
            let nx = tx + nw + SEG_NUM_GAP;
            ui.c.text(num, Rect::new(nx, y + num_dy, (r.right() - nx).max(0.0), CHIP_H), &num_st.color(palette::TEXT_DIM));
        }
    }
    picked
}

/// Focus / Short / Long with their minutes (idle only).
fn draw_phases(ui: &mut Ui, st: &mut AppState, x0: f32, y: f32) {
    let cfg = &st.settings.pomodoro;
    let phases = [Phase::Focus, Phase::ShortBreak, Phase::LongBreak];
    let items = [
        ("Focus", Some(cfg.focus_min.to_string())),
        ("Short", Some(cfg.short_break_min.to_string())),
        ("Long", Some(cfg.long_break_min.to_string())),
    ];
    let sel = phases.iter().position(|ph| *ph == st.pomodoro.phase).unwrap_or(0);
    if let Some(i) = segments(ui, st.now, 1, "focus.chip", Point::new(x0, y), &items, sel) {
        // set_phase also closes a finished cycle (like ending a long break does).
        st.pomodoro.set_phase(phases[i]);
    }
}

/// Cycle dots and "N focus sessions today".
fn draw_stats(ui: &mut Ui, st: &AppState, r: Rect) {
    let cy = r.center().y;
    let mut x = r.x + 1.0;
    let every = st.pomodoro.cfg.long_every;
    if (1..=12).contains(&every) {
        let done = st.pomodoro.cycle_done.min(every);
        let in_progress = st.pomodoro.phase == Phase::Focus && st.pomodoro.is_active();
        for i in 0..every {
            let c = if i < done {
                palette::ORANGE
            } else if i == done && in_progress {
                palette::ORANGE.mul_alpha(0.45)
            } else {
                palette::TRACK
            };
            ui.c.fill_circle(Point::new(x + 3.5, cy), 3.5, c);
            x += 12.0;
        }
        x += 6.0;
    }
    let n = st.store.focus_sessions.get(&st.day_key()).copied().unwrap_or(0);
    let text = match n {
        0 => "No focus sessions yet today".to_string(),
        1 => "1 focus session today".to_string(),
        n => format!("{n} focus sessions today"),
    };
    ui.c.text(&text, Rect::new(x, r.y, (r.right() - x).max(0.0), r.h), &TextStyle::footnote().color(palette::TEXT_DIM));
}

/// A Regular capsule drawn inert (same layout as [`Ui::pill`], no hit registered).
fn disabled_pill(ui: &mut Ui, r: Rect, label: &str, icon: Icon) {
    ui.c.fill_rrect(r, r.h / 2.0, palette::SURFACE.mul_alpha(0.6));
    let st = TextStyle::body().weight(Weight::Semibold).color(palette::DISABLED);
    let tw = ui.c.measure(label, &st, r.w).0;
    let (isz, gap) = (14.0, 6.0);
    let x = r.x + (r.w - isz - gap - tw) / 2.0;
    ui.c.icon(icon, Rect::new(x, r.center().y - isz / 2.0, isz, isz), palette::DISABLED);
    ui.c.text(label, Rect::new(x + isz + gap, r.y, tw + 2.0, r.h), &st);
}

fn sessions_text(n: u32) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}

/// Called by the app when a Pomodoro phase finishes on its own.
pub fn on_phase_ended(st: &mut AppState, e: PhaseEnded) {
    if e.ended == Phase::Timer {
        let subtitle = fmt_minutes(st.pomodoro.timer_min);
        st.notify(Icon::Timer, phase_color(e.ended), "Timer done".to_string(), subtitle, 6.0, Some(NoticeAction::OpenPage(super::PageKind::Focus)));
        st.chime();
        return;
    }
    let key = st.day_key();
    if e.ended == Phase::Focus {
        let n = st.store.focus_sessions.entry(key.clone()).or_insert(0);
        *n = n.saturating_add(1);
        let cutoff = st.local.add_days(-KEEP_STATS_DAYS).day_key();
        st.store.focus_sessions.retain(|k, _| k.as_str() >= cutoff.as_str());
        st.save();
    }
    let today = st.store.focus_sessions.get(&key).copied().unwrap_or(0);
    let minutes = (st.pomodoro.phase_duration(e.next) / 60.0).round() as u32;
    let (icon, color, title, subtitle) = match e.next {
        // `next` is never the quick timer after a focus or a break.
        Phase::Focus | Phase::Timer => (
            Icon::Timer,
            palette::ORANGE,
            "Break's over".to_string(),
            if e.auto_started { format!("{minutes} min focus started") } else { "Click to start the next focus".to_string() },
        ),
        Phase::ShortBreak | Phase::LongBreak => {
            let title = if e.next == Phase::LongBreak {
                format!("Cycle done — {minutes} min long break")
            } else {
                format!("Focus done — {minutes} min break")
            };
            let action = if e.auto_started { "break started" } else { "click to start your break" };
            (Icon::Coffee, palette::GREEN, title, format!("{} today · {action}", sessions_text(today)))
        }
    };
    // When the next phase didn't start by itself, clicking the notice (or its
    // Start pill, which doesn't expand the island) starts it.
    let action = if e.auto_started { NoticeAction::OpenPage(super::PageKind::Focus) } else { NoticeAction::StartFocus };
    st.notify(icon, color, title, subtitle, 6.0, Some(action));
    if !e.auto_started {
        st.set_notice_inline(InlineAction::StartFocus);
    }
    st.chime();
}
