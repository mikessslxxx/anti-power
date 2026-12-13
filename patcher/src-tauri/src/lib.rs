//! Anti-Power Rust backend
//!
//! Browse and clean local Antigravity sessions, and install the usage plugin

mod commands;

use commands::{
    client_versions, configure_export_directory, delete_magpie_probes, delete_sessions,
    export_session_archive, export_session_markdown, get_export_directory, install_plugin,
    launch_antigravity, launch_vscode_overlay, load_session_messages, log_guard_status,
    plugin_status, preview_magpie_probes, preview_session_deletion, refresh_plugin_links,
    scan_sessions, scan_task_logs, set_log_guard, set_vscode_quota_patch, stop_orphan_hub,
    uninstall_plugin,
};
use tauri::Manager;
use tauri_plugin_deep_link::DeepLinkExt;

fn focus_main(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            focus_main(app);
        }))
        .plugin(tauri_plugin_deep_link::init())
        .setup(|app| {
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
            client_versions,
            scan_sessions,
            scan_task_logs,
            log_guard_status,
            set_log_guard,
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
        .run(|_app, _event| {
            #[cfg(target_os = "macos")]
            match _event {
                tauri::RunEvent::WindowEvent {
                    label,
                    event: tauri::WindowEvent::CloseRequested { api, .. },
                    ..
                } if label == "main" => {
                    if let Some(window) = _app.get_webview_window(&label) {
                        if window.hide().is_ok() {
                            api.prevent_close();
                        }
                    }
                }
                tauri::RunEvent::Reopen {
                    has_visible_windows: false,
                    ..
                } => focus_main(_app),
                _ => {}
            }
        });
}
