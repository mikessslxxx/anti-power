//! Tauri commands

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

mod antigravity_clean;
mod antigravity_scan;
mod antigravity_store;
mod cc_switch;
mod cleanup_extras;
mod client_versions;
mod cockpit_cache;
mod deletion_preview;
mod empty_sessions;
mod index_only;
mod log_guard;
mod magpie_probes;
mod orphan_hubs;
mod plugin_install;
mod plugin_links;
mod session_archive;
mod session_export;
mod sessions;
mod subagents;
mod task_logs;
mod usage_ledger;
mod usage_monitor;
mod vscode_quota_patch;

pub use client_versions::client_versions;
pub use log_guard::{log_guard_status, set_log_guard};
pub use plugin_install::{
    install_plugin, launch_antigravity, launch_vscode_overlay, plugin_status, refresh_plugin_links,
    set_vscode_quota_patch, uninstall_plugin,
};
pub use session_export::{
    configure_export_directory, export_session_archive, export_session_markdown,
    get_export_directory,
};
pub use sessions::{
    delete_magpie_probes, delete_sessions, load_session_messages, preview_magpie_probes,
    preview_session_deletion, scan_sessions, stop_orphan_hub,
};
pub use task_logs::scan_task_logs;
