//! `cast devices`: developer view of capture endpoints (enhancements, apps using them) and live changes.

#[derive(clap::Args)]
pub struct DevicesArgs {
    /// Also show each mic's Windows audio enhancements state and the apps using it.
    #[arg(short, long)]
    details: bool,
    /// Then print device changes (plug/unplug, default mic) as they happen. Ctrl+C to stop.
    #[arg(short, long)]
    watch: bool,
}

#[cfg(not(windows))]
pub fn run(_args: DevicesArgs) -> cast_engine::Result<()> {
    Err("`cast devices` needs Windows".into())
}

#[cfg(windows)]
pub fn run(args: DevicesArgs) -> cast_engine::Result<()> {
    use cast_engine::winaudio::{self, DeviceEvent};

    let mics = winaudio::capture_details();
    println!("{}", if mics.is_empty() { "No active capture devices." } else { "Capture devices:" });
    for m in &mics {
        let mut tags = Vec::new();
        if m.is_default {
            tags.push("default");
        }
        if m.is_default_comms {
            tags.push("default comms");
        }
        let tags = if tags.is_empty() { String::new() } else { format!(" ({})", tags.join(", ")) };
        println!("  {}{tags}\n      id: {}", m.name, m.id);
        if args.details {
            println!("      enhancements: {}", m.enhancements);
            if m.apps.is_empty() {
                println!("      apps: none");
            }
            for a in &m.apps {
                let exe = a.exe.as_deref().unwrap_or("<unknown>");
                let state = if a.active { "active" } else { "inactive" };
                println!("      app: {exe} (pid {}, {state})", a.pid);
            }
        }
    }

    if args.watch {
        let watcher = winaudio::watch_devices()?;
        println!("\nWatching for device changes (Ctrl+C to stop)...");
        let label = |name: &Option<String>, id: &str| name.clone().unwrap_or_else(|| id.to_string());
        for e in watcher.events.iter() {
            match e {
                DeviceEvent::Added { id, name, flow } => println!("added   {flow:?}: {}", label(&name, &id)),
                DeviceEvent::Removed { id, name, flow } => println!("removed {flow:?}: {}", label(&name, &id)),
                DeviceEvent::StateChanged { id, name, flow, state } => {
                    println!("state   {flow:?}: {} -> {state:?}", label(&name, &id))
                }
                DeviceEvent::DefaultChanged { flow, role, id, name } => match id {
                    Some(id) => println!("default {flow:?}/{role:?}: {}", label(&name, &id)),
                    None => println!("default {flow:?}/{role:?}: none"),
                },
            }
        }
    }
    Ok(())
}
