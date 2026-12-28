//! Update check and "Update now".
//!
//! When Cast's window opens, `check_for_update` asks GitHub for the latest *published* release of
//! Epochiya/Cast (drafts and pre-releases are never returned by that API) and compares it with this
//! build's version. The user can turn that off; nothing is asked before the terms are agreed to.
//!
//! `install_update` runs only when the user clicks "Update now". It downloads that release's setup and
//! its signature, and opens the setup only if it was signed with Cast's own key for exactly that
//! version, so neither a changed file nor an older one under a new number gets in.
//!
//! The switch lives in `%APPDATA%\Cast\settings.json` under the top-level key `update_check`
//! (bool). That file is shared with other screens (hotkeys, ...): every save re-reads it and only
//! changes this key, keeping all others.

use std::cmp::Ordering;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as Atomic};
use std::time::{Duration, Instant};

use base64::prelude::{Engine as _, BASE64_STANDARD};
use minisign_verify::{PublicKey, Signature};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

const LATEST_URL: &str = "https://api.github.com/repos/Epochiya/Cast/releases/latest";
const DOWNLOADS: &str = "https://github.com/Epochiya/Cast/releases/download";
/// The secret half signs the setup on the maintainer's PC (.github/release/sign-update.ps1).
const PUBLIC_KEY: &str = include_str!("../update-key.pub");
/// The setup is about 80 MB.
const MAX_SETUP: u64 = 400 * 1024 * 1024;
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
    /// Whether "Update now" works: Cast was installed with its setup, not unzipped.
    pub can_install: bool,
}

// ---------- commands ----------

/// Whether the user lets Cast look for updates when it opens (default: yes).
#[tauri::command]
pub fn get_update_setting() -> bool {
    settings_path().and_then(|p| std::fs::read_to_string(p).ok()).is_none_or(|t| setting_from_json(&t))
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

/// Asks GitHub for the latest published release. `manual` is the "Check for updates" button; the check
/// at launch refuses while the setting is off.
#[tauri::command]
pub async fn check_for_update(manual: bool) -> Result<UpdateCheck, String> {
    if !crate::terms::accepted() {
        return Err("Agree to the terms first.".into());
    }
    if !manual && !get_update_setting() {
        return Err("The update check is off.".into());
    }
    tauri::async_runtime::spawn_blocking(fetch_latest).await.map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct Versions {
    current: &'static str,
    /// The version whose "What's new" was last read here.
    seen: Option<String>,
}

const SEEN_KEY: &str = "version_seen";

#[tauri::command]
pub fn versions() -> Versions {
    let seen = crate::terms::read().get(SEEN_KEY).and_then(|v| v.as_str()).map(String::from);
    Versions { current: CURRENT, seen }
}

#[tauri::command]
pub fn version_seen() -> Result<(), String> {
    crate::terms::save(SEEN_KEY, CURRENT.into())
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// "Update now": downloads the newest setup, checks it, opens it and quits. The setup replaces Cast in
/// place and starts it again; the session file turns the mic back on if it was on. Sends
/// `update-progress` (0 to 100).
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    crate::terms::check()?;
    if BUSY.swap(true, Atomic::AcqRel) {
        return Err("The update is already downloading.".into());
    }
    let handle = app.clone();
    let done = tauri::async_runtime::spawn_blocking(move || install(&handle)).await.map_err(|e| e.to_string());
    BUSY.store(false, Atomic::Release);
    done??;
    app.exit(0);
    Ok(())
}

/// Removes the setup of an earlier update. Call at launch; right after an update it may still be in use,
/// and then the next launch removes it.
pub fn clean_up() {
    let _ = std::fs::remove_dir_all(folder());
}

fn folder() -> PathBuf {
    std::env::temp_dir().join("cast-update")
}

fn install(app: &AppHandle) -> Result<(), String> {
    if !installed() {
        return Err("This copy of Cast was unzipped, not installed. Get the new version from its page.".into());
    }
    let latest = fetch_latest()?;
    let version = latest.latest.filter(|_| !latest.up_to_date).ok_or("Cast is already up to date.")?;
    let name = setup_name(&version);
    let url = format!("{DOWNLOADS}/v{version}/{name}");
    let signature = download(&format!("{url}.sig"), 10_000, |_| ())?;
    let mut shown = u64::MAX;
    let setup = download(&url, MAX_SETUP, |percent| {
        if percent != shown {
            shown = percent;
            let _ = app.emit("update-progress", percent);
        }
    })?;
    verify(&setup, &String::from_utf8_lossy(&signature), &name, PUBLIC_KEY)?;
    open_setup(&folder(), &name, &setup)
}

/// The setup's own uninstaller sits next to an installed Cast.
fn installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| exe.with_file_name("uninstall.exe").is_file())
}

/// As release.yml names it.
fn setup_name(version: &str) -> String {
    format!("Cast-{version}-windows-x64-setup.exe")
}

fn open_setup(dir: &Path, name: &str, setup: &[u8]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Couldn't open the update: {e}. Get it from the release page instead.");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir(dir).map_err(failed)?; // fails if someone else made it
    let exe = dir.join(name);
    std::fs::write(&exe, setup).map_err(failed)?;
    // /P: only a progress bar. /R: start Cast again. /UPDATE: keep shortcuts and "start with Windows".
    std::process::Command::new(&exe).args(["/P", "/R", "/UPDATE"]).spawn().map_err(failed)?;
    Ok(())
}

// ---------- network ----------

/// Some connections to GitHub's servers crawl or drop while a new one is fast, so a slow or cut download
/// carries on over a new connection, from where it was.
fn download(url: &str, max: u64, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    const NEW_CONNECTIONS: u32 = 10;
    let failed = |e: String| format!("Couldn't download the update ({e}). Try again, or get it from the release page.");
    let mut bytes: Vec<u8> = Vec::new();
    let mut chunk = vec![0; 64 * 1024];
    let mut left = NEW_CONNECTIONS;
    'connect: loop {
        // A new agent: the old one could hand out the same connection again.
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(15))
            .https_only(true)
            .user_agent(USER_AGENT)
            .build();
        let mut ask = agent.get(url);
        if !bytes.is_empty() {
            ask = ask.set("Range", &format!("bytes={}-", bytes.len()));
        }
        let answer = match ask.call() {
            Ok(a) => a,
            Err(ureq::Error::Status(code, _)) => return Err(failed(format!("GitHub answered {code}"))),
            Err(_) if !bytes.is_empty() && left > 0 => {
                left -= 1;
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            Err(_) => return Err(failed("no connection".into())),
        };
        if answer.status() != 206 {
            bytes.clear(); // the whole file, from the start
        }
        let rest = answer.header("Content-Length").and_then(|n| n.parse::<u64>().ok());
        let size = rest.map(|n| n + bytes.len() as u64);
        if size.unwrap_or(0) > max {
            return Err(failed("the file is too big".into()));
        }
        let mut from = answer.into_reader();
        let mut pace = Pace::new();
        loop {
            match from.read(&mut chunk) {
                Ok(0) if size.is_none_or(|n| n == bytes.len() as u64) => return Ok(bytes),
                Ok(n) if n > 0 => {
                    bytes.extend_from_slice(&chunk[..n]);
                    if bytes.len() as u64 > max {
                        return Err(failed("the file is too big".into()));
                    }
                    if let Some(size) = size.filter(|n| *n > 0) {
                        progress((bytes.len() as u64 * 100 / size).min(100));
                    }
                    if left > 0 && pace.crawls(n, Instant::now()) {
                        left -= 1;
                        continue 'connect;
                    }
                }
                _ if left > 0 => {
                    left -= 1;
                    continue 'connect;
                }
                _ => return Err(failed("the connection was cut".into())),
            }
        }
    }
}

/// Watches one connection's speed.
struct Pace {
    since: Instant,
    bytes: usize,
}

impl Pace {
    const WINDOW: Duration = Duration::from_secs(4);
    /// A second. On internet that is slower than this, the connections run out and the last one stays.
    const SLOW: usize = 400 * 1024;

    fn new() -> Self {
        Self { since: Instant::now(), bytes: 0 }
    }

    fn crawls(&mut self, n: usize, now: Instant) -> bool {
        self.bytes += n;
        let time = now.duration_since(self.since);
        if time < Self::WINDOW {
            return false;
        }
        let slow = (self.bytes as f64) < Self::SLOW as f64 * time.as_secs_f64();
        *self = Self { since: now, bytes: 0 };
        slow
    }
}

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
            can_install: false,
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
        can_install: newer && installed(),
    })
}

/// `signature` and `key` are the base64 text that `tauri signer` writes. Its signature also covers the
/// file name, which holds the version.
fn verify(setup: &[u8], signature: &str, name: &str, key: &str) -> Result<(), String> {
    let refused = || "The update isn't signed by Cast, so it wasn't opened.".to_string();
    let text = |b64: &str| BASE64_STANDARD.decode(b64.trim()).ok().and_then(|b| String::from_utf8(b).ok()).ok_or_else(refused);
    let key = PublicKey::decode(text(key)?.trim()).map_err(|_| refused())?;
    let signature = Signature::decode(&text(signature)?).map_err(|_| refused())?;
    key.verify(setup, &signature, false).map_err(|_| refused())?;
    let signed_name = signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("file:"));
    if signed_name != Some(name) {
        return Err(refused());
    }
    Ok(())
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
    serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| v[SETTING_KEY].as_bool()).unwrap_or(true)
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
    fn setting_defaults_on() {
        assert!(setting_from_json("{}"));
        assert!(setting_from_json("broken"));
        assert!(setting_from_json(r#"{"update_check":true}"#));
        assert!(!setting_from_json(r#"{"update_check":false}"#));
    }

    // A throwaway key, and its signature of "pretend setup" as Cast-9.9.9-windows-x64-setup.exe.
    const TEST_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IENCQ0EzODk3MzNEOUJEODYKUldTR3Zka3psempLeThsYUJsUGRlaUp3U2JmZEx0WFpSYkxBeUR6TERlRnUwUWEzWjhJVFJCV2QK";
    const TEST_SIG: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTR3Zka3psempLeTBoZFNzMmV5aWlKUFM3ZzZOeTFqODYvWVpmWFN0VFhvOU9RVzFqOFppTmRwY2ZOdUVCcHFZMzhmbkFIWFp0MEdVZkVuUXl2QXY4Ym9Od250NDJqZmdrPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDgzMTg4CWZpbGU6Q2FzdC05LjkuOS13aW5kb3dzLXg2NC1zZXR1cC5leGUKb2d2ZnIvRlA3ZVdtc1B5cmlBRGpMdVcxRWNrV1NJR25EaXhSMkpwNGxJQW1ZRzV6Vmd5aWJCcy9lYmYyZDNWZEtGOGl2U3UzOWJPVjhKYWU0ZzFwQUE9PQo=";

    #[test]
    fn only_the_signed_setup_of_that_version_is_accepted() {
        let name = setup_name("9.9.9");
        assert_eq!(verify(b"pretend setup", TEST_SIG, &name, TEST_KEY), Ok(()));
        assert!(verify(b"pretend setuP", TEST_SIG, &name, TEST_KEY).is_err(), "changed file");
        assert!(verify(b"pretend setup", TEST_SIG, &setup_name("10.0.0"), TEST_KEY).is_err(), "old file, new number");
        assert!(verify(b"pretend setup", TEST_SIG, &name, PUBLIC_KEY).is_err(), "someone else's key");
        for broken in ["", "not base64!", "bm90IGEgc2lnbmF0dXJl", &TEST_SIG[..TEST_SIG.len() - 40]] {
            assert!(verify(b"pretend setup", broken, &name, TEST_KEY).is_err(), "{broken}");
        }
        // The signed comment, edited to name another version.
        let forged = String::from_utf8(BASE64_STANDARD.decode(TEST_SIG).unwrap()).unwrap().replace("9.9.9", "9.9.8");
        assert!(verify(b"pretend setup", &BASE64_STANDARD.encode(forged), &setup_name("9.9.8"), TEST_KEY).is_err());
    }

    /// People read it after updating, and release.yml puts it on the release page.
    #[test]
    fn the_changelog_starts_with_this_version() {
        let text = include_str!("../../../CHANGELOG.md").replace('\r', "");
        let first = text.split("\n## ").nth(1).unwrap();
        assert_eq!(first.lines().next(), Some(CURRENT));
        assert!(first.contains("\n- "), "say what changed");
    }

    #[test]
    fn the_built_in_key_is_a_real_key() {
        let text = String::from_utf8(BASE64_STANDARD.decode(PUBLIC_KEY.trim()).unwrap()).unwrap();
        assert!(PublicKey::decode(text.trim()).is_ok());
    }

    /// sign-update.ps1 runs this on the finished setup, so a release that Cast would refuse is never made.
    #[test]
    #[ignore = "needs CAST_SETUP, CAST_SETUP_VERSION"]
    fn release_setup_is_accepted() {
        let setup = std::env::var("CAST_SETUP").unwrap();
        let signature = std::fs::read_to_string(format!("{setup}.sig")).unwrap();
        let name = setup_name(&std::env::var("CAST_SETUP_VERSION").unwrap());
        assert_eq!(verify(&std::fs::read(&setup).unwrap(), &signature, &name, PUBLIC_KEY), Ok(()));
    }

    #[test]
    #[ignore = "downloads 80 MB from GitHub; CAST_SETUP is the same file"]
    fn a_real_setup_downloads() {
        let (mut last, mut steps) = (0, 0);
        let url = format!("{DOWNLOADS}/v0.1.0/{}", setup_name("0.1.0"));
        let setup = download(&url, MAX_SETUP, |p| {
            assert!(p >= last && p <= 100);
            (last, steps) = (p, steps + 1);
        })
        .unwrap();
        assert!(setup == std::fs::read(std::env::var("CAST_SETUP").unwrap()).unwrap(), "not the same bytes");
        assert!(last == 100 && steps > 50);
        assert!(download(&url, 1000, |_| ()).unwrap_err().contains("too big"));
        assert!(download(&format!("{url}.nope"), 1000, |_| ()).unwrap_err().contains("404"));
    }

    #[test]
    fn a_crawling_connection_is_noticed() {
        let mut p = Pace::new();
        let start = p.since;
        let at = |s| start + Duration::from_secs(s);
        assert!(!p.crawls(1000, at(1)), "too early to tell");
        assert!(p.crawls(1000, at(4)));
        assert!(!p.crawls(20 * 1024 * 1024, at(8)));
        assert!(p.crawls(100 * 1024, at(12)), "fast first, slow later");
    }

    #[test]
    fn a_missing_file_is_an_error_not_an_update() {
        assert!(download("http://127.0.0.1:9/x", 10, |_| ()).is_err(), "https only");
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
