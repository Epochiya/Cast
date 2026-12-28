//! Optional update check (SPEC §8: "no network except optional update check (GitHub Releases)").
//!
//! Off by default. Only when the user turns it on does `check_for_update` ask GitHub for the latest
//! *published* release of Epochiya/Cast (drafts and pre-releases are never returned by that API)
//! and compare it with this build's version. Nothing is downloaded or installed: the UI shows a
//! banner that links to the release page.
//!
//! The switch lives in `%APPDATA%\Cast\settings.json` under the top-level key `update_check`
//! (bool). That file is shared with other screens (hotkeys, ...): every save re-reads it and only
//! changes this key, keeping all others.

use std::cmp::Ordering;
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

const LATEST_URL: &str = "https://api.github.com/repos/Epochiya/Cast/releases/latest";
/// Generic on purpose: no version, machine or user details.
const USER_AGENT: &str = "Cast-update-check";
const SETTING_KEY: &str = "update_check";

/// This build's version (the release workflow keeps it equal to tauri.conf.json's).
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct UpdateCheck {
    pub current: String,
    /// Latest published version, `None` if nothing has been published yet.
    pub latest: Option<String>,
    pub up_to_date: bool,
    /// Release page to open; only set when an update is available.
    pub url: Option<String>,
    /// Release notes (Markdown); only set when an update is available.
    pub notes: Option<String>,
}

// ---------- commands ----------

/// Whether the user turned the update check on (default: off).
#[tauri::command]
pub fn get_update_setting() -> bool {
    settings_path().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|t| setting_from_json(&t))
}

/// Turns the update check on or off; keeps every other key in settings.json.
#[tauri::command]
pub fn set_update_setting(enabled: bool) -> Result<bool, String> {
    let path = settings_path().ok_or("APPDATA is not set")?;
    let existing = match std::fs::read_to_string(&path) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    let text = with_setting(existing.as_deref(), enabled)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Write next to it, then replace, so a crash never leaves a half-written file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(enabled)
}

/// Asks GitHub for the latest published release. Refuses while the setting is off, so nothing
/// goes over the network unless the user opted in.
#[tauri::command]
pub async fn check_for_update() -> Result<UpdateCheck, String> {
    if !get_update_setting() {
        return Err("The update check is off. Turn it on in Settings first.".into());
    }
    tauri::async_runtime::spawn_blocking(fetch_latest).await.map_err(|e| e.to_string())?
}

// ---------- network ----------

fn fetch_latest() -> Result<UpdateCheck, String> {
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent(USER_AGENT).build();
    match agent.get(LATEST_URL).set("Accept", "application/vnd.github+json").call() {
        Ok(resp) => {
            let body = resp.into_string().map_err(|e| format!("reading GitHub's answer: {e}"))?;
            evaluate(CURRENT, &body)
        }
        // No published release yet.
        Err(ureq::Error::Status(404, _)) => Ok(UpdateCheck {
            current: CURRENT.into(),
            latest: None,
            up_to_date: true,
            url: None,
            notes: None,
        }),
        Err(ureq::Error::Status(code, _)) => Err(format!("GitHub answered {code}; try again later")),
        Err(e) => Err(format!("Couldn't reach GitHub: {e}")),
    }
}

// ---------- pure logic (tested) ----------

/// Compares `current` with the release JSON from `releases/latest`.
fn evaluate(current: &str, release_json: &str) -> Result<UpdateCheck, String> {
    let release = parse_release(release_json)?;
    let newer = compare_versions(&release.version, current).ok_or_else(|| {
        format!("can't compare versions \"{}\" and \"{current}\"", release.version)
    })? == Ordering::Greater;
    Ok(UpdateCheck {
        current: current.into(),
        latest: Some(release.version),
        up_to_date: !newer,
        url: newer.then_some(release.url),
        notes: newer.then_some(release.notes),
    })
}

#[derive(Debug, PartialEq)]
struct Release {
    version: String,
    url: String,
    notes: String,
}

fn parse_release(json: &str) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("unexpected answer from GitHub: {e}"))?;
    // The `latest` endpoint never returns these, but don't trust it blindly.
    if v["draft"].as_bool() == Some(true) || v["prerelease"].as_bool() == Some(true) {
        return Err("GitHub returned a draft or pre-release as latest".into());
    }
    let tag = v["tag_name"].as_str().ok_or("GitHub's answer has no tag_name")?;
    let url = v["html_url"].as_str().ok_or("GitHub's answer has no html_url")?;
    // Only ever link to this repository's release pages.
    if !url.starts_with("https://github.com/Epochiya/Cast/releases/") {
        return Err(format!("unexpected release URL {url}"));
    }
    Ok(Release {
        version: tag.trim_start_matches('v').to_string(),
        url: url.to_string(),
        notes: v["body"].as_str().unwrap_or_default().to_string(),
    })
}

/// Semantic-version order of `a` and `b` ("1.2.3", "v1.2.3", "1.2.3-rc.1", build metadata after
/// `+` ignored). `None` if either isn't a version.
fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let (a_core, a_pre) = split_version(a)?;
    let (b_core, b_pre) = split_version(b)?;
    Some(a_core.cmp(&b_core).then_with(|| match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        // A release is newer than any of its pre-releases.
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) => compare_prerelease(x, y),
    }))
}

fn split_version(v: &str) -> Option<([u64; 3], Option<&str>)> {
    let v = v.trim().trim_start_matches('v');
    let v = v.split('+').next()?;
    let (core, pre) = match v.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (v, None),
    };
    let mut parts = core.split('.');
    let mut nums = [0u64; 3];
    for n in &mut nums {
        *n = parts.next()?.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some((nums, pre))
}

/// semver §11: dot-separated identifiers; numbers compare numerically and sort before text.
fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut xs = a.split('.');
    let mut ys = b.split('.');
    loop {
        match (xs.next(), ys.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Cast").join("settings.json"))
}

fn setting_from_json(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v[SETTING_KEY].as_bool()).unwrap_or(false)
}

/// settings.json text with `update_check` set, every other key kept. A file that isn't a JSON
/// object is not overwritten (it may be the user's hand edit, or another version's format).
fn with_setting(existing: Option<&str>, enabled: bool) -> Result<String, String> {
    let mut map = match existing.map(str::trim).filter(|t| !t.is_empty()) {
        None => serde_json::Map::new(),
        Some(t) => match serde_json::from_str::<serde_json::Value>(t) {
            Ok(serde_json::Value::Object(m)) => m,
            _ => return Err("settings.json isn't a JSON object; not overwriting it. Fix or delete it first.".into()),
        },
    };
    map.insert(SETTING_KEY.into(), serde_json::Value::Bool(enabled));
    serde_json::to_string_pretty(&serde_json::Value::Object(map)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","html_url":"https://github.com/Epochiya/Cast/releases/tag/{tag}",
                "name":"Cast","draft":false,"prerelease":false,"body":"What's new","assets":[]}}"#
        )
    }

    #[test]
    fn version_order() {
        use Ordering::*;
        assert_eq!(compare_versions("0.2.0", "0.1.0"), Some(Greater));
        assert_eq!(compare_versions("v0.1.0", "0.1.0"), Some(Equal));
        assert_eq!(compare_versions("0.1.10", "0.1.9"), Some(Greater), "numeric, not text");
        assert_eq!(compare_versions("1.0.0", "0.99.99"), Some(Greater));
        assert_eq!(compare_versions("0.1.0", "0.1.0-rc.1"), Some(Greater), "release beats its pre-release");
        assert_eq!(compare_versions("0.1.0-rc.2", "0.1.0-rc.10"), Some(Less));
        assert_eq!(compare_versions("0.1.0-alpha", "0.1.0-alpha.1"), Some(Less));
        assert_eq!(compare_versions("0.1.0-1", "0.1.0-alpha"), Some(Less), "numbers before text");
        assert_eq!(compare_versions("0.0.0-dev+abc1234", "0.0.0-dev+def5678"), Some(Equal), "build metadata ignored");
        assert_eq!(compare_versions("1.2", "1.2.0"), None);
        assert_eq!(compare_versions("1.2.3.4", "1.2.3"), None);
        assert_eq!(compare_versions("latest", "1.2.3"), None);
    }

    #[test]
    fn newer_release_is_offered() {
        let r = evaluate("0.1.0", &release("v0.2.0")).unwrap();
        assert!(!r.up_to_date);
        assert_eq!(r.current, "0.1.0");
        assert_eq!(r.latest.as_deref(), Some("0.2.0"));
        assert_eq!(r.url.as_deref(), Some("https://github.com/Epochiya/Cast/releases/tag/v0.2.0"));
        assert_eq!(r.notes.as_deref(), Some("What's new"));
    }

    #[test]
    fn same_or_older_is_up_to_date() {
        for tag in ["v0.1.0", "v0.0.9", "v0.1.0-rc.1"] {
            let r = evaluate("0.1.0", &release(tag)).unwrap();
            assert!(r.up_to_date, "{tag}");
            assert_eq!(r.url, None);
            assert_eq!(r.notes, None);
        }
        // A dev build is older than any real release.
        assert!(!evaluate("0.0.0-dev+abc1234", &release("v0.1.0")).unwrap().up_to_date);
    }

    #[test]
    fn bad_answers_are_errors() {
        assert!(evaluate("0.1.0", "not json").is_err());
        assert!(evaluate("0.1.0", r#"{"message":"Not Found"}"#).is_err());
        assert!(evaluate("0.1.0", &release("nightly")).is_err());
        let draft = release("v9.0.0").replace(r#""draft":false"#, r#""draft":true"#);
        assert!(evaluate("0.1.0", &draft).is_err());
        let elsewhere = release("v9.0.0").replace("github.com/Epochiya/Cast", "example.com/x");
        assert!(evaluate("0.1.0", &elsewhere).is_err());
    }

    #[test]
    fn missing_body_is_empty_notes() {
        let json = r#"{"tag_name":"v1.0.0","html_url":"https://github.com/Epochiya/Cast/releases/tag/v1.0.0","body":null}"#;
        assert_eq!(evaluate("0.1.0", json).unwrap().notes.as_deref(), Some(""));
    }

    #[test]
    fn setting_defaults_off() {
        assert!(!setting_from_json("{}"));
        assert!(!setting_from_json("broken"));
        assert!(!setting_from_json(r#"{"update_check":"yes"}"#));
        assert!(setting_from_json(r#"{"update_check":true}"#));
    }

    #[test]
    fn saving_keeps_other_keys() {
        let other = r#"{ "hotkeys": { "toggle_mute": "Ctrl+Shift+M" }, "mute_overlay": false }"#;
        let text = with_setting(Some(other), true).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["update_check"], true);
        assert_eq!(v["hotkeys"]["toggle_mute"], "Ctrl+Shift+M");
        assert_eq!(v["mute_overlay"], false);
        let off = with_setting(Some(&text), false).unwrap();
        assert!(!setting_from_json(&off));
        assert!(setting_from_json(&with_setting(None, true).unwrap()), "no file yet");
        assert!(setting_from_json(&with_setting(Some("  "), true).unwrap()), "empty file");
        assert!(with_setting(Some("[1, 2]"), true).is_err(), "not an object: left alone");
        assert!(with_setting(Some("{ broken"), true).is_err());
    }
}
