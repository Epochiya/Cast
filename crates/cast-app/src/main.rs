// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auto;
mod host;
mod hotkeys;
mod tray;
mod preview_host;
mod updates;

use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .manage(host::Host::new())
        .manage(preview_host::Preview::new())
        .setup(|app| {
            app.state::<host::Host>().attach(app.handle().clone());
            tray::init(app)?;
            hotkeys::init(app)?;
            auto::init(app);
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
            tray::app_status,
            tray::set_muted,
            hotkeys::get_hotkeys,
            hotkeys::set_hotkeys,
            auto::get_profiles,
            auto::set_app_rule,
            auto::remove_app_rule,
            auto::set_auto,
            preview_host::preview_play,
            preview_host::preview_stop,
            updates::check_for_update,
            updates::get_update_setting,
            updates::set_update_setting,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Cast")
        .run(tray::on_run_event);
}
