//! System sounds for timers and reminders. `PlaySoundW` has one voice: while
//! an alarm loops, nothing else is played over it.

use crate::commands::Sound;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_FILENAME, SND_FLAGS, SND_LOOP, SND_NODEFAULT};
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;

/// An alarm is looping.
static RINGING: AtomicBool = AtomicBool::new(false);

pub fn play(s: Sound) {
    if RINGING.load(Ordering::Relaxed) {
        return;
    }
    let alias = match s {
        Sound::Chime => w!("Notification.Reminder"),
    };
    unsafe {
        if !PlaySoundW(alias, None, SND_ALIAS | SND_ASYNC | SND_NODEFAULT).as_bool() {
            let _ = PlaySoundW(w!("SystemNotification"), None, SND_ALIAS | SND_ASYNC);
        }
    }
}

/// Windows' own `Media\Alarm01.wav` to `Alarm10.wav`, if it is there.
fn tone_file(tone: u32) -> Option<PathBuf> {
    let mut buf = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])).join("Media").join(format!("Alarm{tone:02}.wav"));
    path.is_file().then_some(path)
}

fn play_file(tone: u32, more: SND_FLAGS) -> bool {
    let Some(path) = tone_file(tone) else { return false };
    unsafe { PlaySoundW(&HSTRING::from(path.as_os_str()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT | more).as_bool() }
}

/// Loop the alarm until [`stop`]; the soft chime once if Windows has no such
/// file.
pub fn ring(tone: u32) {
    let looping = play_file(tone, SND_LOOP);
    RINGING.store(looping, Ordering::Relaxed);
    if !looping {
        play(Sound::Chime);
    }
}

/// Stop the alarm, if one loops.
pub fn stop() {
    if RINGING.swap(false, Ordering::Relaxed) {
        unsafe {
            let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
        }
    }
}

/// Settings: the tone once, never over a ringing alarm.
pub fn preview(tone: u32) {
    if !RINGING.load(Ordering::Relaxed) && !play_file(tone, SND_FLAGS(0)) {
        play(Sound::Chime);
    }
}
