// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_settings;
mod auto;
mod cable;
mod host;
mod hotkeys;
mod tray;
mod preview_host;
mod updates;
mod opening;
mod recover;
mod session;
mod styles;
mod terms;

use tauri::Manager;

fn main() {
    let mut context = tauri::generate_context!();
    if app_settings::started_hidden() && terms::accepted() {
        // Started with Windows: tray only. "Open Cast" builds the window from the same config.
        for w in &mut context.config_mut().app.windows {
            w.create = false;
        }
    }
    tauri::Builder::default()
        // First, so a second copy stops before it touches the tray, the hotkeys or the mic.
        .plugin(tauri_plugin_single_instance::init(|app, args, _dir| {
            if !args.iter().any(|a| a == app_settings::HIDDEN_ARG) {
                tray::open_main(app);
            }
        }))
        .manage(host::Host::new())
        .manage(preview_host::Preview::new())
        .setup(|app| {
            app.state::<host::Host>().attach(app.handle().clone());
            app_settings::init(app);
            updates::clean_up();
            tray::init(app)?;
            hotkeys::init(app)?;
            auto::init(app);
            recover::init(app);
            session::init(app);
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
            host::scan_cancel,
            tray::app_status,
            tray::set_muted,
            tray::set_bypass,
            app_settings::get_app_settings,
            app_settings::set_app_settings,
            hotkeys::get_hotkeys,
            hotkeys::set_hotkeys,
            auto::get_profiles,
            auto::set_app_rule,
            auto::remove_app_rule,
            auto::set_auto,
            auto::list_apps,
            preview_host::preview_play,
            preview_host::preview_stop,
            preview_host::preview_clear,
            preview_host::record_start,
            preview_host::record_stop,
            cable::install_cable,
            styles::get_styles,
            styles::save_style,
            styles::set_wheel,
            styles::delete_style,
            opening::begin_opening,
            opening::end_opening,
            terms::get_terms,
            terms::accept_terms,
            terms::quit_app,
            updates::check_for_update,
            updates::install_update,
            updates::versions,
            updates::version_seen,
            updates::get_update_setting,
            updates::set_update_setting,
        ])
        .build(context)
        .expect("error while building Cast")
        .run(tray::on_run_event);
}
