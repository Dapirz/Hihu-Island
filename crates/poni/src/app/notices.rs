//! The Notifications add-on, Windows' banners and a notice held back.

use super::*;

impl App {
    pub(super) fn show_held_notice(&mut self, now: f64) {
        if let Some((mut n, at)) = self.st.held.take() {
            // Another app's card held from before Do not disturb came on
            // stays in the recent list only.
            let quiet = self.st.quiet.on() && matches!(n.action, Some(NoticeAction::OpenApp(..)));
            if !quiet && now - at <= crate::state::HELD_MAX_S {
                n.until = now + crate::state::NOTICE_S;
                self.st.notice = Some(n);
            }
        }
    }

    // ------------------------------------------------------------ notifications

    /// Notifications came on (`ask`: by its chip in Settings' tabs row, so
    /// Windows' question comes now) or the app started with it on.
    pub(super) fn start_notify(&mut self, ask: bool) {
        self.st.notify_access = NotifyAccess::Unknown;
        if self.notify.is_none() {
            self.notify = services::notifications::Listener::start(self.sink.clone(), ask);
        }
        self.sync_dnd();
    }

    /// Off: stop listening (dropping the listener stops it), and Windows'
    /// pop-ups come back.
    pub(super) fn stop_notify(&mut self) {
        self.notify = None;
        self.st.notify_access = NotifyAccess::Unknown;
        self.sync_banners();
        self.sync_dnd();
    }

    /// Do not disturb is watched while Notifications listens and follows it.
    pub(super) fn sync_dnd(&mut self) {
        let want = self.notify.is_some() && self.st.notifications_on() && self.st.settings.notifications.follow_dnd && self.selftest.is_none();
        if !want {
            self.dnd = None;
            self.st.quiet = Default::default();
        } else if self.dnd.is_none() {
            let sink = self.sink.clone();
            self.dnd = Some(services::notifications::DndWatch::start(move |on| sink.send(AppEvent::Notify(NotifyEvent::Dnd(on)))));
        }
    }

    /// Say once how many came while Do not disturb was on, when someone is
    /// there to see it (also asked on unlock and when the display wakes).
    pub(super) fn say_quiet_summary(&mut self) {
        if self.session_locked || self.display_off {
            return;
        }
        if let Some(n) = self.st.quiet.take_summary() {
            let notice = pages::notifications::summary_notice(n, self.st.accent, self.st.now);
            self.st.show_or_hold(notice, self.fullscreen_hidden);
        }
    }

    /// Windows' pop-ups hidden for exactly the apps the island shows, while
    /// it can read them and Hide Windows' pop-ups is on; back for the rest.
    pub(super) fn sync_banners(&mut self) {
        let n = &self.st.settings.notifications;
        let want: std::collections::BTreeSet<String> = if self.st.notifications_on() && n.hide_banners && self.st.notify_access == NotifyAccess::Allowed && self.selftest.is_none() {
            let mut want: std::collections::BTreeSet<String> = n.shown().map(str::to_string).collect();
            // Every app: also those Windows knows that haven't sent one since
            // Notifications came on, so their next pop-up is the island's too.
            if n.every_app {
                want.extend(services::banners::known_apps());
            }
            want.retain(|id| !services::banners::keeps_its_popup(id));
            want
        } else {
            Default::default()
        };
        self.banners.set(&want);
    }

    pub(super) fn notify_cmd(&mut self, c: NotifyCmd) {
        match c {
            NotifyCmd::Ask => {
                if let Some(l) = self.notify.as_mut() {
                    l.ask();
                }
            }
            NotifyCmd::Check => {
                if let Some(l) = self.notify.as_mut() {
                    l.check();
                }
            }
            NotifyCmd::OpenWindowsSettings => shell::open_notification_settings(),
        }
    }

    pub(super) fn on_notify(&mut self, ev: NotifyEvent) {
        if !self.st.notifications_on() {
            return;
        }
        match ev {
            NotifyEvent::Access(a) => {
                self.st.notify_access = a;
                if let Some(l) = self.notify.as_mut() {
                    l.follow(a);
                }
                self.sync_banners();
            }
            NotifyEvent::Apps(apps) => {
                let mut changed = false;
                for (id, name) in apps {
                    changed |= self.st.settings.notifications.remember(&id, &name).1;
                }
                if changed {
                    self.st.cmd(Command::SaveSettings);
                }
                self.sync_banners();
            }
            NotifyEvent::Dnd(on) => {
                // One already on its way when the watch ended says nothing.
                if self.dnd.is_some() {
                    pinfo!("notifications: Do not disturb {}", if on { "on" } else { "off" });
                    self.st.quiet.set(on);
                    self.say_quiet_summary();
                }
            }
            NotifyEvent::Photo(id, img) => {
                if id == self.st.notice_card_id {
                    self.st.notice_photo = Some(img);
                    self.request_frame();
                }
            }
            NotifyEvent::Logo(app_id, img) => {
                self.st.notify_logos.insert(app_id, img);
                self.request_frame();
            }
            NotifyEvent::Seen(seen) => {
                let (_, changed) = self.st.settings.notifications.remember(&seen.app_id, &seen.app);
                let shows = self.st.settings.notifications.shows(&seen.app_id);
                if changed {
                    self.st.cmd(Command::SaveSettings);
                    // A new app: its next pop-ups are the island's.
                    self.sync_banners();
                }
                // Nobody would see it: Windows keeps it in its own list.
                if !shows || self.session_locked || self.display_off {
                    return;
                }
                if let Some(n) = pages::notifications::message_notice(&seen, &self.st.settings.notifications, self.st.accent, self.st.now) {
                    // Kept for the recent list, and counted until it's looked at.
                    let title = n.title.clone();
                    self.st.recent.push_front(crate::state::Recent { app_id: seen.app_id.clone(), id: seen.id, app: seen.app.clone(), title, text: n.subtitle.clone(), at: self.st.unix });
                    self.st.recent.truncate(pages::notifications::KEEP);
                    let looking = self.expanded && self.st.page == PageKind::Notifications;
                    if !looking {
                        self.st.recent_unseen = self.st.recent_unseen.saturating_add(1);
                    }
                    // Do not disturb: listed and counted, no card.
                    if self.st.quiet.hold(looking) {
                        if let Some(l) = self.notify.as_ref() {
                            l.logo(&seen.app_id);
                        }
                        return;
                    }
                    // Its sender's picture comes a moment later, if it has one
                    // (one kept behind an earlier held notice asks for none).
                    if self.st.show_or_hold(n, self.fullscreen_hidden) {
                        self.st.notice_card_id = seen.id;
                        self.st.notice_photo = None;
                        if let Some(l) = self.notify.as_ref() {
                            l.pictures(&seen.app_id, seen.id);
                        }
                    }
                }
            }
        }
    }
}
