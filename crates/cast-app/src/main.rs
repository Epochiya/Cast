// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .manage(host::Host::new())
        .setup(|app| {
            app.state::<host::Host>().attach(app.handle().clone());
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running Cast");
}
