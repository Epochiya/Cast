//! `cast profiles` (edit app rules, mic profiles, the fallback) and `cast run --auto` (switch presets
//! while running). Windows-only, like the rest of Cast. Runs on the control thread; never on audio threads.

use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use cast_engine::profiles::{self, AppUse, Decision, ProfileStore};
use cast_engine::winaudio::{self, DeviceEvent, DeviceState, DeviceWatcher, Flow, Role};
use cast_engine::{Engine, Intensity, PRESET_NAMES};

#[derive(clap::Args)]
pub struct ProfilesArgs {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(clap::Subcommand)]
enum Action {
    /// Preset for an app using Cast Mic: `cast profiles app Discord.exe gaming`. `--remove` deletes it.
    App {
        /// Exe name, e.g. Discord.exe or obs64.exe (any case; ".exe" optional).
        exe: String,
        /// Built-in preset name or a preset JSON file.
        preset: Option<String>,
        #[arg(long)]
        remove: bool,
    },
    /// Settings for a mic: `cast profiles mic "Fantech" C:\path\my-mic.json`. `--remove` deletes it.
    Mic {
        /// Part of the mic's name (it must be plugged in to add a profile).
        mic: String,
        /// Built-in preset name or a preset JSON file (e.g. the one `cast scan` saved).
        preset: Option<String>,
        #[arg(long)]
        remove: bool,
    },
    /// Preset used when no app rule or mic profile applies.
    Fallback { preset: String },
}

pub fn run(args: ProfilesArgs) -> cast_engine::Result<()> {
    let path = profiles::default_path();
    let mut store = ProfileStore::load(&path)?;
    let Some(action) = args.action else {
        print_store(&store, &path);
        return Ok(());
    };
    match action {
        Action::App { exe, remove: true, .. } => {
            let msg = if store.remove_app(&exe) { "removed" } else { "no rule for" };
            println!("{msg} {exe}");
        }
        Action::App { exe, preset: Some(spec), .. } => {
            let spec = normalize_spec(&spec)?;
            store.set_app(&exe, &spec);
            println!("{exe} -> {spec}");
        }
        Action::App { exe, preset: None, .. } => {
            match store.app_rule(&exe) {
                Some((k, v)) => println!("{k} -> {v}"),
                None => println!("no rule for {exe}"),
            }
            return Ok(());
        }
        Action::Mic { mic, remove: true, .. } => {
            let mut n = store.remove_mic(&mic);
            if let Some((id, _)) = winaudio::find_capture(Some(&mic)) {
                n += store.remove_mic(&id);
            }
            println!("removed {n} mic profile(s) matching \"{mic}\"");
        }
        Action::Mic { mic, preset: Some(spec), .. } => {
            let (id, name) = winaudio::find_capture(Some(&mic))
                .ok_or_else(|| format!("no active mic matching \"{mic}\" (run `cast devices`)"))?;
            let params = profiles::load_spec(&spec)?;
            store.set_mic(&id, &name, params);
            println!("{name} -> settings from {spec}\n  id: {id}");
        }
        Action::Mic { mic, preset: None, .. } => {
            let id = winaudio::find_capture(Some(&mic)).map(|(id, _)| id);
            let q = mic.to_lowercase();
            let found = store.mics.iter().find(|(k, m)| Some(*k) == id.as_ref() || m.name.to_lowercase().contains(&q));
            match found {
                Some((id, m)) => println!("{}  [{id}]\n{}", m.name, m.params.to_json()),
                None => println!("no profile for \"{mic}\""),
            }
            return Ok(());
        }
        Action::Fallback { preset } => {
            store.fallback = normalize_spec(&preset)?;
            println!("fallback -> {}", store.fallback);
        }
    }
    store.save(&path)?;
    Ok(())
}

/// Checks a preset spec loads; built-ins are stored lowercase, files as absolute paths.
fn normalize_spec(spec: &str) -> cast_engine::Result<String> {
    profiles::load_spec(spec)?;
    if let Some(name) = PRESET_NAMES.iter().find(|n| n.eq_ignore_ascii_case(spec)) {
        return Ok(name.to_string());
    }
    Ok(std::path::absolute(spec).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| spec.to_string()))
}

fn print_store(store: &ProfileStore, path: &std::path::Path) {
    println!("Profiles ({}):", path.display());
    println!("  fallback: {}", store.fallback);
    println!("  apps:{}", if store.apps.is_empty() { " none" } else { "" });
    for (exe, spec) in &store.apps {
        println!("    {exe} -> {spec}");
    }
    println!("  mics:{}", if store.mics.is_empty() { " none" } else { "" });
    for (id, m) in &store.mics {
        println!("    {}  [{id}]", m.name);
    }
    println!("Precedence while `cast run --auto`: app rule, then the mic's profile, then the fallback.");
}

/// The capture end of the virtual cable Cast writes into: apps record from it.
/// "CABLE Input (VB-Audio Virtual Cable)" -> "CABLE Output (VB-Audio Virtual Cable)".
pub(crate) fn capture_side(output_name: &str) -> String {
    match output_name.find("Input") {
        Some(i) => format!("{}Output{}", &output_name[..i], &output_name[i + "Input".len()..]),
        None => output_name.to_string(),
    }
}

/// `cast run --auto`: once a second, picks settings from the profile store for the current mic and the
/// apps recording Cast Mic, and applies them when the choice changes. Also reports mic unplugs.
pub struct Auto {
    path: PathBuf,
    store: ProfileStore,
    stamp: Option<SystemTime>,
    mic_id: Option<String>,
    mic_name: String,
    apps_device: String,
    input_is_default: bool,
    intensity: Option<Intensity>,
    watcher: Option<DeviceWatcher>,
    last: Option<Decision>,
    next_poll: Instant,
}

impl Auto {
    /// `input` is the `--input` query (`None` = Windows default mic); `intensity` the `--intensity` override.
    pub fn new(engine: &Engine, input: Option<&str>, intensity: Option<Intensity>) -> Self {
        let path = profiles::default_path();
        let store = ProfileStore::load(&path).unwrap_or_else(|e| {
            println!("auto: {e}; using an empty profile store");
            ProfileStore::default()
        });
        let mic_id = winaudio::find_capture(Some(&engine.input_name)).map(|(id, _)| id);
        let apps_device = capture_side(&engine.output_name);
        let watcher = match winaudio::watch_devices() {
            Ok(w) => Some(w),
            Err(e) => {
                println!("auto: not watching devices: {e}");
                None
            }
        };
        println!("auto: profiles from {}; watching apps on \"{apps_device}\"", path.display());
        Self {
            stamp: modified(&path),
            path,
            store,
            mic_id,
            mic_name: engine.input_name.clone(),
            apps_device,
            input_is_default: input.is_none(),
            intensity,
            watcher,
            last: None,
            next_poll: Instant::now(),
        }
    }

    /// Call from the control loop as often as you like; it does its work about once a second.
    pub fn tick(&mut self, engine: &Engine) {
        self.device_events();
        if Instant::now() < self.next_poll {
            return;
        }
        self.next_poll = Instant::now() + Duration::from_secs(1);

        // `cast profiles ...` in another terminal applies without a restart.
        let stamp = modified(&self.path);
        if stamp != self.stamp {
            self.stamp = stamp;
            match ProfileStore::load(&self.path) {
                Ok(s) => self.store = s,
                Err(e) => say(&format!("kept previous profiles: {e}")),
            }
        }

        let own = std::process::id();
        let apps: Vec<AppUse> = winaudio::apps_using(&self.apps_device)
            .into_iter()
            .filter(|a| a.pid != own)
            .filter_map(|a| a.exe.map(|exe| AppUse { exe, active: a.active }))
            .collect();
        let decision = profiles::decide(&self.store, self.mic_id.as_deref(), &apps);
        if self.last.as_ref() == Some(&decision) {
            return;
        }
        let (mut params, warning) = profiles::resolve(&self.store, self.mic_id.as_deref(), &decision);
        if let Some(i) = self.intensity {
            params.intensity = i;
        }
        engine.set_params(&params);
        say(&format!("switched: {}", decision.describe()));
        if let Some(w) = warning {
            say(&format!("  {w}"));
        }
        self.last = Some(decision);
    }

    fn device_events(&mut self) {
        let Some(w) = &self.watcher else { return };
        let events: Vec<DeviceEvent> = w.events.try_iter().collect();
        for e in events {
            match e {
                DeviceEvent::StateChanged { id, state, .. } if Some(&id) == self.mic_id.as_ref() => {
                    if state == DeviceState::Active {
                        say(&format!(
                            "{} is back. If the meters stay flat, stop and run `cast run` again.",
                            self.mic_name
                        ));
                    } else {
                        say(&format!(
                            "YOUR MIC {} WAS UNPLUGGED ({state:?}). Cast Mic is silent until it's back; \
                             plug it in, or restart with --input <another mic>.",
                            self.mic_name
                        ));
                    }
                }
                DeviceEvent::Removed { id, .. } if Some(&id) == self.mic_id.as_ref() => {
                    say(&format!("YOUR MIC {} WAS REMOVED. Cast Mic is silent; restart with another --input.", self.mic_name));
                }
                DeviceEvent::DefaultChanged { flow: Flow::Capture, role: Role::Console, name, .. }
                    if self.input_is_default =>
                {
                    let name = name.unwrap_or_else(|| "none".into());
                    say(&format!(
                        "Windows default mic is now {name}; this run keeps using {} (restart to switch).",
                        self.mic_name
                    ));
                }
                _ => {}
            }
        }
    }
}

/// One line above the live meter (which redraws with `\r`).
fn say(msg: &str) {
    println!("\rauto: {msg}{:20}", "");
}

fn modified(path: &std::path::Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_side_of_the_cable() {
        assert_eq!(capture_side("CABLE Input (VB-Audio Virtual Cable)"), "CABLE Output (VB-Audio Virtual Cable)");
        assert_eq!(capture_side("Cast Mic"), "Cast Mic");
    }

    #[test]
    fn specs_normalize() {
        assert_eq!(normalize_spec("Gaming").unwrap(), "gaming");
        assert!(normalize_spec("no-such-preset-or-file").is_err());
    }
}
