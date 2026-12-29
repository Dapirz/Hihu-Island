//! The update check's rules: what GitHub's answer says, whether it is newer
//! than this copy, and when to ask again. Nothing here talks to the network
//! (`poni`'s `services::update` does), and nothing is ever downloaded or run.

/// Where the newest release is asked for.
pub const LATEST_URL: &str = "https://api.github.com/repos/Dapirz/Hihu-Island/releases/latest";

/// The check on opening the island asks this long after the last one.
pub const CHECK_EVERY_S: i64 = 24 * 3600;

pub type Version = [u64; 3];

/// "1.2.3": three runs of digits, nothing else.
pub fn parse_version(text: &str) -> Option<Version> {
    let mut parts = text.split('.');
    let mut out = [0; 3];
    for n in &mut out {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *n = p.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// A release tag: "v1.2.3" and nothing else.
pub fn parse_tag(tag: &str) -> Option<Version> {
    parse_version(tag.strip_prefix('v')?)
}

pub fn text(v: Version) -> String {
    format!("{}.{}.{}", v[0], v[1], v[2])
}

/// The release's page, built here: no address from the answer is ever opened.
pub fn release_url(v: Version) -> String {
    format!("https://github.com/Dapirz/Hihu-Island/releases/tag/v{}", text(v))
}

/// The version GitHub's "latest release" answer names. None for a draft, a
/// prerelease, a tag of another shape or a body that isn't that answer.
pub fn latest_from(body: &[u8]) -> Option<Version> {
    let release: serde_json::Value = serde_json::from_slice(body).ok()?;
    let flag = |k: &str| release.get(k).and_then(serde_json::Value::as_bool);
    if flag("draft") != Some(false) || flag("prerelease") != Some(false) {
        return None;
    }
    parse_tag(release.get("tag_name")?.as_str()?)
}

/// `latest` (as kept, "1.2.3") when it is newer than this copy's `current`.
pub fn newer(latest: Option<&str>, current: &str) -> Option<Version> {
    let latest = parse_version(latest?)?;
    (latest > parse_version(current)?).then_some(latest)
}

/// Whether to ask now, `last` asked. A clock set back since doesn't keep it
/// waiting for the old time.
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|t| now < t || now - t >= CHECK_EVERY_S)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tag_is_v_and_three_numbers() {
        assert_eq!(parse_tag("v1.2.3"), Some([1, 2, 3]));
        assert_eq!(parse_tag("v10.0.12"), Some([10, 0, 12]));
        for bad in ["1.2.3", "v1.2", "v1.2.3.4", "v1.2.3-rc1", "v1..3", "v+1.2.3", "v1.2. 3", "V1.2.3", "v99999999999999999999.0.0", ""] {
            assert_eq!(parse_tag(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(newer(Some("1.0.10"), "1.0.9"), Some([1, 0, 10]));
        assert_eq!(newer(Some("2.0.0"), "1.9.9"), Some([2, 0, 0]));
        assert_eq!(newer(Some("1.0.0"), "1.0.0"), None);
        assert_eq!(newer(Some("0.2.30"), "1.0.0"), None);
        assert_eq!(newer(Some("nonsense"), "1.0.0"), None);
        assert_eq!(newer(None, "1.0.0"), None);
    }

    #[test]
    fn only_a_full_release_counts_and_its_address_is_ours() {
        let answer = |tag: &str, draft: bool, pre: bool| format!(r#"{{"tag_name":"{tag}","draft":{draft},"prerelease":{pre},"html_url":"https://evil.example/"}}"#);
        assert_eq!(latest_from(answer("v1.1.0", false, false).as_bytes()), Some([1, 1, 0]));
        assert_eq!(latest_from(answer("v1.1.0", true, false).as_bytes()), None);
        assert_eq!(latest_from(answer("v1.1.0", false, true).as_bytes()), None);
        assert_eq!(latest_from(answer("addon-ja-1", false, false).as_bytes()), None);
        assert_eq!(latest_from(br#"{"message":"Not Found"}"#), None);
        assert_eq!(latest_from(b"<html>"), None);
        assert_eq!(release_url([1, 1, 0]), "https://github.com/Dapirz/Hihu-Island/releases/tag/v1.1.0");
    }

    #[test]
    fn once_a_day_and_a_clock_set_back_does_not_block_it() {
        assert!(due(None, 1_000_000));
        assert!(!due(Some(1_000_000), 1_000_000));
        assert!(!due(Some(1_000_000), 1_000_000 + CHECK_EVERY_S - 1));
        assert!(due(Some(1_000_000), 1_000_000 + CHECK_EVERY_S));
        assert!(due(Some(2_000_000), 1_000_000), "the clock went back");
    }
}
