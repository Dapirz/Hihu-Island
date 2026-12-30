//! Add-ons page, the "+" at the end of the tab row: features only the people
//! who switch them on get (`poni_core::addons`). Most download then; Script
//! reader and System are already in the app and only show their pages
//! (System's readings also run only while it is on).
//!
//! One row per add-on: its icon, its name, what it does (or where its
//! download stands, with a bar while it comes in), its size while it is off,
//! ("Built in" for one with nothing to download), and a switch. The whole
//! row toggles, as in Settings: on downloads the add-on and starts it, off
//! stops it and deletes its files
//! (`Command::SaveSettings`; the app passes the change to `services::addons`).
//! One whose files this build can't get yet stays off and says so
//! (`Status::Unpinned`).
//! Every add-on offered is listed ([`OFFERED`], [`rows`]). From seven rows
//! each is one line: the name, then the line after it.

use crate::commands::Command;
use crate::gfx::TextStyle;
use crate::icons::Icon;
use crate::pages::PageKind;
use crate::state::AppState;
use crate::ui::{wid_n, Ui};
use poni_core::addons::{self, Addon, Status};
use poni_core::geom::{palette, Color, Point, Rect};
use poni_core::names::fmt_bytes;
use std::cell::RefCell;

thread_local! {
    /// The names whose row's words didn't fit, in the page drawn last (the
    /// self-test reads it).
    static CUT: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
}

pub fn cut_rows() -> Vec<&'static str> {
    CUT.with_borrow(|c| c.clone())
}

const INTRO_H: f32 = 18.0;
const ROWS_Y: f32 = 28.0;
/// Five rows fit the island's height (the System page's 256 DIPs), so the
/// window never grows for this page; a sixth packs them closer ([`row_h`]),
/// and from seven each row is one line (rows under [`TWO_LINES`]).
const ROW_H: f32 = 45.0;
const MAX_H: f32 = 256.0;
const BADGE: f32 = 36.0;
const BADGE_COMPACT: f32 = 30.0;
const TEXT_X: f32 = 48.0;
/// A row's hover wash reaches this far past its contents (as in Settings).
const ROW_BLEED: f32 = 8.0;
const SWITCH_W: f32 = 30.0;
const SWITCH_H: f32 = 18.0;
const BAR_H: f32 = 3.0;
/// Rows shorter than this (seven or more of them: 32 DIPs and less, where two
/// lines would overlap) put the line after the name.
const TWO_LINES: f32 = 33.0;
const BADGE_ONE_LINE: f32 = 24.0;
/// Between the name and the line after it, on a one-line row.
const LINE_GAP: f32 = 10.0;
/// The shortest download bar worth drawing after a one-line row's words.
const BAR_MIN: f32 = 24.0;

/// The add-ons this app has, in the page's order: all of them.
pub const OFFERED: &[&Addon] = &addons::ALL;

pub fn height(st: &AppState) -> f32 {
    let n = rows(st).len();
    ROWS_Y + n as f32 * row_h(n)
}

/// The page's rows: every add-on offered.
fn rows(_st: &AppState) -> Vec<&'static Addon> {
    OFFERED.to_vec()
}

fn row_h(n: usize) -> f32 {
    ((MAX_H - ROWS_Y) / n.max(1) as f32).floor().min(ROW_H)
}

/// Where `a` stands: its own switch and download.
fn status(st: &AppState, a: &Addon) -> Status {
    st.addon(a.id)
}

/// Each add-on's icon on its badge.
fn icon(a: &Addon) -> Icon {
    match a.id {
        "sholat" => Icon::Moon,
        "ja" => Icon::Lyrics,
        "script" => Icon::Script,
        "tasks" => Icon::ListChecks,
        "focus" => Icon::Timer,
        "notifications" => Icon::Bell,
        "clipboard" => PageKind::Clipboard.icon(),
        "screentime" => PageKind::Screentime.icon(),
        "ping" => Icon::Signal,
        "netspeed" => Icon::UpDown,
        _ => Icon::Addons,
    }
}

pub fn draw(ui: &mut Ui, st: &mut AppState, area: Rect) {
    let intro = "Every feature's switch. Off, it doesn't run and its download or history goes.";
    ui.c.text(intro, Rect::new(area.x, area.y, area.w, INTRO_H), &TextStyle::footnote().color(palette::TEXT_DIM));
    // The last row's hover wash meets the Pill card's rounded corners.
    let card = super::card::pill_card(st, area);
    let rows = rows(st);
    let h = row_h(rows.len());
    CUT.with_borrow_mut(Vec::clear);
    for (i, a) in rows.iter().enumerate() {
        let row = Rect::new(area.x, area.y + ROWS_Y + i as f32 * h, area.w, h);
        let (clicked, setup) = addon_row(ui, st, row, i, a, card);
        if setup {
            st.cmd(Command::NotifySetup);
        } else if clicked {
            let on = status(st, a).is_on();
            if !st.addon_click(a.id, on) {
                // Its first click: the row asks for one more.
            } else if !on && !a.pinned() {
                // This build can't get its files: it stays off, and its line says why.
                st.addons.insert(a.id, Status::Unpinned);
            } else {
                st.settings.set_addon(a.id, !on);
                st.cmd(Command::SaveSettings);
            }
        }
    }
}

/// Returns whether the row was clicked, and its "Set up" button. `card`: the
/// Pill card (`card::pill_card`).
fn addon_row(ui: &mut Ui, st: &AppState, r: Rect, i: usize, a: &Addon, card: Option<(Rect, f32)>) -> (bool, bool) {
    let status = status(st, a);
    let accent = st.accent;
    let hit = Rect::new(r.x - ROW_BLEED, r.y + 2.0, r.w + 2.0 * ROW_BLEED, r.h - 4.0);
    let resp = ui.button(wid_n("addons.row", i as u64), hit);
    let lit = ui.wash(wid_n("addons.row", i as u64), resp.hovered, false);
    if resp.pressed || lit > 0.0 {
        super::card::fill_box(ui, card, hit, 10.0, Color::white(if resp.pressed { 0.10 } else { 0.06 * lit }));
    }
    let cy = r.center().y;
    // Six rows sit closer: a smaller badge, the text centred in the row;
    // eight are a line each.
    let one_line = r.h < TWO_LINES;
    let (badge, dy) = if one_line {
        // Eleven rows are 20 DIPs: the badge keeps a DIP clear above and below.
        (BADGE_ONE_LINE.min(r.h - 2.0), 0.0)
    } else if r.h < ROW_H {
        (BADGE_COMPACT, ((r.h - ROW_H) / 2.0).round())
    } else {
        (BADGE, 0.0)
    };
    let sw = Rect::new(r.right() - SWITCH_W, cy - SWITCH_H / 2.0, SWITCH_W, SWITCH_H);
    let k = ui.fade(wid_n("addons.switch", i as u64), f32::from(u8::from(status.is_on())));
    // The icon takes the accent with the switch; off, it is grey.
    ui.c.fill_circle(Point::new(r.x + BADGE / 2.0, cy), badge / 2.0, Color::lerp(Color::white(0.10), accent.with_alpha(0.18), k));
    let glyph = if one_line { 14.0f32.min(r.h - 8.0) } else { 18.0 };
    ui.c.icon(icon(a), Rect::from_center(Point::new(r.x + BADGE / 2.0, cy), glyph, glyph), Color::lerp(palette::TEXT_DIM, accent, k));
    crate::pages::settings::draw_switch(ui.c, sw, k, accent);
    let edge = sw.x;
    // The size, while there is a choice to make.
    let mut text_right = edge - 16.0;
    if status == Status::Off {
        let size = if a.downloads() { fmt_bytes(a.size()) } else { "Built in".to_string() };
        let style = TextStyle::footnote().color(palette::TEXT_DIM).right();
        let w = ui.c.measure(&size, &style, 200.0).0.ceil();
        ui.c.text(&size, Rect::new(edge - 10.0 - w, r.y, w, r.h), &style);
        text_right = edge - 10.0 - w - 16.0;
    }
    // Notifications this copy can't read yet, with the script that fixes it.
    let unset = a.id == poni_core::addons::NOTIFICATIONS.id && !st.notify_can;
    let mut setup = false;
    if unset && st.notify_setup {
        let w = ui.pill_width("Set up", false, true);
        // Inside the row's own click area.
        let h = crate::ui::PILL_SMALL.min(hit.h);
        let pr = Rect::new(text_right - w + 6.0, cy - h / 2.0, w, h);
        setup = ui.pill(crate::ui::wid("addons.setup"), pr, "Set up", None, crate::ui::PillStyle::UtilityAccent(accent)).clicked;
        text_right = pr.x - 10.0;
    }

    let x = r.x + TEXT_X;
    let w = (text_right - x).max(0.0);
    let armed = st.addon_armed(a.id);
    let line_color = if armed || status == Status::Failed { palette::ORANGE } else { palette::TEXT_DIM };
    // A built-in one says what it does, on or off; Notifications says how to
    // set it up when this copy can't read notifications.
    let line = if armed {
        crate::state::ARMED_LINE.to_string()
    } else if unset && st.notify_setup {
        "Not set up yet.".to_string()
    } else if unset {
        "Set it up from the Start menu first.".to_string()
    } else if !a.downloads() {
        a.blurb.to_string()
    } else {
        status.line(a)
    };
    let footnote = TextStyle::footnote().color(line_color);
    let title_w = ui.c.measure(a.title, &TextStyle::headline(), 400.0).0.ceil();
    let line_w = ui.c.measure(&line, &footnote, 2000.0).0;
    let (bar, room) = if one_line {
        // The name, then the line after it while there is room, then the
        // download's bar in what is left: under the words it would cross
        // their tails.
        let title_w = title_w.min(w);
        ui.c.text(a.title, Rect::new(x, r.y, title_w + 1.0, r.h), &TextStyle::headline());
        let lx = x + title_w + LINE_GAP;
        if text_right > lx {
            ui.c.text(&line, Rect::new(lx, r.y, text_right - lx, r.h), &footnote);
        }
        let bx = lx + line_w.ceil() + LINE_GAP;
        let bar = (text_right - bx >= BAR_MIN).then(|| Rect::new(bx, cy - BAR_H / 2.0, text_right - bx, BAR_H));
        (bar, text_right - lx)
    } else {
        ui.c.text(a.title, Rect::new(x, r.y + 3.0 + dy, w, 20.0), &TextStyle::headline());
        ui.c.text(&line, Rect::new(x, r.y + 22.0 + dy, w, 17.0), &footnote);
        (Some(Rect::new(x, r.y + 40.0 + dy, w, BAR_H)), w)
    };
    if title_w > w || line_w > room {
        CUT.with_borrow_mut(|c| c.push(a.title));
    }
    if let (Some(p), Some(bar)) = (status.progress(), bar) {
        ui.c.fill_rrect(bar, BAR_H / 2.0, palette::TRACK);
        if p > 0.0 {
            ui.c.fill_rrect(Rect::new(bar.x, bar.y, (bar.w * p).max(BAR_H), BAR_H), BAR_H / 2.0, accent);
        }
    }
    (resp.clicked && !setup, setup)
}

#[cfg(test)]
mod tests {
    use super::*;
    use poni_core::settings::Settings;
    use poni_core::store::Store;

    #[test]
    fn every_add_on_has_its_own_icon() {
        for a in OFFERED {
            assert!(icon(a) != Icon::Addons, "{} falls to the Add-ons page's icon", a.id);
        }
    }

    #[test]
    fn every_row_offered_fits_the_page() {
        let st = AppState::new(Settings::default(), Store::default());
        assert!(height(&st) <= MAX_H, "the window never grows for this page");
        // Six rows at most now: each has room for its two lines; past seven
        // they'd be a line each, with the badges kept apart.
        let h = row_h(rows(&st).len());
        assert!(h >= TWO_LINES || BADGE_ONE_LINE.min(h - 2.0) + 2.0 <= h, "{h} DIPs: the badges keep apart");
    }
}
