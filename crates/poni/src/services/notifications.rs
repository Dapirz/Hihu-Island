//! Other apps' notifications for Notifications, through Windows'
//! notification listener (`Windows.UI.Notifications.Management`).
//!
//! Windows lets only an app with a package identity listen (the capability
//! is in installer/identity/AppxManifest.xml), so the download from GitHub
//! offers no Notifications (`AppState::notify_can`). In the Store copy it's
//! on by default: the page's Allow, or switching it back on in Settings'
//! tabs row, asks Windows once (its question needs the UI thread); once
//! it's allowed, the
//! listener's NotificationChanged event brings each new notification on a
//! thread of Windows' own, and its app and words go to the UI thread as
//! `AppEvent::Notify`. Every answer from Windows reaches the UI thread as
//! `NotifyEvent::Access`, which the app hands back to [`Listener::follow`]. Nothing polls and no thread of ours waits, so it
//! costs nothing at rest; nothing is written down
//! (`poni_core::notifications` decides what the notice says).
//!
//! [`DndWatch`] is the other half: Windows' Do not disturb, for Follow Do
//! not disturb. It needs no package and no permission.

use crate::events::{AppEvent, EventSink};
use crate::state::NotifyAccess;
use poni_core::notifications::Seen;
use windows::core::Result;
use windows::Foundation::{AsyncOperationCompletedHandler, AsyncStatus, EventRegistrationToken, TypedEventHandler};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use std::sync::{Arc, Mutex, MutexGuard};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, ToastNotificationManager, ToastNotificationManagerForUser, ToastNotificationMode, UserNotification, UserNotificationChangedEventArgs,
    UserNotificationChangedKind,
};

/// What the listener tells the UI thread.
#[derive(Debug)]
pub enum NotifyEvent {
    /// What Windows allows now (the app passes it to [`Listener::follow`]).
    Access(NotifyAccess),
    /// The apps with notifications in Windows' list when listening began
    /// (id, name), so the page lists them before they send a new one.
    Apps(Vec<(String, String)>),
    /// A new notification.
    Seen(Seen),
    /// Windows' Do not disturb is on (or priority only, alarms only) or off.
    Dnd(bool),
    /// Who a notification is from, as its own picture (its id): the
    /// sender's photo for the card, where the toast has one on the PC.
    Photo(u32, crate::gfx::Image),
    /// An app's logo (its AppUserModelID), for the notification card;
    /// fetched once per app, the first time it sends one.
    Logo(String, crate::gfx::Image),
}

/// The listener while Notifications is on (None without a package).
pub struct Listener {
    listener: UserNotificationListener,
    token: Option<EventRegistrationToken>,
    sink: EventSink,
}

impl Listener {
    /// Look at what Windows allows and listen if it lets us; `ask`: the
    /// person just switched Notifications on, so Windows' question comes now
    /// (at a start with it on, the page offers Allow instead).
    /// None, with the reason sent, when this copy can't listen at all.
    pub fn start(sink: EventSink, ask: bool) -> Option<Self> {
        if !crate::autostart::packaged() {
            crate::pinfo!("notifications: no package identity, so Windows won't let this copy listen");
            sink.send(AppEvent::Notify(NotifyEvent::Access(NotifyAccess::NoPackage)));
            return None;
        }
        let listener = match UserNotificationListener::Current() {
            Ok(l) => l,
            Err(e) => {
                crate::pwarn!("notifications: no listener: {e}");
                sink.send(AppEvent::Notify(NotifyEvent::Access(NotifyAccess::Failed)));
                return None;
            }
        };
        let mut me = Self { listener, token: None, sink };
        match me.access() {
            NotifyAccess::Ask if ask => me.ask(),
            a => me.tell(a),
        }
        Some(me)
    }

    /// What Windows says now (`Ask` for "not asked yet").
    fn access(&self) -> NotifyAccess {
        match self.listener.GetAccessStatus() {
            Ok(s) => access_of(s, false),
            Err(e) => {
                crate::pwarn!("notifications: access unreadable: {e}");
                NotifyAccess::Failed
            }
        }
    }

    /// Ask Windows (its question). On the UI thread: Windows wants it there.
    /// The answer comes back as `NotifyEvent::Access`.
    pub fn ask(&mut self) {
        let op = match self.listener.RequestAccessAsync() {
            Ok(op) => op,
            Err(e) => {
                crate::pwarn!("notifications: couldn't ask Windows: {e}");
                self.tell(NotifyAccess::Failed);
                return;
            }
        };
        self.sink.send(AppEvent::Notify(NotifyEvent::Access(NotifyAccess::Asking)));
        let sink = self.sink.clone();
        let done = op.SetCompleted(&AsyncOperationCompletedHandler::new(move |op, status| {
            let access = match (status, op.map(|o| o.GetResults())) {
                (AsyncStatus::Completed, Some(Ok(s))) => access_of(s, true),
                _ => NotifyAccess::Failed,
            };
            crate::pinfo!("notifications: Windows answered {access:?}");
            sink.send(AppEvent::Notify(NotifyEvent::Access(access)));
            Ok(())
        }));
        if let Err(e) = done {
            crate::pwarn!("notifications: no answer will come: {e}");
            self.tell(NotifyAccess::Failed);
        }
    }

    /// Look again (the page opened): the person may have changed it in
    /// Windows' settings meanwhile.
    pub fn check(&mut self) {
        let a = self.access();
        self.tell(a);
    }

    /// Pass what Windows allows to the UI thread, which hands it to `follow`.
    fn tell(&self, access: NotifyAccess) {
        self.sink.send(AppEvent::Notify(NotifyEvent::Access(access)));
    }

    /// Do what Windows allows (the app calls it for each `NotifyEvent::Access`):
    /// listen once it's allowed, stop if it no longer is. Sends nothing back
    /// unless listening fails.
    pub fn follow(&mut self, access: NotifyAccess) {
        match access {
            NotifyAccess::Allowed => self.listen(),
            NotifyAccess::Asking => {}
            _ => self.stop(),
        }
    }

    /// Start hearing new notifications, and list the apps already in
    /// Windows' list for the page (once, on a thread of its own).
    fn listen(&mut self) {
        if self.token.is_some() {
            return;
        }
        let sink = self.sink.clone();
        let handler = TypedEventHandler::<UserNotificationListener, UserNotificationChangedEventArgs>::new(move |sender, args| {
            let (Some(listener), Some(args)) = (sender.as_ref(), args.as_ref()) else { return Ok(()) };
            if args.ChangeKind()? != UserNotificationChangedKind::Added {
                return Ok(());
            }
            // One that can't be read (gone already, no words) is skipped.
            let n = listener.GetNotification(args.UserNotificationId()?);
            match n.as_ref().map_err(|e| e.clone()).and_then(read) {
                // Its logo and sender's picture only once the app shows it
                // (`Listener::pictures`): not for apps the island leaves out.
                Ok(mut seen) => {
                    seen.id = args.UserNotificationId().unwrap_or(0);
                    sink.send(AppEvent::Notify(NotifyEvent::Seen(seen)));
                }
                Err(e) => crate::pinfo!("notifications: one skipped: {e}"),
            }
            Ok(())
        });
        match self.listener.NotificationChanged(&handler) {
            Ok(token) => {
                crate::pinfo!("notifications: listening");
                self.token = Some(token);
            }
            Err(e) => {
                crate::pwarn!("notifications: couldn't listen: {e}");
                self.tell(NotifyAccess::Failed);
                return;
            }
        }
        let sink = self.sink.clone();
        let spawned = std::thread::Builder::new().name("poni-notify-apps".into()).spawn(move || {
            // `.get()` waits, so it runs here, never on the UI thread. The
            // listener is the UI thread's object, which can't be used from
            // another thread unmarshalled (RPC_E_WRONG_THREAD): this thread
            // joins the multithreaded apartment and asks for its own.
            let com = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
            let apps = UserNotificationListener::Current().and_then(|l| l.GetNotificationsAsync(NotificationKinds::Toast)).and_then(|op| op.get()).and_then(|list| {
                let mut apps: Vec<(String, String)> = Vec::new();
                for i in 0..list.Size()? {
                    if let Ok((id, name)) = list.GetAt(i).and_then(|n| app_of(&n)) {
                        if !apps.iter().any(|a| a.0 == id) {
                            apps.push((id, name));
                        }
                    }
                }
                Ok(apps)
            });
            match apps {
                Ok(apps) => sink.send(AppEvent::Notify(NotifyEvent::Apps(apps))),
                Err(e) => crate::pinfo!("notifications: Windows' list unreadable: {e}"),
            }
            if com.is_ok() {
                unsafe { windows::Win32::System::Com::CoUninitialize() };
            }
        });
        if let Err(e) = spawned {
            crate::pwarn!("notifications: no thread to list the apps on: {e}");
        }
    }

    /// The app's logo alone, for one that only goes in the recent list.
    pub fn logo(&self, app_id: &str) {
        fetch_logo(app_id.to_string(), self.sink.clone());
    }

    /// A notification the island shows: fetch its app's logo (once per app)
    /// and its sender's picture, each on a thread of its own.
    pub fn pictures(&self, app_id: &str, id: u32) {
        fetch_logo(app_id.to_string(), self.sink.clone());
        fetch_photo(id, self.sink.clone());
    }

    /// Stop hearing them (Notifications off, or Windows no longer allows it).
    pub fn stop(&mut self) {
        if let Some(token) = self.token.take() {
            if let Err(e) = self.listener.RemoveNotificationChanged(token) {
                crate::pwarn!("notifications: stopping failed: {e}");
            }
            crate::pinfo!("notifications: stopped listening");
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Watches Windows' Do not disturb (`NotificationMode`) until dropped: it
/// says how it is once, then at each change. Windows' event, no polling; a
/// thread only for the first read, which takes some 20 ms.
pub struct DndWatch(Arc<Mutex<Watch>>);

#[derive(Default)]
struct Watch {
    stopped: bool,
    hooked: Option<(ToastNotificationManagerForUser, EventRegistrationToken)>,
}

type Tell = Arc<dyn Fn(bool) + Send + Sync>;

impl DndWatch {
    pub fn start(tell: impl Fn(bool) + Send + Sync + 'static) -> Self {
        let watch: Arc<Mutex<Watch>> = Default::default();
        let (theirs, tell): (_, Tell) = (watch.clone(), Arc::new(tell));
        let spawned = std::thread::Builder::new().name("poni-notify-dnd".into()).spawn(move || {
            if let Err(e) = hook(&theirs, tell) {
                // Windows before 11 has no such property: Do not disturb
                // then counts as off.
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| crate::pinfo!("notifications: Do not disturb can't be followed: {e}"));
            }
        });
        if let Err(e) = spawned {
            crate::pwarn!("notifications: no thread to read Do not disturb on: {e}");
        }
        Self(watch)
    }

    /// Take the handler off (one still being put on takes itself off).
    fn stop(&mut self) -> Result<()> {
        let hooked = {
            let mut w = locked(&self.0);
            w.stopped = true;
            w.hooked.take()
        };
        // Outside the lock: a change being handled may be waiting for it.
        match hooked {
            Some((manager, token)) => manager.RemoveNotificationModeChanged(token),
            None => Ok(()),
        }
    }
}

impl Drop for DndWatch {
    fn drop(&mut self) {
        if let Err(e) = self.stop() {
            crate::pwarn!("notifications: leaving Do not disturb failed: {e}");
        }
    }
}

fn locked(watch: &Mutex<Watch>) -> MutexGuard<'_, Watch> {
    watch.lock().unwrap_or_else(|p| p.into_inner())
}

/// Listen for changes, then read how it is now.
fn hook(watch: &Arc<Mutex<Watch>>, tell: Tell) -> Result<()> {
    // The object and its event live in the multithreaded apartment, which
    // must outlast this short thread: held once, for the rest of the run.
    static MTA: std::sync::Once = std::sync::Once::new();
    MTA.call_once(|| {
        if let Err(e) = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() } {
            crate::pwarn!("notifications: no apartment to keep: {e}");
        }
    });
    let manager = ToastNotificationManager::GetDefault()?;
    // Read and told under the lock, so an older answer never follows a newer.
    let say = |w: &Watch, m: &ToastNotificationManagerForUser, tell: &Tell| -> Result<()> {
        if !w.stopped {
            tell(m.NotificationMode()? != ToastNotificationMode::Unrestricted);
        }
        Ok(())
    };
    let (weak, theirs) = (Arc::downgrade(watch), tell.clone());
    let token = manager.NotificationModeChanged(&TypedEventHandler::<ToastNotificationManagerForUser, windows::core::IInspectable>::new(move |sender, _| {
        if let (Some(watch), Some(sender)) = (weak.upgrade(), sender.as_ref()) {
            say(&locked(&watch), sender, &theirs)?;
        }
        Ok(())
    }))?;
    let mut w = locked(watch);
    if w.stopped {
        drop(w);
        return manager.RemoveNotificationModeChanged(token);
    }
    w.hooked = Some((manager.clone(), token));
    say(&w, &manager, &tell)
}

/// Windows' status as the page shows it; `asked`: the answer to our
/// question, where "unspecified" means it went unanswered.
fn access_of(s: UserNotificationListenerAccessStatus, asked: bool) -> NotifyAccess {
    match s {
        UserNotificationListenerAccessStatus::Allowed => NotifyAccess::Allowed,
        UserNotificationListenerAccessStatus::Denied => NotifyAccess::Denied,
        _ if asked => NotifyAccess::Unanswered,
        _ => NotifyAccess::Ask,
    }
}

/// The app a notification came from: its AppUserModelID and name.
fn app_of(n: &UserNotification) -> Result<(String, String)> {
    let info = n.AppInfo()?;
    let id = info.AppUserModelId()?.to_string();
    let name = info.DisplayInfo().and_then(|d| d.DisplayName()).map(|h| h.to_string()).unwrap_or_default();
    Ok((id, name))
}

/// The sender's picture for notification `id`, on a thread of its own:
/// read from Windows' notification database (`wpndb`), tried again once a
/// moment later in case Windows hasn't written the notification yet.
///
/// One such thread at a time: a burst of notifications asks for the newest
/// one's picture (the card shows only that), not a thread each.
fn fetch_photo(id: u32, sink: EventSink) {
    use std::sync::atomic::Ordering::SeqCst;
    if id == 0 {
        return;
    }
    PHOTO_NEXT.store(id, SeqCst);
    if PHOTO_BUSY.swap(true, SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new().name("poni-notify-photo".into()).spawn(move || loop {
        let id = PHOTO_NEXT.swap(0, SeqCst);
        if id == 0 {
            PHOTO_BUSY.store(false, SeqCst);
            // One asked for between the swap and now: take it on.
            if PHOTO_NEXT.load(SeqCst) != 0 && !PHOTO_BUSY.swap(true, SeqCst) {
                continue;
            }
            return;
        }
        for wait in [0u64, 400] {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            if let Some(img) = crate::services::wpndb::sender_picture(id, LOGO_PX) {
                sink.send(AppEvent::Notify(NotifyEvent::Photo(id, img)));
                break;
            }
            // A newer notification came meanwhile: its picture instead.
            if PHOTO_NEXT.load(SeqCst) != 0 {
                break;
            }
        }
    });
    if spawned.is_err() {
        PHOTO_BUSY.store(false, SeqCst);
    }
}

/// The picture thread runs, and the newest notification it should look up.
static PHOTO_BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PHOTO_NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Apps whose logo was asked for already (this run), so each is fetched once.
static LOGOS_ASKED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// The logo's size (pixels): the card's 40 DIPs up to 200 % and more.
const LOGO_PX: u32 = 96;

/// The app's icon as the Start menu shows it, once per app, on a thread of
/// its own (the shell may take a moment), sent as [`NotifyEvent::Logo`]. One
/// that can't be had leaves the card with its plain icon.
fn fetch_logo(app_id: String, sink: EventSink) {
    // Only an id the Apps folder can take (as for opening the app).
    if !crate::shell::app_id_ok(&app_id) {
        return;
    }
    {
        let mut asked = LOGOS_ASKED.lock().unwrap_or_else(|p| p.into_inner());
        if asked.contains(&app_id) {
            return;
        }
        asked.push(app_id.clone());
    }
    let _ = std::thread::Builder::new().name("poni-notify-logo".into()).spawn(move || match crate::services::imaging::app_icon(&app_id, LOGO_PX) {
        Ok(img) => sink.send(AppEvent::Notify(NotifyEvent::Logo(app_id, img))),
        Err(e) => crate::pinfo!("notifications: no logo for an app: {e}"),
    });
}

/// A notification's app and its lines of text (a toast's text elements).
fn read(n: &UserNotification) -> Result<Seen> {
    let (app_id, app) = app_of(n)?;
    let binding = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let texts = binding.GetTextElements()?;
    let mut lines = Vec::new();
    for i in 0..texts.Size()? {
        if let Ok(t) = texts.GetAt(i).and_then(|t| t.Text()) {
            lines.push(t.to_string());
        }
    }
    Ok(Seen { id: 0, app_id, app, lines })
}

/// For the self-test: what this copy can do, without asking Windows anything.
/// Err when a packaged copy can't reach the listener.
pub fn describe() -> std::result::Result<String, String> {
    if !crate::autostart::packaged() {
        return Ok("installer build: no package identity, so it offers no Notifications".into());
    }
    let status = UserNotificationListener::Current().and_then(|l| l.GetAccessStatus()).map_err(|e| format!("packaged: listener unavailable: {e}"))?;
    Ok(format!("packaged: Windows says {:?}", access_of(status, false)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run by hand on Windows 11 (`--ignored`): the handler goes on and comes
    /// off, from an apartment like the UI thread's. Nothing is changed, so a
    /// change being heard is not tested.
    #[test]
    #[ignore]
    fn do_not_disturb_can_be_followed_and_left() {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watch = DndWatch::start(move |on| {
            let _ = tx.send(on);
        });
        let on = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("Windows says how it is");
        println!("Do not disturb on: {on}");
        assert!(locked(&watch.0).hooked.is_some(), "listening");
        watch.stop().expect("the handler comes off");
        assert!(locked(&watch.0).hooked.is_none());
    }
}
