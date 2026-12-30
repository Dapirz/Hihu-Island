//! Screen time page (the Screen time add-on): a day's total, seven days as
//! bars, and that day's apps, most time first, each with its icon.
//!
//! A click on a bar shows its day; the line under the total adds the seven
//! days up. The chevrons beside the bars go back a week at a time (the older
//! days are read then, `Command::ScreenHistory`), and a week says how it
//! compares with the one before. The list scrolls.
//!
//! The stretch under way counts too, up to now, so the page agrees with the
//! clock while it's open (it asks for a frame each half minute then). The
//! apps' icons come from their programs, asked for once each as their rows
//! come into sight (`Command::ScreenIcons`).
//!
//! Picking another day eases over ([`crate::motion`]): the bars glide, the
//! total and its lines cross-fade, and the rows slide to their new places.
//! An app that's gone just goes.

use super::scroll::{fade_edge, Glide, FADE_H};
use crate::commands::Command;
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::motion::mkey;
use crate::state::{AppState, ScreenOld, ScreenView};
use crate::ui::{wid, wid_n, Ui};
use poni_core::datetime::{civil_from_days, days_from_civil, weekday_from_days, MONTH_SHORT, WEEKDAY_SHORT};
use poni_core::geom::{palette, Color, Rect};
use poni_core::screentime::{change_text, fmt_dur, sort_apps, sum_apps, AppTime, KEEP_DAYS};

const H: f32 = 230.0;
/// The top: the total on the left, the week's bars on the right.
const TOP_H: f32 = 64.0;
const BARS_W: f32 = 196.0;
const BAR_GAP: f32 = 8.0;
const BAR_H_MAX: f32 = 40.0;
/// A chevron beside the bars, and the space between it and them.
const ARROW_W: f32 = 18.0;
const ARROW_GAP: f32 = 4.0;
/// The apps under it.
const ROW_H: f32 = 28.0;
const ICON: f32 = 18.0;
/// DIPs scrolled per wheel notch.
const WHEEL_STEP: f32 = ROW_H * 1.5;
/// The page asks for a frame this often while open, so the minutes keep up.
const REFRESH_S: f64 = 30.0;

thread_local! {
    static GLIDE: Glide = const { Glide::new() };
}

pub fn height(_st: &AppState) -> f32 {
    H
}

pub fn next_wake(st: &AppState) -> Option<f64> {
    st.screen_live.as_ref().map(|_| st.now + REFRESH_S)
}

/// Back to today, at the top of its list; the older days are let go.
pub fn reset(st: &mut AppState) {
    show(st, ScreenView::Today);
    st.screen_old = ScreenOld::NotLoaded;
}

fn show(st: &mut AppState, view: ScreenView) {
    st.ui.screen_view = view;
    st.ui.screen_scroll = 0.0;
    GLIDE.with(Glide::reset);
}

/// `view` as it stands on day `today`, keeping `keep` days: a day or week
/// that has left them (or a clock set back past a day) is today again.
fn current(view: ScreenView, today: i64, keep: i64) -> ScreenView {
    match view {
        ScreenView::Day(d) if !(1..keep).contains(&(today - d)) => ScreenView::Today,
        ScreenView::Week(n) if i64::from(n) * 7 >= keep => ScreenView::Today,
        v => v,
    }
}

/// "15 – 21 Dec", "28 Nov – 4 Dec".
fn range_label(from: i64, to: i64) -> String {
    let (_, m0, d0) = civil_from_days(from);
    let (_, m1, d1) = civil_from_days(to);
    let month = |m: u8| MONTH_SHORT[(m as usize + 11) % 12];
    if m0 == m1 {
        format!("{d0} \u{2013} {d1} {}", month(m1))
    } else {
        format!("{d0} {} \u{2013} {d1} {}", month(m0), month(m1))
    }
}

/// "Today", "Yesterday", "Tue 22 Dec".
fn day_label(day: i64, today: i64) -> String {
    match today - day {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => {
            let (_, m, d) = civil_from_days(day);
            format!("{} {d} {}", WEEKDAY_SHORT[weekday_from_days(day) as usize % 7], MONTH_SHORT[(m as usize + 11) % 12])
        }
    }
}

/// A day's time on average, over the days that have any.
fn average(totals: &[u64]) -> u64 {
    let days = totals.iter().filter(|&&t| t > 0).count() as u64;
    totals.iter().sum::<u64>().checked_div(days).unwrap_or(0)
}

/// The stretch under way, if it falls on one of `keys`, and its seconds.
fn live_on<'a>(st: &'a AppState, keys: &[String]) -> Option<(&'a crate::state::ScreenLive, u64)> {
    let l = st.screen_live.as_ref().filter(|l| keys.contains(&l.day))?;
    Some((l, (st.unix - l.since).max(0) as u64))
}

/// The apps of `keys` (oldest first) added up, the stretch under way with
/// them; a day moved to the older file comes from its copy here.
fn apps_of(st: &AppState, keys: &[String]) -> Vec<(String, AppTime)> {
    let older = match &st.screen_old {
        ScreenOld::Ready(u) => Some(u),
        _ => None,
    };
    let mut apps = sum_apps(keys.iter().filter_map(|k| st.screen.days.get(k).or_else(|| older?.days.get(k))));
    if let Some((l, secs)) = live_on(st, keys).filter(|(l, secs)| *secs > 0 && !l.key.is_empty()) {
        match apps.iter_mut().find(|(k, _)| *k == l.key) {
            Some((_, a)) => a.secs += secs,
            None => apps.push((l.key.clone(), AppTime { name: l.name.clone(), path: l.path.clone(), secs })),
        }
        sort_apps(&mut apps);
    }
    apps
}

/// A text that took another's place (`Ui::swap`): `old` fades out under
/// `text` as it comes in.
fn crossfade(ui: &mut Ui, (old, t): &(Option<String>, f32), text: &str, r: Rect, style: &TextStyle) {
    let base = ui.c.alpha();
    if let Some(old) = old {
        // The old one leaves faster than the new one comes: less of a double.
        ui.c.set_alpha(base * (1.0 - t) * (1.0 - t));
        ui.c.text(old, Rect::new(r.x, r.y, r.w.max(200.0), r.h), style);
    }
    ui.c.set_alpha(base * t);
    ui.c.text(text, r, style);
    ui.c.set_alpha(base);
}

/// A line of text that can be clicked, lit under the pointer. `boxed`: with a
/// ground of its own at rest and a chevron, so it reads as a button. `swap`:
/// the text it replaces, fading out.
#[allow(clippy::too_many_arguments)]
fn link(ui: &mut Ui, id: &'static str, x: f32, y: f32, label: &str, color: Color, boxed: bool, swap: (Option<String>, f32)) -> bool {
    let style = TextStyle::footnote().color(color);
    let w = ui.c.measure(label, &style, 200.0).0.ceil();
    let r = Rect::new(x - 6.0, y - 1.0, w + if boxed { 26.0 } else { 12.0 }, 18.0);
    let resp = ui.button(wid(id), r);
    let k = ui.wash(wid(id), resp.hovered, false);
    let rest = if boxed { 0.06 } else { 0.0 };
    let bg = if resp.pressed { 0.16 } else { rest + (0.12 - rest) * k };
    if bg > 0.0 {
        ui.c.fill_rrect(r, 6.0, Color::white(bg));
    }
    let style = style.color(Color::lerp(color, palette::TEXT, if resp.pressed { 1.0 } else { k }));
    crossfade(ui, &swap, label, Rect::new(x, y, w + 2.0, 16.0), &style);
    if boxed {
        ui.c.icon(Icon::ChevronRight, Rect::new(x + w + 4.0, y + 2.0, 12.0, 12.0), palette::TEXT_DIM);
    }
    resp.clicked
}

/// A chevron beside the bars, as tall as their columns.
fn arrow(ui: &mut Ui, id: &'static str, x: f32, y: f32, h: f32, icon: Icon) -> bool {
    let r = Rect::new(x, y, ARROW_W, h);
    let resp = ui.repeat_button(wid(id), r);
    let k = ui.wash(wid(id), resp.hovered, false);
    if resp.pressed || k > 0.0 {
        ui.c.fill_rrect(r, 6.0, Color::white(if resp.pressed { 0.14 } else { 0.08 * k }));
    }
    let middle = Rect::new(x, y + 6.0 + BAR_H_MAX / 2.0 - 7.0, ARROW_W, 14.0);
    ui.c.icon(icon, Rect::from_center(middle.center(), 14.0, 14.0), Color::lerp(palette::TEXT_DIM, palette::TEXT, k));
    resp.clicked
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let today = days_from_civil(st.local.year, st.local.month, st.local.day);
    let keep = st.settings.screen_keep_days as usize;
    let view = current(st.ui.screen_view, today, keep as i64);
    st.ui.screen_view = view;
    let weeks = match view {
        ScreenView::Today => 0,
        ScreenView::Day(d) => ((today - d) / 7) as u32,
        ScreenView::Week(n) => n,
    };

    // The seven days on show, the newest last. A day past the keep is blank.
    let last = today - 7 * i64::from(weeks);
    let day_of = |i: usize| last - (KEEP_DAYS - 1 - i) as i64;
    let first_kept = today - (keep as i64 - 1);
    let keys: Vec<String> = (0..KEEP_DAYS).map(|i| if day_of(i) < first_kept { String::new() } else { st.local.add_days(day_of(i) - today).day_key() }).collect();
    let totals: Vec<u64> = keys.iter().map(|k| st.screen.total(k) + live_on(st, std::slice::from_ref(k)).map_or(0, |l| l.1)).collect();
    let week_total: u64 = totals.iter().sum();
    let shown = match view {
        ScreenView::Today => Some(KEEP_DAYS - 1),
        ScreenView::Day(d) => Some(KEEP_DAYS - 1 - (last - d) as usize),
        ScreenView::Week(_) => None,
    };
    let mut next = None;

    // Where the bars sit: a gutter each side once there's anywhere to go.
    let older = st.screen.oldest(today, keep);
    let gutter = weeks > 0 || older.is_some_and(|d| d <= today - KEEP_DAYS as i64);
    let edge = if gutter { ARROW_W + ARROW_GAP } else { 0.0 };
    let bw = (BARS_W - BAR_GAP * (KEEP_DAYS as f32 - 1.0)) / KEEP_DAYS as f32;
    let x0 = area.right() - edge - BARS_W;
    // Where the left side's text has to stop.
    let text_end = x0 - edge - BAR_GAP;

    // What is shown, its total, and the week's line under it.
    let label = match view {
        ScreenView::Week(0) => "Last 7 days".to_string(),
        ScreenView::Week(_) => range_label(day_of(0), last),
        ScreenView::Today => day_label(today, today),
        ScreenView::Day(d) => day_label(d, today),
    };
    // What's shown, for the cross-fades: a minute passing is no change.
    let stamp = match view {
        ScreenView::Today => 0,
        ScreenView::Week(n) => 1 + u64::from(n),
        ScreenView::Day(d) => d as u64,
    };
    let label_st = TextStyle::footnote().color(palette::TEXT_DIM);
    let swap = ui.swap(wid("screen.label"), stamp, &label);
    crossfade(ui, &swap, &label, Rect::new(area.x, area.y, 160.0, 16.0), &label_st);
    if view != ScreenView::Today {
        let x = area.x + ui.c.measure(&label, &label_st, 160.0).0.ceil() + 18.0;
        if link(ui, "screen.back", x, area.y, "Back to today", st.accent, false, (None, 1.0)) {
            next = Some(ScreenView::Today);
        }
    }
    let total = shown.map_or(week_total, |i| totals[i]);
    let big = fmt_dur(total);
    let big_st = TextStyle::new(26.0).weight(Weight::Semibold).tabular();
    let swap = ui.swap(wid("screen.total"), stamp, &big);
    crossfade(ui, &swap, &big, Rect::new(area.x, area.y + 16.0, 220.0, 32.0), &big_st);
    if let ScreenView::Week(n) = view {
        // Beside the total, on its baseline: in words, or just the figure.
        if let Some(percent) = st.screen.week_change(today, n, keep) {
            let style = TextStyle::footnote().color(palette::TEXT_DIM);
            let x = area.x + ui.c.measure(&big, &big_st, 220.0).0.ceil() + 10.0;
            let (long, short) = change_text(percent);
            let fits = [long, short].into_iter().find(|t| x + ui.c.measure(t, &style, 300.0).0.ceil() <= text_end);
            if let Some(text) = fits {
                // Outfit's baseline sits 0.37 of the size under the middle.
                let y = area.y + 32.0 + 0.37 * (big_st.size - style.size) - 8.0;
                let swap = ui.swap(wid("screen.change"), stamp, &text);
                crossfade(ui, &(None, swap.1), &text, Rect::new(x, y, text_end - x + 2.0, 16.0), &style);
            }
        }
        let text = format!("{} a day on average", fmt_dur(average(&totals)));
        let swap = ui.swap(wid("screen.line"), stamp, &text);
        if link(ui, "screen.average", area.x, area.y + 48.0, &text, palette::TEXT_DIM, false, swap) {
            next = Some(ScreenView::Today);
        }
    } else {
        let text = format!("{} in {}7 days", fmt_dur(week_total), if weeks > 0 { "these " } else { "" });
        let swap = ui.swap(wid("screen.line"), stamp, &text);
        if link(ui, "screen.week", area.x, area.y + 48.0, &text, palette::TEXT_DIM, true, swap) {
            next = Some(ScreenView::Week(weeks));
        }
    }

    // The bars: each one's whole column, its letter too, is what's clicked.
    let most = totals.iter().copied().max().unwrap_or(0).max(1);
    let base = area.y + 6.0 + BAR_H_MAX;
    let column_h = base + 18.0 - area.y;
    for (i, &t) in totals.iter().enumerate() {
        let x = x0 + i as f32 * (bw + BAR_GAP);
        let column = Rect::new(x - BAR_GAP / 2.0, area.y, bw + BAR_GAP, column_h);
        let resp = ui.button(wid_n("screen.day", i as u64), column);
        // The bar's values by its date, so midnight moves no other day's.
        let key = wid_n("screen.bar", day_of(i) as u64);
        let lit = ui.wash(key, resp.hovered, false);
        if resp.pressed || lit > 0.0 {
            ui.c.fill_rrect(column.inset(1.0, 0.0), 6.0, Color::white(if resp.pressed { 0.14 } else { 0.08 * lit }));
        }
        let is_today = day_of(i) == today;
        if resp.clicked && day_of(i) >= first_kept {
            // The selected bar again: its week, or today in this one. Today's:
            // today.
            next = Some(if is_today || (shown == Some(i) && weeks == 0) {
                ScreenView::Today
            } else if shown == Some(i) {
                ScreenView::Week(weeks)
            } else {
                ScreenView::Day(day_of(i))
            });
        }
        let h = (BAR_H_MAX * t as f32 / most as f32).max(if t > 0 { 3.0 } else { 2.0 });
        let selected = shown == Some(i) || (shown.is_none() && t > 0);
        let (rest, hover) = if t > 0 { (0.32, 0.55) } else { (0.10, 0.22) };
        let plain = Color::white(rest + (hover - rest) * lit);
        let chosen = ui.fade(mkey(key, 2), f32::from(u8::from(selected)));
        let color = Color::lerp(plain, st.accent, chosen);
        let h = ui.slide(mkey(key, 3), h);
        ui.c.fill_rrect(Rect::new(x, base - h, bw, h), (bw / 2.0).min(3.0), color);
        let letter = &WEEKDAY_SHORT[weekday_from_days(day_of(i)) as usize % 7][..1];
        let style = TextStyle::caption().center().color(if is_today { palette::TEXT } else { palette::TEXT_DIM });
        ui.c.text(letter, Rect::new(x - 4.0, base + 3.0, bw + 8.0, 14.0), &style);
    }
    if older.is_some_and(|d| d < day_of(0)) && arrow(ui, "screen.prev", x0 - ARROW_GAP - ARROW_W, area.y, column_h, Icon::ChevronLeft) {
        next = Some(ScreenView::Week(weeks + 1));
    }
    if weeks > 0 && arrow(ui, "screen.next", area.right() - ARROW_W, area.y, column_h, Icon::ChevronRight) {
        next = Some(ScreenView::Week(weeks - 1));
    }

    let asked: &[String] = match shown {
        Some(i) => std::slice::from_ref(&keys[i]),
        None => &keys,
    };
    // A day that went to the older file: read it, the list blank meanwhile.
    let moved = asked.iter().any(|k| st.screen.totals.contains_key(k) && !st.screen.days.contains_key(k));
    if moved && matches!(st.screen_old, ScreenOld::NotLoaded) {
        st.screen_old = ScreenOld::Loading;
        st.cmd(Command::ScreenHistory);
    }
    let loading = moved && !matches!(st.screen_old, ScreenOld::Ready(_));
    let apps = if loading { Vec::new() } else { apps_of(st, asked) };
    let list = Rect::new(area.x, area.y + TOP_H + 8.0, area.w, area.h - TOP_H - 8.0);
    // Whether the page's list was already up: an app new to it fades in.
    let listed = ui.moving_value(wid("screen.list")).is_some();
    ui.fade(wid("screen.list"), 1.0);
    if loading {
    } else if apps.is_empty() {
        let none = match view {
            ScreenView::Today => "Nothing counted yet today",
            ScreenView::Day(_) => "Nothing counted that day",
            ScreenView::Week(_) => "Nothing counted in these 7 days",
        };
        ui.c.text(none, Rect::new(list.x, list.y + 20.0, list.w, 20.0), &TextStyle::body().center().color(palette::TEXT_DIM));
    } else {
        draw_list(ui, st, area, list, &apps, listed);
    }
    if let Some(v) = next {
        show(st, v);
    }
}

fn draw_list(ui: &mut Ui, st: &mut AppState, page: Rect, list: Rect, apps: &[(String, AppTime)], listed: bool) {
    let max_scroll = (apps.len() as f32 * ROW_H - list.h).max(0.0);
    // Only claim the wheel when there is something to scroll; otherwise the
    // app uses it to switch pages.
    if max_scroll > 0.0 {
        let w = ui.wheel_in(page);
        if w != 0.0 {
            st.ui.screen_scroll -= w * WHEEL_STEP;
        }
    }
    st.ui.screen_scroll = st.ui.screen_scroll.clamp(0.0, max_scroll);
    let scroll = GLIDE.with(|g| g.step(ui, st.ui.screen_scroll, max_scroll));

    ui.c.clip(list);
    // While the list glides its rows move between pixels; at rest they sit on whole pixels.
    let snap_was = ui.c.set_text_snap(true);
    let most = apps.first().map_or(1, |(_, a)| a.secs.max(1));
    let mut wanted = Vec::new();
    let bar_x = list.x + list.w * 0.45;
    let dur_w = 64.0;
    let bar_w = (list.right() - dur_w - 10.0 - bar_x).max(0.0);
    let base = ui.c.alpha();
    for (i, (key, a)) in apps.iter().enumerate() {
        // Every row's values are kept, in sight or not: one scrolled to
        // later isn't a new one.
        let row = wid_n("screen.app", wid(key));
        if listed && ui.moving_value(mkey(row, 1)).is_none() {
            ui.jump(mkey(row, 1), 0.0);
        }
        let shown = ui.fade(mkey(row, 1), 1.0);
        let at = i as f32 * ROW_H;
        let top = ui.slide(mkey(row, 2), at);
        let fill = ui.slide(mkey(row, 3), (bar_w * a.secs as f32 / most as f32).max(6.0).min(bar_w));
        let lead = ui.fade(mkey(row, 4), f32::from(u8::from(i == 0)));
        let y = list.y + top - scroll;
        if y + ROW_H <= list.y || y >= list.bottom() {
            continue;
        }
        // A row on the move glides between pixels.
        ui.c.set_text_snap(scroll == st.ui.screen_scroll && top == at);
        // Dimmed while on its way: rows that cross don't pile up.
        ui.c.set_alpha(base * shown * (1.0 - 0.6 * ((top - at).abs() / ROW_H).min(1.0)));
        let cy = y + ROW_H / 2.0;
        let icon = Rect::new(list.x, cy - ICON / 2.0, ICON, ICON);
        let got = st.screen_icons.get(key);
        if got.is_none() && !a.path.is_empty() {
            wanted.push((key.clone(), a.path.clone()));
        }
        match got.and_then(Option::as_ref) {
            Some(img) => ui.c.image(img, icon, 4.0),
            None => {
                ui.c.fill_rrect(icon, 4.0, palette::SURFACE_HOVER);
                ui.c.icon(Icon::AppWindow, icon.inset(3.0, 3.0), palette::TEXT_DIM);
            }
        }
        let dur = fmt_dur(a.secs);
        let dur_st = TextStyle::footnote().weight(Weight::Semibold).tabular().right();
        let name_x = icon.right() + 10.0;
        ui.c.text(&a.name, Rect::new(name_x, y, (bar_x - 12.0 - name_x).max(0.0), ROW_H), &TextStyle::body());
        ui.c.fill_rrect(Rect::new(bar_x, cy - 3.0, bar_w, 6.0), 3.0, Color::white(0.08));
        ui.c.fill_rrect(Rect::new(bar_x, cy - 3.0, fill, 6.0), 3.0, Color::lerp(ui.c.painted(Color::white(0.45)), ui.c.painted(st.accent), lead));
        ui.c.text(&dur, Rect::new(list.right() - dur_w, y, dur_w, ROW_H), &dur_st);
    }
    ui.c.set_alpha(base);
    ui.c.set_text_snap(snap_was);
    // Fades where rows are cut off, stronger the more is hidden.
    fade_edge(ui, Rect::new(list.x, list.y, list.w, FADE_H), true, (scroll / FADE_H).min(1.0));
    fade_edge(ui, Rect::new(list.x, list.bottom() - FADE_H, list.w, FADE_H), false, ((max_scroll - scroll) / FADE_H).min(1.0));
    ui.c.unclip();
    if !wanted.is_empty() {
        // Noted as asked right away: one that can't be had isn't asked again.
        st.screen_icons.extend(wanted.iter().map(|(k, _)| (k.clone(), None)));
        st.cmd(Command::ScreenIcons(wanted));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_are_named() {
        let today = days_from_civil(2026, 12, 28);
        assert_eq!(day_label(today, today), "Today");
        assert_eq!(day_label(today - 1, today), "Yesterday");
        assert_eq!(day_label(today - 6, today), "Tue 22 Dec");
    }

    #[test]
    fn the_average_skips_empty_days() {
        assert_eq!(average(&[0, 3600, 0, 7200, 1800]), 4200);
        assert_eq!(average(&[0; 7]), 0);
    }

    #[test]
    fn a_picked_day_stays_its_date() {
        let today = days_from_civil(2026, 12, 28);
        let day = ScreenView::Day(today - 1);
        assert_eq!(current(day, today, 7), day);
        assert_eq!(current(day, today + 5, 7), day, "six days back now");
        assert_eq!(current(day, today + 6, 7), ScreenView::Today, "out of the seven");
        assert_eq!(current(day, today + 6, 90), day);
        assert_eq!(current(day, today + 89, 90), ScreenView::Today);
        assert_eq!(current(day, today - 1, 90), ScreenView::Today);
        assert_eq!(current(ScreenView::Week(0), today, 7), ScreenView::Week(0));
        assert_eq!(current(ScreenView::Week(1), today, 7), ScreenView::Today);
        assert_eq!(current(ScreenView::Week(12), today, 90), ScreenView::Week(12));
        assert_eq!(current(ScreenView::Week(13), today, 90), ScreenView::Today);
    }

    #[test]
    fn weeks_are_named_by_their_dates() {
        let d = |m, day| days_from_civil(2026, m, day);
        assert_eq!(range_label(d(12, 15), d(12, 21)), "15 \u{2013} 21 Dec");
        assert_eq!(range_label(d(11, 28), d(12, 4)), "28 Nov \u{2013} 4 Dec");
    }
}
