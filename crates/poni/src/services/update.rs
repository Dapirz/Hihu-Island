//! Asks GitHub once for the newest release, on a thread of its own that ends
//! with the answer. Nothing is downloaded and nothing is run.

use crate::events::{AppEvent, EventSink};
use crate::services::http::{Client, MtaGuard, DEFAULT_TIMEOUT};
use poni_core::update::{self, Version};

const USER_AGENT: &str = concat!("HihuIsland/", env!("CARGO_PKG_VERSION"));
/// A release's description and its files' list fit many times over.
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// No newer full release than GitHub's latest (or no release at all).
    Latest,
    /// GitHub's latest release is newer than this copy.
    Newer(Version),
    Unreachable,
}

pub fn check(sink: EventSink) {
    let back = sink.clone();
    let asked = std::thread::Builder::new().name("poni-update".into()).spawn(move || sink.send(AppEvent::Update(ask())));
    if asked.is_err() {
        back.send(AppEvent::Update(Answer::Unreachable));
    }
}

fn ask() -> Answer {
    let _com = MtaGuard::new();
    let got = Client::new(USER_AGENT).and_then(|c| c.get_bytes(update::LATEST_URL, DEFAULT_TIMEOUT, MAX_BYTES, |_| {}));
    match got {
        Ok((200, body)) => match update::latest_from(&body) {
            Some(v) if update::newer(Some(&update::text(v)), env!("CARGO_PKG_VERSION")).is_some() => Answer::Newer(v),
            _ => Answer::Latest,
        },
        // No release published yet.
        Ok((404, _)) => Answer::Latest,
        Ok((status, _)) => {
            crate::pinfo!("update check: HTTP {status}");
            Answer::Unreachable
        }
        Err(e) => {
            crate::pinfo!("update check: {e}");
            Answer::Unreachable
        }
    }
}
