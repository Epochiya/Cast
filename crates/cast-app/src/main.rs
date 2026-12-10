// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;
mod preview_host;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .manage(host::Host::new())
        .manage(preview_host::Preview::new())
        .setup(|app| {
            app.state::<host::Host>().attach(app.handle().clone());
            app.state::<preview_host::Preview>().attach(app.handle().clone(), host::models_dir());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            host::list_devices,
            host::start,
            host::stop,
            host::set_params,
            host::set_monitor,
            host::presets,
            host::save_my_mic,
            host::scan_info,
            host::scan,
            preview_host::preview_play,
            preview_host::preview_stop,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Cast");
}
