//! Anti-Power Rust backend
//!
//! Browse and clean local Antigravity sessions, and install the usage plugin

mod commands;
#[cfg(target_os = "macos")]
mod macos;
mod updates;

use commands::{
    client_versions, configure_export_directory, delete_magpie_probes, delete_sessions,
    export_session_archive, export_session_markdown, get_export_directory, install_plugin,
    launch_antigravity, launch_vscode_overlay, load_session_messages, plugin_status,
    preview_magpie_probes, preview_session_deletion, refresh_plugin_links, scan_sessions,
    set_vscode_quota_patch, stop_orphan_hub, uninstall_plugin,
};
use tauri::Manager;
use tauri_plugin_deep_link::DeepLinkExt;

fn focus_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        #[cfg(target_os = "macos")]
        macos::cancel_hide(app);
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "macos")]
    let mut fullscreen_observer = None;
    tauri::Builder::default()
        .manage(updates::Updates::default())
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            focus_main(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            if let Some(home) = std::env::home_dir() {
                if let Err(error) = commands::remove_retired_guard(&home) {
                    eprintln!("Could not remove anti-power-log-guard: {error}");
                }
            }
            #[cfg(target_os = "macos")]
            app.manage(macos::PendingHide::default());
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |_| focus_main(&handle));
            #[cfg(target_os = "linux")]
            {
                if let Err(err) = app.deep_link().register_all() {
                    eprintln!("Could not register antipower://: {err}");
                }
            }
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(target_os = "macos")]
                {
                    let _ = window.set_decorations(true);
                    let _ = window.set_title_bar_style(tauri::TitleBarStyle::Overlay);
                    let _ = window.set_title("");
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = window.set_decorations(false);
                }
            }
            Ok(())
        })
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            updates::check_update,
            updates::install_update,
            client_versions,
            scan_sessions,
            stop_orphan_hub,
            load_session_messages,
            get_export_directory,
            configure_export_directory,
            export_session_markdown,
            export_session_archive,
            preview_session_deletion,
            preview_magpie_probes,
            delete_magpie_probes,
            delete_sessions,
            plugin_status,
            install_plugin,
            refresh_plugin_links,
            launch_antigravity,
            launch_vscode_overlay,
            set_vscode_quota_patch,
            uninstall_plugin
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app, event| match event {
            tauri::RunEvent::ExitRequested { api, code, .. }
                if code.is_none() || code == Some(0) =>
            {
                updates::on_exit(app, api);
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::WindowEvent {
                label,
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } if label == "main" => {
                if let Some(window) = app.get_webview_window(&label) {
                    api.prevent_close();
                    if let Err(error) = macos::close(&window, &mut fullscreen_observer) {
                        eprintln!("Could not hide the main window: {error}");
                    }
                }
            }
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } if !has_visible_windows || app.state::<macos::PendingHide>().is_pending() => {
                focus_main(app)
            }
            _ => {}
        });
}
