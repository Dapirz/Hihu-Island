//! The Clock look as a row of what was picked (Settings > Island > Island at
//! rest): the time, the network add-ons' numbers, the date, the next prayer
//! and, at the right end, the battery as the theme's family draws it (Pill:
//! percentage and glyph; Classic: a bolt while charging, the percentage when
//! low). With the time alone (no date, no prayer) the looks draw as they
//! always have, so this takes over only when something else is picked
//! ([`on`]). With nothing at all to show, the island rests as Minimal
//! ([`style`]).
//!
//! Only what the app already keeps: the minute tick redraws it, which is also
//! when a prayer's time passes (they fall on whole minutes).

use crate::activities::{self, ClockBadge};
use crate::gfx::{TextStyle, Weight};
use crate::icons::Icon;
use crate::island::Geom;
use crate::pill::{self, idle};
use crate::state::AppState;
use crate::ui::Ui;
use poni_core::datetime::{fmt_clock, fmt_date_short};
use poni_core::geom::{palette, Color, Rect};
use poni_core::prayer;
use poni_core::settings::{IdleStyle, PrayerFollow};
use std::cell::{Cell, RefCell};

/// Between the row's items.
const GAP: f32 = 10.0;
/// Content keeps this far in from each end.
const SIDE: f32 = 16.0;
/// Before the battery: the Pill family's own wider gap; Classic's bolt and
/// percentage sit with the rest.
const PILL_MID: f32 = 16.0;
/// No narrower than the time alone's island.
const MIN_W: f32 = 84.0;
const DIM: Color = Color::white(0.55);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Battery {
    Pill(u8, bool),
    Classic(ClockBadge),
}

/// What the row holds, left to right.
struct Parts {
    time: Option<String>,
    /// The network add-ons' slot width (0: neither shows).
    net: f32,
    date: Option<String>,
    prayer: Option<String>,
    battery: Option<Battery>,
}

impl Parts {
    fn empty(&self) -> bool {
        self.time.is_none() && self.net == 0.0 && self.date.is_none() && self.prayer.is_none() && self.battery.is_none()
    }
}

/// What the measured width belongs to: the same parts, with other minutes in
/// them, keep it until they are measured again.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    pill: bool,
    h24: bool,
    time: bool,
    net: u32,
    date: bool,
    prayer: bool,
    battery: u8,
}

/// The next prayer's words, worked out once a minute for one place.
#[derive(Clone, PartialEq)]
struct PrayerKey {
    minute: i64,
    lat: u64,
    lng: u64,
    follow: PrayerFollow,
    id: String,
}

thread_local! {
    /// The width the row measured when it was last drawn (as the status bar
    /// hugs its own: the island's size is asked for without a canvas).
    static WIDTH: Cell<Option<(Shape, f32)>> = const { Cell::new(None) };
    static PRAYER: RefCell<Option<(PrayerKey, Option<String>)>> = const { RefCell::new(None) };
}

/// Whether the closed island rests as the Clock look (outside Diorama's
/// picture).
fn clock_like(st: &AppState) -> bool {
    !pill::diorama::shows(st) && pill::status::shown(st.settings.theme, st.settings.idle_style) == IdleStyle::Clock
}

/// "Ashar 15:24", as the Prayer page writes it; None while it isn't picked
/// or Prayer times has nothing to say.
fn prayer_text(st: &AppState) -> Option<String> {
    if !st.settings.idle_prayer || !st.prayer_on() {
        return None;
    }
    let (lat, lng) = st.prayer_point()?;
    let now = st.prayer_now();
    let key = PrayerKey {
        minute: now.div_euclid(60),
        lat: lat.to_bits(),
        lng: lng.to_bits(),
        follow: st.settings.prayer.follow,
        id: st.prayer.place.as_ref()?.id.clone(),
    };
    if let Some(text) = PRAYER.with(|c| c.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, t)| t.clone())) {
        return text;
    }
    let text = st.prayer_site().and_then(|site| prayer::next_prayer(&site, now).map(|n| format!("{} {}", n.prayer.name(), site.hhmm(n.at))));
    PRAYER.with(|c| *c.borrow_mut() = Some((key, text.clone())));
    text
}

fn parts(st: &AppState) -> Parts {
    let s = &st.settings;
    let battery = if pill::on(s.theme) {
        idle::battery_state(st).map(|(p, c)| Battery::Pill(p, c))
    } else {
        activities::clock_badge(st).map(Battery::Classic)
    };
    Parts {
        time: s.idle_time.then(|| fmt_clock(&st.local, s.use_24h)),
        net: activities::net_slot_w(st),
        date: s.idle_date.then(|| fmt_date_short(&st.local)),
        prayer: prayer_text(st),
        battery,
    }
}

/// The idle look the closed island draws: the one picked, but Minimal where
/// the Clock look has nothing to show.
pub fn style(st: &AppState) -> IdleStyle {
    if clock_like(st) && !st.settings.idle_time && parts(st).empty() {
        IdleStyle::Minimal
    } else {
        st.settings.idle_style
    }
}

/// Whether the row takes the Clock look's place: anything but the time with
/// its usual companions.
pub fn on(st: &AppState) -> bool {
    clock_like(st) && (!st.settings.idle_time || st.settings.idle_date || prayer_text(st).is_some()) && !parts(st).empty()
}

fn shape(st: &AppState, p: &Parts) -> Shape {
    Shape {
        pill: pill::on(st.settings.theme),
        h24: st.settings.use_24h,
        time: p.time.is_some(),
        net: p.net.to_bits(),
        date: p.date.is_some(),
        prayer: p.prayer.is_some(),
        battery: match p.battery {
            None => 0,
            Some(Battery::Pill(..)) => 1,
            Some(Battery::Classic(ClockBadge::Charging)) => 2,
            Some(Battery::Classic(ClockBadge::Low(_))) => 3,
        },
    }
}

/// The left group's width: its items with [`GAP`] between them.
fn group_w(items: &[f32]) -> f32 {
    let shown = items.iter().filter(|w| **w > 0.0);
    shown.clone().sum::<f32>() + GAP * shown.count().saturating_sub(1) as f32
}

fn mid(pill: bool) -> f32 {
    if pill {
        PILL_MID
    } else {
        GAP
    }
}

/// The island's width for a left group and a battery this wide: whole DIP
/// pairs, so the centred body keeps crisp edges.
fn width(pill: bool, left: f32, battery: f32) -> f32 {
    let between = if left > 0.0 && battery > 0.0 { mid(pill) } else { 0.0 };
    let w = (2.0 * SIDE + left + between + battery).max(MIN_W);
    (w / 2.0).ceil() * 2.0
}

/// A first guess before anything was measured, on the wide side.
fn estimate(pill: bool, p: &Parts) -> f32 {
    let chars = |s: &Option<String>, each: f32| s.as_ref().map_or(0.0, |s| s.chars().count() as f32 * each);
    let left = group_w(&[chars(&p.time, 9.0), p.net, chars(&p.date, 7.4), chars(&p.prayer, 7.4)]);
    let battery = match p.battery {
        None => 0.0,
        Some(Battery::Pill(..)) => 36.0 + 6.0 + idle::BATTERY_W,
        Some(Battery::Classic(ClockBadge::Charging)) => activities::BOLT_VISIBLE,
        Some(Battery::Classic(ClockBadge::Low(_))) => 28.0,
    };
    width(pill, left, battery)
}

pub fn geom(st: &AppState) -> Geom {
    let p = parts(st);
    let key = shape(st, &p);
    let w = WIDTH.with(|w| w.get()).filter(|(k, _)| *k == key).map_or_else(|| estimate(key.pill, &p), |(_, w)| w);
    if key.pill {
        Geom::new(w, 32.0, 16.0)
    } else {
        Geom::new(w, 30.0, 14.0)
    }
}

pub fn draw(ui: &mut Ui, st: &AppState, body: Rect) {
    let p = parts(st);
    let key = shape(st, &p);
    let time_st = if key.pill { TextStyle::headline() } else { TextStyle::body().weight(Weight::Semibold) }.tabular().color(Color::white(1.0));
    let dim_st = TextStyle::body().weight(Weight::Medium).tabular().color(DIM);
    let mut size = |s: &Option<String>, style: &TextStyle| s.as_ref().map_or(0.0, |s| ui.c.measure(s, style, 400.0).0.ceil());
    let tw = size(&p.time, &time_st);
    let dw = size(&p.date, &dim_st);
    let pw = size(&p.prayer, &dim_st);

    // The battery's own words and width.
    let (pct, pct_st, bw) = match p.battery {
        None => (String::new(), dim_st, 0.0),
        Some(Battery::Pill(percent, _)) => {
            let s = format!("{percent}%");
            let style = dim_st;
            let w = ui.c.measure(&s, &style, 200.0).0.ceil();
            (s, style, w + 6.0 + idle::BATTERY_W)
        }
        Some(Battery::Classic(ClockBadge::Charging)) => (String::new(), dim_st, activities::BOLT_VISIBLE),
        Some(Battery::Classic(ClockBadge::Low(percent))) => {
            let s = format!("{percent}%");
            let style = TextStyle::footnote().weight(Weight::Semibold).tabular().color(palette::RED);
            let w = ui.c.measure(&s, &style, 100.0).0.ceil();
            (s, style, w)
        }
    };

    let left = group_w(&[tw, p.net, dw, pw]);
    // Spread to the two ends with a battery, else in the middle (the island's
    // extra width under the pointer, or in a card, goes between or around).
    let both = left > 0.0 && bw > 0.0;
    let mut x = if both { body.x + SIDE } else { body.center().x - left / 2.0 };
    let text = |ui: &mut Ui, x: &mut f32, s: &str, w: f32, style: &TextStyle| {
        ui.c.text(s, Rect::new(*x, body.y, w + 2.0, body.h), style);
        *x += w + GAP;
    };
    if let Some(s) = &p.time {
        text(ui, &mut x, s, tw, &time_st);
    }
    if p.net > 0.0 {
        // In the middle of its slot, so the gaps either side of it match.
        let nw = activities::net_w(ui, st);
        activities::draw_net(ui, st, Rect::new(x + (p.net - nw).max(0.0) / 2.0, body.y, p.net, body.h), false);
        x += p.net + GAP;
    }
    if let Some(s) = &p.date {
        text(ui, &mut x, s, dw, &dim_st);
    }
    if let Some(s) = &p.prayer {
        text(ui, &mut x, s, pw, &dim_st);
    }

    let cy = body.center().y;
    let bx = if both { body.right() - SIDE - bw } else { body.center().x - bw / 2.0 };
    match p.battery {
        None => {}
        Some(Battery::Pill(percent, charging)) => {
            let glyph = Rect::new(bx + bw - idle::BATTERY_W, cy - idle::BATTERY_H / 2.0, idle::BATTERY_W, idle::BATTERY_H);
            idle::battery(ui, glyph, percent, charging);
            ui.c.text(&pct, Rect::new(bx, body.y, bw - idle::BATTERY_W - 4.0, body.h), &pct_st);
        }
        Some(Battery::Classic(ClockBadge::Charging)) => {
            let r = Rect::new(bx - activities::BOLT_INSET, cy - activities::BOLT / 2.0, activities::BOLT, activities::BOLT);
            ui.c.icon(Icon::Bolt, r, palette::GREEN);
        }
        Some(Battery::Classic(ClockBadge::Low(_))) => ui.c.text(&pct, Rect::new(bx, body.y, bw + 2.0, body.h), &pct_st),
    }

    // Hug what was just measured from the next frame on.
    let want = width(key.pill, left, bw);
    if WIDTH.with(|w| w.replace(Some((key, want)))) != Some((key, want)) {
        ui.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::PowerState;
    use poni_core::settings::{IdleBattery, Settings, Theme};
    use poni_core::store::Store;

    const THEMES: [Theme; 7] = [Theme::Classic, Theme::Smoke, Theme::Glass, Theme::Pill, Theme::Diorama, Theme::EdgeLight, Theme::Aurora];

    fn state(theme: Theme) -> AppState {
        let mut st = AppState::new(Settings { theme, idle_battery: IdleBattery::On, ..Settings::default() }, Store::default());
        st.power = PowerState { has_battery: true, percent: 76, charging: true, on_ac: true, saver: false };
        st.local.hour = 23;
        st.local.minute = 59;
        st
    }

    fn resting(st: &AppState) -> Geom {
        activities::geom(&activities::Mode::Idle, st)
    }

    #[test]
    fn the_battery_choice_says_when_it_shows() {
        let mut st = state(Theme::Pill);
        // (percent, charging, plugged in) and whether On, Unplugged, Low, Off show it.
        let cases = [
            ((76, true, true), [true, false, false, false]),
            // Full on the charger: Windows clears the charging flag.
            ((100, false, true), [true, false, false, false]),
            ((76, false, false), [true, true, false, false]),
            ((21, false, false), [true, true, false, false]),
            ((20, false, false), [true, true, true, false]),
            ((15, true, true), [true, false, false, false]),
        ];
        for ((percent, charging, on_ac), shows) in cases {
            st.power = PowerState { has_battery: true, percent, charging, on_ac, saver: false };
            for (choice, want) in [IdleBattery::On, IdleBattery::Unplugged, IdleBattery::Low, IdleBattery::Off].into_iter().zip(shows) {
                st.settings.idle_battery = choice;
                assert_eq!(idle::battery_state(&st).is_some(), want, "{choice:?} at {percent} % charging {charging} on AC {on_ac}");
            }
        }
        st.power.has_battery = false;
        st.settings.idle_battery = IdleBattery::On;
        assert_eq!(idle::battery_state(&st), None);
    }

    #[test]
    fn with_the_battery_off_the_island_closes_the_gap() {
        for theme in THEMES {
            let mut st = state(theme);
            let with = resting(&st);
            st.settings.idle_battery = IdleBattery::Off;
            let off = resting(&st);
            let mut none = state(theme);
            none.power.has_battery = false;
            assert_eq!(off, resting(&none), "{theme:?}: as a PC without one");
            // Diorama's picture is one length with a bolt or without.
            if theme != Theme::Diorama {
                assert!(off.w < with.w, "{theme:?}: {} < {}", off.w, with.w);
            }
        }
        let mut st = state(Theme::Pill);
        st.settings.idle_style = IdleStyle::Status;
        st.volume.known = true;
        let with = resting(&st);
        st.settings.idle_battery = IdleBattery::Off;
        assert!(resting(&st).w < with.w, "status: {} < {}", resting(&st).w, with.w);
    }

    #[test]
    fn the_time_alone_keeps_todays_layout_and_the_date_adds_the_row() {
        for theme in THEMES {
            let mut st = state(theme);
            assert!(!on(&st), "{theme:?}");
            let plain = resting(&st);
            st.settings.idle_date = true;
            assert_eq!(on(&st), theme != Theme::Diorama, "{theme:?}");
            if theme != Theme::Diorama {
                assert!(resting(&st).w > plain.w, "{theme:?}");
            }
        }
        // Only the Clock look: Eyes, Minimal, Hidden and Status don't change.
        for look in [IdleStyle::Eyes, IdleStyle::Minimal, IdleStyle::Hidden, IdleStyle::Status] {
            let mut st = state(Theme::Pill);
            st.settings.idle_style = look;
            st.settings.idle_date = true;
            st.settings.idle_time = false;
            assert!(!on(&st), "{look:?}");
            assert_eq!(style(&st), look);
        }
    }

    #[test]
    fn with_nothing_to_show_it_rests_as_minimal() {
        for theme in THEMES.into_iter().filter(|t| *t != Theme::Diorama) {
            let mut st = state(theme);
            st.settings.idle_time = false;
            st.settings.idle_battery = IdleBattery::Off;
            assert_eq!(style(&st), IdleStyle::Minimal, "{theme:?}");
            let got = resting(&st);
            st.settings.idle_time = true;
            st.settings.idle_style = IdleStyle::Minimal;
            assert_eq!(got, resting(&st), "{theme:?}");
        }
        // The battery alone is still something.
        let mut st = state(Theme::Pill);
        st.settings.idle_time = false;
        assert!(on(&st) && style(&st) == IdleStyle::Clock);
    }

    #[test]
    fn the_row_is_never_narrower_than_what_it_holds() {
        for pill in [false, true] {
            for left in [0.0, 30.0, 111.5, 400.0] {
                for battery in [0.0, 6.4, 63.5] {
                    let between = if left > 0.0 && battery > 0.0 { mid(pill) } else { 0.0 };
                    let w = width(pill, left, battery);
                    assert!(w >= 2.0 * SIDE + left + between + battery && w >= MIN_W && w % 2.0 == 0.0, "{pill} {left} {battery}: {w}");
                }
            }
        }
        assert_eq!(group_w(&[40.0, 0.0, 70.0, 0.0]), 40.0 + GAP + 70.0);
        assert_eq!(group_w(&[0.0, 0.0]), 0.0);
    }

    #[test]
    fn the_next_prayer_is_in_the_row_while_prayer_times_is_on() {
        let mut st = state(Theme::Pill);
        st.settings.idle_prayer = true;
        assert_eq!(prayer_text(&st), None, "add-on off");
        assert!(!on(&st));
        st.addons.insert(poni_core::addons::PRAYER_TIMES.id, poni_core::addons::Status::Ready);
        let places = r#"{"places":[{"id":"jakarta","label":"Kota Jakarta","kind":"kota","prov":"DKI Jakarta","lat":-6.1833,"lng":106.8333,"tz":"Asia/Jakarta"}]}"#;
        let list = prayer::PlaceList::parse(places).unwrap();
        st.prayer.place = list.find("jakarta").cloned();
        st.prayer.places = Some(std::sync::Arc::new(list));
        let site = st.prayer_site().unwrap();
        let times = prayer::day_times(&site, 20_000).unwrap();
        st.unix = times.ashar - 60;
        assert_eq!(prayer_text(&st), Some(format!("Ashar {}", site.hhmm(times.ashar))));
        assert!(on(&st));
        // At its own minute the next one takes its place.
        st.unix = times.ashar;
        assert_eq!(prayer_text(&st), Some(format!("Maghrib {}", site.hhmm(times.maghrib))));
        // After Isya: tomorrow's Subuh.
        st.unix = times.isya + 60;
        assert!(prayer_text(&st).unwrap().starts_with("Subuh "));
    }
}
