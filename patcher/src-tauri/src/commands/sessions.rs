//! Session history
//!
//! Browse and clean local Antigravity sessions

use super::antigravity_store::{
    conversation_path, listing_roots, strict_roots, CLI, DESKTOP, MAGPIE, T3,
};
use super::client_versions::external_apps;
use super::deletion_preview::{self, DeletePreview};
use super::orphan_hubs::{self, OrphanHub, StopOutcome};
use super::subagents::Subagent;
use super::{antigravity_clean, antigravity_scan, magpie_probes};

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::path::{Path, PathBuf};

/// Client recorded in the conversation trajectory, independent of its store
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOrigin {
    #[serde(rename = "antigravity")]
    App,
    #[serde(rename = "agy")]
    Cli,
    Vscode,
    Unknown,
}

/// Session metadata
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    /// Physical store used for message loading and cleanup
    pub provider_id: String,
    pub origin: SessionOrigin,
    pub fork_parent_id: Option<String>,
    pub subagent: Option<Subagent>,
    pub session_id: String,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub project_dir: Option<String>,
    pub last_active_at: Option<u64>,
    pub source_path: String,
    /// This source holds index entries but no conversation files for the session
    pub index_only: bool,
    /// A surviving title is still data, never a deletable index-only record
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_only_path: Option<String>,
    /// Verified empty regardless of workspace name, for display filtering only
    pub empty_session: bool,
    /// Known model probes and generated requests, never permission to delete
    pub background_request: bool,
}

/// Expected follow-up work is reported separately from recovery failures
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStatus {
    pub warnings: Vec<String>,
    pub cc_switch_verification_pending: bool,
    pub usage_monitor_cleanup_pending: bool,
    pub cockpit_cleanup_pending: bool,
}

/// Scan results and any warnings from stores that could not be fully scanned or cleaned
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionList {
    pub sessions: Vec<SessionMeta>,
    pub external_apps: Vec<&'static str>,
    pub magpie_store_available: bool,
    pub orphan_hubs: Vec<OrphanHub>,
    pub orphan_hub_stop_supported: bool,
    #[serde(flatten)]
    pub recovery: RecoveryStatus,
}

/// A session or index record targeted for cleanup
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRef {
    pub provider_id: String,
    pub source_path: PathBuf,
    pub session_id: String,
    #[serde(default)]
    pub index_only: bool,
}

impl SessionRef {
    pub(super) fn in_store(
        root: &Path,
        provider: &str,
        id: impl Into<String>,
        index_only: bool,
    ) -> Self {
        let session_id = id.into();
        Self {
            provider_id: provider.into(),
            source_path: conversation_path(root, &session_id),
            session_id,
            index_only,
        }
    }
}

/// Optional cleanup beyond the session stores
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CleanOptions {
    /// Remove session sync records from CC Switch and its backups
    pub cc_switch: bool,
    /// Clear deleted conversation details in the Usage Monitor cache
    pub usage_monitor: bool,
    /// Empty the Antigravity App's Chromium caches
    pub app_cache: bool,
    /// Clear matching Cockpit Tools v6 cache entries
    pub cockpit: bool,
}

/// Per-session deletion errors in order, plus post-commit cleanup warnings
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteReport {
    pub errors: Vec<Option<String>>,
    pub orphan_indexes_deleted: usize,
    #[serde(flatten)]
    pub recovery: RecoveryStatus,
}

/// Magpie model probes included in the deletion confirmation
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MagpieProbePreview {
    pub store: PathBuf,
    pub ids: Vec<String>,
}

/// A single session message
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessage {
    pub role: String,
    pub content: String,
    pub ts: Option<u64>,
}

pub(super) async fn session_worker<T: Send + 'static>(
    action: impl FnOnce(&Path) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let home = std::env::home_dir().ok_or("Cannot find the home directory")?;
        action(&home)
    })
    .await
    .map_err(|error| error.to_string())?
}

/// List session metadata without loading message bodies
#[tauri::command]
pub async fn scan_sessions(sweep_usage_monitor: Option<bool>) -> Result<SessionList, String> {
    session_worker(move |home| {
        Ok(list_sessions(
            home,
            external_apps(home),
            sweep_usage_monitor == Some(true),
        ))
    })
    .await
}

fn list_sessions(
    home: &Path,
    external_apps: Vec<&'static str>,
    sweep_usage_monitor: bool,
) -> SessionList {
    let mut sessions = Vec::new();
    let mut recovery = RecoveryStatus::default();
    let mut magpie_store_available = false;
    for provider in [DESKTOP, CLI, T3, MAGPIE] {
        let roots = match listing_roots(home, provider, &mut recovery.warnings) {
            Ok(roots) => roots,
            Err(error) => {
                let name = if provider == MAGPIE {
                    "Magpie"
                } else {
                    provider
                };
                recovery.warnings.push(format!("{name}: {error}"));
                continue;
            }
        };
        if provider == MAGPIE {
            for root in &roots {
                antigravity_clean::recover_store(home, root, true, &mut recovery);
            }
            magpie_store_available = !roots.is_empty() && external_apps.contains(&MAGPIE);
        } else {
            antigravity_clean::recover_pending(home, &roots, &mut recovery);
        }
        if matches!(provider, T3 | MAGPIE) && !external_apps.contains(&provider) {
            continue;
        }
        sessions.extend(antigravity_scan::scan_roots(
            home,
            provider,
            roots,
            &mut recovery.warnings,
        ));
    }
    antigravity_scan::resolve_index_origins(&mut sessions);
    sessions.sort_by_key(|session| Reverse(session.last_active_at));
    if sweep_usage_monitor && !recovery.usage_monitor_cleanup_pending {
        antigravity_clean::sweep_usage_monitor(home, &mut recovery);
    }
    SessionList {
        sessions,
        external_apps,
        magpie_store_available,
        orphan_hubs: orphan_hubs::find(home),
        orphan_hub_stop_supported: orphan_hubs::stop_supported(),
        recovery,
    }
}

/// Recheck and stop the confirmed orphan hub
#[tauri::command]
pub async fn stop_orphan_hub(hub: OrphanHub) -> Result<StopOutcome, String> {
    session_worker(move |home| orphan_hubs::stop(home, hub)).await
}

/// Load a session's messages on demand
#[tauri::command]
pub async fn load_session_messages(
    provider_id: String,
    source_path: String,
) -> Result<Vec<SessionMessage>, String> {
    session_worker(move |home| {
        antigravity_scan::load_messages(home, &provider_id, Path::new(&source_path))
    })
    .await
}

/// Preview subagents and index targets before showing the deletion confirmation
#[tauri::command]
pub async fn preview_session_deletion(sessions: Vec<SessionRef>) -> Result<DeletePreview, String> {
    session_worker(move |home| Ok(deletion_preview::preview(home, &sessions))).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeDialog {
    title: String,
    sessions: String,
    indexes: String,
    confirm: String,
    cancel: String,
    skipped: String,
}

/// Delete confirmed sessions and indexes, asking again if more targets appear
#[tauri::command]
pub async fn delete_sessions(
    window: tauri::Window,
    sessions: Vec<SessionRef>,
    preview: DeletePreview,
    options: Option<CleanOptions>,
    change_dialog: ChangeDialog,
) -> Result<DeleteReport, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    session_worker(move |home| {
        Ok(antigravity_clean::delete(
            home,
            &sessions,
            &preview,
            options.unwrap_or_default(),
            &|root, ids, indexes| {
                let prompt = if indexes {
                    &change_dialog.indexes
                } else {
                    &change_dialog.sessions
                };
                let list = ids
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("\n");
                let accepted = window
                    .dialog()
                    .message(format!("{prompt}\n\n{}\n{list}", root.display()))
                    .parent(&window)
                    .title(&change_dialog.title)
                    .kind(MessageDialogKind::Warning)
                    .buttons(MessageDialogButtons::OkCancelCustom(
                        change_dialog.confirm.clone(),
                        change_dialog.cancel.clone(),
                    ))
                    .blocking_show();
                if accepted {
                    Ok(())
                } else {
                    Err(change_dialog.skipped.clone().into())
                }
            },
        ))
    })
    .await
}

/// Preview empty Magpie model probes grouped by store
#[tauri::command]
pub async fn preview_magpie_probes() -> Result<Vec<MagpieProbePreview>, String> {
    session_worker(|home| {
        let mut previews = Vec::new();
        for root in strict_roots(home, MAGPIE).map_err(|error| error.to_string())? {
            let preview = magpie_probes::preview(root).map_err(|error| error.to_string())?;
            if !preview.ids.is_empty() {
                previews.push(preview);
            }
        }
        Ok(previews)
    })
    .await
}

/// Recheck and delete only the Magpie probes included in the confirmation
#[tauri::command]
pub async fn delete_magpie_probes(
    ids: Vec<String>,
    store: PathBuf,
) -> Result<RecoveryStatus, String> {
    session_worker(move |home| {
        antigravity_clean::delete_magpie_probes(home, &store, &ids)
            .map_err(|error| error.to_string())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uninstalled_apps_leave_their_sessions_off_the_list_and_on_disk() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        for store in [
            ".t3/userdata/providers/antigravity/work/antigravity-acp",
            ".local/state/magpie-agy-bridge/agy-home/antigravity-cli",
        ] {
            let dir = home.join(store).join("conversations");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("856cc87c-870e-4263-a285-d76de34c9910.pb"),
                b"session",
            )
            .unwrap();
        }
        let hidden = list_sessions(&home, vec![], false);
        assert!(hidden.sessions.is_empty());
        assert!(!hidden.magpie_store_available);
        for app in [T3, MAGPIE] {
            let list = list_sessions(&home, vec![app], false);
            assert_eq!(list.sessions.len(), 1);
            assert_eq!(list.sessions[0].provider_id, app);
            assert_eq!(list.magpie_store_available, app == MAGPIE);
        }
    }

    #[test]
    fn session_list_serializes_the_magpie_button_flag_for_the_viewer() {
        let response = SessionList {
            sessions: Vec::new(),
            external_apps: vec![MAGPIE],
            magpie_store_available: true,
            orphan_hubs: Vec::new(),
            orphan_hub_stop_supported: false,
            recovery: RecoveryStatus::default(),
        };
        let json = serde_json::to_value(response).unwrap();
        assert_eq!(json["magpieStoreAvailable"], true);
        assert_eq!(json["externalApps"], serde_json::json!(["magpie"]));
        assert!(json.get("magpie_store_available").is_none());
        assert_eq!(json["orphanHubs"], serde_json::json!([]));
        assert_eq!(json["orphanHubStopSupported"], false);
    }

    #[test]
    fn delete_report_serializes_the_leftover_index_count_for_the_viewer() {
        let report = DeleteReport {
            errors: vec![None],
            orphan_indexes_deleted: 2,
            recovery: RecoveryStatus::default(),
        };
        let json = serde_json::to_value(report).unwrap();
        assert_eq!(json["orphanIndexesDeleted"], 2);
        assert_eq!(json["usageMonitorCleanupPending"], false);
        assert!(json.get("orphan_indexes_deleted").is_none());
    }
}
