//! Coordinate session deletion, index cleanup, and cleanup recovery

use super::antigravity_scan::{contains_id, history_owner, live_ids, mentions_any, open_db};
use super::antigravity_store::{
    checked_file, checked_path, is_t3_store, locate, valid_id, CLI, DESKTOP, INDEX_DB, MAGPIE,
    METADATA, RPC_CACHE, T3,
};
use super::cc_switch;
use super::cleanup_extras::{self, Cleaned};
use super::deletion_preview::{source_path, DeletePreview, StoreIds};
use super::index_only;
use super::magpie_probes;
use super::sessions::{CleanOptions, DeleteReport, RecoveryStatus, SessionRef};
use super::subagents::AgentMetadata;
use super::usage_monitor::{self, CacheCleanup};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;
use sysinfo::{Process, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

pub(super) const STAGE_PREFIX: &str = ".anti-power-clean-";
const PREPARE_PREFIX: &str = ".anti-power-prepare-";
const PURGE_PREFIX: &str = ".anti-power-purge-";
const COMMIT_TABLE: &str = "anti_power_cleanup_commits";
const RECEIPT: &str = "post-clean.json";
const RECEIPT_PREFIX: &str = ".anti-power-extras-";
const SYNC_PENDING: &str = ".anti-power-sync-pending";
const PLAN: &str = "plan.json";
const LOCK: &str = ".anti-power-clean.lock";
const DESKTOP_INDEX: &str = "agyhub_summaries_proto.pb";
const CLI_INDEX: &str = "jetbox_summaries_proto.pb";
pub(super) const RECENTS: &str = "cache/last_conversations.json";
pub(super) const HISTORY: &str = "history.jsonl";
const SIDECAR: &str = "sidecar_data";
type Filter = fn(&[u8], &BTreeSet<String>) -> Result<Option<Vec<u8>>>;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// A failure that every session in the store would hit again
#[derive(Debug)]
struct StoreWide(String);

impl std::fmt::Display for StoreWide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreWide {}

pub(super) fn store_wide(error: impl ToString) -> Box<dyn std::error::Error> {
    Box::new(StoreWide(error.to_string()))
}

// All transactions are settled, but a temporary directory could not be removed
#[derive(Debug)]
struct PurgePending(String);

impl std::fmt::Display for PurgePending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PurgePending {}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Client {
    AppOrCli,
    Ide,
}

#[derive(Clone, Copy)]
enum Scope<'a> {
    Selected,
    MagpieProbes,
    MatchingIndexes(&'a BTreeSet<String>),
    HistoricalIndexes {
        home: &'a Path,
        protected_roots: &'a StoreIds,
    },
}

pub(super) type ConfirmChange<'a> = dyn Fn(&Path, &BTreeSet<String>, bool) -> Result<()> + 'a;

#[derive(Debug)]
struct NewChildren {
    extra: BTreeSet<String>,
    affected: BTreeSet<String>,
}

struct CascadeConsent<'a> {
    ask: &'a ConfirmChange<'a>,
    declined: StoreIds,
}

impl<'a> CascadeConsent<'a> {
    fn new(ask: &'a ConfirmChange<'a>) -> Self {
        Self {
            ask,
            declined: StoreIds::new(),
        }
    }
}

#[derive(Debug)]
struct RemovedSessions {
    ids: BTreeSet<String>,
    full_ids: BTreeSet<String>,
}

impl std::fmt::Display for NewChildren {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Additional nested sessions need confirmation")
    }
}

impl std::error::Error for NewChildren {}

#[derive(Clone, Copy)]
struct ConfirmedTargets<'a> {
    rows: &'a [&'a str],
    explicit: &'a [&'a str],
    index_only: &'a BTreeSet<String>,
    approved: &'a BTreeSet<String>,
    declined: &'a BTreeSet<String>,
    protected_roots: Option<&'a BTreeSet<String>>,
}

pub(super) fn delete_magpie_probes(
    home: &Path,
    confirmed_store: &Path,
    ids: &[String],
) -> Result<RecoveryStatus> {
    if ids.is_empty() {
        return Ok(RecoveryStatus::default());
    }
    if !ids.iter().all(|id| valid_id(id)) || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err("Invalid Magpie model probe selection".into());
    }
    let root = magpie_probes::root(home)?.ok_or("Magpie session store no longer exists")?;
    if root != confirmed_store {
        return Err("Magpie session store changed since the deletion preview".into());
    }
    let targets: Vec<_> = ids.iter().map(String::as_str).collect();
    clean(
        &root,
        CLI_INDEX,
        ConfirmedTargets {
            rows: &targets,
            explicit: &targets,
            index_only: &BTreeSet::new(),
            approved: &BTreeSet::new(),
            declined: &BTreeSet::new(),
            protected_roots: None,
        },
        CleanOptions::default(),
        Scope::MagpieProbes,
        || running_clients()?.require_magpie_closed().map(drop),
    )?;
    let mut recovery = RecoveryStatus::default();
    recover_store(home, &root, true, &mut recovery);
    Ok(recovery)
}

/// Delete sessions, clean leftover indexes, and update external app data
pub(super) fn delete(
    home: &Path,
    sessions: &[SessionRef],
    preview: &DeletePreview,
    options: CleanOptions,
    confirm: &ConfirmChange<'_>,
) -> DeleteReport {
    let (mut report, cleaned_roots) = delete_with_indexes(
        home,
        sessions,
        preview,
        options,
        require_clients_closed,
        confirm,
    );
    for root in cleaned_roots {
        recover_store(home, &root, false, &mut report.recovery);
    }
    report
}

pub(super) fn delete_with_indexes(
    home: &Path,
    sessions: &[SessionRef],
    preview: &DeletePreview,
    options: CleanOptions,
    check_clients: impl Fn(bool) -> Result<()>,
    confirm: &ConfirmChange<'_>,
) -> (DeleteReport, BTreeSet<PathBuf>) {
    let mut consent = CascadeConsent::new(confirm);
    let Batch {
        full_ids,
        errors,
        mut cleaned,
        mut removed,
    } = delete_with(
        home,
        sessions,
        options,
        Scope::Selected,
        &check_clients,
        &preview.selected_children,
        &mut consent,
    );
    let mut report = DeleteReport {
        errors,
        recovery: RecoveryStatus::default(),
        orphan_indexes_deleted: 0,
    };
    if cleaned.is_empty() {
        return (report, cleaned);
    }
    // A child created after preview can have index-only copies in other stores
    let new_full: BTreeSet<_> = full_ids.difference(&preview.full_ids).cloned().collect();
    let mut matching = preview.matching_indexes.clone();
    if !new_full.is_empty() {
        let (late, warning) = index_only::discover(home, sessions, &new_full);
        matching.extend(late.matching);
        if let Some(error) = warning {
            report.recovery.warnings.push(format!(
                "Could not fully verify additional matching indexes: {error}"
            ));
        }
    }
    let targets =
        index_only::targets_after_deletion(sessions, &full_ids, &matching, &preview.orphan_indexes);
    let selected_ids = removed
        .iter()
        .filter_map(|path| path.file_stem()?.to_str().map(str::to_ascii_lowercase))
        .collect();
    for (mut indexes, historical) in [(targets.matching, false), (targets.historical, true)] {
        indexes.retain(|row| {
            let root = row.source_path.parent().and_then(Path::parent);
            !removed.contains(&index_only::index_target_path(row))
                && !root
                    .and_then(|root| consent.declined.get(root))
                    .is_some_and(|ids| ids.contains(&row.session_id.to_ascii_lowercase()))
        });
        if indexes.is_empty() {
            continue;
        }
        let mut protected_roots;
        let scope = if historical {
            protected_roots = preview.skipped_matching_roots.clone();
            for row in sessions.iter().chain(&matching) {
                if let Some(root) = row.source_path.parent().and_then(Path::parent) {
                    protected_roots
                        .entry(root.to_owned())
                        .or_default()
                        .insert(row.session_id.clone());
                }
            }
            protected_roots.retain(|root, ids| {
                ids.retain(|id| !removed.contains(&source_path(root, id)));
                !ids.is_empty()
            });
            Scope::HistoricalIndexes {
                home,
                protected_roots: &protected_roots,
            }
        } else {
            Scope::MatchingIndexes(&selected_ids)
        };
        let batch = delete_with(
            home,
            &indexes,
            options,
            scope,
            &check_clients,
            &preview.matching_ids,
            &mut consent,
        );
        cleaned.extend(batch.cleaned);
        removed.extend(batch.removed);
        for (session, error) in indexes.iter().zip(batch.errors) {
            if let Some(error) = error {
                report.recovery.warnings.push(format!(
                    "Could not clean index at {}: {error}",
                    session.source_path.display()
                ));
            } else if historical {
                report.orphan_indexes_deleted += 1;
            }
        }
    }
    (report, cleaned)
}

struct Batch {
    full_ids: BTreeSet<String>,
    errors: Vec<Option<String>>,
    cleaned: BTreeSet<PathBuf>,
    removed: BTreeSet<PathBuf>,
}

fn delete_with(
    home: &Path,
    sessions: &[SessionRef],
    options: CleanOptions,
    scope: Scope<'_>,
    check_clients: &dyn Fn(bool) -> Result<()>,
    confirmed_ids: &StoreIds,
    consent: &mut CascadeConsent<'_>,
) -> Batch {
    let mut full_ids = BTreeSet::new();
    let mut removed = BTreeSet::new();
    let mut results = vec![None; sessions.len()];
    let mut cleaned = BTreeSet::new();
    let mut stores = BTreeMap::<_, Vec<_>>::new();
    for (i, session) in sessions.iter().enumerate() {
        match locate_store(home, session) {
            Ok(root) => {
                let store = (root, index_name(&session.provider_id));
                let target = (session.session_id.as_str(), session.index_only);
                stores.entry(store).or_default().push((i, target));
            }
            Err(error) => results[i] = Some(error),
        }
    }
    if let Err(error) = check_clients(false) {
        for (i, _) in stores.into_values().flatten() {
            results[i] = Some(error.to_string());
        }
        return Batch {
            full_ids,
            errors: results,
            cleaned,
            removed,
        };
    }
    for ((root, index), group) in stores {
        let targets: Vec<_> = group.iter().map(|(_, (id, _))| *id).collect();
        let index_only: BTreeSet<_> = group
            .iter()
            .filter(|(_, (_, index_only))| *index_only)
            .map(|(_, (id, _))| id.to_ascii_lowercase())
            .collect();
        let mut approved = confirmed_ids.get(&root).cloned().unwrap_or_default();
        if matches!(scope, Scope::Selected) {
            approved.extend(targets.iter().map(|id| (*id).to_owned()));
        }
        let declined = consent.declined.entry(root.clone()).or_default();
        let protected_roots = match scope {
            Scope::HistoricalIndexes {
                protected_roots, ..
            } => protected_roots.get(&root),
            _ => None,
        };
        // Recheck the entire T3 branch even when the selection says index-only
        let t3 = is_t3_store(&root);
        let none = BTreeSet::new();
        let scope = if t3 && matches!(scope, Scope::Selected) {
            Scope::MatchingIndexes(&none)
        } else {
            scope
        };
        let options = if t3 {
            CleanOptions {
                cockpit: options.cockpit,
                ..Default::default()
            }
        } else {
            options
        };
        let check_store = || check_clients(t3);
        let mut clean_group = |rows: &[&str]| -> Result<()> {
            loop {
                match clean(
                    &root,
                    index,
                    ConfirmedTargets {
                        rows,
                        explicit: if matches!(scope, Scope::Selected) {
                            &targets
                        } else {
                            rows
                        },
                        index_only: &index_only,
                        approved: &approved,
                        declined,
                        protected_roots,
                    },
                    options,
                    scope,
                    check_store,
                ) {
                    Ok(committed) => {
                        full_ids.extend(committed.full_ids);
                        cleaned.insert(root.clone());
                        for id in committed.ids {
                            removed.insert(source_path(&root, &id));
                        }
                        return Ok(());
                    }
                    Err(error) => {
                        let extra = error.downcast::<NewChildren>()?;
                        // The database transaction and store lock have been released
                        if let Err(error) = (consent.ask)(
                            &root,
                            &extra.extra,
                            matches!(scope, Scope::MatchingIndexes(_)),
                        ) {
                            declined
                                .extend(extra.affected.iter().map(|id| id.to_ascii_lowercase()));
                            return Err(store_wide(error));
                        }
                        approved.extend(extra.extra);
                    }
                }
            }
        };
        if let Err(error) = clean_group(&targets) {
            // Retry sessions individually on failure, but skip retries for store-wide errors
            let mut error =
                (group.len() == 1 || error.is::<StoreWide>()).then(|| error.to_string());
            for (i, (id, _)) in &group {
                results[*i] = error.clone().or_else(|| match clean_group(&[*id]) {
                    Ok(()) => None,
                    Err(retry) => {
                        if retry.is::<StoreWide>() {
                            error = Some(retry.to_string());
                        }
                        Some(retry.to_string())
                    }
                });
            }
        }
    }
    Batch {
        full_ids,
        errors: results,
        cleaned,
        removed,
    }
}

pub(super) fn locate_store(
    home: &Path,
    session: &SessionRef,
) -> std::result::Result<PathBuf, String> {
    if session.provider_id == MAGPIE || (session.provider_id == T3 && !session.index_only) {
        return Err("This session is read-only".into());
    }
    let (root, id) = locate(home, &session.provider_id, &session.source_path)?;
    if id != session.session_id {
        return Err("Antigravity conversation ID does not match its source".into());
    }
    let relative = root.strip_prefix(home).map_err(|error| error.to_string())?;
    checked_path(home, relative)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "Antigravity session store no longer exists".into())
}

pub(super) fn index_name(provider_id: &str) -> &'static str {
    if provider_id == DESKTOP {
        DESKTOP_INDEX
    } else {
        CLI_INDEX
    }
}

#[derive(Default)]
struct Running {
    clients: Vec<(Client, u32, String)>,
    cc_switch: bool,
    magpie: bool,
    t3: bool,
    cockpit: bool,
}

impl Running {
    fn require_t3_closed(self) -> Result<Self> {
        if self.t3 {
            return Err("Quit T3 Code before cleaning its indexes".into());
        }
        self.require_closed()
    }

    fn require_magpie_closed(self) -> Result<Self> {
        if self.magpie {
            return Err("Quit Magpie before cleaning its model probe sessions".into());
        }
        self.require_closed()
    }

    fn require_closed(self) -> Result<Self> {
        if self.clients.is_empty() {
            return Ok(self);
        }
        let processes = self
            .clients
            .iter()
            .map(|(client, pid, name)| {
                let label = match client {
                    Client::Ide if !name.to_ascii_lowercase().contains("antigravity") => {
                        format!("Antigravity IDE {name}")
                    }
                    _ => name.clone(),
                };
                format!("{label} (PID {pid})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        Err(
            format!("Quit these Antigravity processes before cleaning sessions: {processes}")
                .into(),
        )
    }
}

fn require_clients_closed(t3: bool) -> Result<()> {
    let running = running_clients()?;
    if t3 {
        running.require_t3_closed().map(drop)
    } else {
        running.require_closed().map(drop)
    }
}

fn running_clients() -> Result<Running> {
    let mut system = System::new()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing().with_exe(UpdateKind::OnlyIfNotSet),
    );
    if system.processes().is_empty() {
        return Err("Could not verify that Google Antigravity clients are closed".into());
    }
    let mut running = Running::default();
    let own = sysinfo::get_current_pid().ok();
    let started = own
        .and_then(|pid| system.process(pid))
        .map(Process::start_time);
    for process in system.processes().values() {
        // Anti-Power's own `agy --version` probe is not a client
        if own.is_some()
            && process.parent() == own
            && started.is_some_and(|started| process.start_time() >= started)
        {
            continue;
        }
        let name = process
            .exe()
            .and_then(Path::file_name)
            .unwrap_or_else(|| process.name());
        let name = name.to_string_lossy();
        let path = process
            .exe()
            .map(|path| path.to_string_lossy())
            .unwrap_or_default();
        if let Some(client) = client(&name, &path) {
            running
                .clients
                .push((client, process.pid().as_u32(), name.to_string()));
        }
        running.cc_switch |= cc_switch::is_process_name(&name);
        let lower = name.to_ascii_lowercase();
        let executable = lower.trim_end_matches(".exe");
        running.t3 |= matches!(
            executable,
            "t3" | "t3code" | "t3-code" | "t3 code" | "t3 code (beta)" | "t3 code (nightly)"
        ) || executable.starts_with("t3 code helper");
        running.cockpit |= matches!(
            executable,
            "cockpit-tools" | "cockpit_tools" | "cockpit tools" | "cockpittools"
        );
        running.magpie |= matches!(executable, "magpie" | "magpie-bun");
    }
    running.clients.sort_unstable_by_key(|(_, pid, _)| *pid);
    Ok(running)
}

// Antigravity IDE is out of scope, but it still blocks cleanup while it runs
fn client(name: &str, path: &str) -> Option<Client> {
    let name = name.to_ascii_lowercase();
    let name = name.trim_end_matches(".exe");
    let path = path.to_ascii_lowercase();
    let helper = (name.starts_with("language_server")
        || matches!(name, "agentapi" | "agy-desktop-helper"))
        && path.contains("antigravity");
    let ide = ["antigravity ide", "antigravity-ide", "antigravity-insiders"];
    if ide.contains(&name)
        || (name == "antigravity" || helper) && ide.iter().any(|ide| path.contains(ide))
    {
        Some(Client::Ide)
    } else if matches!(name, "antigravity" | "agy") || helper {
        Some(Client::AppOrCli)
    } else {
        None
    }
}

fn clean(
    root: &Path,
    index: &str,
    targets: ConfirmedTargets<'_>,
    options: CleanOptions,
    scope: Scope<'_>,
    check_clients: impl Fn() -> Result<()>,
) -> Result<RemovedSessions> {
    check_clients().map_err(store_wide)?;
    with_store_lock(root, |root| {
        let mut index_db = open_index_with_identity(root).map_err(store_wide)?;
        if !recovery_dirs(root).map_err(store_wide)?.is_empty() {
            check_clients().map_err(store_wide)?;
            match recover_locked(root, index_db.as_ref().map(|(conn, _)| conn)) {
                Ok(()) => {}
                Err(error) if error.is::<PurgePending>() => {}
                Err(error) => return Err(store_wide(error)),
            }
        }
        clean_locked(
            root,
            index,
            targets,
            options,
            scope,
            check_clients,
            index_db.as_mut().map(|(conn, identity)| (conn, &*identity)),
        )
    })
}

/// Finish or undo interrupted cleanups and name the stores that still need attention
pub(super) fn recover_pending(home: &Path, store_roots: &[PathBuf], recovery: &mut RecoveryStatus) {
    for root in store_roots {
        let relative = root.strip_prefix(home).unwrap_or(root);
        match checked_path(home, relative) {
            Ok(Some(root)) => recover_store(home, &root, false, recovery),
            Ok(None) => {}
            Err(error) => recovery
                .warnings
                .push(format!("{}: {error}", root.display())),
        }
    }
}

pub(super) fn sweep_usage_monitor(home: &Path, recovery: &mut RecoveryStatus) {
    let writer_running =
        || Ok(!running_clients()?.clients.is_empty() || usage_monitor::writer_running()?);
    match usage_monitor::sweep(home, writer_running) {
        Ok(CacheCleanup::Complete) => {}
        Ok(CacheCleanup::Pending) => recovery.usage_monitor_cleanup_pending = true,
        Err(error) => recovery.warnings.push(format!("Usage Monitor: {error}")),
    }
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    local_done: bool,
    ids: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    deleted_databases: BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    selected_ids: BTreeSet<String>,
    options: CleanOptions,
}

impl Receipt {
    fn needs_session_ids(&self) -> bool {
        !self.local_done
            || self.options.cc_switch
            || self.options.usage_monitor
            || self.options.cockpit
    }

    fn read(path: &Path) -> Result<Self> {
        let receipt: Self = serde_json::from_reader(File::open(path)?)?;
        if !receipt.ids.iter().all(|id| valid_id(id))
            || !receipt.selected_ids.is_subset(&receipt.ids)
        {
            return Err("Invalid session ID in cleanup receipt".into());
        }
        Ok(receipt)
    }
}

fn receipts(root: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(suffix) = name.to_str().and_then(|n| n.strip_prefix(RECEIPT_PREFIX)) {
            if valid_stage_suffix(suffix) {
                if !entry.file_type()?.is_file() {
                    return Err("Invalid cleanup receipt".into());
                }
                paths.push(entry.path());
            }
        }
    }
    Ok(paths)
}

pub(super) fn recover_store(
    home: &Path,
    root: &Path,
    is_magpie: bool,
    recovery: &mut RecoveryStatus,
) {
    match recover_store_with(home, root, is_magpie, running_clients) {
        Ok(status) => {
            recovery.warnings.extend(status.warnings);
            recovery.cc_switch_verification_pending |= status.cc_switch_verification_pending;
            recovery.usage_monitor_cleanup_pending |= status.usage_monitor_cleanup_pending;
            recovery.cockpit_cleanup_pending |= status.cockpit_cleanup_pending;
        }
        Err(error) => recovery
            .warnings
            .push(format!("{}: {error}", root.display())),
    }
}

fn recover_store_with(
    home: &Path,
    root: &Path,
    is_magpie: bool,
    clients: fn() -> Result<Running>,
) -> Result<RecoveryStatus> {
    if recovery_dirs(root)?.is_empty()
        && receipts(root)?.is_empty()
        && checked_file(root, SYNC_PENDING)?.is_none()
    {
        return Ok(RecoveryStatus::default());
    }
    with_store_lock(root, |locked| {
        let stages = recovery_dirs(locked)?;
        let running = clients()?;
        let closed = if is_magpie {
            running.require_magpie_closed()
        } else if is_t3_store(root) {
            running.require_t3_closed()
        } else {
            running.require_closed()
        };
        let running = match closed {
            Ok(running) => running,
            Err(error) if stages.is_empty() => {
                let pending_receipts = receipts(locked)?;
                // Pure cache and sync follow-ups can wait for the clients to close
                let mut status = RecoveryStatus {
                    cc_switch_verification_pending: checked_file(locked, SYNC_PENDING)?.is_some(),
                    ..Default::default()
                };
                for path in &pending_receipts {
                    let receipt = Receipt::read(path)?;
                    if !receipt.local_done
                        || !(receipt.options.usage_monitor || receipt.options.cockpit)
                        || receipt.options.app_cache
                        || receipt.options.cc_switch
                    {
                        return Err(error);
                    }
                    status.usage_monitor_cleanup_pending |= receipt.options.usage_monitor;
                    status.cockpit_cleanup_pending |= receipt.options.cockpit;
                }
                return Ok(status);
            }
            Err(error) => return Err(error),
        };
        let replay = || {
            replay_extras(
                home,
                root,
                running.cc_switch,
                usage_monitor::writer_running,
                || Ok(running_clients()?.cockpit),
            )
        };
        if !stages.is_empty() {
            let mut warnings = Vec::new();
            let connection = match open_index(locked) {
                Ok(connection) => connection,
                Err(error) => {
                    for (phase, dir) in &stages {
                        if *phase == Phase::Active && Stage::load(dir)?.plan.has_index {
                            return Err(error);
                        }
                    }
                    warnings.push(format!("{}: {error}", locked.display()));
                    None
                }
            };
            match recover_locked(locked, connection.as_ref()) {
                Ok(()) => compact(connection.as_ref()),
                Err(error) if error.is::<PurgePending>() => warnings.push(error.to_string()),
                Err(error) => return Err(error),
            }
            drop(connection);
            let mut status = replay().map_err(|error| {
                warnings.push(error.to_string());
                warnings.join("\n")
            })?;
            status.warnings.extend(warnings);
            return Ok(status);
        }
        replay()
    })
}

pub(super) fn replay_extras(
    home: &Path,
    root: &Path,
    cc_running: bool,
    monitor_running: fn() -> Result<bool>,
    cockpit_running: fn() -> Result<bool>,
) -> Result<RecoveryStatus> {
    let mut warnings = Vec::new();
    let mut monitor_pending = false;
    let mut cockpit_pending = false;
    let pending = root.join(SYNC_PENDING);
    let mut verify = checked_file(root, SYNC_PENDING)?.is_some();
    let mut swept = false;
    let receipts = receipts(root)?;
    let provider = if root == home.join(".gemini/antigravity") {
        DESKTOP
    } else if is_t3_store(root) {
        T3
    } else {
        CLI
    };
    for path in receipts {
        let outcome: Result<()> = (|| {
            let mut receipt = Receipt::read(&path)?;
            // Recheck the store on replay in case the user has restored a backup
            let mut can_clean_targets = true;
            if !receipt.ids.is_empty() && receipt.needs_session_ids() {
                match live_ids(home, root, provider, Some(&receipt.ids)) {
                    Ok(live) => receipt
                        .ids
                        .retain(|id| !live.contains(&id.to_ascii_lowercase())),
                    Err(error) => {
                        warnings.push(format!(
                            "{}: could not recheck deleted sessions: {error}",
                            root.display()
                        ));
                        can_clean_targets = false;
                    }
                }
            }
            receipt.selected_ids.retain(|id| receipt.ids.contains(id));
            let group = Cleaned {
                root: root.to_owned(),
                ids: receipt.ids,
            };
            if can_clean_targets && !receipt.local_done {
                let errors = cleanup_extras::clean_local(home, &group, &receipt.deleted_databases);
                receipt.local_done = errors.is_empty();
                warnings.extend(errors);
            }
            if receipt.local_done {
                receipt.deleted_databases.clear();
            }
            if receipt.options.app_cache {
                let errors = cleanup_extras::clean_caches(home);
                receipt.options.app_cache = !errors.is_empty();
                warnings.extend(errors);
            }
            if receipt.options.cockpit && can_clean_targets {
                match super::cockpit_cache::clean(home, &group, cockpit_running) {
                    Ok(CacheCleanup::Complete) => receipt.options.cockpit = false,
                    Ok(CacheCleanup::Pending) => cockpit_pending = true,
                    Err(error) => warnings.push(format!("Cockpit Tools: {error}")),
                }
            }
            if receipt.options.usage_monitor && can_clean_targets {
                match usage_monitor::clean(home, &group, &receipt.selected_ids, monitor_running) {
                    Ok(CacheCleanup::Complete) => receipt.options.usage_monitor = false,
                    Ok(CacheCleanup::Pending) => monitor_pending = true,
                    Err(error) => warnings.push(format!("Usage Monitor: {error}")),
                }
            }
            if !receipt.options.usage_monitor {
                receipt.selected_ids.clear();
            }
            if can_clean_targets && receipt.options.cc_switch {
                // An in-flight import may write a cursor after our transaction
                if cc_running && !verify {
                    File::create_new(&pending)?.sync_all()?;
                    verify = true;
                }
                let result = cc_switch::clean(home, &group, cc_running);
                swept = true;
                receipt.options.cc_switch = !result.targets_done;
                // An incomplete orphan sweep can retry without retaining selected IDs
                if !result.warnings.is_empty() && !verify {
                    File::create_new(&pending)?.sync_all()?;
                    verify = true;
                }
                if verify && !cc_running && result.warnings.is_empty() {
                    fs::remove_file(&pending)?;
                    verify = false;
                }
                warnings.extend(result.warnings);
            }
            receipt.ids = group.ids;
            if !receipt.needs_session_ids() {
                if !receipt.options.app_cache {
                    return Ok(fs::remove_file(&path)?);
                }
                receipt.ids.clear();
            }
            cleanup_extras::replace_file(&path, &serde_json::to_vec(&receipt)?)?;
            Ok(())
        })();
        if let Err(error) = outcome {
            warnings.push(format!("{}: {error}", path.display()));
        }
    }
    if verify && !swept {
        let group = Cleaned {
            root: root.to_owned(),
            ids: BTreeSet::new(),
        };
        let errors = cc_switch::clean(home, &group, cc_running).warnings;
        if errors.is_empty() && !cc_running {
            fs::remove_file(pending)?;
        }
        warnings.extend(errors);
    }
    Ok(RecoveryStatus {
        warnings,
        cc_switch_verification_pending: verify && cc_running,
        usage_monitor_cleanup_pending: monitor_pending,
        cockpit_cleanup_pending: cockpit_pending,
    })
}

fn store_lock_file(root: &Path) -> Result<File> {
    let path = checked_file(root, LOCK)?.unwrap_or_else(|| root.join(LOCK));
    Ok(fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?)
}

// Keep a different store from staging files while its absence evidence is in use
pub(super) fn store_read_lock(root: &Path) -> Result<File> {
    let file = match checked_file(root, LOCK)? {
        Some(path) => File::open(path)?,
        None => store_lock_file(root)?,
    };
    file.try_lock_shared()?;
    Ok(file)
}

// Avoid creating a lock file in stores that have never been cleaned
pub(super) fn read_store<T>(root: &Path, read: impl Fn() -> Result<T>) -> Result<T> {
    let locked_read = || {
        let _guard = store_read_lock(root)?;
        read()
    };
    if checked_file(root, LOCK)?.is_some() {
        return locked_read();
    }
    let snapshot = read();
    // Retry under lock if a first cleanup started during the unlocked read
    if checked_file(root, LOCK)?.is_some() {
        drop(snapshot);
        locked_read()
    } else {
        snapshot
    }
}

struct ExclusiveStoreLock(File);

impl Drop for ExclusiveStoreLock {
    fn drop(&mut self) {
        // A child starting concurrently can still hold a duplicate of the locked descriptor
        let _ = self.0.unlock();
    }
}

pub(super) fn with_store_lock<T>(
    root: &Path,
    action: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let lock = || -> Result<(PathBuf, ExclusiveStoreLock)> {
        if fs::symlink_metadata(root)?.file_type().is_symlink() {
            return Err("Cannot clean an Antigravity store through a symlink".into());
        }
        let root = root.canonicalize()?;
        let lock = store_lock_file(&root)?;
        lock.try_lock()
            .map_err(|error| format!("Cannot lock session cleanup: {error}"))?;
        Ok((root, ExclusiveStoreLock(lock)))
    };
    let (root, _lock) = lock().map_err(store_wide)?;
    action(&root)
}

fn clean_locked(
    root: &Path,
    index: &str,
    targets: ConfirmedTargets<'_>,
    options: CleanOptions,
    scope: Scope<'_>,
    check_clients: impl Fn() -> Result<()>,
    index_db: Option<(&mut Connection, &IndexIdentity)>,
) -> Result<RemovedSessions> {
    let (mut connection, identity) = match index_db {
        Some((conn, identity)) => (Some(conn), Some(identity)),
        None => (None, None),
    };
    let tx = connection
        .as_mut()
        .map(|conn| conn.transaction_with_behavior(TransactionBehavior::Immediate))
        .transpose()
        .map_err(store_wide)?;
    let probes_only = matches!(scope, Scope::MagpieProbes);
    let selected = || targets.rows.iter().map(|id| (*id).to_owned()).collect();
    let related = if probes_only {
        let ids = selected();
        let db = tx
            .as_deref()
            .ok_or("Magpie session summary database is missing")?;
        magpie_probes::require_probes(root, db, &ids)?;
        ids
    } else {
        let tree = NestedSessions::read(root, tx.as_deref())?;
        if let Some(roots) = targets.protected_roots {
            // Recheck ancestry in the transaction that will remove the summary rows
            let roots: Vec<_> = roots.iter().map(String::as_str).collect();
            let protected = folded_ids(&tree.related(&roots));
            if let Some(id) = targets
                .rows
                .iter()
                .find(|id| protected.contains(&id.to_ascii_lowercase()))
            {
                return Err(format!(
                    "Session {id} belongs to a branch that was skipped or could not be deleted"
                )
                .into());
            }
        }
        tree.checked_branch(targets.rows, targets.explicit)?
    };
    let ids = if matches!(scope, Scope::HistoricalIndexes { .. }) {
        selected()
    } else {
        related.clone()
    };
    // A declined session may also be reachable through a matching or historical index
    if ids
        .iter()
        .any(|id| targets.declined.contains(&id.to_ascii_lowercase()))
    {
        return Err("This cleanup includes a session whose deletion was canceled".into());
    }
    // A per-row retry must retain casing conflicts from the user's whole selection
    let spelling_ids = if matches!(scope, Scope::Selected) {
        selected_spellings(&ids, targets.approved.iter().map(String::as_str))
    } else {
        ids.clone()
    };
    if matches!(scope, Scope::MatchingIndexes(_)) {
        index_only::require_matching_index_targets(root, &ids)?;
    } else {
        require_matching_artifact_spelling(root, &spelling_ids)?;
    }
    if matches!(scope, Scope::Selected | Scope::MatchingIndexes(_)) {
        let extra: BTreeSet<_> = related.difference(targets.approved).cloned().collect();
        if !extra.is_empty() {
            return Err(Box::new(NewChildren {
                extra,
                affected: related,
            }));
        }
    }
    let mut full_ids = BTreeSet::new();
    if matches!(scope, Scope::Selected) {
        for id in &ids {
            if !targets.index_only.contains(&id.to_ascii_lowercase())
                && index_only::session_has_data(root, id)?
            {
                full_ids.insert(id.to_ascii_lowercase());
            }
        }
    }
    let presence = lock_presence(root, &ids)?;
    let only_indexes = matches!(
        scope,
        Scope::MatchingIndexes(_) | Scope::HistoricalIndexes { .. }
    );
    let (index_only_ids, full_targets) = if only_indexes {
        (ids.clone(), BTreeSet::new())
    } else {
        ids.iter()
            .cloned()
            .partition(|id| targets.index_only.contains(&id.to_ascii_lowercase()))
    };
    let placeholders = session_files(root, &index_only_ids)?;
    let presence_dir = root.join("presence");
    let mut checked_files = Vec::new();
    for (i, path) in placeholders.iter().enumerate() {
        if path.parent() != Some(presence_dir.as_path()) {
            index_only::require_empty_path(path)?;
            checked_files.push(i);
        }
    }
    let mut files = if only_indexes {
        Vec::new()
    } else {
        let mut files = placeholders;
        files.extend(session_files(root, &full_targets)?);
        files
    };
    if options.rpc_cache && matches!(scope, Scope::Selected) {
        for id in &ids {
            files.extend(super::antigravity_scan::rpc_files(root, id)?);
        }
    }
    let brain = root.join("brain");
    let attachment_ids = files
        .iter()
        .filter(|path| path.parent() == Some(brain.as_path()))
        .filter_map(|path| path.file_name()?.to_str().map(str::to_ascii_lowercase))
        .collect();
    let archives = usage_monitor::migration_archives(root, &attachment_ids)?;
    let attachment_sources = usage_monitor::protect_moved_attachments(root, &archives, &files)?;
    let mut replacements = Vec::new();
    if let Some(path) = checked_file(root, index)? {
        let original = fs::read(&path)?;
        if let Some(filtered) = filtered_index(&original, &ids, index == DESKTOP_INDEX)? {
            replacements.push(Replacement {
                path,
                original,
                filtered,
            });
        }
    }
    let caches: [(&str, Filter); 3] = [
        (RECENTS, filtered_recents),
        (METADATA, filtered_metadata),
        (HISTORY, filtered_history),
    ];
    for (name, filter) in caches {
        if name == HISTORY && (only_indexes || probes_only) {
            // Keep prompts visible to the final eligibility check
            continue;
        }
        if let Some(path) = checked_file(root, name)? {
            let original = fs::read(&path)?;
            if let Some(filtered) = filter(&original, &ids)? {
                replacements.push(Replacement {
                    path,
                    original,
                    filtered,
                });
            }
        }
    }
    // T3 index cleanup leaves plugin events and logs untouched
    let skip_local = probes_only || is_t3_store(root);
    let mut events = BTreeMap::new();
    if !skip_local {
        sidecar_changes(root, &ids, &mut events, &mut replacements)?;
        files.extend(events.keys().cloned());
    }
    check_clients().map_err(store_wide)?;
    let mut probe_databases = BTreeMap::new();
    if let Some(tx) = &tx {
        if probes_only {
            for (i, path) in files.iter().enumerate() {
                if matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("db" | "db-wal")
                ) {
                    probe_databases.insert(i, probe_digest(path)?);
                }
            }
            magpie_probes::require_probes(root, tx, &ids)?;
        } else {
            remove_index_rows(tx, &ids)?;
        }
    }
    let stage = Stage::prepare(root, files, &replacements, tx.is_some())?;
    let selected_ids = if options.usage_monitor {
        match scope {
            Scope::Selected => ids.clone(),
            Scope::MatchingIndexes(selected) => ids
                .iter()
                .filter(|id| selected.contains(&id.to_ascii_lowercase()))
                .cloned()
                .collect(),
            _ => BTreeSet::new(),
        }
    } else {
        BTreeSet::new()
    };
    let receipt = Receipt {
        local_done: skip_local,
        selected_ids,
        ids,
        deleted_databases: if skip_local {
            BTreeSet::new()
        } else {
            stage.deleted_databases()
        },
        options,
    };
    let mut commit_attempted = false;
    let result = (|| -> Result<()> {
        stage.write_receipt(&receipt)?;
        stage.apply(root, &replacements)?;
        check_clients().map_err(store_wide)?;
        if matches!(scope, Scope::MatchingIndexes(_)) {
            index_only::require_matching_index_targets(root, &receipt.ids)?;
        } else {
            require_matching_artifact_spelling(root, &spelling_ids)?;
            index_only::require_no_session_data(root, &index_only_ids)?;
        }
        if !only_indexes {
            // An empty placeholder can gain data before it is moved to the staging directory
            for i in checked_files {
                index_only::require_empty_path(&stage.saved_file(i)).map_err(|error| {
                    format!(
                        "{} changed during cleanup: {error}",
                        stage.plan.files[i].path.display()
                    )
                })?;
            }
            if let Some(path) = session_files(root, &full_targets)?.first() {
                return Err(
                    format!("Session file reappeared during cleanup: {}", path.display()).into(),
                );
            }
        }
        let _orphan_locks = match scope {
            Scope::HistoricalIndexes { home, .. } => {
                index_only::lock_historical_sources(home, root, &related)?
            }
            _ => Vec::new(),
        };
        // Staging moved the source `.db`, so only an archive written during cleanup counts here
        usage_monitor::protect_new_archives(root, &attachment_ids, &archives)?;
        for &(slot, id) in &attachment_sources {
            usage_monitor::require_attachment_source(id, &stage.saved_file(slot))?;
        }
        stage.verify_applied(root, &events)?;
        if let Some(db) = tx.as_deref().filter(|_| probes_only) {
            magpie_probes::require_probes(root, db, &receipt.ids)?;
            stage.verify_probes(&probe_databases)?;
            remove_index_rows(db, &receipt.ids)?;
        }
        sync_dir(&stage.dir)?;
        stage.sync_live_parents(root)?;
        require_current_index(root, tx.as_deref().zip(identity))?;
        commit_attempted = true;
        stage.commit(tx)
    })();

    let result = if commit_attempted && result.is_err() {
        // A commit error can leave a visible marker, so settle the recorded outcome
        match stage
            .is_committed(connection.as_deref())
            .map_err(store_wide)?
        {
            true => Ok(()),
            false => result,
        }
    } else {
        result
    };
    if result.is_ok() {
        drop(presence);
    }
    let recovery = recover_locked(root, connection.as_deref());
    let removed = || RemovedSessions {
        ids: receipt.ids,
        full_ids,
    };
    match (result, recovery) {
        (Ok(()), Ok(())) => {
            compact(connection.as_deref());
            Ok(removed())
        }
        (Err(error), Ok(())) => Err(error),
        // The caller retries recovery and reports any remaining work for this committed store
        (Ok(()), Err(_)) => Ok(removed()),
        (Err(error), Err(recovery)) => {
            Err(store_wide(format!("{error}. Recovery failed: {recovery}")))
        }
    }
}

fn open_index(root: &Path) -> Result<Option<Connection>> {
    Ok(open_index_with_identity(root)?.map(|(conn, _)| conn))
}

#[cfg(unix)]
type IndexIdentity = (u64, u64);
#[cfg(not(unix))]
type IndexIdentity = same_file::Handle;

fn index_identity(path: &Path) -> io::Result<IndexIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Closing an independent descriptor for this inode can release SQLite's POSIX locks
        let metadata = fs::symlink_metadata(path)?;
        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    same_file::Handle::from_path(path)
}

fn require_current_index(root: &Path, index: Option<(&Connection, &IndexIdentity)>) -> Result<()> {
    match (index, checked_file(root, INDEX_DB)?) {
        (None, None) => Ok(()),
        (None, Some(_)) => Err(store_wide("Summary database appeared during cleanup")),
        (Some((_conn, original)), Some(path)) if index_identity(&path)? == *original => {
            #[cfg(unix)]
            {
                // Confirm the fd opened by SQLite still matches the path
                let mut moved = -1;
                _conn.file_control(
                    rusqlite::DEFAULT_NAME,
                    rusqlite::FileControl::HasMoved(&mut moved),
                )?;
                if moved != 0 {
                    return Err(store_wide("Summary database changed during cleanup"));
                }
            }
            Ok(())
        }
        _ => Err(store_wide("Summary database changed during cleanup")),
    }
}

fn open_index_with_identity(root: &Path) -> Result<Option<(Connection, IndexIdentity)>> {
    let Some(path) = checked_file(root, INDEX_DB)? else {
        return Ok(None);
    };
    for filename in [
        "conversation_summaries.db-wal",
        "conversation_summaries.db-shm",
        "conversation_summaries.db-journal",
    ] {
        checked_file(root, filename)?;
    }
    let identity = index_identity(&path)?;
    let conn = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    require_current_index(root, Some((&conn, &identity)))?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.pragma_update(None, "synchronous", "FULL")?;
    // Overwrite deleted rows so their text does not linger in free pages
    conn.pragma_update(None, "secure_delete", true)?;
    Ok(Some((conn, identity)))
}

pub(super) fn has_column(conn: &Connection, table: &str, column: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2)",
        [table, column],
        |row| row.get(0),
    )
}

pub(super) fn related_ids(
    root: &Path,
    conn: Option<&Connection>,
    selected: &[&str],
) -> Result<BTreeSet<String>> {
    NestedSessions::read(root, conn)?.checked_related(selected)
}

// Parent UUIDs compare case-insensitively; child IDs retain their spelling on disk
#[derive(Default)]
pub(super) struct NestedSessions {
    children: BTreeMap<String, Vec<String>>,
    unreadable: BTreeMap<String, String>,
}

impl NestedSessions {
    pub(super) fn read_store(root: &Path) -> Result<Self> {
        let db = checked_file(root, INDEX_DB)?
            .map(|path| open_db(&path))
            .transpose()?;
        Self::read(root, db.as_ref())
    }

    pub(super) fn read(root: &Path, conn: Option<&Connection>) -> Result<Self> {
        let mut tree = Self::default();
        let Some(conn) = conn else {
            return Ok(tree);
        };
        if !has_column(conn, "conversation_summaries", "nesting_depth")?
            || !has_column(conn, "conversation_summaries", "parent_conversation_id")?
        {
            return Ok(tree);
        }
        let mut statement = conn.prepare(
            "SELECT * FROM conversation_summaries
             WHERE nesting_depth > 0 AND parent_conversation_id != ''
               AND lower(conversation_id) IN (
                   SELECT lower(conversation_id) FROM conversation_summaries
                   GROUP BY lower(conversation_id) HAVING COUNT(*) = 1
               )",
        )?;
        let mut parents = BTreeMap::new();
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let child: String = row.get("conversation_id")?;
            if valid_id(&child) {
                let (metadata, parsed) = AgentMetadata::from_summary(row, &child);
                if let Some(parent) = metadata.cascade_parent() {
                    if let Err(error) = parsed {
                        tree.unreadable.insert(
                            child.clone(),
                            format!(
                            "Cannot verify fork metadata in raw_summary for {child} at {}: {error}",
                            root.join(INDEX_DB).display()
                        ),
                        );
                    }
                    parents.insert(
                        child.to_ascii_lowercase(),
                        (child, parent.to_ascii_lowercase()),
                    );
                }
            }
        }
        if parents.is_empty() {
            return Ok(tree);
        }
        // Decide the relationship only after seeing all on-disk spellings for this UUID
        let mut databases = BTreeMap::<String, Vec<PathBuf>>::new();
        if let Some(dir) = checked_path(root, Path::new("conversations"))? {
            for entry in fs::read_dir(dir)? {
                let name = entry?.file_name();
                let Some((id, ext)) = name.to_str().and_then(|name| name.rsplit_once('.')) else {
                    continue;
                };
                let key = id.to_ascii_lowercase();
                if ext.eq_ignore_ascii_case("db") && parents.contains_key(&key) {
                    databases
                        .entry(key)
                        .or_default()
                        .push(Path::new("conversations").join(name));
                }
            }
        }
        for (key, (child, parent)) in parents {
            if let Some(paths) = databases.get(&key) {
                match child_database_fork(root, &child, paths) {
                    Ok(true) => {
                        tree.unreadable.remove(&child);
                        continue;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        tree.unreadable.insert(child.clone(), error.to_string());
                    }
                }
            }
            tree.children.entry(parent).or_default().push(child);
        }
        Ok(tree)
    }

    pub(super) fn checked_related(&self, selected: &[&str]) -> Result<BTreeSet<String>> {
        self.checked_branch(selected, selected)
    }

    pub(super) fn checked_branch(
        &self,
        roots: &[&str],
        explicit: &[&str],
    ) -> Result<BTreeSet<String>> {
        let related = self.related(roots);
        for (child, error) in &self.unreadable {
            if related.contains(child) && !explicit.contains(&child.as_str()) {
                return Err(error.clone().into());
            }
        }
        Ok(related)
    }

    // Inventory retains uncertain links so a possible child's data also protects its parent
    pub(super) fn related(&self, selected: &[&str]) -> BTreeSet<String> {
        let mut ids: BTreeSet<_> = selected.iter().map(|id| (*id).to_owned()).collect();
        let mut pending: Vec<_> = ids.iter().cloned().collect();
        while let Some(parent) = pending.pop() {
            if let Some(children) = self.children.get(&parent.to_ascii_lowercase()) {
                for child in children {
                    if ids.insert(child.clone()) {
                        pending.push(child.clone());
                    }
                }
            }
        }
        ids
    }

    pub(super) fn ancestors_of<'a>(&'a self, protected: &HashSet<String>) -> HashSet<&'a str> {
        let parents: HashMap<_, _> = self
            .children
            .iter()
            .flat_map(|(parent, children)| {
                children
                    .iter()
                    .map(|child| (child.to_ascii_lowercase(), parent.as_str()))
            })
            .collect();
        let mut pending: Vec<_> = parents
            .iter()
            .filter_map(|(child, parent)| protected.contains(child).then_some(*parent))
            .collect();
        let mut ancestors = HashSet::new();
        while let Some(id) = pending.pop() {
            if ancestors.insert(id) {
                pending.extend(parents.get(id).copied());
            }
        }
        ancestors
    }
}

fn child_database_fork(root: &Path, child: &str, paths: &[PathBuf]) -> Result<bool> {
    let mut database: Option<PathBuf> = None;
    for relative in paths {
        // Check the spelling SQLite will actually open, including on case-sensitive volumes
        let canonical = relative.with_extension("db");
        let path = checked_file(root, &canonical).map_err(|e| {
            format!(
                "Cannot verify fork metadata at {}: {e}",
                root.join(relative).display()
            )
        })?;
        let Some(path) = path else {
            if &canonical != relative {
                continue;
            }
            return Err(format!(
                "Conversation database disappeared: {}",
                root.join(relative).display()
            )
            .into());
        };
        if let Some(other) = &database {
            if other != &path {
                return Err(format!(
                    "Ambiguous conversation databases for {child}: {} and {}",
                    other.display(),
                    path.display()
                )
                .into());
            }
        }
        database = Some(path);
    }
    let Some(path) = database else {
        return Ok(false);
    };
    let mut metadata = AgentMetadata::default();
    let parsed = open_db(&path)
        .map_err(Into::into)
        .and_then(|db| metadata.read_trajectory_metadata(&db, child));
    if metadata.is_fork() {
        return Ok(true);
    }
    parsed
        .map(|()| false)
        .map_err(|e| format!("Cannot verify fork metadata at {}: {e}", path.display()).into())
}

fn remove_index_rows(conn: &Connection, ids: &BTreeSet<String>) -> Result<()> {
    // One statement per table, since the FTS table has no index on the ID
    let ids = serde_json::to_string(&folded_ids(ids))?;
    for table in [
        "conversation_summaries",
        "conversations_fts",
        "conversation_parents",
    ] {
        let definition: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(definition) = definition {
            let removed = conn.execute(
                &format!(
                    "DELETE FROM {table} WHERE lower(conversation_id) IN
                     (SELECT value FROM json_each(?1))"
                ),
                [&ids],
            )?;
            if removed > 0
                && table == "conversations_fts"
                && definition.to_ascii_lowercase().contains("using fts5")
            {
                // Rebuild the FTS index without enabling a persistent format change
                conn.execute(
                    "INSERT INTO conversations_fts(conversations_fts) VALUES ('rebuild')",
                    [],
                )?;
            }
        }
    }
    Ok(())
}

fn compact(connection: Option<&Connection>) {
    if let Some(conn) = connection {
        // Compact removed rows out of free pages; a reader can defer either step without undoing the deletion
        let _ = conn.execute_batch("VACUUM");
        let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    }
}

fn lock_presence(root: &Path, ids: &BTreeSet<String>) -> Result<Vec<File>> {
    let mut locks = Vec::new();
    for id in ids {
        if let Some(path) = checked_file(root, &format!("presence/{id}.lock"))? {
            let file = fs::OpenOptions::new().read(true).write(true).open(path)?;
            file.try_lock()
                .map_err(|error| format!("Cannot lock conversation {id}: {error}"))?;
            locks.push(file);
        }
    }
    Ok(locks)
}

pub(super) fn session_files(root: &Path, ids: &BTreeSet<String>) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for id in ids {
        for relative in session_artifacts(id) {
            if let Some(path) = checked_file(root, &relative)? {
                files.push(path);
            }
        }
        if let Some(path) = checked_path(root, &Path::new("brain").join(id))? {
            if !path.is_dir() {
                return Err(format!("Expected a session directory at {}", path.display()).into());
            }
            files.push(path);
        }
    }
    Ok(files)
}

fn session_artifacts(id: &str) -> [String; 7] {
    let [db, wal, shm, journal] = conversation_db_artifacts(id);
    [
        db,
        wal,
        shm,
        journal,
        format!("conversations/{id}.pb"),
        format!("annotations/{id}.pbtxt"),
        format!("presence/{id}.lock"),
    ]
}

fn conversation_db_artifacts(id: &str) -> [String; 4] {
    [
        format!("conversations/{id}.db"),
        format!("conversations/{id}.db-wal"),
        format!("conversations/{id}.db-shm"),
        format!("conversations/{id}.db-journal"),
    ]
}

// Index IDs are case-insensitive, but distinct filesystem entries may use another spelling
pub(super) fn require_matching_artifact_spelling(
    root: &Path,
    ids: &BTreeSet<String>,
) -> Result<()> {
    let mut selected = BTreeMap::<String, Option<&str>>::new();
    for id in ids {
        selected
            .entry(id.to_ascii_lowercase())
            .and_modify(|expected| *expected = None)
            .or_insert(Some(id.as_str()));
    }
    for directory in ["brain", "conversations", "annotations", "presence"] {
        let Some(dir) = checked_path(root, Path::new(directory))? else {
            continue;
        };
        for entry in fs::read_dir(dir)? {
            let name = entry?.file_name();
            let relative = Path::new(directory).join(name);
            let Some(id) = relative.file_stem().and_then(|id| id.to_str()) else {
                continue;
            };
            let key = id.to_ascii_lowercase();
            let Some(expected) = selected.get(&key) else {
                continue;
            };
            if *expected == Some(id) {
                continue;
            }
            // A canonical cleanup path can resolve a .DB, .PB or other case variant
            let mut canonical = relative.clone();
            if let Some(ext) = relative.extension() {
                canonical.set_extension(ext.to_ascii_lowercase());
            }
            if (PlannedFile {
                path: canonical.clone(),
                replace: false,
            })
            .validate()
                && (relative == canonical || checked_path(root, &canonical)?.is_some())
            {
                return Err(format!(
                    "Session artifact uses a different ID spelling: {}",
                    root.join(relative).display()
                )
                .into());
            }
        }
    }
    Ok(())
}

pub(super) fn selected_spellings<'a>(
    ids: &BTreeSet<String>,
    selected: impl Iterator<Item = &'a str>,
) -> BTreeSet<String> {
    let keys = folded_ids(ids);
    let mut spellings = ids.clone();
    spellings.extend(
        selected
            .filter(|id| keys.contains(&id.to_ascii_lowercase()))
            .map(str::to_owned),
    );
    spellings
}

fn folded_ids(ids: &BTreeSet<String>) -> BTreeSet<String> {
    ids.iter().map(|id| id.to_ascii_lowercase()).collect()
}

pub(super) fn conversation_db_id(path: &Path) -> Option<&str> {
    (path.extension()? == "db").then(|| conversation_db_artifact_id(path))?
}

fn conversation_db_artifact_id(path: &Path) -> Option<&str> {
    let id = path.file_stem()?.to_str()?;
    (path.parent()? == Path::new("conversations")
        && matches!(
            path.extension()?.to_str()?,
            "db" | "db-wal" | "db-shm" | "db-journal"
        )
        && valid_id(id))
    .then_some(id)
}

// A cache in an unknown format blocks cleanup only when it names the conversation
fn unrecognized(bytes: &[u8], ids: &BTreeSet<String>, name: &str) -> Result<Option<Vec<u8>>> {
    if mentions_any(bytes, ids) {
        return Err(
            format!("A selected conversation is referenced in an unrecognized {name}").into(),
        );
    }
    Ok(None)
}

fn filtered_recents(bytes: &[u8], ids: &BTreeSet<String>) -> Result<Option<Vec<u8>>> {
    let Ok(mut value) = serde_json::from_slice::<BTreeMap<String, String>>(bytes) else {
        return unrecognized(bytes, ids, "recent conversation cache");
    };
    let ids = folded_ids(ids);
    let count = value.len();
    value.retain(|_, id| !ids.contains(&id.to_ascii_lowercase()));
    Ok((value.len() != count)
        .then(|| serde_json::to_vec_pretty(&value))
        .transpose()?)
}

fn filtered_metadata(bytes: &[u8], ids: &BTreeSet<String>) -> Result<Option<Vec<u8>>> {
    let mut value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    let Some(entries) = value
        .get_mut("conversations")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return unrecognized(bytes, ids, "conversation metadata cache");
    };
    let ids = folded_ids(ids);
    let count = entries.len();
    entries.retain(|id, _| !ids.contains(&id.to_ascii_lowercase()));
    Ok((entries.len() != count)
        .then(|| serde_json::to_vec_pretty(&value))
        .transpose()?)
}

// Drop the prompts that the Antigravity CLI recorded for the conversation and keep other lines byte for byte
fn filtered_history(bytes: &[u8], ids: &BTreeSet<String>) -> Result<Option<Vec<u8>>> {
    let mut result = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !history_owner(line).is_some_and(|owner| contains_id(ids, &owner)) {
            result.extend_from_slice(line);
        }
    }
    Ok((result.len() != bytes.len()).then_some(result))
}

#[derive(Clone, Copy, PartialEq)]
enum SidecarFile {
    Event,
    UsageCache,
    Log,
}

// Plugin sidecars keep files under sidecar_data/<plugin>/<panel>/
fn sidecar_file(relative: &Path) -> Option<SidecarFile> {
    let parts: Vec<&str> = relative
        .components()
        .map(|part| match part {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let [SIDECAR, _, _, folder, name] = parts[..] else {
        return None;
    };
    match (folder, name) {
        ("events", name) if name.ends_with(".json") => Some(SidecarFile::Event),
        // Accept cache replacements in recovery journals from earlier releases
        ("data", "trajectory_usage_cache.json") => Some(SidecarFile::UsageCache),
        ("logs", "sidecar.log") => Some(SidecarFile::Log),
        _ => None,
    }
}

fn entries(dir: &Path, folders: bool) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    if !fs::symlink_metadata(dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Ok(paths);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if if folders {
            kind.is_dir()
        } else {
            kind.is_file()
        } {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn sidecar_changes(
    root: &Path,
    ids: &BTreeSet<String>,
    events: &mut BTreeMap<PathBuf, Vec<u8>>,
    replacements: &mut Vec<Replacement>,
) -> Result<()> {
    for plugin in entries(&root.join(SIDECAR), true)? {
        for panel in entries(&plugin, true)? {
            // Usage caches are handled after commit, once every session store has been checked
            for folder in ["events", "logs"] {
                for path in entries(&panel.join(folder), false)? {
                    let Some(kind) = sidecar_file(path.strip_prefix(root)?) else {
                        continue;
                    };
                    let original = fs::read(&path)?;
                    let filtered = match kind {
                        SidecarFile::Event => {
                            if event_conversation(&original).is_some_and(|id| contains_id(ids, &id))
                            {
                                events.insert(path, original);
                            }
                            continue;
                        }
                        SidecarFile::UsageCache => continue,
                        SidecarFile::Log => filtered_lines(&original, ids),
                    };
                    if let Some(filtered) = filtered {
                        replacements.push(Replacement {
                            path,
                            original,
                            filtered,
                        });
                    }
                }
            }
        }
    }
    Ok(())
}

// A sidecar event belongs to the conversation it was raised in; events from forks name the original as root
fn event_conversation(bytes: &[u8]) -> Option<String> {
    let event = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
    let metadata = &event["payload"]["conversationMetadata"]["metadata"];
    let nested = metadata["nestingDepth"].as_u64().unwrap_or(0) > 0;
    let forked = metadata["parentConversationId"]
        .as_str()
        .is_some_and(|parent| !parent.is_empty());
    if forked && !nested {
        return None;
    }
    metadata["rootConversationId"].as_str().map(str::to_owned)
}

fn filtered_lines(bytes: &[u8], ids: &BTreeSet<String>) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(bytes.len());
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        if !mentions_any(line, ids) {
            result.extend_from_slice(line);
        }
    }
    (result.len() != bytes.len()).then_some(result)
}

// Filter summary entries while preserving unrelated protobuf fields byte for byte
fn filtered_index(bytes: &[u8], ids: &BTreeSet<String>, desktop: bool) -> Result<Option<Vec<u8>>> {
    let mut result = Vec::with_capacity(bytes.len());
    let invalid = || store_wide("Unrecognized Antigravity summary index format");
    let folded = folded_ids(ids);
    let mut rest = bytes;
    while !rest.is_empty() {
        let (tag, body, raw) = next_field(&mut rest).ok_or_else(invalid)?;
        if let Some((id, _)) = summary_entry(tag, body, desktop).map_err(|()| invalid())? {
            if folded.contains(&id.to_ascii_lowercase()) {
                continue;
            }
        } else if mentions_any(raw, ids) {
            return Err(
                "A selected conversation is referenced in an unsupported summary field".into(),
            );
        }
        result.extend_from_slice(raw);
    }
    Ok((result.len() != bytes.len()).then_some(result))
}

pub(super) fn session_index_subset(
    mut bytes: &[u8],
    ids: &BTreeSet<String>,
    desktop: bool,
) -> Result<Vec<u8>> {
    let mut subset = Vec::new();
    let folded = folded_ids(ids);
    while !bytes.is_empty() {
        let (tag, body, raw) = next_field(&mut bytes).ok_or("Malformed summary index")?;
        match summary_entry(tag, body, desktop).map_err(|_| "Malformed summary entry")? {
            Some((id, _)) if folded.contains(&id.to_ascii_lowercase()) => {
                subset.extend_from_slice(raw)
            }
            None if mentions_any(raw, ids) => {
                return Err(
                    "A selected conversation is referenced in an unsupported summary field".into(),
                );
            }
            _ => {}
        }
    }
    Ok(subset)
}

/// Decode the summary index without treating malformed entries as an empty store
pub(super) fn indexed_ids(bytes: &[u8], desktop: bool, orphan_sweep: bool) -> Result<Vec<String>> {
    Ok(indexed_entries(bytes, desktop, orphan_sweep)?
        .into_iter()
        .map(|(id, _)| id.to_owned())
        .collect())
}

pub(super) fn indexed_entries(
    bytes: &[u8],
    desktop: bool,
    orphan_sweep: bool,
) -> Result<Vec<(&str, &[u8])>> {
    let mut entries = Vec::new();
    let mut rest = bytes;
    while !rest.is_empty() {
        let (tag, body, _) = next_field(&mut rest).ok_or("Malformed summary index")?;
        if let Some(entry) =
            summary_entry(tag, body, desktop).map_err(|_| "Malformed summary entry")?
        {
            entries.push(entry);
        } else if orphan_sweep && tag & 7 == 2 {
            return Err("Unknown field in the summary index".into());
        }
    }
    Ok(entries)
}

fn summary_entry(
    tag: u64,
    body: &[u8],
    desktop: bool,
) -> std::result::Result<Option<(&str, &[u8])>, ()> {
    // The App's UUID-to-timestamp map has a varint value with an empty body
    match tag {
        10 => map_entry(body, 18).map(Some).ok_or(()),
        18 if desktop => Ok(map_entry(body, 16)),
        _ => Ok(None),
    }
}

fn map_entry(mut entry: &[u8], value_tag: u64) -> Option<(&str, &[u8])> {
    let mut key = None;
    let mut value = None;
    while !entry.is_empty() {
        let (tag, body, _) = next_field(&mut entry)?;
        if tag == 10 && key.is_none() {
            let id = std::str::from_utf8(body).ok()?;
            if !valid_id(id) {
                return None;
            }
            key = Some(id);
        } else if tag == value_tag && value.is_none() {
            value = Some(body);
        } else {
            return None;
        }
    }
    key.zip(value)
}

pub(super) fn next_field<'a>(rest: &mut &'a [u8]) -> Option<(u64, &'a [u8], &'a [u8])> {
    let from = *rest;
    let tag = varint(rest)?;
    if tag >> 3 == 0 {
        return None;
    }
    let size = match tag & 7 {
        0 => {
            varint(rest)?;
            0
        }
        1 => 8,
        2 => usize::try_from(varint(rest)?).ok()?,
        5 => 4,
        _ => return None,
    };
    let body = rest.get(..size)?;
    *rest = rest.get(size..)?;
    Some((tag, body, &from[..from.len() - rest.len()]))
}

pub(super) fn varint(rest: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, tail) = rest.split_first()?;
        *rest = tail;
        if shift == 63 && *byte > 1 {
            return None;
        }
        value |= u64::from(byte & 0x7f) << shift;
        if *byte < 0x80 {
            return Some(value);
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Prepare,
    Active,
    Purge,
}

impl Phase {
    fn prefix(self) -> &'static str {
        match self {
            Self::Prepare => PREPARE_PREFIX,
            Self::Active => STAGE_PREFIX,
            Self::Purge => PURGE_PREFIX,
        }
    }

    fn remove_dir(self, path: &Path) -> io::Result<()> {
        let result = fs::remove_dir_all(path);
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if self == Self::Purge
            && result
                .as_ref()
                .is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        {
            return retry_readonly_purge(path);
        }
        result
    }
}

fn valid_stage_suffix(suffix: &str) -> bool {
    matches!(suffix.len(), 6 | 12) && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn recovery_dirs(root: &Path) -> Result<Vec<(Phase, PathBuf)>> {
    let mut dirs = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        for phase in [Phase::Prepare, Phase::Active, Phase::Purge] {
            if let Some(suffix) = name.strip_prefix(phase.prefix()) {
                if valid_stage_suffix(suffix) && (phase != Phase::Prepare || suffix.len() == 12) {
                    if !entry.file_type()?.is_dir() {
                        return Err(format!("Invalid cleanup directory: {name}").into());
                    }
                    dirs.push((phase, entry.path()));
                }
                break;
            }
        }
    }
    Ok(dirs)
}

fn recover_locked(root: &Path, connection: Option<&Connection>) -> Result<()> {
    let mut dirs = recovery_dirs(root)?;
    for (phase, dir) in &mut dirs {
        if *phase == Phase::Active {
            let stage = Stage::load(dir)?;
            if !stage.is_committed(connection)? {
                stage.restore(root)?;
            } else {
                sync_dir(dir)?;
                if let Some(receipt) = checked_file(dir, RECEIPT)? {
                    let suffix = dir
                        .file_name()
                        .and_then(|n| n.to_str())
                        .and_then(|n| n.strip_prefix(STAGE_PREFIX))
                        .ok_or("Invalid cleanup stage")?;
                    rename_exclusive(&receipt, &root.join(format!("{RECEIPT_PREFIX}{suffix}")))?;
                    sync_dir(root)?;
                }
            }
            *dir = phase_path(root, dir, Phase::Active, Phase::Purge)?;
            *phase = Phase::Purge;
        }
    }
    if !dirs.is_empty() {
        // Keep the commit marker until the active directories are durably retired
        sync_dir(root)?;
        if let Some(conn) = connection {
            if let Err(error) = conn.execute(&format!("DROP TABLE IF EXISTS {COMMIT_TABLE}"), []) {
                return Err(PurgePending(format!(
                    "Could not clear cleanup commit markers: {error}"
                ))
                .into());
            }
        }
        let mut pending = Vec::new();
        for (phase, dir) in dirs {
            if let Err(error) = phase.remove_dir(&dir) {
                pending.push(format!(
                    "Cleanup files remain at {}: {error}",
                    dir.display()
                ));
            }
        }
        if !pending.is_empty() {
            return Err(PurgePending(pending.join("\n")).into());
        }
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn retry_readonly_purge(path: &Path) -> io::Result<()> {
    use rustix::fs::{openat, Dir, FileType, Mode, OFlags, CWD};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    const FLAGS: OFlags = OFlags::RDONLY
        .union(OFlags::DIRECTORY)
        .union(OFlags::NOFOLLOW)
        .union(OFlags::CLOEXEC);

    // Use directory fds so symlinks cannot redirect chmod
    fn allow_removal(dir: &File, device: u64) -> io::Result<()> {
        let meta = dir.metadata()?;
        if meta.dev() != device {
            return Err(io::Error::from(io::ErrorKind::CrossesDevices));
        }
        let mode = meta.permissions().mode();
        if meta.uid() == rustix::process::geteuid().as_raw() && mode & 0o300 != 0o300 {
            dir.set_permissions(fs::Permissions::from_mode(mode | 0o300))?;
        }
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == c"."
                || name == c".."
                || !matches!(entry.file_type(), FileType::Directory | FileType::Unknown)
            {
                continue;
            }
            match openat(dir, name, FLAGS, Mode::empty()) {
                Ok(child) => allow_removal(&File::from(child), device)?,
                Err(
                    rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP | rustix::io::Errno::NOENT,
                ) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    let dir = File::from(openat(CWD, path, FLAGS, Mode::empty())?);
    allow_removal(&dir, dir.metadata()?.dev())?;
    fs::remove_dir_all(path)
}

fn phase_path(root: &Path, path: &Path, from: Phase, to: Phase) -> Result<PathBuf> {
    let suffix = path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix(from.prefix()))
        .ok_or("Invalid cleanup directory name")?;
    let destination = root.join(format!("{}{suffix}", to.prefix()));
    rename_exclusive(path, &destination)?;
    sync_dir(root)?;
    Ok(destination)
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_: &Path) -> io::Result<()> {
    Ok(())
}

// FAT/exFAT and network mounts report hard-link absence through platform-specific errors
fn hard_link_unsupported(error: &io::Error) -> bool {
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(1 | 50)) {
        return true;
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    if error.raw_os_error() == Some(rustix::io::Errno::PERM.raw_os_error()) {
        return true;
    }
    error.kind() == io::ErrorKind::Unsupported
}

// The destination must stay absent through the rename, including for directories
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};

    Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
}

#[cfg(windows)]
fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    const MOVEFILE_WRITE_THROUGH: u32 = 8;
    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid cleanup path",
            ));
        }
        units.push(0);
        Ok(units)
    };
    let from = wide(from)?;
    let to = wide(to)?;
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn rename_exclusive(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Exclusive rename is unavailable",
    ))
}

struct Stage {
    dir: PathBuf,
    plan: CleanupPlan,
}

struct Replacement {
    path: PathBuf,
    original: Vec<u8>,
    filtered: Vec<u8>,
}

#[derive(Deserialize, Serialize)]
struct CleanupPlan {
    has_index: bool,
    #[serde(default)]
    replacement_identity: ReplacementIdentity,
    files: Vec<PlannedFile>,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Serialize)]
enum ReplacementIdentity {
    #[default]
    Legacy,
    HardLink,
    BytesOnly,
}

#[derive(Deserialize, Serialize)]
struct PlannedFile {
    path: PathBuf,
    replace: bool,
}

fn probe_digest(path: &Path) -> Result<[u8; 32]> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(format!(
            "Expected a Magpie probe database file at {}",
            path.display()
        )
        .into());
    }
    let mut digest = Sha256::new();
    io::copy(&mut File::open(path)?, &mut digest)?;
    Ok(digest.finalize().into())
}

impl PlannedFile {
    fn validate(&self) -> bool {
        if let Some(kind) = sidecar_file(&self.path) {
            return self.replace == (kind != SidecarFile::Event);
        }
        if self.replace {
            return [DESKTOP_INDEX, CLI_INDEX, RECENTS, METADATA, HISTORY]
                .iter()
                .any(|name| self.path == Path::new(name));
        }
        if let Ok(rest) = self.path.strip_prefix(RPC_CACHE) {
            return rest.parent().and_then(Path::to_str).is_some_and(valid_id)
                && matches!(
                    rest.file_name().and_then(|name| name.to_str()),
                    Some("usage.jsonl" | "manifest.json")
                );
        }
        let Some(id) = self.path.file_stem().and_then(|stem| stem.to_str()) else {
            return false;
        };
        if !valid_id(id) {
            return false;
        }
        self.path == Path::new("brain").join(id)
            || session_artifacts(id)
                .iter()
                .any(|name| self.path == Path::new(name))
    }
}

impl Stage {
    fn saved_file(&self, i: usize) -> PathBuf {
        self.dir.join(format!("saved-{i}"))
    }

    fn deleted_databases(&self) -> BTreeSet<PathBuf> {
        self.plan
            .files
            .iter()
            .filter(|file| !file.replace && conversation_db_id(&file.path).is_some())
            .map(|file| file.path.clone())
            .collect()
    }

    fn prepare(
        root: &Path,
        files: Vec<PathBuf>,
        replacements: &[Replacement],
        has_index: bool,
    ) -> Result<Self> {
        Self::prepare_with_link(root, files, replacements, has_index, |from, to| {
            fs::hard_link(from, to)
        })
    }

    fn prepare_with_link(
        root: &Path,
        files: Vec<PathBuf>,
        replacements: &[Replacement],
        has_index: bool,
        link: impl Fn(&Path, &Path) -> io::Result<()>,
    ) -> Result<Self> {
        let temp = tempfile::Builder::new()
            .prefix(PREPARE_PREFIX)
            .rand_bytes(12)
            .tempdir_in(root)?;
        let mut plan = CleanupPlan {
            has_index,
            replacement_identity: ReplacementIdentity::HardLink,
            files: Vec::new(),
        };
        for path in files {
            plan.files.push(PlannedFile {
                path: path.strip_prefix(root)?.to_owned(),
                replace: false,
            });
        }
        for replacement in replacements {
            let i = plan.files.len();
            let pending = temp.path().join(format!("publish-{i}"));
            for path in [temp.path().join(format!("next-{i}")), pending.clone()] {
                let mut file = File::create_new(path)?;
                file.write_all(&replacement.filtered)?;
                file.sync_all()?;
            }
            if plan.replacement_identity == ReplacementIdentity::HardLink {
                // Record the fallback before publishing the plan or moving live files
                match link(&pending, &temp.path().join(format!("installed-{i}"))) {
                    Ok(()) => {}
                    Err(error) if hard_link_unsupported(&error) => {
                        plan.replacement_identity = ReplacementIdentity::BytesOnly;
                    }
                    Err(error) => {
                        return Err(store_wide(format!(
                            "Cannot stage a hard link for {}: {error}",
                            replacement.path.display()
                        )));
                    }
                }
            }
            plan.files.push(PlannedFile {
                path: replacement.path.strip_prefix(root)?.to_owned(),
                replace: true,
            });
        }
        let mut plan_file = File::create_new(temp.path().join(PLAN))?;
        serde_json::to_writer(&mut plan_file, &plan)?;
        plan_file.sync_all()?;
        drop(plan_file);

        // No live files move until the complete plan has been published
        sync_dir(temp.path())?;
        let dir = phase_path(root, &temp.keep(), Phase::Prepare, Phase::Active)?;
        Ok(Self { dir, plan })
    }

    fn load(dir: &Path) -> Result<Self> {
        let file = checked_file(dir, PLAN)?
            .ok_or_else(|| format!("Cleanup recovery plan missing at {}", dir.display()))?;
        let plan: CleanupPlan = serde_json::from_reader(File::open(file)?)?;
        let mut paths = BTreeSet::new();
        if !plan
            .files
            .iter()
            .all(|file| file.validate() && paths.insert(&file.path))
        {
            return Err(format!("Invalid cleanup recovery plan at {}", dir.display()).into());
        }
        Ok(Self {
            dir: dir.to_owned(),
            plan,
        })
    }

    fn write_receipt(&self, receipt: &Receipt) -> Result<()> {
        let mut file = File::create_new(self.dir.join(RECEIPT))?;
        serde_json::to_writer(&mut file, receipt)?;
        file.sync_all()?;
        Ok(())
    }

    fn apply(&self, root: &Path, replacements: &[Replacement]) -> Result<()> {
        let mut replacements = replacements.iter();
        for (i, file) in self.plan.files.iter().enumerate() {
            let path = checked_path(root, &file.path)?
                .ok_or_else(|| format!("Session file disappeared: {}", file.path.display()))?;
            let backup = self.saved_file(i);
            rename_exclusive(&path, &backup)?;
            if file.replace {
                if !fs::symlink_metadata(&backup)?.is_file() {
                    return Err(
                        format!("Expected a session index file at {}", path.display()).into(),
                    );
                }
                let replacement = replacements.next().ok_or("Missing index replacement")?;
                if fs::read(&backup)? != replacement.original {
                    return Err(format!(
                        "Session index changed during cleanup: {}",
                        path.display()
                    )
                    .into());
                }
                let pending = self.dir.join(format!("publish-{i}"));
                let file = fs::OpenOptions::new().write(true).open(&pending)?;
                file.set_permissions(fs::metadata(&backup)?.permissions())?;
                file.sync_all()?;
                drop(file);
                rename_exclusive(&pending, &path)?;
            }
        }
        Ok(())
    }

    fn verify_applied(&self, root: &Path, events: &BTreeMap<PathBuf, Vec<u8>>) -> Result<()> {
        for (i, file) in self.plan.files.iter().enumerate() {
            let path = root.join(&file.path);
            let live = checked_path(root, &file.path)?;
            let unchanged = if file.replace {
                if let Some(live) = live {
                    if self.plan.replacement_identity == ReplacementIdentity::BytesOnly {
                        self.matches_replacement_bytes(i, &live)?
                    } else {
                        self.is_replacement(i, &live)?
                    }
                } else {
                    false
                }
            } else {
                live.is_none()
                    && match events.get(&path) {
                        Some(original) => {
                            let saved = checked_file(&self.dir, &format!("saved-{i}"))?
                                .ok_or("Staged sidecar event disappeared")?;
                            fs::read(saved)? == *original
                        }
                        None => true,
                    }
            };
            if !unchanged {
                return Err(
                    format!("Session file changed during cleanup: {}", path.display()).into(),
                );
            }
        }
        Ok(())
    }

    fn verify_probes(&self, databases: &BTreeMap<usize, [u8; 32]>) -> Result<()> {
        let nonempty_databases = databases.keys().try_fold(BTreeSet::new(), |mut ids, &i| {
            if let Some(id) = conversation_db_id(&self.plan.files[i].path) {
                if fs::symlink_metadata(self.saved_file(i))?.len() > 0 {
                    ids.insert(id);
                }
            }
            Ok::<_, io::Error>(ids)
        })?;
        for (i, file) in self.plan.files.iter().enumerate() {
            if file.replace || file.path.starts_with("presence") {
                continue;
            }
            let saved = self.saved_file(i);
            if let Some(original) = databases.get(&i) {
                if probe_digest(&saved)? != *original {
                    return Err(format!(
                        "Magpie probe changed during cleanup: {}",
                        file.path.display()
                    )
                    .into());
                }
            } else if !(file.path.extension().is_some_and(|ext| ext == "db-shm")
                && conversation_db_artifact_id(&file.path)
                    .is_some_and(|id| nonempty_databases.contains(id)))
            {
                index_only::require_empty_path(&saved)?;
            }
        }
        Ok(())
    }

    fn sync_live_parents(&self, root: &Path) -> Result<()> {
        let parents: BTreeSet<_> = self
            .plan
            .files
            .iter()
            .filter_map(|file| file.path.parent())
            .collect();
        for parent in parents {
            if parent.as_os_str().is_empty() {
                sync_dir(root)?;
            } else if let Some(path) = checked_path(root, parent)? {
                sync_dir(&path)?;
            }
        }
        Ok(())
    }

    fn commit(&self, tx: Option<rusqlite::Transaction<'_>>) -> Result<()> {
        if let Some(tx) = tx {
            // Put the marker in the same transaction as the index changes
            tx.execute(
                &format!("CREATE TABLE IF NOT EXISTS {COMMIT_TABLE} (stage TEXT PRIMARY KEY)"),
                [],
            )?;
            tx.execute(
                &format!("INSERT INTO {COMMIT_TABLE} VALUES (?1)"),
                [self
                    .dir
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or("Invalid cleanup stage")?],
            )?;
            tx.commit()?;
        } else {
            File::create_new(self.dir.join("committed"))?.sync_all()?;
            sync_dir(&self.dir)?;
        }
        Ok(())
    }

    fn is_committed(&self, connection: Option<&Connection>) -> Result<bool> {
        if !self.plan.has_index {
            return Ok(checked_file(&self.dir, "committed")?.is_some());
        }
        let conn = connection.ok_or("Summary database missing during cleanup recovery")?;
        if !conn.is_autocommit() {
            return Err(
                "Summary database transaction is still open during cleanup recovery".into(),
            );
        }
        if !has_column(conn, COMMIT_TABLE, "stage")? {
            return Ok(false);
        }
        Ok(conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM {COMMIT_TABLE} WHERE stage = ?1)"),
            [self
                .dir
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Invalid cleanup stage")?],
            |row| row.get(0),
        )?)
    }

    fn restore(&self, root: &Path) -> Result<()> {
        self.restore_with(root, |_| Ok(()))
    }

    fn restore_with(
        &self,
        root: &Path,
        mut before_restore: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        let mut conflicts = Vec::new();
        let mut checked = BTreeSet::new();
        let planned = self
            .plan
            .files
            .iter()
            .enumerate()
            .map(|(i, file)| (file.path.as_path(), i))
            .collect();
        for (i, file) in self.plan.files.iter().enumerate().rev() {
            if let Some(id) = conversation_db_artifact_id(&file.path) {
                if !checked.insert(id) {
                    continue;
                }
                if let Err(error) = self.restore_database(root, id, &planned, &mut before_restore) {
                    conflicts.push(error.to_string());
                }
            } else if let Err(error) =
                before_restore(i).and_then(|()| self.restore_file(root, i, file))
            {
                conflicts.push(format!("{}: {error}", file.path.display()));
            }
        }
        if !conflicts.is_empty() {
            return Err(format!(
                "Recovery files are at {}\n{}",
                self.dir.display(),
                conflicts.join("\n")
            )
            .into());
        }
        self.sync_live_parents(root)?;
        sync_dir(&self.dir)?;
        Ok(())
    }

    fn restore_database(
        &self,
        root: &Path,
        id: &str,
        planned: &BTreeMap<&Path, usize>,
        before_restore: &mut impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        let result = self.restore_database_once(root, id, planned, before_restore);
        if matches!(&result, Err(error) if error.is::<MissingRestoredWal>()) {
            return self.restore_database_once(root, id, planned, before_restore);
        }
        result
    }

    fn restore_database_once(
        &self,
        root: &Path,
        id: &str,
        planned: &BTreeMap<&Path, usize>,
        before_restore: &mut impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        let paths = conversation_db_artifacts(id);
        let main_and_wal = planned
            .get(Path::new(&paths[0]))
            .copied()
            .zip(planned.get(Path::new(&paths[1])).copied());
        if let Some((main, wal)) = main_and_wal {
            if checked_file(&self.dir, &self.database_copy_name(main))?.is_some()
                && checked_file(&self.dir, &format!("saved-{main}"))?.is_none()
            {
                let capture = self.dir.join(format!("restaging-{main}"));
                if !database_capture_exists(&capture)?
                    && checked_file(root, &paths[0])?.is_some()
                    && checked_file(root, &paths[1])?.is_some()
                {
                    return self.finish_database_restore(root, main, wal);
                }
                // Reclaim an unchanged main file before retrying WAL restore
                self.restage_database_file(root, main, rename_exclusive)?;
            }
        }
        let slots: Vec<_> = paths
            .iter()
            .filter_map(|path| planned.get(Path::new(path)).copied())
            .collect();
        let mut has_backup = false;
        for i in &slots {
            has_backup |= checked_file(&self.dir, &format!("saved-{i}"))?.is_some();
        }
        if !has_backup {
            return Ok(());
        }

        // A remaining backup means an interrupted restore can still have live companions
        self.restage_database_files(root, &slots)?;
        let mut pending = Vec::new();
        for path in paths {
            let slot = planned.get(Path::new(&path));
            let backup = match slot {
                Some(&i) => checked_file(&self.dir, &format!("saved-{i}"))?.map(|file| (i, file)),
                None => None,
            };
            if (backup.is_some() || slot.is_none()) && checked_file(root, &path)?.is_some() {
                return Err(format!("Newer data exists at {}", root.join(path).display()).into());
            }
            pending.extend(backup);
        }
        // Publish the database after its WAL, SHM and journal
        pending.reverse();
        for (position, (i, backup)) in pending.iter().enumerate() {
            let (i, file) = (*i, &self.plan.files[*i]);
            let has_more = position + 1 < pending.len();
            // A partial apply can leave a planned WAL in place with no staged copy
            let wal = match main_and_wal {
                Some((main, wal))
                    if i == main
                        && checked_file(&self.dir, &format!("restore-copy-{wal}"))?.is_some() =>
                {
                    Some(wal)
                }
                _ => None,
            };
            let result: Result<()> = (|| {
                if has_more {
                    self.keep_database_backup(i, backup)?;
                }
                before_restore(i)?;
                if let Some(wal) = wal {
                    self.keep_database_backup(i, backup)?;
                    self.require_restored_wal(root, wal)?;
                }
                self.restore_file(root, i, file)?;
                if has_more {
                    sync_dir(&root.join("conversations"))?;
                    sync_dir(&self.dir)?;
                }
                Ok(())
            })();
            if let Err(error) = result {
                return match self.restage_database_files(root, &slots) {
                    Ok(()) if error.is::<MissingRestoredWal>() => Err(error),
                    Ok(()) => Err(format!("{}: {error}", file.path.display()).into()),
                    Err(restage) => {
                        Err(format!("{}: {error}\n{restage}", file.path.display()).into())
                    }
                };
            }
            if let Some(wal) = wal {
                // A published database can already be open; retain its backups on a conflict
                self.finish_database_restore(root, i, wal)?;
            }
        }
        Ok(())
    }

    fn finish_database_restore(&self, root: &Path, main: usize, wal: usize) -> Result<()> {
        // Sync published files before retiring the WAL backup
        sync_dir(&root.join("conversations"))?;
        sync_dir(&self.dir)?;
        let copy = self.database_copy_name(main);
        let original = checked_file(&self.dir, &copy)?.ok_or("Missing original database backup")?;
        let link = checked_file(&self.dir, &format!("restore-link-{main}"))?;
        let relative = &self.plan.files[main].path;
        let live = checked_file(root, relative)?.ok_or_else(|| {
            format!(
                "Restored database is missing at {}",
                root.join(relative).display()
            )
        })?;
        if !matches_database_restore(&original, link.as_deref(), &live)? {
            return Err(format!("Newer data exists at {}", live.display()).into());
        }
        self.require_restored_wal(root, wal)?;
        if checked_file(root, relative)?.is_none() {
            return Err(format!("Restored database is missing at {}", live.display()).into());
        }
        if let Some(link) = &link {
            if !same_file::is_same_file(link, &live)? {
                return Err(format!("Restored database changed at {}", live.display()).into());
            }
        }
        fs::remove_file(original)?;
        sync_dir(&self.dir)?;
        if let Some(link) = link {
            fs::remove_file(link)?;
        }
        sync_dir(&self.dir)?;
        Ok(())
    }

    fn require_restored_wal(&self, root: &Path, i: usize) -> Result<()> {
        let original = checked_file(&self.dir, &self.database_copy_name(i))?
            .ok_or("Missing original WAL backup")?;
        let identity = checked_file(&self.dir, &format!("restore-link-{i}"))?;
        let relative = &self.plan.files[i].path;
        let missing = || MissingRestoredWal(root.join(relative));
        let live = checked_file(root, relative)?.ok_or_else(missing)?;
        if !matches_database_restore(&original, identity.as_deref(), &live)? {
            return Err(format!("Newer data exists at {}", live.display()).into());
        }
        if checked_file(root, relative)?.is_none() {
            return Err(missing().into());
        }
        if let Some(identity) = identity {
            if !same_file::is_same_file(identity, &live)? {
                return Err(format!("Newer data exists at {}", live.display()).into());
            }
        }
        Ok(())
    }

    fn database_copy_name(&self, i: usize) -> String {
        if conversation_db_id(&self.plan.files[i].path).is_some() {
            format!("restore-main-{i}")
        } else {
            format!("restore-copy-{i}")
        }
    }

    fn keep_database_backup(&self, i: usize, backup: &Path) -> Result<()> {
        self.keep_database_backup_with_link(i, backup, |from, to| fs::hard_link(from, to))
    }

    fn keep_database_backup_with_link(
        &self,
        i: usize,
        backup: &Path,
        link_backup: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        let link = format!("restore-link-{i}");
        let copy = self.database_copy_name(i);
        // Keep the original bytes independent of the inode published to the store
        if checked_file(&self.dir, &copy)?.is_none() {
            let temp = tempfile::NamedTempFile::new_in(&self.dir)?;
            fs::copy(backup, temp.path())?;
            temp.as_file().sync_all()?;
            rename_exclusive(temp.path(), &self.dir.join(copy))?;
        }
        if checked_file(&self.dir, &link)?.is_none() {
            match link_backup(backup, &self.dir.join(link)) {
                Ok(()) => {}
                Err(error) if hard_link_unsupported(&error) => {}
                Err(error) => return Err(error.into()),
            }
        }
        sync_dir(&self.dir)?;
        Ok(())
    }

    fn restage_database_files(&self, root: &Path, slots: &[usize]) -> Result<()> {
        let mut conflicts = Vec::new();
        for &i in slots {
            if let Err(error) = self.restage_database_file(root, i, rename_exclusive) {
                conflicts.push(format!("{}: {error}", self.plan.files[i].path.display()));
            }
        }
        if conflicts.is_empty() {
            Ok(())
        } else {
            Err(conflicts.join("\n").into())
        }
    }

    fn restage_database_file(
        &self,
        root: &Path,
        i: usize,
        move_live: impl FnOnce(&Path, &Path) -> io::Result<()>,
    ) -> Result<()> {
        let saved = checked_file(&self.dir, &format!("saved-{i}"))?;
        let copy = checked_file(&self.dir, &self.database_copy_name(i))?;
        let identity = checked_file(&self.dir, &format!("restore-link-{i}"))?;
        let Some(original) = copy.as_deref().or(saved.as_deref()) else {
            if identity.is_some() {
                return Err("Missing original database backup".into());
            }
            return Ok(());
        };

        let relative = &self.plan.files[i].path;
        let live = root.join(relative);
        let main = conversation_db_id(relative).is_some();
        let capture = self.dir.join(format!("restaging-{i}"));
        let may_restage = || -> Result<bool> {
            // Without a link, a missing source plus snapshot marks an interrupted restore
            Ok(identity.is_some()
                || (saved.is_none()
                    && (main || checked_path(root, &relative.with_extension("db"))?.is_none())))
        };
        let mut captured = database_capture_exists(&capture)?;
        if !captured && may_restage()? {
            if let Some(live) = checked_file(root, relative)? {
                if matches_database_restore(original, identity.as_deref(), &live)? {
                    move_live(&live, &capture)?;
                    captured = true;
                }
            }
        }
        if captured {
            // Sync the move before discarding a verified duplicate
            let parent = checked_path(root, Path::new("conversations"))?
                .ok_or("Missing conversations directory")?;
            sync_dir(&parent)?;
            sync_dir(&self.dir)?;
            if matches_database_restore(original, identity.as_deref(), &capture)? && may_restage()?
            {
                fs::remove_file(&capture)?;
            } else {
                // Preserve the captured file if its live name is already occupied
                rename_exclusive(&capture, &live).map_err(|error| {
                    format!("Newer data is held at {}: {error}", capture.display())
                })?;
            }
            sync_dir(&parent)?;
            sync_dir(&self.dir)?;
        }
        if let (None, Some(copy)) = (saved, copy) {
            if identity.is_none() && checked_path(root, relative)?.is_some() {
                // Retain publication evidence until the conflict is cleared
                return Err(format!("Newer data exists at {}", live.display()).into());
            }
            rename_exclusive(&copy, &self.saved_file(i))?;
            sync_dir(&self.dir)?;
        }
        if let Some(identity) = identity {
            fs::remove_file(identity)?;
        }
        sync_dir(&self.dir)?;
        Ok(())
    }

    fn restore_file(&self, root: &Path, i: usize, file: &PlannedFile) -> Result<()> {
        let path = root.join(&file.path);
        let retired_name = format!("retired-{i}");
        let retired = self.dir.join(&retired_name);
        let conflict = || {
            if file.replace && self.plan.replacement_identity == ReplacementIdentity::BytesOnly {
                format!("Cannot identify the live replacement at {}", path.display())
            } else {
                format!("Newer data exists at {}", path.display())
            }
        };
        // A crash can leave the displaced live file in the stage before it was verified
        if file.replace
            && checked_path(&self.dir, Path::new(&retired_name))?.is_some()
            && !self.is_replacement(i, &retired)?
        {
            if checked_path(root, &file.path)?.is_none() {
                rename_exclusive(&retired, &path)?;
            }
            return Err(conflict().into());
        }
        let Some(backup) = checked_path(&self.dir, Path::new(&format!("saved-{i}")))? else {
            return Ok(());
        };
        if let Some(current) = checked_path(root, &file.path)? {
            if !file.replace || !self.is_replacement(i, &current)? {
                return Err(conflict().into());
            }
            rename_exclusive(&current, &retired)?;
            if !self.is_replacement(i, &retired)? {
                rename_exclusive(&retired, &path)?;
                return Err(conflict().into());
            }
        }
        rename_exclusive(&backup, &path)?;
        Ok(())
    }

    fn is_replacement(&self, i: usize, path: &Path) -> Result<bool> {
        match self.plan.replacement_identity {
            ReplacementIdentity::BytesOnly => return Ok(false),
            ReplacementIdentity::Legacy => {}
            ReplacementIdentity::HardLink => {
                let Some(installed) = checked_file(&self.dir, &format!("installed-{i}"))? else {
                    return Ok(false);
                };
                if !same_file::is_same_file(installed, path)? {
                    return Ok(false);
                }
            }
        }
        self.matches_replacement_bytes(i, path)
    }

    fn matches_replacement_bytes(&self, i: usize, path: &Path) -> Result<bool> {
        if !fs::symlink_metadata(path)?.is_file() {
            return Ok(false);
        }
        let Some(expected) = checked_file(&self.dir, &format!("next-{i}"))? else {
            return Ok(false);
        };
        Ok(fs::read(expected)? == fs::read(path)?)
    }
}

#[derive(Debug)]
struct MissingRestoredWal(PathBuf);

impl std::fmt::Display for MissingRestoredWal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Restored WAL is missing at {}", self.0.display())
    }
}

impl std::error::Error for MissingRestoredWal {}

fn database_capture_exists(capture: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(capture) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

fn matches_database_restore(
    original: &Path,
    identity: Option<&Path>,
    path: &Path,
) -> io::Result<bool> {
    use io::{BufRead, BufReader};

    if !fs::symlink_metadata(path)?.is_file() {
        return Ok(false);
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let file = {
        use rustix::fs::{open, Mode, OFlags};
        File::from(open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )?)
    };
    #[cfg(windows)]
    let file = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?
    };
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Ok(false);
    }
    let candidate;
    let file = if let Some(identity) = identity {
        candidate = same_file::Handle::from_file(file)?;
        if candidate != same_file::Handle::from_path(identity)? {
            return Ok(false);
        }
        candidate.as_file()
    } else {
        &file
    };
    let mut actual = BufReader::new(file);
    let mut expected = BufReader::new(File::open(original)?);
    loop {
        let a = actual.fill_buf()?;
        let b = expected.fill_buf()?;
        let len = a.len().min(b.len());
        if len == 0 {
            return Ok(a.is_empty() && b.is_empty());
        }
        if a[..len] != b[..len] {
            return Ok(false);
        }
        actual.consume(len);
        expected.consume(len);
    }
}

#[cfg(test)]
mod tests {
    use super::super::antigravity_scan::store_index_ids;
    use super::super::antigravity_store::APP_DATA;
    use super::*;
    use std::cell::Cell;

    const TARGET: &str = "00000000-0000-4000-8000-000000000001";
    const FORK: &str = "00000000-0000-4000-8000-000000000002";
    const NESTED: &str = "00000000-0000-4000-8000-000000000003";

    const CC_SWITCH_CLEANUP: CleanOptions = CleanOptions {
        cc_switch: true,
        usage_monitor: false,
        app_cache: false,
        cockpit: false,
        rpc_cache: false,
    };
    const CC_SWITCH_AND_APP_CACHE_CLEANUP: CleanOptions = CleanOptions {
        app_cache: true,
        ..CC_SWITCH_CLEANUP
    };

    #[test]
    fn rpc_cleanup_stages_only_recognized_files_and_rolls_back_on_interruption() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let directory = root.join(RPC_CACHE).join(TARGET);
        fs::create_dir_all(&directory).unwrap();
        for name in ["manifest.json", "usage.jsonl", "unrelated"] {
            fs::write(directory.join(name), "original").unwrap();
        }
        clean(root, CLI_INDEX, &[TARGET]).unwrap();
        assert!(directory.join("manifest.json").exists());
        let options = CleanOptions {
            rpc_cache: true,
            ..Default::default()
        };
        let result = clean_with_client_check(root, CLI_INDEX, &[TARGET], options, || {
            if directory.join("usage.jsonl").exists() {
                Ok(())
            } else {
                Err("interrupted".into())
            }
        });
        assert!(result.is_err());
        assert_eq!(
            fs::read(directory.join("usage.jsonl")).unwrap(),
            b"original"
        );
        clean_with_options(root, CLI_INDEX, &[TARGET], options).unwrap();
        assert!(!directory.join("usage.jsonl").exists());
        assert!(!directory.join("manifest.json").exists());
        assert_eq!(fs::read(directory.join("unrelated")).unwrap(), b"original");
    }

    fn summary_entry(id: &str, timestamp: bool) -> Vec<u8> {
        let mut entry = vec![if timestamp { 18 } else { 10 }, 40, 10, 36];
        entry.extend_from_slice(id.as_bytes());
        entry.extend(if timestamp { [16, 1] } else { [18, 0] });
        entry
    }

    fn replay_extras(home: &Path, root: &Path, cc_running: bool) -> Result<Vec<String>> {
        super::replay_extras(home, root, cc_running, || Ok(false), || Ok(false))
            .map(|status| status.warnings)
    }

    fn clean(root: &Path, index: &str, ids: &[&str]) -> Result<()> {
        clean_with_options(root, index, ids, CleanOptions::default())
    }

    fn clean_with_options(
        root: &Path,
        index: &str,
        ids: &[&str],
        options: CleanOptions,
    ) -> Result<()> {
        clean_with_client_check(root, index, ids, options, || Ok(()))
    }

    fn clean_with_client_check(
        root: &Path,
        index: &str,
        ids: &[&str],
        options: CleanOptions,
        check_clients: impl Fn() -> Result<()>,
    ) -> Result<()> {
        let mut approved: BTreeSet<_> = ids.iter().map(|id| (*id).to_owned()).collect();
        approved.insert(NESTED.to_owned());
        super::clean(
            root,
            index,
            ConfirmedTargets {
                rows: ids,
                explicit: ids,
                index_only: &BTreeSet::new(),
                approved: &approved,
                declined: &BTreeSet::new(),
                protected_roots: None,
            },
            options,
            Scope::Selected,
            check_clients,
        )
        .map(drop)
    }

    fn receipt_fixture(ids: BTreeSet<String>) -> Receipt {
        Receipt {
            local_done: false,
            ids,
            deleted_databases: BTreeSet::new(),
            selected_ids: BTreeSet::new(),
            options: CleanOptions::default(),
        }
    }

    fn fixture_children(home: &Path, rows: &[SessionRef]) -> StoreIds {
        rows.iter()
            .filter_map(|row| locate_store(home, row).ok())
            .map(|root| (root, BTreeSet::from([NESTED.to_owned()])))
            .collect()
    }

    fn delete_with_indexes(
        home: &Path,
        selected: &[SessionRef],
        matching: &[SessionRef],
        historical: &[SessionRef],
        options: CleanOptions,
        check_clients: impl Fn() -> Result<()>,
    ) -> (DeleteReport, BTreeSet<PathBuf>) {
        let mut preview = DeletePreview::default();
        preview.matching_indexes.extend_from_slice(matching);
        preview.orphan_indexes.extend_from_slice(historical);
        preview.selected_children = fixture_children(home, selected);
        preview.full_ids.extend(
            selected
                .iter()
                .filter(|row| !row.index_only)
                .map(|row| row.session_id.to_ascii_lowercase()),
        );
        preview.full_ids.insert(NESTED.to_owned());
        preview.matching_ids = fixture_children(home, matching);
        for row in matching {
            if let Ok(root) = locate_store(home, row) {
                preview
                    .matching_ids
                    .entry(root)
                    .or_default()
                    .insert(row.session_id.clone());
            }
        }
        super::delete_with_indexes(
            home,
            selected,
            &preview,
            options,
            |_| check_clients(),
            &|_, _, _| panic!("Unexpected change"),
        )
    }

    fn delete_with(
        home: &Path,
        selected: &[SessionRef],
        options: CleanOptions,
        scope: Scope<'_>,
        check_clients: impl Fn() -> Result<()>,
    ) -> (Vec<Option<String>>, BTreeSet<PathBuf>) {
        let stores = fixture_children(home, selected);
        let batch = super::delete_with(
            home,
            selected,
            options,
            scope,
            &|_| check_clients(),
            &stores,
            &mut CascadeConsent::new(&|_, _, _| panic!("Unexpected change")),
        );
        (batch.errors, batch.cleaned)
    }

    fn store() -> tempfile::TempDir {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let conn = Connection::open(root.join(INDEX_DB)).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT, nesting_depth INTEGER
             );
             CREATE VIRTUAL TABLE conversations_fts USING fts5(conversation_id UNINDEXED, body);
             CREATE TABLE conversation_parents (conversation_id TEXT PRIMARY KEY, parent_id TEXT);",
        )
        .unwrap();
        for (id, parent, depth) in [(TARGET, "", 0), (FORK, TARGET, 0), (NESTED, TARGET, 1)] {
            conn.execute(
                "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3)",
                rusqlite::params![id, parent, depth],
            )
            .unwrap();
            conn.execute("INSERT INTO conversations_fts VALUES (?1, 'example')", [id])
                .unwrap();
            conn.execute(
                "INSERT INTO conversation_parents VALUES (?1, ?2)",
                [id, parent],
            )
            .unwrap();
            for folder in ["brain", "annotations", "conversations", "cache", "presence"] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            fs::create_dir(root.join("brain").join(id)).unwrap();
            fs::write(
                root.join("brain").join(id).join("transcript.jsonl"),
                b"example",
            )
            .unwrap();
            for suffix in [".db", ".db-wal", ".db-shm", ".db-journal"] {
                let path = root.join("conversations").join(format!("{id}{suffix}"));
                if id == NESTED && suffix == ".db" {
                    Connection::open(path)
                        .unwrap()
                        .execute_batch("PRAGMA user_version = 1")
                        .unwrap();
                } else if id == NESTED {
                    fs::write(path, []).unwrap();
                } else {
                    fs::write(path, b"example").unwrap();
                }
            }
            fs::write(
                root.join("annotations").join(format!("{id}.pbtxt")),
                b"example",
            )
            .unwrap();
            fs::write(root.join("presence").join(format!("{id}.lock")), b"").unwrap();
        }
        fs::write(
            root.join(METADATA),
            serde_json::json!({"conversations": {
                TARGET: {"summary": {"ID": TARGET, "Title": "Target"}, "is_internal": false},
                FORK: {"summary": {"ID": FORK, "Title": "Fork"}, "is_internal": false},
            }})
            .to_string(),
        )
        .unwrap();
        let proto: Vec<_> = [TARGET, FORK, NESTED]
            .into_iter()
            .flat_map(|id| [summary_entry(id, false), summary_entry(id, true)].concat())
            .collect();
        fs::write(root.join(DESKTOP_INDEX), proto).unwrap();
        fs::write(
            root.join("cache/last_conversations.json"),
            format!(r#"{{"/example":"{TARGET}","/fork":"{FORK}"}}"#),
        )
        .unwrap();
        fs::write(root.join("user_settings.pb"), b"untouched").unwrap();
        fs::write(root.join(HISTORY), history(&[TARGET, FORK])).unwrap();
        temp
    }

    fn history(ids: &[&str]) -> String {
        let mut lines = String::from("{\"type\":\"command\",\"display\":\"/help\"}\n");
        for id in ids {
            lines += &format!("{{\"conversationId\":\"{id}\",\"display\":\"prompt\"}}\n");
        }
        lines
    }

    fn assert_rows(root: &Path, expected: &[&str]) {
        let conn = Connection::open(root.join(INDEX_DB)).unwrap();
        for table in [
            "conversation_summaries",
            "conversations_fts",
            "conversation_parents",
        ] {
            let mut statement = conn
                .prepare(&format!(
                    "SELECT conversation_id FROM {table} ORDER BY conversation_id"
                ))
                .unwrap();
            let rows: Vec<String> = statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(rows, expected, "{table}");
        }
    }

    #[test]
    fn deleting_a_selected_subagent_keeps_its_parent_and_fork() {
        let store = store();
        clean(store.path(), DESKTOP_INDEX, &[NESTED]).unwrap();
        assert_rows(store.path(), &[TARGET, FORK]);
        for id in [TARGET, FORK] {
            assert!(store
                .path()
                .join(format!("conversations/{id}.db"))
                .is_file());
        }
        assert!(!store
            .path()
            .join(format!("conversations/{NESTED}.db"))
            .exists());
    }

    #[test]
    fn keeps_migrated_source_attachments_and_deletes_other_selected_sessions() {
        let home = tempfile::tempdir().unwrap();
        let cli = home.path().join(".gemini/antigravity-cli");
        let archives = home.path().join(
            ".gemini/antigravity/sidecar_data/usage-monitor/panel/data/session-migration-backups/archived-sources",
        );
        for (source, id) in [("cli", TARGET), ("desktop", FORK)] {
            let archive = archives.join(source);
            fs::create_dir_all(&archive).unwrap();
            fs::write(
                archive.join(format!("{id}.protected.json")),
                format!(r#"{{"cascadeId":"{id}","prunedAtMs":1795478400000}}"#),
            )
            .unwrap();
            let brain = cli.join("brain").join(id);
            fs::create_dir_all(&brain).unwrap();
            fs::write(brain.join("attachment.png"), b"attachment").unwrap();
        }
        let sessions = [TARGET, FORK].map(|id| SessionRef {
            provider_id: CLI.into(),
            session_id: id.into(),
            source_path: cli.join("conversations").join(format!("{id}.db")),
            index_only: false,
        });

        let (errors, cleaned) = delete_with(
            home.path(),
            &sessions,
            CleanOptions::default(),
            Scope::Selected,
            || Ok(()),
        );
        assert!(errors[0]
            .as_deref()
            .unwrap()
            .contains("Usage Monitor archived session"));
        assert!(errors[1].is_none());
        assert_eq!(cleaned, BTreeSet::from([cli.clone()]));
        assert!(cli
            .join("brain")
            .join(TARGET)
            .join("attachment.png")
            .is_file());
        assert!(!cli.join("brain").join(FORK).exists());
    }

    #[test]
    fn protects_profile_attachments_with_a_scoped_migration_marker() {
        let home = tempfile::tempdir().unwrap();
        let profile = home.path().join(".cc-switch/agy/work");
        let root = profile.join("antigravity-cli");
        let brain = root.join("brain").join(TARGET);
        let archive = profile.join(".um-session-migration-backups/archived-sources/cli");
        fs::create_dir_all(&brain).unwrap();
        fs::create_dir_all(&archive).unwrap();
        fs::write(brain.join("image.png"), b"attachment").unwrap();
        fs::write(archive.join(format!("{TARGET}.protected.json")), "{}").unwrap();
        let result = clean(&root, CLI_INDEX, &[TARGET]);
        assert!(result.unwrap_err().to_string().contains("archived session"));
        assert_eq!(fs::read(brain.join("image.png")).unwrap(), b"attachment");
    }

    #[test]
    fn rolls_back_cleanup_if_a_migration_archive_appears_before_commit() {
        let home = tempfile::tempdir().unwrap();
        let base = home.path().join(".gemini");
        fs::create_dir(&base).unwrap();
        let desktop = base.join("antigravity");
        fs::rename(store().keep(), &desktop).unwrap();
        let brain = desktop.join("brain").join(TARGET);
        let archive = base.join(
            "antigravity-cli/sidecar_data/usage-monitor/panel/data/session-migration-backups/archived-sources/desktop",
        );

        let error = clean_with_client_check(
            &desktop,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions::default(),
            || {
                if !brain.exists() {
                    fs::create_dir_all(&archive)?;
                    fs::write(
                        archive.join(format!("{TARGET}_2026-11-24T00-00-00-000Z.db")),
                        b"snapshot",
                    )?;
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Usage Monitor archived session"));
        assert!(brain.join("transcript.jsonl").is_file());
        assert!(desktop
            .join("conversations")
            .join(format!("{TARGET}.db"))
            .is_file());
        assert_rows(&desktop, &[TARGET, FORK, NESTED]);
        assert!(recovery_dirs(&desktop).unwrap().is_empty());
    }

    #[test]
    fn deletes_a_session_whose_migration_failed_after_archiving() {
        let home = tempfile::tempdir().unwrap();
        let base = home.path().join(".gemini");
        fs::create_dir(&base).unwrap();
        let desktop = base.join("antigravity");
        fs::rename(store().keep(), &desktop).unwrap();
        // The archive stays when the target write fails, but the source keeps its `.db`
        let archive = base.join(
            "antigravity/sidecar_data/usage-monitor/panel/data/session-migration-backups/archived-sources/desktop",
        );
        fs::create_dir_all(&archive).unwrap();
        fs::write(
            archive.join(format!("{TARGET}_2026-11-24T00-00-00-000Z.db")),
            b"snapshot",
        )
        .unwrap();

        clean(&desktop, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(!desktop.join("brain").join(TARGET).exists());
        assert!(!desktop
            .join("conversations")
            .join(format!("{TARGET}.db"))
            .exists());
    }

    #[test]
    fn cleanup_clears_an_index_only_session_and_preserves_its_fork() {
        let temp = store();
        let root = temp.path();
        fs::remove_dir_all(root.join("brain").join(TARGET)).unwrap();
        for suffix in [".db", ".db-wal", ".db-shm", ".db-journal"] {
            fs::remove_file(root.join("conversations").join(format!("{TARGET}{suffix}"))).unwrap();
        }
        clean(root, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert_rows(root, &[FORK]);
        assert!(!root.join("brain").join(NESTED).exists());
        assert!(!root
            .join("annotations")
            .join(format!("{TARGET}.pbtxt"))
            .exists());
        assert!(!root
            .join("conversations")
            .join(format!("{NESTED}.db-wal"))
            .exists());
        assert!(root.join("brain").join(FORK).is_dir());
        assert_eq!(
            fs::read(root.join(DESKTOP_INDEX)).unwrap(),
            [summary_entry(FORK, false), summary_entry(FORK, true)].concat(),
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(
                &fs::read(root.join("cache/last_conversations.json")).unwrap(),
            )
            .unwrap(),
            serde_json::json!({"/fork": FORK}),
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(METADATA)).unwrap())
                .unwrap(),
            serde_json::json!({"conversations": {
                FORK: {"summary": {"ID": FORK, "Title": "Fork"}, "is_internal": false},
            }}),
        );
        assert_eq!(
            fs::read_to_string(root.join(HISTORY)).unwrap(),
            history(&[FORK])
        );
        for (id, kept) in [(TARGET, false), (NESTED, false), (FORK, true)] {
            let lock = root.join("presence").join(format!("{id}.lock"));
            assert_eq!(lock.exists(), kept, "{id}");
        }
        assert_eq!(
            fs::read(root.join("user_settings.pb")).unwrap(),
            b"untouched"
        );
        let index = fs::read(root.join(INDEX_DB)).unwrap();
        assert!(!index
            .windows(NESTED.len())
            .any(|bytes| bytes == NESTED.as_bytes()));
        assert!(root.join(LOCK).is_file());
        clean(root, DESKTOP_INDEX, &[TARGET]).unwrap();
    }

    #[test]
    fn client_restart_restores_files_and_rolls_back_indexes() {
        let temp = store();
        let root = temp.path();
        let proto = fs::read(root.join(DESKTOP_INDEX)).unwrap();
        let checks = Cell::new(0);
        let error = clean_with_client_check(
            root,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions::default(),
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    Err("client restarted".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "client restarted");
        assert_rows(root, &[TARGET, FORK, NESTED]);
        assert!(root.join("brain").join(TARGET).is_dir());
        assert!(root
            .join("conversations")
            .join(format!("{NESTED}.db-journal"))
            .is_file());
        assert_eq!(fs::read(root.join(DESKTOP_INDEX)).unwrap(), proto);
        assert!(root
            .join("presence")
            .join(format!("{TARGET}.lock"))
            .is_file());
        assert!(fs::read_to_string(root.join(METADATA))
            .unwrap()
            .contains(TARGET));
        assert_eq!(
            fs::read_to_string(root.join(HISTORY)).unwrap(),
            history(&[TARGET, FORK])
        );
    }

    #[test]
    fn unknown_cache_formats_block_cleanup_only_when_they_name_the_session() {
        let ids = BTreeSet::from([TARGET.to_owned()]);
        for bytes in [&b""[..], b"null", br#"{"conversations":null}"#] {
            assert!(filtered_recents(bytes, &ids).unwrap().is_none());
            assert!(filtered_metadata(bytes, &ids).unwrap().is_none());
        }
        let unknown = format!(r#"["{TARGET}"]"#);
        assert!(filtered_recents(unknown.as_bytes(), &ids).is_err());
        assert!(filtered_metadata(unknown.as_bytes(), &ids).is_err());
    }

    #[test]
    fn unknown_index_format_leaves_the_conversation_intact() {
        let temp = store();
        let root = temp.path();
        fs::write(root.join(DESKTOP_INDEX), [10, 255]).unwrap();
        assert!(clean(root, DESKTOP_INDEX, &[TARGET]).is_err());
        assert_rows(root, &[TARGET, FORK, NESTED]);
        assert!(root.join("brain").join(TARGET).is_dir());
    }

    #[test]
    fn cleanup_matches_uuid_case_in_indexes_and_preserves_unrelated_data() {
        const LOWER: &str = "abcdefab-0000-4000-8000-000000000001";
        const UPPER: &str = "ABCDEFAB-0000-4000-8000-000000000001";
        let temp = store();
        let root = temp.path();
        write_conversations(root, &[UPPER]);
        let conn = Connection::open(root.join(INDEX_DB)).unwrap();
        for (table, values) in [
            ("conversation_summaries", "?1, '', 0"),
            ("conversations_fts", "?1, 'value'"),
            ("conversation_parents", "?1, ''"),
        ] {
            conn.execute(&format!("INSERT INTO {table} VALUES ({values})"), [LOWER])
                .unwrap();
        }
        drop(conn);
        let kept_proto = [summary_entry(FORK, false), vec![24, 1]].concat();
        let removed_proto = [summary_entry(LOWER, false), summary_entry(LOWER, true)].concat();
        let proto = [removed_proto.clone(), kept_proto.clone()].concat();
        fs::write(root.join(DESKTOP_INDEX), &proto).unwrap();
        let ids = BTreeSet::from([UPPER.to_owned()]);
        assert_eq!(
            session_index_subset(&proto, &ids, true).unwrap(),
            removed_proto
        );

        let metadata = serde_json::json!({"conversations": {LOWER: {}, FORK: {"title": LOWER}}});
        let recents = serde_json::json!({"/selected": LOWER, "/kept": FORK});
        fs::write(root.join(METADATA), metadata.to_string()).unwrap();
        fs::write(root.join(RECENTS), recents.to_string()).unwrap();
        clean(root, DESKTOP_INDEX, &[UPPER]).unwrap();

        assert_rows(root, &[TARGET, FORK, NESTED]);
        assert_eq!(fs::read(root.join(DESKTOP_INDEX)).unwrap(), kept_proto);
        let read_json = |name| {
            serde_json::from_slice::<serde_json::Value>(&fs::read(root.join(name)).unwrap())
                .unwrap()
        };
        assert_eq!(
            read_json(METADATA),
            serde_json::json!({"conversations": {FORK: {"title": LOWER}}})
        );
        assert_eq!(read_json(RECENTS), serde_json::json!({"/kept": FORK}));
    }

    #[test]
    fn index_only_cleanup_preserves_artifacts_with_another_uuid_spelling() {
        const LOWER: &str = "abcdefab-0000-4000-8000-000000000001";
        const UPPER: &str = "ABCDEFAB-0000-4000-8000-000000000001";
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write_conversations(root, &[UPPER]);
        let index = summary_entry(LOWER, false);
        fs::write(root.join(CLI_INDEX), &index).unwrap();
        let error = super::clean(
            root,
            CLI_INDEX,
            ConfirmedTargets {
                rows: &[LOWER],
                explicit: &[LOWER],
                index_only: &BTreeSet::from([LOWER.to_owned()]),
                approved: &BTreeSet::from([LOWER.to_owned()]),
                declined: &BTreeSet::new(),
                protected_roots: None,
            },
            CleanOptions::default(),
            Scope::Selected,
            || Ok(()),
        )
        .unwrap_err();
        assert!(error.to_string().contains("different ID spelling"));
        assert!(root.join(format!("conversations/{UPPER}.db")).is_file());
        assert_eq!(fs::read(root.join(CLI_INDEX)).unwrap(), index);
    }

    #[test]
    fn cleanup_rejects_dual_case_selection_with_one_or_both_spellings_on_disk() {
        let lower = "abcdefab-0000-4000-8000-000000000001";
        let upper = lower.to_ascii_uppercase();
        for with_upper_artifact in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            write_conversations(root, &[lower]);
            let dir = root.join("conversations");
            let mut expected_names = BTreeSet::from([format!("{lower}.db")]);
            let pb = format!("{upper}.pb");
            if with_upper_artifact {
                fs::write(dir.join(&pb), b"different session artifact").unwrap();
                expected_names.insert(pb.clone());
            }
            let index = summary_entry(lower, false);
            fs::write(root.join(CLI_INDEX), &index).unwrap();

            let error = clean(root, CLI_INDEX, &[lower, &upper]).unwrap_err();
            assert!(
                error.to_string().contains("different ID spelling"),
                "{error}"
            );
            let names: BTreeSet<_> = fs::read_dir(&dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            assert_eq!(names, expected_names);
            assert!(dir.join(format!("{lower}.db")).is_file());
            if with_upper_artifact {
                assert_eq!(
                    fs::read(dir.join(pb)).unwrap(),
                    b"different session artifact"
                );
            }
            assert_eq!(fs::read(root.join(CLI_INDEX)).unwrap(), index);
        }
    }

    #[test]
    fn cleanup_preserves_uuid_spelling_with_uppercase_extensions() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let dir = root.join("conversations");
        fs::create_dir(&dir).unwrap();
        let lower = "abcdefab-0000-4000-8000-000000000001";
        let upper = lower.to_ascii_uppercase();
        for suffix in ["DB", "PB"] {
            let filename = format!("{upper}.{suffix}");
            let path = dir.join(&filename);
            fs::write(&path, b"keep").unwrap();
            for ids in [vec![lower], vec![lower, &upper]] {
                let result = clean(root, CLI_INDEX, &ids);
                if dir
                    .join(format!("{upper}.{}", suffix.to_ascii_lowercase()))
                    .exists()
                {
                    let error = result.unwrap_err();
                    assert!(
                        error.to_string().contains("different ID spelling"),
                        "{error}"
                    );
                } else {
                    // The uppercase extension is outside the plan on a case-sensitive volume
                    result.unwrap();
                }
                assert_eq!(
                    fs::read_dir(&dir)
                        .unwrap()
                        .next()
                        .unwrap()
                        .unwrap()
                        .file_name(),
                    filename.as_str()
                );
                assert_eq!(fs::read(&path).unwrap(), b"keep");
            }
            fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn truncated_summary_preserves_legacy_child_and_parent() {
        let temp = store();
        let root = temp.path();
        for filename in conversation_db_artifacts(NESTED) {
            fs::remove_file(root.join(filename)).unwrap();
        }
        let child = root.join(format!("conversations/{NESTED}.pb"));
        fs::write(&child, b"legacy session").unwrap();
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch("ALTER TABLE conversation_summaries ADD COLUMN raw_summary BLOB")
            .unwrap();
        let marker = [&[194, 1, 36], TARGET.as_bytes()].concat();
        for bytes in [&marker[..marker.len() - 1], &[138, 1, 1, 120]] {
            db.execute(
                "UPDATE conversation_summaries SET raw_summary = ?1 WHERE conversation_id = ?2",
                rusqlite::params![bytes, NESTED],
            )
            .unwrap();
            let error = clean(root, DESKTOP_INDEX, &[TARGET]).unwrap_err();
            assert!(error.to_string().contains("raw_summary"), "{error}");
            assert_rows(root, &[TARGET, FORK, NESTED]);
            assert_eq!(fs::read(&child).unwrap(), b"legacy session");
        }
        // A complete fork field remains evidence even if a later field is torn
        db.execute(
            "UPDATE conversation_summaries SET raw_summary = ?1 WHERE conversation_id = ?2",
            rusqlite::params![[marker, vec![0x80]].concat(), NESTED],
        )
        .unwrap();
        clean(root, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert_rows(root, &[FORK, NESTED]);
        assert_eq!(fs::read(child).unwrap(), b"legacy session");
    }

    #[test]
    fn removes_deleted_search_terms_from_disk() {
        let temp = store();
        let root = temp.path();
        let conn = Connection::open(root.join(INDEX_DB)).unwrap();
        conn.execute(
            "UPDATE conversations_fts SET body = 'deletedsearchfixture' WHERE conversation_id = ?1",
            [TARGET],
        )
        .unwrap();
        conn.execute(
            "UPDATE conversations_fts SET body = 'keptsearchfixture' WHERE conversation_id = ?1",
            [FORK],
        )
        .unwrap();
        drop(conn);
        let contains = |term: &str| {
            fs::read(root.join(INDEX_DB))
                .unwrap()
                .windows(term.len())
                .any(|bytes| bytes == term.as_bytes())
        };
        assert!(contains("deletedsearchfixture"));
        clean(root, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(!contains("deletedsearchfixture"));
        assert!(contains("keptsearchfixture"));
        assert_rows(root, &[FORK]);
    }

    #[test]
    fn interruption_fixture_child() {
        let Some(root) = std::env::var_os("ANTI_POWER_INTERRUPTION_FIXTURE") else {
            return;
        };
        let root = PathBuf::from(root);
        assert!(root.join("interruption-fixture").is_file());
        let mut conn = open_index(&root).unwrap();
        let tx = conn.as_mut().map(|conn| {
            conn.transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap()
        });
        let ids = related_ids(&root, tx.as_deref(), &[TARGET]).unwrap();
        let files = session_files(&root, &ids).unwrap();
        let index = root.join(DESKTOP_INDEX);
        let original = fs::read(&index).unwrap();
        let filtered = filtered_index(&original, &ids, true).unwrap().unwrap();
        let replacements = [Replacement {
            path: index,
            original,
            filtered,
        }];
        let stage = Stage::prepare(&root, files, &replacements, tx.is_some()).unwrap();
        if let Some(tx) = &tx {
            remove_index_rows(tx, &ids).unwrap();
        }
        stage
            .write_receipt(&Receipt {
                deleted_databases: stage.deleted_databases(),
                ..receipt_fixture(ids)
            })
            .unwrap();
        stage.apply(&root, &replacements).unwrap();
        if std::env::var_os("ANTI_POWER_INTERRUPTION_COMMIT").is_some() {
            stage.commit(tx).unwrap();
        }
        std::process::exit(17);
    }

    #[test]
    fn recovers_before_and_after_commit_even_when_the_process_exits() {
        for with_index in [false, true] {
            for committed in [false, true] {
                let temp = store();
                let canonical_root = temp.path().canonicalize().unwrap();
                let root = canonical_root.as_path();
                fs::write(root.join("interruption-fixture"), b"").unwrap();
                if !with_index {
                    fs::remove_file(root.join(INDEX_DB)).unwrap();
                }
                let original_index = fs::read(root.join(DESKTOP_INDEX)).unwrap();
                let mut child = std::process::Command::new(std::env::current_exe().unwrap());
                child
                    .args([
                        "--exact",
                        "commands::antigravity_clean::tests::interruption_fixture_child",
                    ])
                    .env("ANTI_POWER_INTERRUPTION_FIXTURE", root)
                    .env_remove("ANTI_POWER_INTERRUPTION_COMMIT");
                if committed {
                    child.env("ANTI_POWER_INTERRUPTION_COMMIT", "1");
                }
                let output = child.output().unwrap();
                assert_eq!(output.status.code(), Some(17), "{output:?}");
                assert!(!recovery_dirs(root).unwrap().is_empty());
                assert!(!root.join("brain").join(TARGET).is_dir());

                let conn = open_index(root).unwrap();
                recover_locked(root, conn.as_ref()).unwrap();
                assert!(recovery_dirs(root).unwrap().is_empty());
                assert_eq!(receipts(root).unwrap().len(), usize::from(committed));
                assert_eq!(root.join("brain").join(TARGET).is_dir(), !committed);
                assert_eq!(
                    fs::read(root.join(DESKTOP_INDEX)).unwrap() == original_index,
                    !committed
                );
                assert!(root.join("brain").join(FORK).is_dir());
                if let Some(conn) = &conn {
                    assert!(!has_column(conn, COMMIT_TABLE, "stage").unwrap());
                    if committed {
                        assert_rows(root, &[FORK]);
                    } else {
                        assert_rows(root, &[TARGET, FORK, NESTED]);
                    }
                }
            }
        }
    }

    fn write_conversations(root: &Path, ids: &[&str]) {
        let dir = root.join("conversations");
        fs::create_dir_all(&dir).unwrap();
        for id in ids {
            fs::write(dir.join(format!("{id}.db")), "fixture").unwrap();
        }
    }

    fn sync_db(home: &Path) -> Connection {
        let dir = home.join(".cc-switch");
        fs::create_dir_all(&dir).unwrap();
        let db = Connection::open(dir.join("cc-switch.db")).unwrap();
        db.execute_batch("CREATE TABLE session_log_sync(file_path TEXT PRIMARY KEY)")
            .unwrap();
        db
    }

    fn insert_cursor(db: &Connection, root: &Path, id: &str) -> String {
        let cursor = format!("agy:{}/brain/{id}/transcript.jsonl", root.display());
        db.execute("INSERT INTO session_log_sync VALUES (?1)", [&cursor])
            .unwrap();
        cursor
    }

    fn sync_rows(db: &Connection) -> Vec<String> {
        db.prepare("SELECT file_path FROM session_log_sync ORDER BY 1")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn an_incomplete_orphan_sweep_retries_without_keeping_selected_ids() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let profile = home.join(".cc-switch/agy/work/antigravity-cli");
        let metadata = profile.join(METADATA);
        fs::create_dir_all(metadata.parent().unwrap()).unwrap();
        fs::write(&metadata, "unreadable").unwrap();
        let db = sync_db(home);
        let orphan = insert_cursor(&db, &profile, FORK);
        insert_cursor(&db, &app, TARGET);
        write_conversations(&app, &[TARGET]);
        clean_with_options(&app, DESKTOP_INDEX, &[TARGET], CC_SWITCH_CLEANUP).unwrap();
        assert!(!replay_extras(home, &app, false).unwrap().is_empty());
        assert!(receipts(&app).unwrap().is_empty());
        assert!(fs::read(app.join(SYNC_PENDING)).unwrap().is_empty());
        assert_eq!(sync_rows(&db), [orphan.as_str()]);

        let offline = profile.with_file_name("offline");
        fs::rename(&profile, &offline).unwrap();
        fs::write(&profile, "not a store").unwrap();
        let warnings = replay_extras(home, &app, false).unwrap();
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("could not enumerate agy")));
        assert!(app.join(SYNC_PENDING).exists());
        assert_eq!(sync_rows(&db), [orphan]);

        fs::remove_file(&profile).unwrap();
        fs::rename(offline, &profile).unwrap();
        fs::remove_file(metadata).unwrap();
        assert!(replay_extras(home, &app, false).unwrap().is_empty());
        assert!(sync_rows(&db).is_empty());
        assert!(!app.join(SYNC_PENDING).exists());
    }

    #[test]
    fn torn_history_delays_only_cleanup_that_needs_its_evidence() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        let history_path = cli.join(HISTORY);
        let torn_row = |id| format!("{{\"conversationId\":\"{id}\",\"display\":");
        let unrelated = torn_row(FORK);
        fs::write(&history_path, history(&[TARGET]) + &unrelated).unwrap();

        let app_data = home.join(APP_DATA);
        let cache = app_data.join("Cache");
        fs::create_dir_all(&cache).unwrap();
        let state = app_data.join("app_storage.json");
        fs::write(
            &state,
            format!(r#"{{"antigravity-multi-conversation-layout-v3-{TARGET}":"open"}}"#),
        )
        .unwrap();
        let db = sync_db(home);
        let selected = insert_cursor(&db, &cli, TARGET);
        let orphan = insert_cursor(&db, &cli, FORK);
        clean_with_options(&cli, CLI_INDEX, &[TARGET], CC_SWITCH_AND_APP_CACHE_CLEANUP).unwrap();
        let remaining = history(&[]) + &unrelated;
        assert_eq!(fs::read_to_string(&history_path).unwrap(), remaining);

        fs::write(&history_path, history(&[]) + &torn_row(TARGET)).unwrap();
        let warnings = replay_extras(home, &cli, false).unwrap();
        assert!(warnings.iter().any(|warning| warning.contains(HISTORY)));
        assert!(!cache.exists());
        assert!(fs::read_to_string(&state).unwrap().contains(TARGET));
        assert_eq!(sync_rows(&db), [selected, orphan.clone()]);
        assert_eq!(receipts(&cli).unwrap().len(), 1);

        fs::write(&history_path, &remaining).unwrap();
        let warnings = replay_extras(home, &cli, false).unwrap();
        assert!(warnings.iter().any(|warning| warning.contains(HISTORY)));
        assert!(receipts(&cli).unwrap().is_empty());
        assert!(!fs::read_to_string(&state).unwrap().contains(TARGET));
        assert_eq!(sync_rows(&db), [orphan]);
        assert!(cli.join(SYNC_PENDING).exists());
        assert_eq!(fs::read_to_string(&history_path).unwrap(), remaining);

        fs::write(history_path, history(&[])).unwrap();
        assert!(replay_extras(home, &cli, false).unwrap().is_empty());
        assert!(sync_rows(&db).is_empty());
        assert!(!cli.join(SYNC_PENDING).exists());
    }

    #[test]
    fn replay_preserves_a_restored_index_only_session_in_the_selected_store() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        write_conversations(&app, &[TARGET, FORK]);
        clean_with_options(&app, DESKTOP_INDEX, &[TARGET, FORK], CC_SWITCH_CLEANUP).unwrap();

        let state = home.join(APP_DATA).join("app_storage.json");
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        let layout = |id: &str| format!("antigravity-multi-conversation-layout-v3-{id}");
        fs::write(
            &state,
            serde_json::json!({layout(TARGET): "open", layout(FORK): "open"}).to_string(),
        )
        .unwrap();
        let db = sync_db(home);
        let restored = insert_cursor(&db, &app, TARGET);
        insert_cursor(&db, &app, FORK);
        // A partial restore must leave the receipt pending until its index can be read
        fs::write(app.join(DESKTOP_INDEX), [10, 255]).unwrap();
        let warnings = replay_extras(home, &app, false).unwrap();
        assert!(warnings
            .iter()
            .any(|warning| warning.contains("could not recheck deleted sessions")));
        assert_eq!(receipts(&app).unwrap().len(), 1);
        assert!(fs::read_to_string(&state).unwrap().contains(FORK));
        fs::write(app.join(DESKTOP_INDEX), summary_entry(TARGET, false)).unwrap();
        assert!(replay_extras(home, &app, false).unwrap().is_empty());
        assert!(receipts(&app).unwrap().is_empty());
        let saved = fs::read_to_string(&state).unwrap();
        assert!(saved.contains(TARGET) && !saved.contains(FORK));
        assert_eq!(sync_rows(&db), [restored]);
    }

    #[test]
    fn replays_ledger_cleanup_and_verifies_late_cc_switch_writes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&app, &[TARGET]);
        write_conversations(&cli, &[TARGET]);
        let cache = home.join(APP_DATA).join("Cache");
        fs::create_dir_all(&cache).unwrap();
        let ledger = app.join("sidecar_data/anti-power-usage/panel/data/ledger.json");
        fs::create_dir_all(ledger.parent().unwrap()).unwrap();
        let saved = serde_json::json!({"version":1, "sessions":{
            TARGET: {"store":"app", "title":"private", "buckets":[{"day":"2026-11-19","model":"m","client":"app","steps":1,"cost":1.0}]},
            FORK: {"store":"app","parentId":TARGET,"buckets":[]}
        }, "deleted":[]});
        fs::write(&ledger, saved.to_string()).unwrap();
        let db = sync_db(home);
        let app_cursor = insert_cursor(&db, &app, TARGET);
        clean(&app, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(replay_extras(home, &app, false).unwrap().is_empty());
        assert!(fs::read_to_string(&ledger).unwrap().contains(TARGET));
        assert!(cache.is_dir());
        assert_eq!(sync_rows(&db), [app_cursor]);
        clean_with_options(&cli, CLI_INDEX, &[TARGET], CC_SWITCH_AND_APP_CACHE_CLEANUP).unwrap();
        insert_cursor(&db, &cli, TARGET);
        let deferred = super::replay_extras(home, &cli, true, || Ok(false), || Ok(false)).unwrap();
        assert!(deferred.cc_switch_verification_pending && deferred.warnings.is_empty());
        assert!(sync_rows(&db).is_empty());
        assert!(!cache.exists());
        assert!(receipts(&cli).unwrap().is_empty());
        assert!(cli.join(SYNC_PENDING).is_file());
        insert_cursor(&db, &cli, TARGET);
        assert!(replay_extras(home, &cli, false).unwrap().is_empty());
        assert!(sync_rows(&db).is_empty());
        assert!(!cli.join(SYNC_PENDING).exists());
        let text = fs::read_to_string(&ledger).unwrap();
        assert!(!text.contains(TARGET) && !text.contains("private"));
        let final_ledger: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(final_ledger["deleted"][0]["steps"], 1);
    }

    #[test]
    fn ledger_waits_for_a_known_offline_copy_until_its_database_is_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let profile = home.join(".cc-switch/agy/work/antigravity-cli");
        write_conversations(&app, &[TARGET]);
        write_conversations(&profile, &[TARGET]);
        let offline = home.join("offline");
        fs::rename(&profile, &offline).unwrap();
        let ledger = app.join("sidecar_data/anti-power-usage/panel/data/ledger.json");
        fs::create_dir_all(ledger.parent().unwrap()).unwrap();
        let saved = serde_json::json!({"version":1, "sessions":{TARGET:{
            "store":"app", "knownCopies":["app", "cc-switch:work"],
            "missingCopies":{"app":10,"cc-switch:work":null},
            "buckets":[{"day":"2026-11-19","model":"m","client":"app","steps":1}]
        }}, "deleted":[]});
        fs::write(&ledger, saved.to_string()).unwrap();
        clean(&app, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(replay_extras(home, &app, false).unwrap().is_empty());
        let read =
            || serde_json::from_slice::<serde_json::Value>(&fs::read(&ledger).unwrap()).unwrap();
        let saved = read();
        assert_eq!(
            saved["sessions"][TARGET]["knownCopies"],
            serde_json::json!(["cc-switch:work"])
        );
        assert_eq!(
            saved["sessions"][TARGET]["missingCopies"],
            serde_json::json!({"cc-switch:work":null})
        );
        assert_eq!(saved["deleted"], serde_json::json!([]));

        fs::create_dir_all(&profile).unwrap();
        fs::write(profile.join(CLI_INDEX), summary_entry(TARGET, false)).unwrap();
        clean(&profile, CLI_INDEX, &[TARGET]).unwrap();
        assert!(replay_extras(home, &profile, false).unwrap().is_empty());
        assert_eq!(read(), saved);

        fs::rename(offline.join("conversations"), profile.join("conversations")).unwrap();
        clean(&profile, CLI_INDEX, &[TARGET]).unwrap();
        assert!(replay_extras(home, &profile, false).unwrap().is_empty());
        let folded = read();
        assert!(folded["sessions"].get(TARGET).is_none());
        assert_eq!(folded["deleted"][0]["steps"], 1);
    }

    #[test]
    fn retries_cache_cleanup_without_rereading_the_session_indexes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        write_conversations(&app, &[TARGET]);
        clean_with_options(
            &app,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions {
                app_cache: true,
                ..Default::default()
            },
        )
        .unwrap();
        let cache = home.join(APP_DATA).join("Cache");
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        fs::write(&cache, "not a directory").unwrap();
        assert_eq!(replay_extras(home, &app, false).unwrap().len(), 1);
        let receipts = receipts(&app).unwrap();
        assert_eq!(receipts.len(), 1);
        assert!(!fs::read_to_string(&receipts[0]).unwrap().contains(TARGET));

        fs::remove_file(&cache).unwrap();
        fs::create_dir(&cache).unwrap();
        fs::write(app.join(DESKTOP_INDEX), [10, 255]).unwrap();
        assert!(replay_extras(home, &app, false).unwrap().is_empty());
        assert!(!cache.exists() && !receipts[0].exists());
    }

    #[test]
    fn recovery_preserves_files_written_after_the_interruption() {
        let temp = store();
        let root = temp.path();
        let index = root.join(DESKTOP_INDEX);
        let original = fs::read(&index).unwrap();
        let replacements = [Replacement {
            path: index.clone(),
            original: original.clone(),
            filtered: b"staged replacement".to_vec(),
        }];
        let stage = Stage::prepare(root, Vec::new(), &replacements, false).unwrap();
        stage.apply(root, &replacements).unwrap();
        fs::write(&index, b"newer data").unwrap();

        let error = recover_locked(root, None).unwrap_err();
        assert!(error.to_string().contains("Newer data exists"));
        assert_eq!(fs::read(&index).unwrap(), b"newer data");
        assert_eq!(fs::read(stage.dir.join("saved-0")).unwrap(), original);
    }

    #[test]
    fn recovery_preserves_a_new_index_with_identical_bytes_and_can_retry() {
        let temp = store();
        let root = temp.path();
        let index = root.join(DESKTOP_INDEX);
        let original = fs::read(&index).unwrap();
        let filtered = summary_entry(FORK, false);
        let replacements = [Replacement {
            path: index.clone(),
            original: original.clone(),
            filtered: filtered.clone(),
        }];
        let stage = Stage::prepare(root, Vec::new(), &replacements, false).unwrap();
        stage.apply(root, &replacements).unwrap();

        let new_index = root.join("new-index");
        fs::write(&new_index, &filtered).unwrap();
        fs::rename(&new_index, &index).unwrap();
        assert!(recover_locked(root, None)
            .unwrap_err()
            .to_string()
            .contains("Newer data exists"));
        assert_eq!(fs::read(&index).unwrap(), filtered);
        assert_eq!(fs::read(stage.saved_file(0)).unwrap(), original);

        rename_exclusive(&index, &new_index).unwrap();
        recover_locked(root, None).unwrap();
        assert_eq!(fs::read(&index).unwrap(), original);
        assert_eq!(fs::read(new_index).unwrap(), filtered);
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn denied_hard_link_aborts_before_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let index = root.join(DESKTOP_INDEX);
        fs::write(&index, b"original").unwrap();
        let edit = Replacement {
            path: index.clone(),
            original: b"original".to_vec(),
            filtered: Vec::new(),
        };
        let result = Stage::prepare_with_link(root, Vec::new(), &[edit], false, |_, _| {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let denied = io::Error::from_raw_os_error(rustix::io::Errno::ACCESS.raw_os_error());
            #[cfg(windows)]
            let denied = io::Error::from_raw_os_error(5);
            #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
            let denied = io::Error::from(io::ErrorKind::PermissionDenied);
            Err(denied)
        });
        assert!(result.is_err());
        assert_eq!(fs::read(index).unwrap(), b"original");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }

    #[test]
    fn unsupported_hard_links_allow_commit_and_preserve_both_versions_during_rollback() {
        for committed in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let index = root.join(DESKTOP_INDEX);
            let original = summary_entry(TARGET, false);
            let filtered = Vec::new();
            fs::write(&index, &original).unwrap();
            let replacements = [Replacement {
                path: index.clone(),
                original: original.clone(),
                filtered: filtered.clone(),
            }];
            let stage = Stage::prepare_with_link(root, Vec::new(), &replacements, false, |_, _| {
                #[cfg(any(target_os = "linux", target_os = "macos"))]
                if committed {
                    return Err(io::Error::from_raw_os_error(
                        rustix::io::Errno::PERM.raw_os_error(),
                    ));
                }
                #[cfg(windows)]
                {
                    Err(io::Error::from_raw_os_error(if committed { 1 } else { 50 }))
                }
                #[cfg(not(windows))]
                Err(io::ErrorKind::Unsupported.into())
            })
            .unwrap();
            let stage = Stage::load(&stage.dir).unwrap();
            assert!(stage.plan.replacement_identity == ReplacementIdentity::BytesOnly);
            stage.apply(root, &replacements).unwrap();
            stage.verify_applied(root, &BTreeMap::new()).unwrap();
            fs::write(&index, b"concurrent change").unwrap();
            assert!(stage.verify_applied(root, &BTreeMap::new()).is_err());
            fs::write(&index, &filtered).unwrap();
            if committed {
                stage.commit(None).unwrap();
                recover_locked(root, None).unwrap();
                assert_eq!(fs::read(&index).unwrap(), filtered);
            } else {
                let error = recover_locked(root, None).unwrap_err();
                assert!(error
                    .to_string()
                    .contains("Cannot identify the live replacement"));
                assert_eq!(fs::read(&index).unwrap(), filtered);
                assert_eq!(fs::read(stage.saved_file(0)).unwrap(), original);
                rename_exclusive(&index, &root.join("conflict-copy")).unwrap();
                recover_locked(root, None).unwrap();
                assert_eq!(fs::read(&index).unwrap(), original);
            }
            assert!(recovery_dirs(root).unwrap().is_empty());
        }
    }

    #[test]
    fn interrupted_legacy_cleanup_retries_receipt_promotion_and_purge() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let active = root.join(format!("{STAGE_PREFIX}123abc"));
        fs::create_dir(&active).unwrap();
        fs::write(active.join(PLAN), br#"{"has_index":false,"files":[]}"#).unwrap();
        fs::write(active.join("committed"), []).unwrap();
        let receipt = receipt_fixture(BTreeSet::from([TARGET.to_owned()]));
        Stage::load(&active)
            .unwrap()
            .write_receipt(&receipt)
            .unwrap();

        let destination = root.join(format!("{RECEIPT_PREFIX}123abc"));
        fs::write(&destination, b"previous receipt").unwrap();
        let purge = root.join(format!("{PURGE_PREFIX}def456"));
        fs::create_dir(&purge).unwrap();
        let unrelated = root.join(format!("{PREPARE_PREFIX}ghi789"));
        fs::create_dir(&unrelated).unwrap();

        assert!(recover_locked(root, None).is_err());
        assert!(active.join(RECEIPT).is_file());
        assert_eq!(fs::read(&destination).unwrap(), b"previous receipt");
        rename_exclusive(&destination, &root.join("previous-receipt")).unwrap();
        recover_locked(root, None).unwrap();
        assert_eq!(
            receipts(root).unwrap().as_slice(),
            std::slice::from_ref(&destination)
        );
        assert_eq!(Receipt::read(&destination).unwrap().ids, receipt.ids);
        assert!(recovery_dirs(root).unwrap().is_empty());
        assert!(unrelated.is_dir());
    }

    #[test]
    fn cleanup_preserves_an_index_updated_after_it_was_read() {
        let temp = store();
        let root = temp.path();
        let path = root.join(DESKTOP_INDEX);
        let mut updated = fs::read(&path).unwrap();
        updated.extend(summary_entry("00000000-0000-4000-8000-000000000004", false));
        let checks = Cell::new(0);
        let error = clean_with_client_check(
            root,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions::default(),
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 2 {
                    fs::write(&path, &updated)?;
                }
                Ok(())
            },
        )
        .unwrap_err();

        assert!(error.to_string().contains("Session index changed"));
        assert_eq!(fs::read(path).unwrap(), updated);
        assert_rows(root, &[TARGET, FORK, NESTED]);
        assert!(root.join("brain").join(TARGET).is_dir());
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn cleanup_preserves_a_sidecar_event_reassigned_after_it_was_read() {
        let temp = store();
        let root = temp.path();
        let event = root.join("sidecar_data/plugin/panel/events/one.json");
        fs::create_dir_all(event.parent().unwrap()).unwrap();
        fs::write(&event, sidecar_event(TARGET, "", 0)).unwrap();
        let updated = sidecar_event(FORK, "", 0);
        let checks = Cell::new(0);
        let error = clean_with_client_check(
            root,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions::default(),
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 2 {
                    fs::write(&event, &updated)?;
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("changed during cleanup"));
        assert_eq!(fs::read_to_string(event).unwrap(), updated);
        assert_rows(root, &[TARGET, FORK, NESTED]);
        assert!(root.join("brain").join(TARGET).is_dir());
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn cleanup_rolls_back_if_a_summary_database_appears_before_commit() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write_conversations(root, &[TARGET]);
        let index = summary_entry(TARGET, false);
        fs::write(root.join(CLI_INDEX), &index).unwrap();
        let checks = Cell::new(0);
        let error =
            clean_with_client_check(root, CLI_INDEX, &[TARGET], CleanOptions::default(), || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    let database = Connection::open(root.join(INDEX_DB))?;
                    database.execute("CREATE TABLE concurrent_write (message TEXT)", [])?;
                }
                Ok(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("Summary database appeared"));
        assert!(root.join(INDEX_DB).is_file());
        assert_eq!(fs::read(root.join(CLI_INDEX)).unwrap(), index);
        assert!(root.join(format!("conversations/{TARGET}.db")).is_file());
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn index_check_uses_the_file_opened_by_sqlite() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join(INDEX_DB);
        let db = Connection::open(&path).unwrap();
        fs::rename(&path, root.join("retired.db")).unwrap();
        File::create_new(&path).unwrap();
        let current_path_identity = index_identity(&path).unwrap();
        let error = require_current_index(&root, Some((&db, &current_path_identity))).unwrap_err();
        assert!(error.to_string().contains("Summary database changed"));
    }

    #[cfg(unix)]
    #[test]
    fn index_check_preserves_the_write_lock_for_other_processes() {
        const PROBE: &str = "ANTI_POWER_INDEX_LOCK_TEST_PATH";
        const LOCK_CONFIRMED: i32 = 17;
        if let Some(path) = std::env::var_os(PROBE) {
            let mut db =
                Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).unwrap();
            db.busy_timeout(Duration::ZERO).unwrap();
            let error = db
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .unwrap_err();
            assert_eq!(
                error.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy)
            );
            std::process::exit(LOCK_CONFIRMED);
        }

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join(INDEX_DB);
        Connection::open(&path)
            .unwrap()
            .execute_batch("PRAGMA journal_mode=DELETE; CREATE TABLE fixture (id INTEGER)")
            .unwrap();
        let (mut db, identity) = open_index_with_identity(&root).unwrap().unwrap();
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .unwrap();
        require_current_index(&root, Some((&tx, &identity))).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "commands::antigravity_clean::tests::index_check_preserves_the_write_lock_for_other_processes"])
            .env(PROBE, path)
            .output().unwrap();
        assert_eq!(child.status.code(), Some(LOCK_CONFIRMED), "{child:?}");
        tx.rollback().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_rolls_back_if_an_open_summary_database_is_replaced() {
        let temp = store();
        let root = temp.path();
        let summary = root.join(INDEX_DB);
        let retired = root.join("retired-summary.db");
        let original_index = fs::read(root.join(DESKTOP_INDEX)).unwrap();
        let checks = Cell::new(0);
        let error = clean_with_client_check(
            root,
            DESKTOP_INDEX,
            &[TARGET],
            CleanOptions::default(),
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    rename_exclusive(&summary, &retired)?;
                    fs::write(&summary, b"replacement summary database")?;
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Summary database changed"));
        assert_eq!(fs::read(summary).unwrap(), b"replacement summary database");
        assert!(retired.is_file());
        assert_eq!(fs::read(root.join(DESKTOP_INDEX)).unwrap(), original_index);
        assert!(root.join(format!("conversations/{TARGET}.db")).is_file());
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn rescan_keeps_same_id_in_the_other_store_until_selected() {
        use super::super::antigravity_scan::scan;
        use super::super::antigravity_store::CLI;

        let home = tempfile::tempdir().unwrap();
        let gemini = home.path().join(".gemini");
        fs::create_dir(&gemini).unwrap();
        let desktop = gemini.join("antigravity");
        let cli = gemini.join("antigravity-cli");
        fs::rename(store().keep(), &desktop).unwrap();
        fs::rename(store().keep(), &cli).unwrap();
        let cli_proto: Vec<_> = [TARGET, FORK, NESTED]
            .into_iter()
            .flat_map(|id| summary_entry(id, false))
            .collect();
        fs::write(cli.join(CLI_INDEX), cli_proto).unwrap();
        fs::remove_file(cli.join(DESKTOP_INDEX)).unwrap();
        let target_present = |provider| {
            scan(home.path(), provider)
                .unwrap()
                .iter()
                .any(|session| session.session_id == TARGET)
        };
        assert!(target_present(CLI) && target_present(DESKTOP));
        clean(&cli, CLI_INDEX, &[TARGET]).unwrap();
        assert!(!target_present(CLI) && target_present(DESKTOP));
        clean(&desktop, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(!target_present(CLI) && !target_present(DESKTOP));
    }

    #[test]
    fn clears_matching_indexes_after_deletion_and_keeps_complete_copies() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        let profile = home.join(".cc-switch/agy/example/antigravity-cli");
        fs::create_dir_all(cli.join("conversations")).unwrap();
        fs::create_dir_all(profile.parent().unwrap()).unwrap();
        fs::rename(store().keep(), &app).unwrap();
        fs::rename(store().keep(), &profile).unwrap();
        fs::write(
            cli.join(CLI_INDEX),
            [summary_entry(TARGET, false), summary_entry(FORK, false)].concat(),
        )
        .unwrap();
        let session = |root: &Path, provider: &str, id: &str, index_only| SessionRef {
            provider_id: provider.into(),
            session_id: id.into(),
            source_path: root.join("conversations").join(format!("{id}.db")),
            index_only,
        };
        let selected = [session(&app, DESKTOP, TARGET, false)];
        let matches = [
            session(&cli, CLI, TARGET, true),
            session(&profile, CLI, TARGET, true),
            session(&cli, CLI, FORK, true),
        ];
        fs::write(&matches[0].source_path, []).unwrap();
        fs::create_dir_all(cli.join("brain").join(TARGET).join("empty")).unwrap();

        let (report, cleaned) = delete_with_indexes(
            home,
            &selected,
            &matches,
            &[],
            CleanOptions::default(),
            || Err("client running".into()),
        );
        assert_eq!(report.errors, [Some("client running".into())]);
        assert!(cleaned.is_empty() && report.recovery.warnings.is_empty());
        assert!(fs::read(cli.join(CLI_INDEX))
            .unwrap()
            .windows(TARGET.len())
            .any(|bytes| bytes == TARGET.as_bytes()));

        let (report, cleaned) = delete_with_indexes(
            home,
            &selected,
            &matches,
            &[],
            CleanOptions::default(),
            || Ok(()),
        );
        assert_eq!(report.errors, [None]);
        assert_eq!(cleaned, BTreeSet::from([app.clone(), cli.clone()]));
        assert_eq!(report.recovery.warnings.len(), 1);
        assert!(report.recovery.warnings[0].contains("Session data is present"));
        assert_rows(&app, &[FORK]);
        assert_eq!(
            fs::read(cli.join(CLI_INDEX)).unwrap(),
            summary_entry(FORK, false)
        );
        assert_rows(&profile, &[TARGET, FORK, NESTED]);
        assert_eq!(fs::read(&matches[1].source_path).unwrap(), b"example");
    }

    #[test]
    fn matching_receipts_only_redact_ide_records_for_sessions_removed_in_selected_stores() {
        const REMOTE: &str = "00000000-0000-4000-8000-000000000004";
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&cli).unwrap();
        fs::rename(store().keep(), &app).unwrap();
        let conn = Connection::open(cli.join(INDEX_DB)).unwrap();
        conn.execute_batch("CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT, nesting_depth INTEGER)").unwrap();
        for (id, parent, depth) in [(TARGET, "", 0), (NESTED, TARGET, 1), (REMOTE, TARGET, 1)] {
            conn.execute(
                "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3)",
                rusqlite::params![id, parent, depth],
            )
            .unwrap();
        }
        drop(conn);

        let cache = app.join("sidecar_data/usage-monitor/panel/data/trajectory_usage_cache.json");
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        let record = serde_json::json!({"appSource": "ide", "title": "private title", "steps": [{"turnPrompt": "private prompt"}]});
        fs::write(
            &cache,
            serde_json::json!({TARGET: record, NESTED: record, REMOTE: record}).to_string(),
        )
        .unwrap();
        let session = |root: &Path, provider: &str, index_only| SessionRef {
            provider_id: provider.into(),
            session_id: TARGET.into(),
            source_path: root.join(format!("conversations/{TARGET}.db")),
            index_only,
        };
        let selected = [session(&app, DESKTOP, false)];
        let matching = session(&cli, CLI, true);
        let mut preview = DeletePreview::default();
        preview
            .selected_children
            .insert(app.clone(), BTreeSet::from([NESTED.to_owned()]));
        preview.matching_indexes.push(matching);
        preview.matching_ids.insert(
            cli.clone(),
            BTreeSet::from([TARGET.to_owned(), NESTED.to_owned()]),
        );
        preview
            .full_ids
            .extend([TARGET.to_owned(), NESTED.to_owned()]);
        let confirmed = Cell::new(false);
        let (report, cleaned) = super::delete_with_indexes(
            home,
            &selected,
            &preview,
            CleanOptions {
                usage_monitor: true,
                ..Default::default()
            },
            |_| Ok(()),
            &|root, ids, indexes| {
                assert_eq!(root, cli);
                assert_eq!(ids, &BTreeSet::from([REMOTE.to_owned()]));
                assert!(indexes);
                confirmed.set(true);
                Ok(())
            },
        );
        assert!(confirmed.get());
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(cleaned, BTreeSet::from([app, cli.clone()]));
        let receipt = Receipt::read(&receipts(&cli).unwrap()[0]).unwrap();
        assert_eq!(
            receipt.ids,
            BTreeSet::from([TARGET.to_owned(), NESTED.to_owned(), REMOTE.to_owned()])
        );
        assert_eq!(
            receipt.selected_ids,
            BTreeSet::from([TARGET.to_owned(), NESTED.to_owned()])
        );
        let warnings = replay_extras(home, &cli, false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let after: serde_json::Value = serde_json::from_slice(&fs::read(cache).unwrap()).unwrap();
        assert_eq!(after[REMOTE], record);
        for id in [TARGET, NESTED] {
            assert_ne!(after[id]["title"], record["title"]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cleanup_lock_releases_before_an_inherited_descriptor_closes() {
        let temp = tempfile::tempdir().unwrap();
        let file = store_lock_file(temp.path()).unwrap();
        file.try_lock().unwrap();
        let inherited = file.try_clone().unwrap();
        let guard = ExclusiveStoreLock(file);
        assert!(with_store_lock(temp.path(), |_| Ok(())).is_err());
        drop(guard);
        with_store_lock(temp.path(), |_| Ok(())).unwrap();
        drop(inherited);
    }

    #[test]
    fn selected_index_only_placeholder_can_gain_data_during_cleanup() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        fs::create_dir(home.join(".gemini")).unwrap();
        let root = home.join(".gemini/antigravity");
        fs::rename(store().keep(), &root).unwrap();
        for path in session_files(&root, &BTreeSet::from([FORK.to_owned()])).unwrap() {
            if path.is_dir() {
                fs::remove_dir_all(path).unwrap();
            } else {
                fs::remove_file(path).unwrap();
            }
        }
        let targets = [(TARGET, false), (FORK, true)].map(|(id, index_only)| SessionRef {
            provider_id: DESKTOP.to_owned(),
            source_path: root.join("conversations").join(format!("{id}.db")),
            session_id: id.to_owned(),
            index_only,
        });
        let placeholder = &targets[1].source_path;
        fs::write(placeholder, []).unwrap();
        let checks = Cell::new(0);
        let (report, _) =
            delete_with_indexes(home, &targets, &[], &[], CleanOptions::default(), || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    fs::write(placeholder, b"newly synced")?;
                }
                Ok(())
            });
        assert_eq!(report.errors[0], None);
        assert!(
            report.errors[1]
                .as_ref()
                .is_some_and(|error| error.contains("Session data is present")),
            "{:?}",
            report.errors
        );
        assert_eq!(fs::read(placeholder).unwrap(), b"newly synced");
        assert_rows(&root, &[FORK]);

        fs::write(placeholder, []).unwrap();
        let (report, _) = delete_with_indexes(
            home,
            &targets[1..],
            &[],
            &[],
            CleanOptions::default(),
            || Ok(()),
        );
        assert_eq!(report.errors, [None]);
        assert!(!placeholder.exists());
        assert_rows(&root, &[]);
    }

    #[test]
    fn matching_index_cleanup_rolls_back_if_a_copy_appears() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("conversations")).unwrap();
        let proto = summary_entry(TARGET, false);
        fs::write(root.join(CLI_INDEX), &proto).unwrap();
        let conversation = root.join("conversations").join(format!("{TARGET}.db"));
        let checks = Cell::new(0);

        let error = super::clean(
            root,
            CLI_INDEX,
            ConfirmedTargets {
                rows: &[TARGET],
                explicit: &[TARGET],
                index_only: &BTreeSet::from([TARGET.to_owned()]),
                approved: &BTreeSet::from([TARGET.to_owned()]),
                declined: &BTreeSet::new(),
                protected_roots: None,
            },
            CleanOptions::default(),
            Scope::MatchingIndexes(&BTreeSet::from([TARGET.to_owned()])),
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    fs::write(&conversation, b"newly synced")?;
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Session data is present"));
        assert_eq!(fs::read(root.join(CLI_INDEX)).unwrap(), proto);
        assert_eq!(fs::read(conversation).unwrap(), b"newly synced");
    }

    #[test]
    fn historical_cleanup_only_clears_approved_unbacked_indexes_after_a_successful_deletion() {
        const ORPHAN: &str = "00000000-0000-4000-8000-000000000004";
        const ARCHIVED: &str = "00000000-0000-4000-8000-000000000005";
        const LATER: &str = "00000000-0000-4000-8000-000000000006";
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        let profile = home.join(".cc-switch/agy/example/antigravity-cli");
        fs::create_dir_all(cli.join("cache")).unwrap();
        fs::create_dir_all(profile.join("brain").join(NESTED)).unwrap();
        fs::rename(store().keep(), &app).unwrap();
        let archive = app.join(
            "sidecar_data/usage-monitor/panel/data/session-migration-backups/archived-sources/cli",
        );
        fs::create_dir_all(&archive).unwrap();
        fs::write(
            archive.join(format!("{ARCHIVED}_2026-11-24T00-00-00-000Z.db")),
            b"archive",
        )
        .unwrap();
        let write_index = |ids: &[&str]| {
            let bytes: Vec<_> = ids.iter().flat_map(|id| summary_entry(id, false)).collect();
            fs::write(cli.join(CLI_INDEX), bytes).unwrap();
        };
        write_index(&[TARGET, NESTED, FORK, ORPHAN, ARCHIVED]);
        let selected = [SessionRef {
            provider_id: DESKTOP.into(),
            source_path: app.join("conversations").join(format!("{TARGET}.db")),
            session_id: TARGET.into(),
            index_only: false,
        }];

        let preview = index_only::discover(home, &selected, &BTreeSet::from([TARGET.to_owned()]))
            .0
            .historical;
        assert_eq!(preview.len(), 1);
        assert_eq!(preview[0].session_id, ORPHAN);
        write_index(&[TARGET, NESTED, FORK, ORPHAN, ARCHIVED, LATER]);
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &[],
            &preview,
            CleanOptions::default(),
            || Err("client running".into()),
        );
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 0);
        assert_eq!(
            index_only::discover(home, &selected, &BTreeSet::from([TARGET.to_owned()]))
                .0
                .historical
                .len(),
            2
        );

        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &[],
            &preview,
            CleanOptions {
                usage_monitor: true,
                ..Default::default()
            },
            || Ok(()),
        );
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
        let app_receipts = receipts(&app).unwrap();
        let cli_receipts = receipts(&cli).unwrap();
        assert_eq!(app_receipts.len(), 1);
        assert_eq!(cli_receipts.len(), 1);
        // The nested agent run is selected along with its parent
        assert_eq!(
            Receipt::read(&app_receipts[0]).unwrap().selected_ids,
            [TARGET, NESTED].map(str::to_owned).into()
        );
        assert!(Receipt::read(&cli_receipts[0])
            .unwrap()
            .selected_ids
            .is_empty());
        let remaining = store_index_ids(&cli, CLI, None).unwrap();
        assert_eq!(
            remaining,
            [TARGET, NESTED, FORK, ARCHIVED, LATER]
                .map(str::to_owned)
                .into()
        );
        assert_rows(&app, &[FORK]);
    }

    #[test]
    fn historical_cleanup_rechecks_other_stores_before_committing() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(app.join("conversations")).unwrap();
        fs::create_dir_all(&cli).unwrap();
        fs::write(cli.join(CLI_INDEX), summary_entry(TARGET, false)).unwrap();
        assert_eq!(
            index_only::discover(home, &[], &BTreeSet::new())
                .0
                .historical
                .len(),
            1
        );
        let checks = Cell::new(0);
        let conversation = app.join("conversations").join(format!("{TARGET}.db"));
        let error = super::clean(
            &cli,
            CLI_INDEX,
            ConfirmedTargets {
                rows: &[TARGET],
                explicit: &[TARGET],
                index_only: &BTreeSet::from([TARGET.to_owned()]),
                approved: &BTreeSet::new(),
                declined: &BTreeSet::new(),
                protected_roots: None,
            },
            CleanOptions::default(),
            Scope::HistoricalIndexes {
                home,
                protected_roots: &StoreIds::new(),
            },
            || {
                checks.set(checks.get() + 1);
                if checks.get() == 3 {
                    fs::write(&conversation, b"newly synced")?;
                }
                Ok(())
            },
        )
        .unwrap_err();
        assert!(error.to_string().contains("Session data"));
        assert_eq!(
            fs::read(cli.join(CLI_INDEX)).unwrap(),
            summary_entry(TARGET, false)
        );
        assert_eq!(fs::read(conversation).unwrap(), b"newly synced");

        fs::create_dir(app.join(format!("{STAGE_PREFIX}interrupted"))).unwrap();
        assert!(index_only::discover(home, &[], &BTreeSet::new())
            .1
            .unwrap()
            .contains("cleanup is in progress"));
    }

    #[test]
    fn cleans_several_sessions_in_one_pass() {
        let temp = store();
        let root = temp.path();
        clean(root, DESKTOP_INDEX, &[TARGET, FORK]).unwrap();
        assert_rows(root, &[]);
        assert!(fs::read(root.join(DESKTOP_INDEX)).unwrap().is_empty());
        assert_eq!(
            fs::read_to_string(root.join(HISTORY)).unwrap(),
            history(&[])
        );
        assert!(recovery_dirs(root).unwrap().is_empty());
        for id in [TARGET, FORK, NESTED] {
            assert!(!root.join("brain").join(id).exists());
        }
    }

    #[test]
    fn a_blocked_session_does_not_hold_back_the_rest_of_its_batch() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        fs::create_dir(home.join(".gemini")).unwrap();
        let root = home.join(".gemini/antigravity");
        fs::rename(store().keep(), &root).unwrap();
        fs::remove_dir_all(root.join("brain").join(FORK)).unwrap();
        fs::write(root.join("brain").join(FORK), b"unexpected").unwrap();
        let session = |id: &str| SessionRef {
            provider_id: DESKTOP.to_owned(),
            source_path: root.join("conversations").join(format!("{id}.db")),
            session_id: id.to_owned(),
            index_only: false,
        };

        let sessions = [session(TARGET), session(FORK), session("invalid")];
        let (results, _) = delete_with(
            home,
            &sessions,
            CleanOptions::default(),
            Scope::Selected,
            || Ok(()),
        );
        assert_eq!(results[0], None);
        assert!(results[1].as_deref().unwrap().contains("session directory"));
        assert!(results[2].is_some());
        assert_rows(&root, &[FORK]);

        let (results, _) = delete_with(
            home,
            &sessions[1..2],
            CleanOptions::default(),
            Scope::Selected,
            || Err("client running".into()),
        );
        assert_eq!(results, [Some("client running".to_owned())]);
    }

    #[test]
    fn a_store_wide_failure_is_not_retried_for_each_session() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        fs::create_dir(home.join(".gemini")).unwrap();
        let root = home.join(".gemini/antigravity");
        fs::rename(store().keep(), &root).unwrap();
        fs::write(root.join(DESKTOP_INDEX), [10, 255]).unwrap();
        let sessions = [TARGET, FORK].map(|id| SessionRef {
            provider_id: DESKTOP.to_owned(),
            source_path: root.join("conversations").join(format!("{id}.db")),
            session_id: id.to_owned(),
            index_only: false,
        });

        let checks = Cell::new(0);
        let (results, cleaned) = delete_with(
            home,
            &sessions,
            CleanOptions::default(),
            Scope::Selected,
            || {
                checks.set(checks.get() + 1);
                Ok(())
            },
        );
        assert!(cleaned.is_empty());
        for error in results {
            assert!(error.unwrap().contains("summary index format"));
        }
        // One check for the batch and one for the only pass over the store
        assert_eq!(checks.get(), 2);
        assert_rows(&root, &[TARGET, FORK, NESTED]);
    }

    #[cfg(unix)]
    #[test]
    fn a_committed_cleanup_with_undeletable_staged_files_counts_as_deleted() {
        use std::os::unix::fs::PermissionsExt;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        fs::create_dir(home.join(".gemini")).unwrap();
        let root = home.join(".gemini/antigravity");
        fs::rename(store().keep(), &root).unwrap();
        let locked = root.join("brain").join(TARGET).join("vendor");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("module"), b"example").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let can_purge = File::create_new(locked.join("probe")).is_ok();
        let cache = home.join(APP_DATA).join("Cache");
        fs::create_dir_all(&cache).unwrap();
        let sessions = [TARGET, FORK].map(|id| SessionRef {
            provider_id: DESKTOP.to_owned(),
            source_path: root.join("conversations").join(format!("{id}.db")),
            session_id: id.to_owned(),
            index_only: false,
        });

        let (results, cleaned) = delete_with(
            home,
            &sessions,
            CleanOptions {
                app_cache: true,
                ..Default::default()
            },
            Scope::Selected,
            || Ok(()),
        );
        assert_eq!(results, [None, None]);
        assert_eq!(cleaned, BTreeSet::from([root.clone()]));
        assert_rows(&root, &[]);
        let idle = || Ok(Running::default());
        assert_eq!(receipts(&root).unwrap().len(), 1);
        let status = recover_store_with(home, &root, false, idle).unwrap();
        assert!(receipts(&root).unwrap().is_empty());
        assert!(!cache.exists());
        if can_purge {
            assert!(status.warnings.is_empty());
            return;
        }
        assert_eq!(status.warnings.len(), 1);
        assert!(status.warnings[0].contains("Cleanup files remain at"));
        let (_, purge) = recovery_dirs(&root).unwrap().pop().unwrap();
        let locked = fs::read_dir(&purge)
            .unwrap()
            .map(|entry| entry.unwrap().path().join("vendor"))
            .find(|path| path.is_dir())
            .unwrap();
        fs::set_permissions(locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(recover_store_with(home, &root, false, idle)
            .unwrap()
            .warnings
            .is_empty());
        assert!(recovery_dirs(&root).unwrap().is_empty());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn purges_readonly_directories_from_current_and_previous_deletions() {
        use std::os::unix::fs::{symlink, PermissionsExt};

        let store = store();
        let root = store.path();
        let outside = tempfile::tempdir().unwrap();
        let original = outside.path().join("original");
        fs::write(&original, b"keep").unwrap();
        fs::set_permissions(&original, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(outside.path(), fs::Permissions::from_mode(0o555)).unwrap();

        let session = root.join("brain").join(TARGET);
        let previous = root.join(format!("{PURGE_PREFIX}HDrrJR5zYxL5"));
        for staged in [&session, &previous.join("saved-11")] {
            let scratch = staged.join("scratch");
            let nested = scratch.join("target");
            fs::create_dir_all(&nested).unwrap();
            symlink(outside.path(), nested.join("link")).unwrap();
            fs::hard_link(&original, nested.join("file")).unwrap();
            fs::set_permissions(&nested, fs::Permissions::from_mode(0o555)).unwrap();
            fs::set_permissions(&scratch, fs::Permissions::from_mode(0o555)).unwrap();
        }

        // Refresh finishes the old purge without touching the live session
        recover_locked(root, None).unwrap();
        assert!(!previous.exists());
        assert_eq!(
            fs::metadata(session.join("scratch"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o555
        );
        clean(root, DESKTOP_INDEX, &[TARGET]).unwrap();
        assert!(!session.exists());
        assert!(recovery_dirs(root).unwrap().is_empty());
        assert_eq!(fs::read(&original).unwrap(), b"keep");
        assert_eq!(
            fs::metadata(&original).unwrap().permissions().mode() & 0o777,
            0o444
        );
        assert_eq!(
            fs::metadata(outside.path()).unwrap().permissions().mode() & 0o777,
            0o555
        );
        fs::set_permissions(outside.path(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn sidecar_event(root: &str, parent: &str, depth: u64) -> String {
        serde_json::json!({"payload": {"conversationMetadata": {"metadata": {
            "rootConversationId": root,
            "parentConversationId": parent,
            "nestingDepth": depth,
        }}}})
        .to_string()
    }

    #[test]
    fn cleans_plugin_sidecar_data_for_the_session() {
        let temp = store();
        let root = temp.path();
        let panel = root.join(SIDECAR).join("usage-monitor/panel");
        for folder in ["events", "data", "logs"] {
            fs::create_dir_all(panel.join(folder)).unwrap();
        }
        let events = panel.join("events");
        const MIXED: &str = "abcdef00-0000-4000-8000-000000000001";
        write_conversations(root, &[MIXED]);
        let upper = MIXED.to_ascii_uppercase();
        assert_ne!(upper, MIXED);
        fs::write(events.join("target.json"), sidecar_event(TARGET, "", 0)).unwrap();
        fs::write(events.join("upper.json"), sidecar_event(&upper, "", 0)).unwrap();
        fs::write(events.join("nested.json"), sidecar_event(TARGET, TARGET, 1)).unwrap();
        fs::write(events.join("fork.json"), sidecar_event(TARGET, TARGET, 0)).unwrap();
        fs::write(events.join("other.json"), sidecar_event(FORK, "", 0)).unwrap();
        fs::write(events.join("unknown.json"), format!("not json {TARGET}")).unwrap();
        let cache = panel.join("data/trajectory_usage_cache.json");
        fs::write(
            &cache,
            format!(r#"{{"{TARGET}":{{"title":"Target"}},"{FORK}":{{}}}}"#),
        )
        .unwrap();
        let log = panel.join("logs/sidecar.log");
        fs::write(
            &log,
            format!("start\nloading {TARGET}\nloading {upper}\nloading {NESTED}\nloading {FORK}\n"),
        )
        .unwrap();

        clean(root, DESKTOP_INDEX, &[TARGET, MIXED]).unwrap();
        let mut kept: Vec<_> = fs::read_dir(&events)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        kept.sort();
        assert_eq!(kept, ["fork.json", "other.json", "unknown.json"]);
        assert_eq!(
            fs::read_to_string(cache).unwrap(),
            format!(r#"{{"{TARGET}":{{"title":"Target"}},"{FORK}":{{}}}}"#)
        );
        assert_eq!(
            fs::read_to_string(log).unwrap(),
            format!("start\nloading {FORK}\n")
        );
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn optional_monitor_cleanup_sweeps_orphans_and_keeps_other_profiles_and_accounting() {
        use serde_json::{json, Value};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        let profile = home.join(".cc-switch/agy/work/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        write_conversations(&profile, &[FORK]);
        let data = app.join("sidecar_data/usage-monitor/panel/data");
        fs::create_dir_all(&data).unwrap();
        let cache = data.join("trajectory_usage_cache.json");
        let session = json!({"title":"original title","diskMtimeMs":1,"appSource":"cli",
            "steps":[{"modelKey":"M", "cacheReadTokens":45, "inputTokens":7,"turnPrompt":"original prompt"}]});
        let original = json!({TARGET:session, FORK:session, NESTED:session});
        fs::write(&cache, serde_json::to_vec(&original).unwrap()).unwrap();
        let quota = data.join("cli-status-snapshot.json");
        fs::write(&quota, b"unchanged quota snapshot").unwrap();

        clean_with_options(
            &cli,
            CLI_INDEX,
            &[TARGET],
            CleanOptions {
                usage_monitor: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&cache).unwrap()).unwrap(),
            original
        );

        // An unreadable store postpones the sweep; refresh replays the same receipt
        fs::write(
            profile.join("conversation_summaries.db"),
            b"unreadable database",
        )
        .unwrap();
        assert!(!replay_extras(home, &cli, false).unwrap().is_empty());
        assert!(!receipts(&cli).unwrap().is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&cache).unwrap()).unwrap(),
            original
        );
        fs::remove_file(profile.join("conversation_summaries.db")).unwrap();
        let busy = super::replay_extras(home, &cli, false, || Ok(true), || Ok(false)).unwrap();
        assert!(busy.usage_monitor_cleanup_pending && busy.warnings.is_empty());
        assert!(!cli
            .join("conversations")
            .join(format!("{TARGET}.db"))
            .exists());
        assert!(!receipts(&cli).unwrap().is_empty());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&cache).unwrap()).unwrap(),
            original
        );
        let warnings = replay_extras(home, &cli, false).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert!(receipts(&cli).unwrap().is_empty());
        let after: Value = serde_json::from_slice(&fs::read(&cache).unwrap()).unwrap();
        assert_eq!(after[FORK], session);
        for id in [TARGET, NESTED] {
            assert_ne!(after[id]["title"], session["title"]);
            assert_eq!(
                after[id]["steps"][0],
                json!({"modelKey":"M","cacheReadTokens":45,"inputTokens":7})
            );
        }
        assert_eq!(fs::read(quota).unwrap(), b"unchanged quota snapshot");
    }

    #[test]
    fn monitor_can_flush_new_usage_after_deletion_before_refresh() {
        use serde_json::{json, Value};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        clean_with_options(
            &cli,
            CLI_INDEX,
            &[TARGET],
            CleanOptions {
                usage_monitor: true,
                ..Default::default()
            },
        )
        .unwrap();

        // The standalone writer has not created the cache file yet
        let busy = super::replay_extras(home, &cli, false, || Ok(true), || Ok(false)).unwrap();
        assert!(busy.usage_monitor_cleanup_pending && busy.warnings.is_empty());
        assert_eq!(receipts(&cli).unwrap().len(), 1);
        let reopened = recover_store_with(home, &cli, false, || {
            Ok(Running {
                clients: vec![(Client::AppOrCli, 42, "agy".to_owned())],
                ..Running::default()
            })
        })
        .unwrap();
        assert!(reopened.usage_monitor_cleanup_pending && reopened.warnings.is_empty());

        let data = cli.join("sidecar_data/usage-monitor/panel/data");
        fs::create_dir_all(&data).unwrap();
        let cache = data.join("trajectory_usage_cache.json");
        let step = json!({"modelKey":"M", "inputTokens":70, "outputTokens":12, "cost":0.05});
        let mut original = json!({TARGET:{"title":"private title","steps":[step]}});
        original[TARGET]["appSource"] = json!("ide");
        original[TARGET]["steps"][0]["turnPrompt"] = json!("private prompt");
        fs::write(&cache, serde_json::to_vec(&original).unwrap()).unwrap();
        let failed = super::replay_extras(
            home,
            &cli,
            false,
            || Err("process check failed".into()),
            || Ok(false),
        )
        .unwrap();
        assert!(!failed.usage_monitor_cleanup_pending && !failed.warnings.is_empty());
        assert_eq!(receipts(&cli).unwrap().len(), 1);
        let done = super::replay_extras(home, &cli, false, || Ok(false), || Ok(false)).unwrap();
        assert!(!done.usage_monitor_cleanup_pending && done.warnings.is_empty());
        assert!(receipts(&cli).unwrap().is_empty());
        let after: Value = serde_json::from_slice(&fs::read(cache).unwrap()).unwrap();
        assert_ne!(after[TARGET]["title"], original[TARGET]["title"]);
        assert_eq!(after[TARGET]["steps"][0], step);
    }

    #[test]
    fn recovery_plans_accept_only_known_sidecar_files() {
        let planned = |path: &str, replace| {
            PlannedFile {
                path: PathBuf::from(path),
                replace,
            }
            .validate()
        };
        assert!(planned("sidecar_data/swarm/board/events/1.json", false));
        assert!(planned(
            "sidecar_data/a/b/data/trajectory_usage_cache.json",
            true
        ));
        assert!(planned("sidecar_data/a/b/logs/sidecar.log", true));
        assert!(!planned("sidecar_data/a/b/events/1.json", true));
        assert!(!planned("sidecar_data/a/b/logs/sidecar.log", false));
        assert!(!planned("sidecar_data/a/../events/1.json", false));
        assert!(!planned("sidecar_data/a/b/data/settings.json", true));
    }

    #[test]
    fn sync_marker_alone_is_a_notice_while_clients_are_open() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join(".gemini/antigravity");
        fs::create_dir_all(&root).unwrap();
        let running = || {
            Ok(Running {
                clients: vec![(Client::AppOrCli, 42, "agy".to_owned())],
                ..Running::default()
            })
        };
        assert!(
            !recover_store_with(home, &root, false, running)
                .unwrap()
                .cc_switch_verification_pending
        );
        fs::write(root.join(SYNC_PENDING), []).unwrap();
        let deferred = recover_store_with(home, &root, false, running).unwrap();
        assert!(deferred.cc_switch_verification_pending && deferred.warnings.is_empty());
        assert!(root.join(SYNC_PENDING).is_file());
        fs::write(root.join(format!("{RECEIPT_PREFIX}123456789012")), []).unwrap();
        assert!(recover_store_with(home, &root, false, running).is_err());
    }

    #[test]
    fn cc_switch_does_not_block_cleanup() {
        let running = |cc_switch| {
            Running {
                cc_switch,
                ..Running::default()
            }
            .require_closed()
        };
        assert!(running(true).is_ok_and(|running| running.cc_switch));
        assert!(running(false).is_ok_and(|running| !running.cc_switch));
        let error = Running {
            clients: vec![
                (Client::AppOrCli, 42, "agy".to_owned()),
                (Client::Ide, 57, "language_server".to_owned()),
            ],
            cc_switch: true,
            ..Running::default()
        }
        .require_closed()
        .err()
        .unwrap()
        .to_string();
        assert!(
            error.contains("agy (PID 42)")
                && error.contains("Antigravity IDE language_server (PID 57)")
        );
        assert!(!error.contains("CC Switch"));
    }

    #[test]
    fn names_the_client_that_blocks_cleanup() {
        let app = "/Applications/Antigravity.app/Contents";
        let ide = "/Applications/Antigravity IDE.app/Contents";
        let cli = "/opt/homebrew/Caskroom/antigravity-cli/1.5.12/antigravity";
        for (name, path, expected) in [
            (
                "Antigravity",
                format!("{app}/MacOS/Antigravity"),
                Some(Client::AppOrCli),
            ),
            ("antigravity", cli.to_owned(), Some(Client::AppOrCli)),
            ("agy.exe", String::new(), Some(Client::AppOrCli)),
            (
                "language_server",
                format!("{app}/Resources/bin/language_server"),
                Some(Client::AppOrCli),
            ),
            (
                "language_server",
                format!("{ide}/Resources/bin/language_server"),
                Some(Client::Ide),
            ),
            (
                "Antigravity IDE",
                format!("{ide}/MacOS/Antigravity IDE"),
                Some(Client::Ide),
            ),
            (
                "Antigravity",
                format!("{ide}/MacOS/Antigravity"),
                Some(Client::Ide),
            ),
            (
                "language_server",
                "/usr/local/bin/language_server".to_owned(),
                None,
            ),
            ("Code Helper", String::new(), None),
        ] {
            assert_eq!(client(name, &path), expected, "{name} at {path}");
        }
    }

    #[test]
    fn archive_rejects_an_unknown_summary_field_for_the_selected_id() {
        let mut bytes = summary_entry(TARGET, false);
        bytes[0] = 26;
        assert!(session_index_subset(&bytes, &BTreeSet::from([TARGET.to_owned()]), true).is_err());
        assert!(
            session_index_subset(&bytes, &BTreeSet::from([FORK.to_owned()]), true)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn lists_and_cleans_a_record_that_only_the_summary_index_holds() {
        use super::super::antigravity_scan::scan;
        use super::super::antigravity_store::CLI;

        let home = tempfile::tempdir().unwrap();
        for (provider, relative, index, timestamp) in [
            (CLI, ".gemini/antigravity-cli", CLI_INDEX, false),
            (DESKTOP, ".gemini/antigravity", DESKTOP_INDEX, true),
        ] {
            let root = home.path().join(relative);
            fs::create_dir_all(&root).unwrap();
            let entries = [
                summary_entry(TARGET, timestamp),
                summary_entry(FORK, timestamp),
            ]
            .concat();
            let subset =
                session_index_subset(&entries, &BTreeSet::from([TARGET.to_owned()]), timestamp)
                    .unwrap();
            assert_eq!(subset, summary_entry(TARGET, timestamp));
            fs::write(root.join(index), summary_entry(TARGET, timestamp)).unwrap();
            let rows = scan(home.path(), provider).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].session_id == TARGET && rows[0].index_only);

            clean(&root, index, &[TARGET]).unwrap();
            assert!(scan(home.path(), provider).unwrap().is_empty());
            fs::write(root.join(index), [10, 255]).unwrap();
            assert!(scan(home.path(), provider).unwrap().is_empty());
        }
    }

    #[test]
    fn magpie_cleanup_rechecks_preview_and_keeps_real_sessions() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("magpie-custom/antigravity-cli");
        let conversations = root.join("conversations");
        fs::create_dir_all(&conversations).unwrap();
        let summary = Connection::open(root.join(INDEX_DB)).unwrap();
        summary.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY, workspace_uris TEXT, step_count INTEGER DEFAULT 0,
                last_user_input_step_index INTEGER DEFAULT -1, title TEXT DEFAULT '',
                preview TEXT DEFAULT '', nesting_depth INTEGER DEFAULT 0, parent_conversation_id TEXT DEFAULT ''
            );",
        ).unwrap();
        let workspace = |name: &str| {
            let path = std::env::temp_dir().join(name);
            let url = tauri::Url::from_file_path(path).unwrap();
            serde_json::to_string(&[url.as_str()]).unwrap()
        };
        let probe = workspace("magpie-agy-models-Ab12Cd");
        let history = "00000000-0000-4000-8000-000000000004";
        for (id, uris) in [
            (TARGET, probe.clone()),
            (FORK, probe.clone()),
            (NESTED, workspace("my-magpie-agy-models-Ab12Cd")),
            (history, probe),
        ] {
            summary.execute(
                "INSERT INTO conversation_summaries (conversation_id,workspace_uris) VALUES (?1,?2)",
                [id, &uris],
            ).unwrap();
        }
        fs::write(
            root.join(HISTORY),
            format!("{{\"conversationId\":\"{history}\"}}\n"),
        )
        .unwrap();
        fs::write(
            root.join(CLI_INDEX),
            [summary_entry(TARGET, false), summary_entry(FORK, false)].concat(),
        )
        .unwrap();
        let empty = conversations.join(format!("{TARGET}.db"));
        let real = conversations.join(format!("{FORK}.db"));
        for path in [&empty, &real] {
            Connection::open(path)
                .unwrap()
                .execute("CREATE TABLE steps (id INTEGER)", [])
                .unwrap();
        }
        Connection::open(&real)
            .unwrap()
            .execute("INSERT INTO steps VALUES (1)", [])
            .unwrap();
        let preview = magpie_probes::preview(root.clone()).unwrap();
        assert_eq!(preview.ids, [TARGET]);

        let writer = fs::OpenOptions::new().append(true).open(&empty).unwrap();
        let attempt = |write_during_staging| {
            let checks = Cell::new(0);
            super::clean(
                &root,
                CLI_INDEX,
                ConfirmedTargets {
                    rows: &[TARGET],
                    explicit: &[TARGET],
                    index_only: &BTreeSet::new(),
                    approved: &BTreeSet::new(),
                    declined: &BTreeSet::new(),
                    protected_roots: None,
                },
                CleanOptions::default(),
                Scope::MagpieProbes,
                || {
                    checks.set(checks.get() + 1);
                    if write_during_staging && checks.get() == 3 {
                        (&writer).write_all(b"late data")?;
                    }
                    Ok(())
                },
            )
        };
        let update = |steps: u8| {
            summary
                .execute(
                    "UPDATE conversation_summaries SET step_count = ?1 WHERE conversation_id = ?2",
                    rusqlite::params![steps, TARGET],
                )
                .unwrap();
        };
        update(1);
        assert!(attempt(false).is_err() && empty.exists());
        update(0);
        let history_path = root.join(HISTORY);
        let original_history = fs::read(&history_path).unwrap();
        let escaped_target = TARGET.replacen('0', r"\u0030", 1);
        fs::write(
            &history_path,
            format!("{{\"conversationId\":\"{escaped_target}\"}}\n"),
        )
        .unwrap();
        assert!(attempt(false).is_err() && empty.exists());
        fs::write(&history_path, original_history).unwrap();

        let original_db = fs::read(&empty).unwrap();
        assert!(attempt(true)
            .unwrap_err()
            .to_string()
            .contains("Magpie probe changed"));
        assert_eq!(
            fs::read(&empty).unwrap(),
            [original_db.as_slice(), b"late data"].concat()
        );
        fs::write(&empty, original_db).unwrap();
        attempt(false).unwrap();

        assert!(!empty.exists() && real.exists());
        assert_eq!(store_index_ids(&root, CLI, None).unwrap().len(), 3);
        assert_eq!(
            indexed_ids(&fs::read(root.join(CLI_INDEX)).unwrap(), false, false).unwrap(),
            [FORK]
        );
        assert!(magpie_probes::preview(root).unwrap().ids.is_empty());
    }

    #[test]
    fn preexisting_torn_history_for_deleted_session_is_dropped_and_replay_finishes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        let history_path = cli.join(HISTORY);
        let torn_target = format!(
            "{{\"conversationId\":\"{TARGET}\",\"display\":\"ab{{\"conversationId\":\"{FORK}\",\"display\":\"merged\"}}\n"
        );
        let kept = history(&[]);
        fs::write(&history_path, format!("{torn_target}{kept}")).unwrap();

        clean(&cli, CLI_INDEX, &[TARGET]).unwrap();

        assert_eq!(fs::read_to_string(&history_path).unwrap(), kept);
        assert!(replay_extras(home, &cli, false).unwrap().is_empty());
        assert!(receipts(&cli).unwrap().is_empty());
    }

    #[test]
    fn torn_history_mentioning_a_removed_session_keeps_the_other_owners_prompt() {
        let line = format!(r#"{{"conversationId":"{FORK}","display":"Review {TARGET}"#);
        let ids = BTreeSet::from([TARGET.to_owned()]);
        assert!(filtered_history(line.as_bytes(), &ids).unwrap().is_none());
    }

    #[test]
    fn torn_history_for_another_owner_mentioning_deleted_session_does_not_block_replay() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        let history_path = cli.join(HISTORY);
        let other_torn = format!(
            r#"{{"metadata":{{"conversationId":"{TARGET}"}},"conversationId":"{FORK}","display":"Review {TARGET}"#
        );
        fs::write(&history_path, format!("{}{other_torn}", history(&[TARGET]))).unwrap();

        clean(&cli, CLI_INDEX, &[TARGET]).unwrap();

        assert_eq!(
            fs::read_to_string(&history_path).unwrap(),
            format!("{}{other_torn}", history(&[]))
        );
        let warnings = replay_extras(home, &cli, false).unwrap();
        assert!(!warnings.iter().any(|warning| warning.contains(HISTORY)));
        assert!(receipts(&cli).unwrap().is_empty());
    }

    #[test]
    fn torn_history_with_complete_nonleading_owner_is_removed() {
        let line = format!(r#"{{"display":"x","conversationId":"{TARGET}""#);
        let ids = BTreeSet::from([TARGET.to_owned()]);
        assert_eq!(
            filtered_history(line.as_bytes(), &ids).unwrap(),
            Some(Vec::new())
        );
    }

    #[test]
    fn unowned_torn_history_is_preserved_and_replay_resumes_after_repair() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        write_conversations(&cli, &[TARGET]);
        let path = cli.join(HISTORY);
        let torn = format!(r#"{{"display":"Review {TARGET}","#);
        fs::write(&path, history(&[TARGET]) + &torn).unwrap();
        clean(&cli, CLI_INDEX, &[TARGET]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), history(&[]) + &torn);
        assert!(replay_extras(home, &cli, false)
            .unwrap()
            .iter()
            .any(|warning| warning.contains(HISTORY)));
        assert_eq!(receipts(&cli).unwrap().len(), 1);

        let repaired = format!("{torn}\"conversationId\":\"{FORK}\"}}\n");
        let expected = history(&[]) + &repaired;
        fs::write(&path, &expected).unwrap();
        assert!(replay_extras(home, &cli, false).unwrap().is_empty());
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        assert!(receipts(&cli).unwrap().is_empty());
    }

    #[test]
    fn zip_backs_up_the_same_mixed_case_history_that_cleanup_removes() {
        use std::io::{Read, Seek};
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        let id = "abcdef12-abcd-4abc-8abc-abcdef123456";
        let conversations = cli.join("conversations");
        fs::create_dir_all(&conversations).unwrap();
        fs::write(conversations.join(format!("{id}.pb")), b"session").unwrap();
        let row = format!(
            "{{\"conversationId\":\"{}\",\"display\":\"prompt\"}}\n",
            id.to_ascii_uppercase()
        );
        let other = history(&[FORK]);
        fs::write(cli.join(HISTORY), other.clone() + &row).unwrap();
        let mut file = tempfile::tempfile().unwrap();
        super::super::session_archive::write_archive(
            home,
            CLI,
            &conversations.join(format!("{id}.db")),
            home,
            &mut file,
        )
        .unwrap();
        file.rewind().unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        let mut saved = String::new();
        zip.by_name("antigravity-cli/history.jsonl")
            .unwrap()
            .read_to_string(&mut saved)
            .unwrap();
        assert_eq!(saved, row);
        clean(&cli, CLI_INDEX, &[id]).unwrap();
        assert_eq!(fs::read_to_string(cli.join(HISTORY)).unwrap(), other);
    }

    #[test]
    fn restore_puts_back_session_files_even_when_a_cache_conflicts() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        write_conversations(root, &[TARGET]);
        let db = root.join(format!("conversations/{TARGET}.db"));
        let recents = root.join(RECENTS);
        fs::create_dir_all(recents.parent().unwrap()).unwrap();
        let original = format!(r#"{{"/work":"{TARGET}"}}"#).into_bytes();
        let filtered = b"{}".to_vec();
        fs::write(&recents, &original).unwrap();

        let replacements = vec![Replacement {
            path: recents.clone(),
            original,
            filtered,
        }];
        let stage = Stage::prepare(root, vec![db.clone()], &replacements, false).unwrap();
        stage.apply(root, &replacements).unwrap();
        assert!(!db.exists());

        // Client rewrites cache before recovery
        fs::write(&recents, format!(r#"{{"/work":"{FORK}"}}"#)).unwrap();
        let error = stage.restore(root).unwrap_err().to_string();
        assert!(error.contains("Newer data exists"));
        assert!(db.is_file());
    }

    #[test]
    fn recovery_restores_unrelated_files_when_a_parent_is_missing_and_retries() {
        let temp = store();
        let root = temp.path();
        let db = root.join(format!("conversations/{TARGET}.db"));
        let recents = root.join(RECENTS);
        let original = fs::read(&recents).unwrap();
        let replacements = [Replacement {
            path: recents.clone(),
            original: original.clone(),
            filtered: b"{}".to_vec(),
        }];
        let database_files = conversation_db_artifacts(TARGET).map(|path| root.join(path));
        let stage = Stage::prepare(root, database_files.into(), &replacements, false).unwrap();
        stage.apply(root, &replacements).unwrap();
        rename_exclusive(&root.join("cache"), &root.join("old-cache")).unwrap();

        assert!(recover_locked(root, None).is_err());
        assert!(db.is_file());
        assert_eq!(fs::read(stage.saved_file(4)).unwrap(), original);
        fs::create_dir(root.join("cache")).unwrap();
        recover_locked(root, None).unwrap();
        assert_eq!(fs::read(recents).unwrap(), original);
        assert_eq!(
            fs::read(root.join("old-cache/last_conversations.json")).unwrap(),
            b"{}"
        );
    }

    #[test]
    fn recovery_keeps_database_and_wal_together_when_a_live_file_conflicts() {
        for conflict in [0, 1] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal, other]) = staged_database_with_unrelated_session(root);
            let paths = [&db, &wal];
            fs::write(paths[conflict], b"newer").unwrap();

            assert!(recover_locked(root, None)
                .unwrap_err()
                .to_string()
                .contains("Newer data exists"));
            assert!(other.is_file());
            assert!(!paths[1 - conflict].exists());
            assert_eq!(fs::read(paths[conflict]).unwrap(), b"newer");
            for slot in [0, 1] {
                assert_eq!(fs::read(stage.saved_file(slot)).unwrap(), b"original");
            }
            rename_exclusive(paths[conflict], &root.join("newer")).unwrap();
            recover_locked(root, None).unwrap();
            for path in paths {
                assert_eq!(fs::read(path).unwrap(), b"original");
            }
        }
    }

    #[test]
    fn purge_and_receipt_replay_can_finish_with_a_damaged_summary_database() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join(".gemini/antigravity");
        fs::create_dir_all(root.join(format!("{PURGE_PREFIX}abcdef"))).unwrap();
        fs::write(root.join(INDEX_DB), b"not a SQLite database").unwrap();
        let cache = home.join(APP_DATA).join("Cache");
        fs::create_dir_all(&cache).unwrap();
        let receipt = Receipt {
            local_done: true,
            options: CleanOptions {
                app_cache: true,
                ..Default::default()
            },
            ..receipt_fixture(BTreeSet::new())
        };
        let receipt_path = root.join(format!("{RECEIPT_PREFIX}abcdef"));
        serde_json::to_writer(File::create(&receipt_path).unwrap(), &receipt).unwrap();

        let status = recover_store_with(home, &root, false, || Ok(Running::default())).unwrap();
        assert_eq!(status.warnings.len(), 1);
        assert!(!cache.exists() && !receipt_path.exists());
        assert!(recovery_dirs(&root).unwrap().is_empty());
        assert_eq!(
            fs::read(root.join(INDEX_DB)).unwrap(),
            b"not a SQLite database"
        );
    }

    #[test]
    fn history_filter_keeps_valid_json_with_duplicate_owner_fields() {
        let ambiguous = format!(
            "{{\"conversationId\":\"{FORK}\",\"conversationId\":\"{TARGET}\",\"display\":\"keep\"}}\n"
        );
        let input = history(&[TARGET]) + &ambiguous;
        assert_eq!(
            filtered_history(input.as_bytes(), &BTreeSet::from([TARGET.to_owned()]))
                .unwrap()
                .unwrap(),
            (history(&[]) + &ambiguous).as_bytes()
        );
    }

    #[test]
    fn recovery_restages_wal_when_database_restore_fails_mid_group() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal, other]) = staged_database_with_unrelated_session(root);

        let error = stage
            .restore_with(root, |i| {
                if i == 0 {
                    // Simulate a live database appearing after its WAL sibling was restored
                    fs::write(&db, b"newer")?;
                }
                Ok(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("Newer data exists"));
        assert!(other.is_file());
        assert!(!wal.exists());
        assert_eq!(fs::read(&db).unwrap(), b"newer");
        for slot in [0, 1] {
            assert_eq!(fs::read(stage.saved_file(slot)).unwrap(), b"original");
        }
        rename_exclusive(&db, &root.join("newer")).unwrap();
        recover_locked(root, None).unwrap();
        for path in [&db, &wal] {
            assert_eq!(fs::read(path).unwrap(), b"original");
        }
    }

    fn staged_database_with_unrelated_session(root: &Path) -> (Stage, [PathBuf; 3]) {
        let [db, wal, ..] = conversation_db_artifacts(TARGET).map(|path| root.join(path));
        let other = root.join(format!("conversations/{FORK}.db"));
        staged_fixture_files(root, [db, wal, other])
    }

    fn sqlite_wal_fixture(root: &Path) -> [PathBuf; 2] {
        fs::create_dir(root.join("conversations")).unwrap();
        let [db, wal, ..] = conversation_db_artifacts(TARGET).map(|path| root.join(path));
        let source = root.join("source.db");
        let conn = Connection::open(&source).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA wal_autocheckpoint=0;
             CREATE TABLE messages(text TEXT);
             PRAGMA wal_checkpoint(TRUNCATE);
             INSERT INTO messages VALUES ('committed in WAL');",
        )
        .unwrap();
        fs::copy(&source, &db).unwrap();
        let main_only = root.join("main-only.db");
        fs::copy(&source, &main_only).unwrap();
        assert_eq!(sqlite_message_count(&main_only), 0);
        fs::copy(root.join("source.db-wal"), &wal).unwrap();
        [db, wal]
    }

    fn sqlite_message_count(path: &Path) -> i64 {
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
            .unwrap()
    }

    fn staged_sqlite_wal(root: &Path) -> (Stage, [PathBuf; 2]) {
        let paths = sqlite_wal_fixture(root);
        (stage_files(root, &paths), paths)
    }

    fn stage_files(root: &Path, paths: &[PathBuf]) -> Stage {
        let stage = Stage::prepare(root, paths.to_vec(), &[], false).unwrap();
        stage.apply(root, &[]).unwrap();
        stage
    }

    fn publish_staged_database_file(stage: &Stage, root: &Path, i: usize, no_link: bool) {
        if no_link {
            stage
                .keep_database_backup_with_link(i, &stage.saved_file(i), |_, _| {
                    Err(io::ErrorKind::Unsupported.into())
                })
                .unwrap();
            assert!(!stage.dir.join(format!("restore-link-{i}")).exists());
        } else {
            stage.keep_database_backup(i, &stage.saved_file(i)).unwrap();
        }
        stage.restore_file(root, i, &stage.plan.files[i]).unwrap();
    }

    #[test]
    fn recovery_retries_a_wal_removed_before_main_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal]) = staged_sqlite_wal(root);
        let mut removed = false;
        stage
            .restore_with(root, |i| {
                if i == 0 && !removed {
                    assert!(!db.exists());
                    fs::remove_file(&wal)?;
                    removed = true;
                }
                Ok(())
            })
            .unwrap();
        assert!(removed);
        recover_locked(root, None).unwrap();
        assert!(!stage.dir.exists());
        assert_eq!(sqlite_message_count(&db), 1);
    }

    #[test]
    fn recovery_preserves_a_wal_replaced_before_main_publication() {
        for competing_db in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal]) = staged_sqlite_wal(root);
            let original = fs::read(stage.saved_file(1)).unwrap();
            stage
                .restore_with(root, |i| {
                    if i == 0 {
                        let replacement = root.join("replacement");
                        fs::write(&replacement, b"new WAL")?;
                        fs::rename(&replacement, &wal)?;
                        if competing_db {
                            fs::write(&db, b"new database")?;
                        }
                    }
                    Ok(())
                })
                .unwrap_err();
            assert_eq!(fs::read(&wal).unwrap(), b"new WAL");
            assert_eq!(fs::read(stage.saved_file(1)).unwrap(), original);
            assert!(recover_locked(root, None).is_err());
            if competing_db {
                assert_eq!(fs::read(&db).unwrap(), b"new database");
                rename_exclusive(&db, &root.join("new-db")).unwrap();
            } else {
                assert!(!db.exists());
            }
            rename_exclusive(&wal, &root.join("new-wal")).unwrap();
            recover_locked(root, None).unwrap();
            assert_eq!(sqlite_message_count(&db), 1);
        }
    }

    #[test]
    fn recovery_resumes_database_publication_after_main_rename() {
        for (missing_wal, no_link) in [(false, false), (true, false), (false, true), (true, true)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal]) = staged_sqlite_wal(root);
            publish_staged_database_file(&stage, root, 1, no_link);
            stage.require_restored_wal(root, 1).unwrap();
            if missing_wal {
                fs::remove_file(&wal).unwrap();
            }
            publish_staged_database_file(&stage, root, 0, no_link);

            recover_locked(root, None).unwrap();
            assert!(!stage.dir.exists());
            assert_eq!(sqlite_message_count(&db), 1);
        }
    }

    #[test]
    fn recovery_preserves_main_changed_before_finalization() {
        for (replace, identical) in [(false, false), (true, false), (true, true)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal]) = staged_sqlite_wal(root);
            let original_db = fs::read(stage.saved_file(0)).unwrap();
            let original_wal = fs::read(stage.saved_file(1)).unwrap();
            publish_staged_database_file(&stage, root, 1, false);
            publish_staged_database_file(&stage, root, 0, false);
            if identical && !stage.dir.join("restore-link-0").exists() {
                continue;
            }
            let competing = if identical {
                original_db.as_slice()
            } else {
                b"new database"
            };
            if replace {
                let replacement = root.join("replacement");
                fs::write(&replacement, competing).unwrap();
                fs::rename(&replacement, &db).unwrap();
            } else {
                fs::write(&db, competing).unwrap();
            }

            assert!(recover_locked(root, None).is_err());
            assert_eq!(fs::read(&db).unwrap(), competing);
            assert_eq!(fs::read(&wal).unwrap(), original_wal);
            assert_eq!(
                fs::read(stage.dir.join("restore-main-0")).unwrap(),
                original_db
            );
            rename_exclusive(&db, &root.join("new-db")).unwrap();
            recover_locked(root, None).unwrap();
            assert_eq!(sqlite_message_count(&db), 1);
        }
    }

    #[test]
    fn recovery_replays_an_interrupted_wal_without_hard_links() {
        for captured in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal]) = staged_sqlite_wal(root);
            publish_staged_database_file(&stage, root, 1, true);
            if captured {
                rename_exclusive(&wal, &stage.dir.join("restaging-1")).unwrap();
            }

            recover_locked(root, None).unwrap();
            assert!(!stage.dir.exists());
            assert_eq!(sqlite_message_count(&db), 1);
        }
    }

    #[test]
    fn recovery_preserves_conflicting_data_without_hard_links() {
        for changed_wal in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal]) = staged_sqlite_wal(root);
            let original = fs::read(stage.saved_file(1)).unwrap();
            publish_staged_database_file(&stage, root, 1, true);
            if changed_wal {
                fs::write(&wal, b"new WAL").unwrap();
            } else {
                fs::write(&db, b"new database").unwrap();
            }

            assert!(recover_locked(root, None).is_err());
            assert_eq!(
                fs::read(stage.dir.join("restore-copy-1")).unwrap(),
                original
            );
            if changed_wal {
                assert!(!db.exists());
                assert_eq!(fs::read(&wal).unwrap(), b"new WAL");
                rename_exclusive(&wal, &root.join("new-wal")).unwrap();
            } else {
                assert_eq!(fs::read(&db).unwrap(), b"new database");
                assert_eq!(fs::read(&wal).unwrap(), original);
                rename_exclusive(&db, &root.join("new-db")).unwrap();
            }
            recover_locked(root, None).unwrap();
            assert_eq!(sqlite_message_count(&db), 1);
        }
    }

    #[test]
    fn recovery_preserves_competing_wals_after_capture_without_hard_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal]) = staged_sqlite_wal(root);
        let original = fs::read(stage.saved_file(1)).unwrap();
        publish_staged_database_file(&stage, root, 1, true);
        let capture = stage.dir.join("restaging-1");
        let result = stage.restage_database_file(root, 1, |live, capture| {
            fs::write(live, b"changed WAL")?;
            rename_exclusive(live, capture)?;
            Err(io::Error::other("Interrupted after capture"))
        });
        assert!(result.is_err());
        fs::write(&wal, b"competing WAL").unwrap();

        assert!(recover_locked(root, None).is_err());
        assert_eq!(fs::read(&wal).unwrap(), b"competing WAL");
        assert_eq!(fs::read(&capture).unwrap(), b"changed WAL");
        assert_eq!(
            fs::read(stage.dir.join("restore-copy-1")).unwrap(),
            original
        );
        rename_exclusive(&wal, &root.join("competing-wal")).unwrap();
        assert!(recover_locked(root, None).is_err());
        assert_eq!(fs::read(&wal).unwrap(), b"changed WAL");
        rename_exclusive(&wal, &root.join("changed-wal")).unwrap();
        recover_locked(root, None).unwrap();
        assert_eq!(sqlite_message_count(&db), 1);
    }

    #[test]
    fn recovery_preserves_a_wal_left_live_by_partial_apply() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let [db, wal] = sqlite_wal_fixture(root);
        let stage = Stage::prepare(root, vec![db.clone(), wal], &[], false).unwrap();
        rename_exclusive(&db, &stage.saved_file(0)).unwrap();

        recover_locked(root, None).unwrap();
        assert!(!stage.dir.exists());
        assert_eq!(sqlite_message_count(&db), 1);
    }

    fn staged_database(root: &Path) -> (Stage, [PathBuf; 3]) {
        let [db, wal, shm, _] = conversation_db_artifacts(TARGET).map(|path| root.join(path));
        staged_fixture_files(root, [db, wal, shm])
    }

    fn staged_fixture_files(root: &Path, paths: [PathBuf; 3]) -> (Stage, [PathBuf; 3]) {
        fs::create_dir(root.join("conversations")).unwrap();
        for path in &paths {
            fs::write(path, b"original").unwrap();
        }
        (stage_files(root, &paths), paths)
    }

    #[test]
    fn recovery_leaves_replaced_wal_and_shm_live() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal, shm]) = staged_database(root);

        let error = stage
            .restore_with(root, |i| {
                if i == 0 {
                    fs::write(&db, b"newer database")?;
                    for (path, bytes) in [(&wal, b"newer WAL".as_slice()), (&shm, b"original")] {
                        let replacement = root.join("replacement");
                        fs::write(&replacement, bytes)?;
                        fs::rename(replacement, path)?;
                    }
                }
                Ok(())
            })
            .unwrap_err();
        assert!(error.to_string().contains("Newer data exists"));
        assert_eq!(fs::read(&db).unwrap(), b"newer database");
        assert_eq!(fs::read(&wal).unwrap(), b"newer WAL");
        assert_eq!(fs::read(&shm).unwrap(), b"original");
        assert!(!same_file::is_same_file(stage.saved_file(2), &shm).unwrap());
        for i in 0..3 {
            assert_eq!(fs::read(stage.saved_file(i)).unwrap(), b"original");
        }
        assert!(recover_locked(root, None).is_err());
        for (name, path) in [("new-db", &db), ("new-wal", &wal), ("new-shm", &shm)] {
            rename_exclusive(path, &root.join(name)).unwrap();
        }
        recover_locked(root, None).unwrap();
        for path in [&db, &wal, &shm] {
            assert_eq!(fs::read(path).unwrap(), b"original");
        }
        assert!(recovery_dirs(root).unwrap().is_empty());
    }

    #[test]
    fn recovery_restages_a_wal_published_before_interruption() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal, shm]) = staged_database(root);
        publish_staged_database_file(&stage, root, 1, false);
        assert!(!stage.saved_file(1).exists());
        fs::write(&db, b"newer database").unwrap();

        assert!(recover_locked(root, None).is_err());
        assert_eq!(fs::read(&db).unwrap(), b"newer database");
        assert!(!wal.exists() && !shm.exists());
        assert_eq!(fs::read(stage.saved_file(1)).unwrap(), b"original");
        rename_exclusive(&db, &root.join("new-db")).unwrap();
        recover_locked(root, None).unwrap();
        for path in [&db, &wal, &shm] {
            assert_eq!(fs::read(path).unwrap(), b"original");
        }
    }

    #[test]
    fn recovery_leaves_a_wal_overwritten_in_place_live() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal, shm]) = staged_database(root);

        stage
            .restore_with(root, |i| {
                if i == 0 {
                    fs::write(&db, b"newer database")?;
                    fs::write(&wal, b"new data")?;
                    assert!(same_file::is_same_file(
                        stage.dir.join("restore-link-1"),
                        &wal
                    )?);
                }
                Ok(())
            })
            .unwrap_err();
        assert_eq!(fs::read(&wal).unwrap(), b"new data");
        assert_eq!(fs::read(stage.saved_file(1)).unwrap(), b"original");
        assert!(!same_file::is_same_file(stage.saved_file(1), &wal).unwrap());
        assert!(!shm.exists());
        assert!(recover_locked(root, None).is_err());
        assert_eq!(fs::read(&wal).unwrap(), b"new data");
        rename_exclusive(&db, &root.join("new-db")).unwrap();
        rename_exclusive(&wal, &root.join("new-wal")).unwrap();
        recover_locked(root, None).unwrap();
        for path in [&db, &wal, &shm] {
            assert_eq!(fs::read(path).unwrap(), b"original");
        }
    }

    #[test]
    fn recovery_leaves_a_wal_of_unknown_identity_live() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let (stage, [db, wal, _]) = staged_database(root);
        stage.keep_database_backup(1, &stage.saved_file(1)).unwrap();
        fs::remove_file(stage.dir.join("restore-link-1")).unwrap();
        stage.restore_file(root, 1, &stage.plan.files[1]).unwrap();
        fs::write(&db, b"newer database").unwrap();

        assert!(recover_locked(root, None).is_err());
        assert_eq!(fs::read(&wal).unwrap(), b"original");
        let backup = stage.dir.join("restore-copy-1");
        assert_eq!(fs::read(&backup).unwrap(), b"original");
        assert!(!same_file::is_same_file(&backup, &wal).unwrap());
    }

    #[test]
    fn recovery_checks_the_wal_moved_after_the_identity_check() {
        for (replace, interrupted) in [(true, false), (true, true), (false, false), (false, true)] {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path();
            let (stage, [db, wal, shm]) = staged_database(root);
            publish_staged_database_file(&stage, root, 1, false);
            fs::write(&db, b"newer database").unwrap();

            let result = stage.restage_database_file(root, 1, |live, capture| {
                if replace {
                    let replacement = root.join("replacement");
                    fs::write(&replacement, b"new data")?;
                    fs::rename(replacement, live)?;
                } else {
                    fs::write(live, b"new data")?;
                }
                rename_exclusive(live, capture)?;
                if interrupted {
                    return Err(io::Error::other("Interrupted after capture"));
                }
                Ok(())
            });
            assert_eq!(result.is_err(), interrupted);
            if interrupted {
                fs::write(&wal, b"another WAL").unwrap();
                let error = recover_locked(root, None).unwrap_err();
                assert!(error.to_string().contains("Newer data is held at"));
                assert_eq!(
                    fs::read(stage.dir.join("restaging-1")).unwrap(),
                    b"new data"
                );
                assert_eq!(fs::read(&wal).unwrap(), b"another WAL");
                rename_exclusive(&wal, &root.join("another-wal")).unwrap();
                assert!(recover_locked(root, None).is_err());
            }
            assert_eq!(fs::read(&wal).unwrap(), b"new data");
            assert_eq!(fs::read(stage.saved_file(1)).unwrap(), b"original");
            rename_exclusive(&db, &root.join("new-db")).unwrap();
            rename_exclusive(&wal, &root.join("new-wal")).unwrap();
            recover_locked(root, None).unwrap();
            for path in [&db, &wal, &shm] {
                assert_eq!(fs::read(path).unwrap(), b"original");
            }
        }
    }

    #[test]
    fn nested_sessions_skip_forks_marked_only_in_session_database() {
        let fork = "abcdefab-0000-4000-8000-000000000099";
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir(root.join("conversations")).unwrap();
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT PRIMARY KEY,
                parent_conversation_id TEXT,
                nesting_depth INTEGER,
                raw_summary BLOB
             )",
        )
        .unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, '', 0, NULL), (?2, ?1, 1, NULL), (?3, ?1, 1, NULL)",
            [TARGET, fork, NESTED],
        )
        .unwrap();
        let fork_db =
            Connection::open(root.join(format!("conversations/{}.db", fork.to_ascii_uppercase())))
                .unwrap();
        fork_db
            .execute_batch("CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB)")
            .unwrap();
        fork_db
            .execute(
                "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
                [vec![120u8, 1]],
            )
            .unwrap();
        drop(fork_db);
        drop(db);

        let tree = NestedSessions::read_store(root).unwrap();
        assert_eq!(
            tree.related(&[TARGET]),
            BTreeSet::from([TARGET.to_owned(), NESTED.to_owned()])
        );
    }
}
