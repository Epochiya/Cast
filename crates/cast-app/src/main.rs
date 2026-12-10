// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;
mod hotkeys;
mod tray;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .manage(host::Host::new())
        .setup(|app| {
            app.state::<host::Host>().attach(app.handle().clone());
            tray::init(app)?;
            hotkeys::init(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            host::list_devices,
            host::start,
            host::stop,
            host::set_params,
            host::presets,
            host::save_my_mic,
            host::scan_info,
            host::scan,
            tray::app_status,
            tray::set_muted,
            hotkeys::get_hotkeys,
            hotkeys::set_hotkeys,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Cast")
        .run(tray::on_run_event);
}
