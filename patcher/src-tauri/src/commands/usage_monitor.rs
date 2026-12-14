//! Protect migrated session attachments and clean Usage Monitor session data

use super::antigravity_clean::{
    conversation_db_id, index_name, indexed_ids, store_read_lock, with_store_lock,
};
use super::antigravity_scan::live_ids;
use super::antigravity_store::{
    checked_file, checked_path, strict_roots, valid_id, CLI, DESKTOP, MAGPIE, T3,
};
use super::cleanup_extras::{parse_node_json, replace_file, Cleaned};
use rusqlite::{
    config::DbConfig, params, Connection, OpenFlags, OptionalExtension, TransactionBehavior,
};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PLUGIN: &str = ".gemini/config/plugins/usage-monitor";
const CACHE: &str = "trajectory_usage_cache.json";
const BACKUP: &str = "trajectory_usage_cache.json.bak";
const LEDGER: &str = "trajectory_store.sqlite";
const DEEP_STATS: &str = ".deep_stats_cache.json";
const EPOCH_KEY: &str = "ledger_epoch";
// Usage Monitor recognizes this exact title when backfilling its search index
const DELETED: &str = "[Deleted Session]";
const STEP_PROMPTS: [&str; 3] = ["turnPrompt", "turnPromptClean", "userPrompt"];
const PANEL_DATA_DIRS: [&str; 2] = [
    "sidecar_data/usage-monitor/panel/data",
    "sidecar_data/usage-monitor/data",
];

const USAGE_FIELDS: [&str; 14] = [
    "accountName",
    "createdAt",
    "createdAtMs",
    "totalDurationSec",
    "isCompactionStep",
    "modelKey",
    "modelDisplayName",
    "responseModel",
    "apiProvider",
    "inputTokens",
    "cacheReadTokens",
    "outputTokens",
    "thinkingTokens",
    "responseTokens",
];

pub(super) enum CacheCleanup {
    Complete,
    Pending,
}

pub(super) fn clean(
    home: &Path,
    cleaned: &Cleaned,
    selected_ids: &BTreeSet<String>,
    writer_running: fn() -> Result<bool>,
) -> Result<CacheCleanup> {
    clean_caches(home, Some(cleaned), selected_ids, writer_running)
}

pub(super) fn sweep(home: &Path, writer_running: fn() -> Result<bool>) -> Result<CacheCleanup> {
    clean_caches(home, None, &BTreeSet::new(), writer_running)
}

fn clean_caches(
    home: &Path,
    cleaned: Option<&Cleaned>,
    selected_ids: &BTreeSet<String>,
    writer_running: fn() -> Result<bool>,
) -> Result<CacheCleanup> {
    let mut roots = strict_roots(home, DESKTOP)?;
    roots.extend(strict_roots(home, CLI)?);
    // IDE sessions can keep a local copy alive and its panel can cache App and CLI sessions
    roots.extend([".gemini/antigravity-ide", ".gemini/antigravity-idea"].map(|p| home.join(p)));
    let mut data_dirs = vec![PathBuf::from(format!("{PLUGIN}/sidecars/panel/.data"))];
    for root in &roots {
        let relative = root.strip_prefix(home)?;
        data_dirs.extend(PANEL_DATA_DIRS.map(|data| relative.join(data)));
    }
    let mut deep_caches = Vec::new();
    let mut caches = BTreeMap::new();
    let mut errors = BTreeSet::new();
    for dir in data_dirs {
        for name in [LEDGER, CACHE, BACKUP] {
            match checked_path(home, &dir.join(name)) {
                Ok(Some(_)) => caches
                    .entry(home.join(&dir))
                    .or_insert_with(Vec::new)
                    .push(name),
                Ok(None) => {}
                Err(error) => {
                    errors.insert(error.to_string());
                }
            }
        }
    }
    for root in &roots {
        let brain = root.join("brain");
        match checked_file(home, brain.join(DEEP_STATS).strip_prefix(home)?) {
            Ok(Some(_)) => deep_caches.push(brain),
            Ok(None) => {}
            Err(error) => {
                errors.insert(error.to_string());
            }
        }
    }
    // A writer may still hold records it has never flushed to disk
    if (cleaned.is_some() || !caches.is_empty()) && writer_running()? {
        return Ok(CacheCleanup::Pending);
    }
    if caches.is_empty() && (cleaned.is_none() || deep_caches.is_empty()) {
        return cache_cleanup_result(errors, false);
    }

    let compatible = caches.values().any(|names| names.contains(&CACHE)) && reads_history(home);
    let mut sources = Sources {
        selected: selected_ids
            .iter()
            .map(|id| id.to_ascii_lowercase())
            .collect(),
        deleted: cleaned
            .into_iter()
            .flat_map(|group| &group.ids)
            .map(|id| id.to_ascii_lowercase())
            .collect(),
        external_complete: compatible,
        ..Sources::default()
    };
    let mut locks = Vec::new();
    for root in roots {
        let is_app = root == home.join(".gemini/antigravity");
        let is_cli = root.ends_with("antigravity-cli");
        if is_app || is_cli {
            sources
                .dirs
                .extend([root.join("brain"), root.join("conversations")]);
        }
        if checked_path(home, root.strip_prefix(home)?)?.is_none() {
            continue;
        }
        if (is_app || is_cli) && cleaned.is_none_or(|group| group.root != root) {
            locks.push(store_read_lock(&root)?);
        }
        sources.live.extend(live_ids(
            home,
            &root,
            if is_app { DESKTOP } else { CLI },
            None,
        )?);
        if !is_app && !is_cli {
            if let Some(path) = checked_file(&root, index_name(DESKTOP))? {
                let ids = indexed_ids(&fs::read(path)?, true, true)?;
                sources
                    .live
                    .extend(ids.into_iter().map(|id| id.to_ascii_lowercase()));
            }
        }
        if sources.external_complete && sources.read_external(&root).is_err() {
            sources.external_complete = false;
        }
        if is_app || is_cli {
            for name in ["brain", "conversations"] {
                if checked_path(&root, Path::new(name))?.is_some() {
                    sources.app |= is_app;
                    sources.cli |= is_cli;
                }
            }
        }
    }

    // Bridge stores protect shared IDs without adding their plugin data to cleanup
    for provider in [T3, MAGPIE] {
        for root in strict_roots(home, provider)? {
            locks.push(store_read_lock(&root)?);
            sources.live.extend(live_ids(home, &root, provider, None)?);
        }
    }

    let mut deep_targets = sources.deleted.clone();
    let mut checkpoint_pending = false;
    for (dir, files) in caches {
        let result = with_store_lock(&dir, |dir| {
            // Use the ledger's evidence for both JSON caches in this directory
            let mut ledger_ids = BTreeSet::new();
            for name in files {
                let result = (|| {
                    let path = checked_file(dir, name)?.ok_or("Usage Monitor cache moved")?;
                    if name == LEDGER {
                        let Some(ledger) =
                            clean_sqlite(&path, &sources, writer_running, &mut errors)?
                        else {
                            return Ok(CacheCleanup::Pending);
                        };
                        ledger_ids = ledger.ids;
                        deep_targets.extend(ledger_ids.iter().cloned());
                        checkpoint_pending |= ledger.checkpoint_pending;
                        return Ok(CacheCleanup::Complete);
                    }
                    clean_json_cache(
                        &path,
                        &sources,
                        &ledger_ids,
                        name == CACHE && compatible,
                        &mut deep_targets,
                        writer_running,
                    )
                })();
                match result {
                    Ok(CacheCleanup::Complete) => {}
                    Ok(CacheCleanup::Pending) => return Ok(CacheCleanup::Pending),
                    Err(error) => {
                        errors.insert(format!("{}: {error}", dir.join(name).display()));
                    }
                }
            }
            Ok(CacheCleanup::Complete)
        });
        match result {
            Ok(CacheCleanup::Complete) => {}
            Ok(CacheCleanup::Pending) => return cache_cleanup_result(errors, true),
            Err(error) => {
                errors.insert(format!("{}: {error}", dir.display()));
            }
        }
    }
    deep_targets.retain(|id| valid_id(id) && !sources.live.contains(id));
    if !deep_targets.is_empty() {
        for brain in deep_caches {
            let result = with_store_lock(&brain, |brain| {
                let Some(path) = checked_file(brain, DEEP_STATS)? else {
                    return Ok(CacheCleanup::Complete);
                };
                clean_deep_titles(&path, &deep_targets, &sources.selected, writer_running)
            });
            match result {
                Ok(CacheCleanup::Pending) => return cache_cleanup_result(errors, true),
                Ok(CacheCleanup::Complete) => {}
                Err(error) => {
                    errors.insert(format!("{}: {error}", brain.join(DEEP_STATS).display()));
                }
            }
        }
    }
    cache_cleanup_result(errors, checkpoint_pending)
}

fn cache_cleanup_result(errors: BTreeSet<String>, pending: bool) -> Result<CacheCleanup> {
    if !errors.is_empty() {
        return Err(errors.into_iter().collect::<Vec<_>>().join("\n").into());
    }
    Ok(if pending {
        CacheCleanup::Pending
    } else {
        CacheCleanup::Complete
    })
}

// The CLI reads a qualified title first, then the shared lowercase UUID
fn clean_deep_titles(
    path: &Path,
    targets: &BTreeSet<String>,
    selected: &BTreeSet<String>,
    writer_running: fn() -> Result<bool>,
) -> Result<CacheCleanup> {
    let bytes = fs::read(path)?;
    let mut data: Value = parse_node_json(&bytes)?;
    let entries = data["perConvo"]
        .as_object()
        .ok_or("Unknown deep stats format")?;
    let mut local = HashSet::new();
    let mut shared = HashSet::new();
    let mut protected = HashSet::new();
    let mut entry_keys = HashSet::new();
    for (key, entry) in entries {
        let (prefix, raw_id) = key.split_once(':').unwrap_or(("ide", key));
        let id = raw_id.to_ascii_lowercase();
        if !targets.contains(&id) {
            continue;
        }
        entry_keys.insert(key.clone());
        let source = match entry.get("appSource") {
            None | Some(Value::Null) if entry.is_object() => prefix,
            Some(Value::String(source)) if source.is_empty() => prefix,
            Some(Value::String(source)) => source,
            _ => "",
        };
        if matches!(source, "standalone" | "cli") || source == "ide" && selected.contains(&id) {
            local.insert(key.clone());
            shared.insert(id);
        } else {
            protected.insert(id);
        }
    }
    let Some(titles) = data.get_mut("titleMap") else {
        return Ok(CacheCleanup::Complete);
    };
    let titles = titles
        .as_object_mut()
        .ok_or("Invalid deep stats title map")?;
    let mut changed = false;
    for key in &local {
        let id = key
            .split_once(':')
            .map_or(key.as_str(), |(_, id)| id)
            .to_ascii_lowercase();
        // Keep a shared fallback used by another source and mask only the local lookup
        if key.contains(':')
            && protected.contains(&id)
            && titles.contains_key(&id)
            && !titles.contains_key(key)
        {
            titles.insert(key.clone(), DELETED.into());
            changed = true;
        }
    }
    for (key, title) in titles.iter_mut() {
        let id = key.to_ascii_lowercase();
        let mask = if let Some((source, uuid)) = id.split_once(':') {
            local.contains(key)
                || (!entry_keys.contains(key)
                    && targets.contains(uuid)
                    && (matches!(source, "standalone" | "cli")
                        || source == "ide" && selected.contains(uuid)))
        } else {
            (shared.contains(&id) || selected.contains(&id) && targets.contains(&id))
                && !protected.contains(&id)
        };
        if mask && title.as_str() != Some(DELETED) {
            *title = DELETED.into();
            changed = true;
        }
    }
    if changed {
        if writer_running()? {
            return Ok(CacheCleanup::Pending);
        }
        if fs::read(path)? != bytes {
            return Err("Deep stats changed during cleanup".into());
        }
        replace_file(path, &serde_json::to_vec(&data)?)?;
    }
    Ok(CacheCleanup::Complete)
}

fn clean_json_cache(
    path: &Path,
    sources: &Sources,
    ledger_ids: &BTreeSet<String>,
    compatible: bool,
    deep_targets: &mut BTreeSet<String>,
    writer_running: fn() -> Result<bool>,
) -> Result<CacheCleanup> {
    let bytes = fs::read(path)?;
    let mut records: Map<String, Value> = parse_node_json(&bytes)?;
    let (changed, damaged, matched) = clean_records(&mut records, sources, ledger_ids, compatible);
    deep_targets.extend(matched);
    if changed {
        if writer_running()? {
            return Ok(CacheCleanup::Pending);
        }
        if fs::read(path)? != bytes {
            return Err("Usage Monitor cache changed during cleanup".into());
        }
        replace_file(path, &serde_json::to_vec(&records)?)?;
    }
    if !damaged.is_empty() {
        return Err(format!("Invalid session records for {}", damaged.join(", ")).into());
    }
    Ok(CacheCleanup::Complete)
}

struct LedgerCleanup {
    ids: BTreeSet<String>,
    checkpoint_pending: bool,
}

fn clean_sqlite(
    path: &Path,
    sources: &Sources,
    writer_running: fn() -> Result<bool>,
    errors: &mut BTreeSet<String>,
) -> Result<Option<LedgerCleanup>> {
    let dir = path.parent().ok_or("Invalid Usage Monitor ledger path")?;
    for suffix in ["-wal", "-shm", "-journal"] {
        checked_file(dir, &format!("{LEDGER}{suffix}"))?;
    }
    let mut conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.pragma_update(None, "trusted_schema", false)?;
    conn.pragma_update(None, "secure_delete", true)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version: String = tx.query_row(
        "SELECT value FROM ledger_meta WHERE key = 'schema_version'",
        [],
        |row| row.get(0),
    )?;
    if version != "1" {
        return Err(format!("Unsupported Usage Monitor ledger schema: {version}").into());
    }

    let mut matched = BTreeSet::new();
    let mut changed = 0;
    {
        let mut list =
            tx.prepare("SELECT cascade_id, is_archived, meta_json FROM conversations")?;
        let mut rows = list.query([])?;
        let mut targets = Vec::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let lower = id.to_ascii_lowercase();
            if !valid_id(&id) || sources.live.contains(&lower) {
                continue;
            }
            let archived: bool = row.get(1)?;
            let meta = row.get_ref(2)?.as_bytes().ok().and_then(|bytes| {
                parse_node_json::<Value>(bytes)
                    .ok()
                    .filter(Value::is_object)
            });
            let Some(meta) = meta else {
                errors.insert(format!(
                    "{}: invalid session metadata for {id}",
                    path.display()
                ));
                continue;
            };
            if sources.missing(&lower, &meta, false, archived) {
                matched.insert(lower);
                targets.push((id, archived, meta));
            }
        }
        let mut update_meta = tx.prepare(
            "UPDATE conversations SET meta_json = ?2, is_archived = 1
             WHERE cascade_id = ?1 COLLATE BINARY",
        )?;
        let mut invalid_steps = tx.prepare(
            "SELECT EXISTS(SELECT 1 FROM steps WHERE cascade_id = ?1 COLLATE BINARY
             AND detail_json IS NOT NULL AND CASE WHEN json_valid(detail_json) THEN
                 json_type(detail_json) NOT IN ('object', 'null') ELSE 1 END)",
        )?;
        let mut update_steps = tx.prepare(
            "UPDATE steps SET detail_json = json_remove(detail_json, ?2, ?3, ?4)
             WHERE cascade_id = ?1 COLLATE BINARY AND CASE WHEN json_valid(detail_json) THEN
                 json_type(detail_json) = 'object' AND (
                     json_type(detail_json, ?2) IS NOT NULL OR json_type(detail_json, ?3) IS NOT NULL
                     OR json_type(detail_json, ?4) IS NOT NULL) END",
        )?;
        let paths = STEP_PROMPTS.map(|field| format!("$.{field}"));
        for (id, archived, mut meta) in targets {
            if invalid_steps.query_row([&id], |row| row.get::<_, bool>(0))? {
                errors.insert(format!("{}: invalid step details for {id}", path.display()));
            }
            if redact_header(&mut meta) || !archived {
                if update_meta.execute(params![id, serde_json::to_string(&meta)?])? != 1 {
                    return Err("Unexpected changes to Usage Monitor session metadata".into());
                }
                changed += 1;
            }
            changed += update_steps.execute(params![id, paths[0], paths[1], paths[2]])?;
        }
    }
    let search_changes = redact_search(&tx, &matched, sources)?;
    changed += search_changes;
    if changed > 0 {
        // Force cached readers to reload even when only step details changed
        let bumped = tx.execute(
            "UPDATE ledger_meta SET value = CAST(value AS INTEGER) + 1 WHERE key = ?1
             AND CAST(value AS TEXT) = CAST(CAST(value AS INTEGER) AS TEXT)
             AND CAST(value AS INTEGER) >= 0 AND CAST(value AS INTEGER) < ?2",
            params![EPOCH_KEY, i64::MAX],
        )?;
        if bumped != 1 {
            return Err("Invalid Usage Monitor ledger epoch".into());
        }
        if tx.total_changes() != (changed + bumped) as u64 {
            return Err("Unexpected changes while redacting the Usage Monitor ledger".into());
        }
        if search_changes > 0 {
            // FTS5 writes shadow tables, so rebuild after checking the ordinary row counts
            rebuild_search(&tx)?;
        }
        if writer_running()? {
            return Ok(None);
        }
    }
    tx.commit()?;
    let checkpoint_pending = (!matched.is_empty() || !sources.deleted.is_empty())
        && conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            row.get::<_, i64>(0)
        })? != 0;
    Ok(Some(LedgerCleanup {
        ids: matched,
        checkpoint_pending,
    }))
}

fn redact_search(db: &Connection, matched: &BTreeSet<String>, sources: &Sources) -> Result<usize> {
    // v1.6.4 adds an optional search index without changing the ledger schema version
    if !db.table_exists(None, "session_search_docs")? {
        return Ok(0);
    }
    // Defer FTS updates to one rebuild per batch
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    let mut update = db.prepare(
        "UPDATE session_search_docs SET title = '', workspace_path = '', prompts_text = '',
             prompt_turns_json = '[]', artifact_names = '', is_archived = 1, is_redacted = 1,
             source_write_seq = max(source_write_seq, coalesce(
                 (SELECT write_seq FROM conversations WHERE lower_id = ?1), 0))
         WHERE lower_id = ?1 AND (app_source IN ('app', 'cli') OR (app_source = 'ide' AND ?2))
             AND (title != '' OR workspace_path != '' OR prompts_text != ''
             OR prompt_turns_json != '[]' OR artifact_names != '' OR is_archived != 1
             OR is_redacted != 1 OR source_write_seq < (
                 SELECT write_seq FROM conversations WHERE lower_id = ?1))",
    )?;
    let mut changed = 0;
    for id in matched {
        changed += update.execute(params![id, sources.selected.contains(id)])?;
    }
    // A receipt can also cover a stale search document whose ledger row is already gone
    let mut orphan = db.prepare(
        "DELETE FROM session_search_docs WHERE lower_id = ?1
         AND (app_source IN ('app', 'cli') OR (app_source = 'ide' AND ?2))
         AND NOT EXISTS (SELECT 1 FROM conversations WHERE lower_id = ?1)",
    )?;
    for id in sources.deleted.difference(matched) {
        if valid_id(id) && !sources.live.contains(id) {
            changed += orphan.execute(params![id, sources.selected.contains(id)])?;
        }
    }
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, true)?;
    Ok(changed)
}

fn rebuild_search(db: &Connection) -> Result<()> {
    let definition: Option<String> = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'session_search_fts' COLLATE NOCASE",
            [],
            |row| row.get(0),
        )
        .optional()?;
    let Some(definition) = definition else {
        return Ok(());
    };
    let sql = definition
        .to_ascii_lowercase()
        .replace(char::is_whitespace, "");
    if !sql.contains("usingfts5(") || !sql.contains("content='session_search_docs'") {
        return Err("Unknown Usage Monitor search index layout".into());
    }
    db.execute(
        "INSERT INTO session_search_fts(session_search_fts) VALUES ('rebuild')",
        [],
    )?;
    Ok(())
}

fn reads_history(home: &Path) -> bool {
    if !super::plugin_install::installed(home).is_ok_and(|v| v.is_some()) {
        return false;
    }
    let read = |name| {
        checked_file(home, &format!("{PLUGIN}/sidecars/panel/backend/{name}"))
            .ok()
            .flatten()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|s| s.replace("\r\n", "\n"))
    };
    let (Some(config), Some(aggregator)) = (read("config.mjs"), read("usage-aggregator.mjs"))
    else {
        return false;
    };
    // Upstream v1.5.3 shipped before and after ab59b5f; hash the three history-reader functions
    let matches = |source: &str, start: &str, end: &str, digest: &str| {
        source
            .split_once(start)
            .and_then(|(_, tail)| tail.split_once(end))
            .is_some_and(|(body, _)| format!("{:x}", Sha256::digest(body)) == digest)
    };
    matches(
        &config,
        "const HISTORY_PREFIX = 'usage-history:';",
        "export function hasUsageHistory(",
        "85c78fac1c1192296ba401d5195bbe1d22e1b475e33e4e435df4c4c31af92b99",
    ) && matches(
        &config,
        "export function flushTrajectoryCacheNow() {",
        "\n}",
        "b657cce0b8ef19b133b3815f45c76d5a7f3cff71230ada7ea67af86a4d8ec608",
    ) && matches(
        &aggregator,
        "function collectUsageEntriesToAggregate(familySet, endpoint = null) {",
        "\n}",
        "967eee5c283bd2885922ff69d1881a5e8ce267f2b19cd4b9385e2710bf78d0bd",
    )
}

fn history_key(id: &str) -> String {
    format!(
        "usage-history:{:x}",
        Sha256::digest(id.to_ascii_lowercase())
    )
}

fn covers_usage(record: &Value, archive: &Value) -> bool {
    let Some([saved]) = archive.as_array().map(Vec::as_slice) else {
        return false;
    };
    let (Some(steps), Some(copy)) = (record["steps"].as_array(), saved["steps"].as_array()) else {
        return false;
    };
    ["appSource", "accountName"]
        .iter()
        .all(|k| record.get(k) == saved.get(k))
        && steps.len() == copy.len()
        && steps.iter().zip(copy).all(|(step, snapshot)| {
            step.is_object()
                && snapshot.is_object()
                && USAGE_FIELDS
                    .iter()
                    .all(|field| step.get(field) == snapshot.get(field))
        })
}

fn redact_header(record: &mut Value) -> bool {
    let mut changed = record
        .as_object_mut()
        .is_some_and(|fields| fields.remove("remoteIncMeta").is_some());
    if record["title"].as_str() != Some(DELETED) {
        record["title"] = DELETED.into();
        changed = true;
    }
    if record["archived"] != true {
        record["archived"] = true.into();
        changed = true;
    }
    if let Some(swarm) = record.get_mut("swarmMeta").and_then(Value::as_object_mut) {
        changed |= swarm.remove("title").is_some();
    }
    if let Some(spec) = record
        .get_mut("subagentSpec")
        .and_then(Value::as_object_mut)
    {
        changed |= spec.remove("initialPrompt").is_some();
        if spec
            .get("typeName")
            .and_then(Value::as_str)
            .is_some_and(|name| name.trim().eq_ignore_ascii_case("side_question"))
        {
            changed |= spec.remove("role").is_some();
        }
    }
    changed
}

fn redact(record: &mut Value) -> bool {
    let mut changed = redact_header(record);
    for step in record
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(fields) = step.as_object_mut() {
            for key in STEP_PROMPTS {
                changed |= fields.remove(key).is_some();
            }
        }
    }
    changed
}

#[derive(Default)]
struct Sources {
    deleted: BTreeSet<String>,
    selected: BTreeSet<String>,
    live: HashSet<String>,
    dirs: HashSet<PathBuf>,
    app: bool,
    cli: bool,
    external: HashSet<String>,
    external_complete: bool,
}

impl Sources {
    fn missing(&self, id: &str, record: &Value, ledger_match: bool, archived: bool) -> bool {
        let known_source = match record.get("appSource").map(Value::as_str) {
            Some(Some("cli")) => self.cli,
            Some(Some("standalone")) => self.app,
            None | Some(Some("")) => self.app || self.cli,
            // "ide" also covers out-of-scope IDE stores, so clean only selected IDs
            Some(Some("ide")) if self.selected.contains(id) => false,
            _ => return false,
        };
        if let Some(dirs) = record.get("localStoreDirs") {
            return dirs.as_array().is_some_and(|dirs| {
                !dirs.is_empty()
                    && dirs
                        .iter()
                        .all(|d| d.as_str().is_some_and(|s| self.dirs.contains(Path::new(s))))
            });
        }
        self.deleted.contains(id)
            || ledger_match
            || known_source
                && (archived
                    || record["diskMtimeMs"].as_f64().is_some_and(|ms| ms > 0.0)
                    || record["offlineSqliteTelemetry"] == true
                    || record["diskFileSig"]
                        .as_str()
                        .is_some_and(|s| !s.is_empty()))
    }

    fn read_external(&mut self, root: &Path) -> Result<()> {
        if let Some(file) = checked_file(root, "brain/.deep_stats_cache.json")? {
            let data: Value = serde_json::from_reader(fs::File::open(file)?)?;
            let entries = data["perConvo"]
                .as_object()
                .ok_or("Unknown deep stats format")?;
            self.external.extend(
                entries
                    .keys()
                    .map(|k| k.rsplit(':').next().unwrap().to_ascii_lowercase()),
            );
        }
        Ok(())
    }
}

fn clean_records(
    records: &mut Map<String, Value>,
    sources: &Sources,
    ledger_ids: &BTreeSet<String>,
    compatible: bool,
) -> (bool, Vec<String>, Vec<String>) {
    let mut linked = HashSet::new();
    let mut seen = HashSet::new();
    for (id, row) in records.iter().filter(|(id, _)| valid_id(id)) {
        if !seen.insert(id.to_ascii_lowercase()) {
            linked.insert(id.to_ascii_lowercase());
        }
        for field in [
            "rootConversationId",
            "parentConversationId",
            "parentCascadeId",
        ] {
            if let Some(parent) = row[field]
                .as_str()
                .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case(id))
            {
                linked.insert(parent.to_ascii_lowercase());
                linked.insert(id.to_ascii_lowercase());
            }
        }
        for child in row["subagentRefs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["cascadeId"].as_str())
        {
            linked.insert(child.to_ascii_lowercase());
            linked.insert(id.to_ascii_lowercase());
        }
    }
    let mut remove = Vec::new();
    let mut mask = Vec::new();
    let mut damaged = Vec::new();
    for (key, row) in records.iter().filter(|(key, _)| valid_id(key)) {
        let id = key.to_ascii_lowercase();
        if sources.live.contains(&id) {
            continue;
        }
        let ledger_match = ledger_ids.contains(&id);
        if !row.is_object() {
            if sources.deleted.contains(&id) || ledger_match {
                damaged.push(key.clone());
            }
            continue;
        }
        if !sources.missing(&id, row, ledger_match, row["archived"] == true) {
            continue;
        }
        if row.get("steps").is_some_and(|steps| {
            !steps
                .as_array()
                .is_some_and(|steps| steps.iter().all(Value::is_object))
        }) {
            damaged.push(key.clone());
        }
        if compatible
            && sources.external_complete
            && !sources.external.contains(&id)
            && !linked.contains(&id)
            && records
                .get(&history_key(&id))
                .is_some_and(|a| covers_usage(row, a))
        {
            remove.push(key.clone());
        } else {
            mask.push(key.clone());
        }
    }
    let matched = mask
        .iter()
        .chain(&remove)
        .map(|key| key.to_ascii_lowercase())
        .collect();
    let mut changed = !remove.is_empty();
    for key in remove {
        records.remove(&key);
    }
    for key in mask {
        changed |= redact(records.get_mut(&key).unwrap());
    }
    (changed, damaged, matched)
}

/// Migration archives and post-prune protection markers, as (lowercase ID, path)
pub(super) fn migration_archives(
    root: &Path,
    ids: &HashSet<String>,
) -> Result<BTreeSet<(String, PathBuf)>> {
    let mut archives = BTreeSet::new();
    if ids.is_empty() {
        return Ok(archives);
    }
    let source = match root.file_name().and_then(|name| name.to_str()) {
        Some("antigravity") => "desktop",
        Some("antigravity-cli") => "cli",
        _ => return Ok(archives),
    };
    let Some(base) = root.parent() else {
        return Ok(archives);
    };
    let archive = Path::new("archived-sources").join(source);
    let backup_dirs = [
        "antigravity",
        "antigravity-cli",
        "antigravity-ide",
        "antigravity-idea",
    ]
    .into_iter()
    .flat_map(|store| PANEL_DATA_DIRS.map(|data| Path::new(store).join(data)))
    .chain([PathBuf::from(
        "config/plugins/usage-monitor/sidecars/panel/.data",
    )])
    .map(|dir| dir.join("session-migration-backups"))
    .chain([PathBuf::from(".um-session-migration-backups")]);
    for backup in backup_dirs {
        let Some(dir) = checked_path(base, &backup.join(&archive))? else {
            continue;
        };
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let name = name.to_ascii_lowercase();
            let Some(id) = name
                .strip_suffix(".protected.json")
                .or_else(|| name.strip_suffix(".db")?.split_once('_').map(|(id, _)| id))
                .filter(|id| ids.contains(*id))
            else {
                continue;
            };
            if !entry.file_type()?.is_file() {
                return Err(format!(
                    "Expected a Usage Monitor migration file at {}",
                    entry.path().display()
                )
                .into());
            }
            archives.insert((id.to_owned(), entry.path()));
        }
    }
    Ok(archives)
}

/// Require a nonempty planned source `.db` and return its position for rechecking after staging
pub(super) fn protect_moved_attachments<'a>(
    root: &Path,
    archives: &'a BTreeSet<(String, PathBuf)>,
    files: &[PathBuf],
) -> Result<Vec<(usize, &'a str)>> {
    if archives.is_empty() {
        return Ok(Vec::new());
    }
    let databases: BTreeMap<_, _> = files
        .iter()
        .enumerate()
        .filter_map(|(i, path)| {
            let relative = path.strip_prefix(root).ok()?;
            Some((conversation_db_id(relative)?, (i, relative)))
        })
        .collect();
    let brain = root.join("brain");
    let mut spellings = BTreeMap::new();
    // Match the folded archive key to the planned attachment directory's exact spelling
    for id in files
        .iter()
        .filter(|path| path.parent() == Some(brain.as_path()))
        .filter_map(|path| path.file_name()?.to_str())
    {
        spellings
            .entry(id.to_ascii_lowercase())
            .and_modify(|spelling| *spelling = None)
            .or_insert(Some(id));
    }
    let archived_ids: BTreeSet<_> = archives.iter().map(|(id, _)| id.as_str()).collect();
    let mut sources = Vec::new();
    for id in archived_ids {
        let &(i, relative) = spellings
            .get(id)
            .and_then(|spelling| databases.get(spelling.as_ref()?))
            .ok_or_else(|| archived_attachment_error(id))?;
        let path = checked_path(root, relative)?.ok_or_else(|| archived_attachment_error(id))?;
        require_attachment_source(id, &path)?;
        sources.push((i, id));
    }
    Ok(sources)
}

pub(super) fn require_attachment_source(id: &str, path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() > 0 => Ok(()),
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Err(archived_attachment_error(id).into()),
    }
}

fn archived_attachment_error(id: &str) -> String {
    format!(
        "Usage Monitor archived session {id} during migration. Its source attachments may still be in use"
    )
}

/// Refuse to commit if Usage Monitor archived a session while cleanup was running
pub(super) fn protect_new_archives(
    root: &Path,
    ids: &HashSet<String>,
    before: &BTreeSet<(String, PathBuf)>,
) -> Result<()> {
    if let Some((id, _)) = migration_archives(root, ids)?.difference(before).next() {
        return Err(format!(
            "Usage Monitor archived session {id} during cleanup. Its source attachments may still be in use"
        )
        .into());
    }
    Ok(())
}

fn menu_bar_writer(executable: &str, args: &[std::ffi::OsString]) -> bool {
    // UsageMonitorBar passes the standalone script path via the environment
    executable == "usagemonitorbar"
        || matches!(executable, "node" | "nodejs" | "bun")
            && args.windows(2).any(|pair| {
                pair[0] == "-e"
                    && pair[1].to_str().is_some_and(|script| {
                        script.contains("USAGE_MONITOR_STANDALONE_ENTRY")
                            && script.contains("USAGE_MONITOR_MENUBAR_PORT")
                            && script.contains("runStandaloneCli")
                    })
            })
}

// Standalone Usage Monitor can still republish its in-memory cache after Antigravity exits
pub(super) fn writer_running() -> Result<bool> {
    let mut system = System::new()?;
    system.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing()
            .with_exe(UpdateKind::OnlyIfNotSet)
            .with_cmd(UpdateKind::OnlyIfNotSet)
            .with_cwd(UpdateKind::OnlyIfNotSet),
    );
    if system.processes().is_empty() {
        return Err("Could not check Usage Monitor processes".into());
    }
    for process in system.processes().values() {
        // Linux names a process after its main thread, which recent Node calls MainThread
        let executable = process
            .exe()
            .and_then(Path::file_name)
            .unwrap_or_else(|| process.name())
            .to_string_lossy()
            .to_ascii_lowercase();
        if cfg!(target_os = "macos") && menu_bar_writer(&executable, process.cmd()) {
            return Ok(true);
        }
        if !matches!(
            executable.trim_end_matches(".exe"),
            "node" | "nodejs" | "bun"
        ) {
            continue;
        }
        if process.cmd().iter().any(|arg| {
            let script = Path::new(arg);
            let path = process.cwd().unwrap_or(Path::new("")).join(script);
            let panel = path.parent().unwrap_or(Path::new(""));
            panel.ends_with("sidecars/panel")
                && matches!(
                    path.file_name().and_then(|s| s.to_str()),
                    Some("standalone.mjs" | "main.mjs" | "mcp-entry.mjs" | "bridge-daemon.mjs")
                )
                && (panel.join("backend/usage-aggregator.mjs").is_file()
                    || panel.join("backend/usage/snapshots.mjs").is_file()
                    || panel.ends_with("usage-monitor/sidecars/panel"))
        }) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GONE: &str = "03c99748-3260-4cd8-bc4f-0dc527ac4101";
    const LIVE: &str = "aac8ef39-9b48-4f89-a778-39df18634944";

    #[test]
    fn recognizes_the_menu_bar_app_and_its_standalone_watchdog() {
        let args = [
            "node".into(),
            "--input-type=module".into(),
            "-e".into(),
            "const entry = process.env.USAGE_MONITOR_STANDALONE_ENTRY;
             await mod.runStandaloneCli(['--port', process.env.USAGE_MONITOR_MENUBAR_PORT]);"
                .into(),
        ];
        assert!(menu_bar_writer("usagemonitorbar", &[]));
        assert!(menu_bar_writer("node", &args));
        assert!(!menu_bar_writer("node", &args[..3]));
        assert!(!menu_bar_writer(
            "node",
            &["-e".into(), "runStandaloneCli()".into()]
        ));
        assert!(!menu_bar_writer("other", &args));
    }

    fn panel_data(root: &Path) -> PathBuf {
        let data = root.join(PANEL_DATA_DIRS[0]);
        fs::create_dir_all(&data).unwrap();
        data
    }

    fn read_cache(path: &Path) -> Value {
        serde_json::from_reader(fs::File::open(path).unwrap()).unwrap()
    }

    fn open_test_ledger(path: &Path) -> Connection {
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "CREATE TABLE ledger_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO ledger_meta VALUES ('schema_version', '1');
             CREATE TABLE conversations (cascade_id TEXT PRIMARY KEY, is_archived INTEGER, meta_json TEXT);
             CREATE TABLE steps (cascade_id TEXT, pos INTEGER, accounting_json TEXT, detail_json TEXT);",
        )
        .unwrap();
        db
    }

    fn fixture() -> (Value, Value) {
        let usage = json!({"accountName":"test", "createdAtMs":1794124800000_i64,
            "modelKey":"gemini-4-carbon-high", "inputTokens":70_000, "cacheReadTokens":20_000,
            "outputTokens":10_000,"thinkingTokens":123,"totalDurationSec":2.125});
        let archive = json!([{"appSource":"cli","accountName":"test","steps":[usage.clone()]}]);
        let mut step = usage;
        step["turnPrompt"] = "private prompt".into();
        step["turnPromptClean"] = "clean private prompt".into();
        step["anomaly"] = json!({"count":1});
        let row = json!({"title":"private title", "swarmMeta":{"title":"private swarm","other":1},
            "diskMtimeMs":1200,"appSource":"cli","accountName":"test","steps":[step]});
        (row, archive)
    }

    #[test]
    fn cli_history_redacts_deep_titles_without_a_plugin_ledger() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join(".gemini/antigravity-cli");
        let brain = root.join("brain");
        fs::create_dir_all(&brain).unwrap();
        let other = home.join(".gemini/antigravity/conversations");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(format!("{LIVE}.pb")), [1]).unwrap();
        let file = brain.join(DEEP_STATS);
        let gone_key = format!("cli:{GONE}");
        let live_key = format!("cli:{LIVE}");
        let entry = json!({"entries":[{"inp":27, "out":3, "ts":"2026-12-01T10:00:00Z"}]});
        let original = json!({"perConvo":{&gone_key:&entry, &live_key:&entry},
            "titleMap":{&gone_key:"old title", GONE:"old fallback", &live_key:"keep"}, "schema":9});
        fs::write(&file, original.to_string()).unwrap();
        let group = Cleaned {
            root: root.clone(),
            ids: [GONE.into(), LIVE.into()].into(),
        };
        assert!(matches!(
            clean(home, &group, &group.ids, || Ok(true)).unwrap(),
            CacheCleanup::Pending
        ));
        assert_eq!(read_cache(&file), original);
        assert!(matches!(
            clean(home, &group, &group.ids, || Ok(false)).unwrap(),
            CacheCleanup::Complete
        ));
        let mut expected = original;
        expected["titleMap"][&gone_key] = DELETED.into();
        expected["titleMap"][GONE] = DELETED.into();
        assert_eq!(read_cache(&file), expected);
        check_cli_history(home, &home.join("test-data"), &[], 30);
    }

    fn check_cli_history(home: &Path, data: &Path, extra_args: &[&str], tokens: u64) {
        if let Some(cli) = std::env::var_os("USAGE_MONITOR_TEST_CLI_USAGE") {
            let output = std::process::Command::new("node")
                .arg(cli)
                .args(["history", "--range", "all", "--json"])
                .args(extra_args)
                .env("ANTIGRAVITY_GEMINI_DIR", home.join(".gemini"))
                .env("USAGE_MONITOR_DATA_DIR", data)
                .env("HOME", home)
                .env("USERPROFILE", home)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let report: Value = serde_json::from_slice(&output.stdout).unwrap();
            let rows = report["history"].as_array().unwrap();
            let gone = rows.iter().find(|r| r["cascadeId"] == GONE).unwrap();
            assert_eq!(gone["title"], DELETED);
            assert_eq!(gone["totalTokens"], tokens);
        }
    }

    fn check_cli_search(home: &Path, data: &Path, before: bool) {
        let Some(cli) = std::env::var_os("USAGE_MONITOR_TEST_CLI_USAGE") else {
            return;
        };
        let cli = PathBuf::from(cli).canonicalize().unwrap();
        let search = cli
            .parent()
            .unwrap()
            .join("backend/storage/ledger/search.mjs");
        if !search.is_file() {
            return;
        }
        let script = r#"
            import assert from 'node:assert/strict';
            import {DatabaseSync} from 'node:sqlite';
            import {pathToFileURL} from 'node:url';
            const [search, cli, path, live, gone, before] = process.argv.slice(1);
            const {searchLedgerSqliteFile} = await import(pathToFileURL(search));
            const {runCliSessionSearch} = await import(pathToFileURL(cli));
            const expected = before === 'true' ? [live, gone].sort() : [live];
            for (const query of ['private title', 'clean prompt', 'pr', 'privateworkspace']) {
                const index = searchLedgerSqliteFile(path, {query});
                const result = runCliSessionSearch({query, dataDir: process.env.USAGE_MONITOR_DATA_DIR});
                for (const report of [index, result]) {
                    assert.deepEqual(report.results.map(r => r.cascadeId).sort(), expected);
                }
            }
            if (before === 'false') {
                // Simulate backfill after a plugin upgrade
                const db = new DatabaseSync(path);
                db.prepare('DELETE FROM session_search_docs WHERE lower_id=?').run(gone);
                db.close();
                const rebuilt = searchLedgerSqliteFile(path, {query:'privateworkspace'});
                assert.equal(rebuilt.backfill.indexed, 1);
                assert.deepEqual(rebuilt.results.map(r => r.cascadeId), [live]);
            }
        "#;
        assert!(std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(search)
            .arg(cli)
            .arg(data.join(LEDGER))
            .args([LIVE, GONE, &before.to_string()])
            .env("ANTIGRAVITY_GEMINI_DIR", home.join(".gemini"))
            .env("USAGE_MONITOR_DATA_DIR", data)
            .env("HOME", home)
            .env("USERPROFILE", home)
            .status()
            .unwrap()
            .success());
    }

    #[test]
    fn deep_stats_shared_titles_respect_ide_selection_and_unknown_sources() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join(DEEP_STATS);
        let cli = format!("cli:{GONE}");
        let ide = format!("ide:{GONE}");
        let remote = format!("ssh:{LIVE}");
        let data = json!({"perConvo":{&cli:{}, &ide:{}, &remote:{}},
            "titleMap":{GONE:"shared", &ide:"IDE", LIVE:"remote"}});
        fs::write(&file, data.to_string()).unwrap();
        let targets = [GONE.into(), LIVE.into()].into();
        clean_deep_titles(&file, &targets, &BTreeSet::new(), || Ok(false)).unwrap();
        assert_eq!(
            read_cache(&file)["titleMap"],
            json!({GONE:"shared", &ide:"IDE", LIVE:"remote", &cli:DELETED})
        );
        clean_deep_titles(&file, &targets, &targets, || Ok(false)).unwrap();
        assert_eq!(
            read_cache(&file)["titleMap"],
            json!({GONE:DELETED, &ide:DELETED, LIVE:"remote", &cli:DELETED})
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_migration_markers_and_detects_new_ones() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().join(".gemini");
        let root = base.join("antigravity-cli");
        let archives = base.join(".um-session-migration-backups/archived-sources/cli");
        fs::create_dir_all(&archives).unwrap();
        let id = GONE.to_ascii_uppercase();
        let marker = archives.join(format!("{id}.protected.json"));
        let ids = [GONE.to_owned()].into();
        let before = migration_archives(&root, &ids).unwrap();
        std::os::unix::fs::symlink(temp.path().join("missing"), &marker).unwrap();
        assert!(migration_archives(&root, &ids).is_err());
        fs::remove_file(&marker).unwrap();
        fs::write(&marker, "{}").unwrap();
        assert!(protect_new_archives(&root, &ids, &before).is_err());
        let found = migration_archives(&root, &ids).unwrap();
        assert_eq!(found, [(GONE.to_owned(), marker)].into());
    }

    #[test]
    fn migration_requires_a_source_database_at_the_cleanup_path() {
        use super::super::antigravity_clean::session_files;

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = GONE.to_ascii_uppercase();
        let archives = [(GONE.to_owned(), root.join("marker"))].into();
        let selected = BTreeSet::from([id.clone()]);
        let brain = root.join("brain").join(&id);
        let conversations = root.join("conversations");
        let source = conversations.join(format!("{id}.db"));
        fs::create_dir_all(&brain).unwrap();
        fs::create_dir(&conversations).unwrap();

        let without_source = session_files(root, &selected).unwrap();
        assert!(protect_moved_attachments(root, &archives, &without_source).is_err());
        for alternate in [format!("{id}.DB"), format!("{GONE}.db")] {
            let alternate = conversations.join(alternate);
            fs::write(&alternate, "source").unwrap();
            let plan = session_files(root, &selected).unwrap();
            assert_eq!(
                protect_moved_attachments(root, &archives, &plan).is_ok(),
                plan.contains(&source)
            );
            fs::remove_file(alternate).unwrap();
        }

        fs::write(&source, b"").unwrap();
        let with_source = session_files(root, &selected).unwrap();
        assert!(protect_moved_attachments(root, &archives, &with_source).is_err());
        fs::write(&source, "source").unwrap();
        assert!(protect_moved_attachments(root, &archives, &without_source).is_err());
        let source_index = with_source.iter().position(|path| path == &source).unwrap();
        let sources = protect_moved_attachments(root, &archives, &with_source).unwrap();
        assert_eq!(sources, [(source_index, GONE)]);
        fs::remove_file(source).unwrap();
        assert!(protect_moved_attachments(root, &archives, &with_source).is_err());
    }

    #[test]
    fn cleanup_preserves_migrated_attachments_with_an_empty_source_database() {
        use super::super::antigravity_clean::{delete_with_indexes, RECENTS};
        use super::super::deletion_preview::DeletePreview;
        use super::super::sessions::{CleanOptions, SessionRef};

        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let base = home.join(".gemini");
        let root = base.join("antigravity-cli");
        let source = root.join(format!("conversations/{GONE}.db"));
        let attachment = root.join(format!("brain/{GONE}/attachment.png"));
        let marker = base.join(format!(
            ".um-session-migration-backups/archived-sources/cli/{GONE}.protected.json"
        ));
        let recents = root.join(RECENTS);
        let original_recents = json!({"/example": GONE}).to_string();
        for (path, contents) in [
            (&source, b"".as_slice()),
            (&attachment, b"attachment"),
            (&marker, b"{}"),
            (&recents, original_recents.as_bytes()),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, contents).unwrap();
        }
        let sessions = [SessionRef {
            provider_id: CLI.into(),
            source_path: source.clone(),
            session_id: GONE.into(),
            index_only: false,
        }];
        let clean = |check_clients: &dyn Fn() -> Result<()>| {
            let (report, _) = delete_with_indexes(
                home,
                &sessions,
                &DeletePreview::default(),
                CleanOptions::default(),
                |_| check_clients(),
                &|_, _, _| panic!("Unexpected cascade confirmation"),
            );
            report.errors.into_iter().next().unwrap()
        };
        let assert_protected = |error: Option<String>| {
            assert!(error.unwrap().contains("Usage Monitor archived session"));
            assert_eq!(fs::metadata(&source).unwrap().len(), 0);
            assert_eq!(fs::read(&attachment).unwrap(), b"attachment");
            assert_eq!(fs::read_to_string(&recents).unwrap(), original_recents);
            assert!(marker.is_file());
        };

        assert_protected(clean(&|| Ok(())));

        fs::write(&source, b"source database").unwrap();
        let open_source = fs::OpenOptions::new().write(true).open(&source).unwrap();
        let error = clean(&|| {
            if !attachment.exists() {
                assert_eq!(fs::read(&recents)?, b"{}");
                open_source.set_len(0)?;
            }
            Ok(())
        });
        drop(open_source);
        assert_protected(error);

        fs::remove_file(marker).unwrap();
        assert_eq!(clean(&|| Ok(())), None);
        assert!(!source.exists());
        assert!(!attachment.exists());
        assert_eq!(fs::read(&recents).unwrap(), b"{}");
    }

    #[test]
    fn unreadable_ledger_does_not_block_json_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(cli.join("conversations")).unwrap();
        let data = panel_data(&cli);
        let (mut row, _) = fixture();
        for name in [CACHE, BACKUP] {
            fs::write(data.join(name), json!({GONE:row}).to_string()).unwrap();
        }
        fs::write(data.join(LEDGER), b"bad ledger").unwrap();

        let error = sweep(home, || Ok(false)).err().unwrap();
        assert!(error.to_string().contains(LEDGER));
        assert_eq!(fs::read(data.join(LEDGER)).unwrap(), b"bad ledger");
        assert!(redact(&mut row));
        for name in [CACHE, BACKUP] {
            assert_eq!(read_cache(&data.join(name))[GONE], row);
        }
    }

    #[test]
    fn retries_damaged_json_records_after_redacting_readable_fields() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        let file = panel_data(&cli).join(CACHE);
        let (mut row, _) = fixture();
        row["localStoreDirs"] = json!([cli.join("conversations")]);
        row["steps"]
            .as_array_mut()
            .unwrap()
            .push(json!(["private detail"]));
        let other = "00000000-0000-4000-8000-000000000003";
        let mut external = row.clone();
        external["localStoreDirs"] = json!([home.join("custom/conversations")]);
        let mut entries = json!({GONE: row, LIVE: "opaque record", other: external});
        fs::write(&file, entries.to_string()).unwrap();
        let receipt = Cleaned {
            root: cli,
            ids: [GONE, LIVE, other].map(str::to_owned).into(),
        };
        let retry = || clean(home, &receipt, &receipt.ids, || Ok(false));

        let error = retry().err().unwrap().to_string();
        assert!(error.contains(GONE) && error.contains(LIVE));
        let after = read_cache(&file);
        assert_eq!(after[GONE]["title"], DELETED);
        assert_eq!(after[GONE]["steps"][0]["inputTokens"], 70_000);
        assert!(after[GONE]["steps"][0].get("turnPrompt").is_none());
        assert_eq!(after[GONE]["steps"][1], row["steps"][1]);
        assert_eq!(after[LIVE], entries[LIVE]);
        assert_eq!(after[other], external);

        row["steps"].as_array_mut().unwrap().pop();
        entries[GONE] = row.clone();
        entries[LIVE] = row;
        fs::write(&file, entries.to_string()).unwrap();
        assert!(matches!(retry().unwrap(), CacheCleanup::Complete));
        let bytes = fs::read(&file).unwrap();
        let after: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(after[GONE]["title"], DELETED);
        assert_eq!(after[LIVE], after[GONE]);
        assert_eq!(after[other], external);
        assert!(matches!(retry().unwrap(), CacheCleanup::Complete));
        assert_eq!(fs::read(file).unwrap(), bytes);
    }

    #[test]
    fn rolls_back_without_a_valid_ledger_epoch_and_retries_after_repair() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap().join(LEDGER);
        let db = open_test_ledger(&path);
        let meta = json!({"title":"private title", "appSource":"cli"}).to_string();
        let detail = json!({"userPrompt":"private prompt", "ttftSec":2}).to_string();
        db.execute(
            "INSERT INTO conversations VALUES (?1, 1, ?2)",
            params![GONE, meta],
        )
        .unwrap();
        db.execute(
            "INSERT INTO steps VALUES (?1, 0, '[19]', ?2)",
            params![GONE, detail],
        )
        .unwrap();
        let sources = Sources {
            cli: true,
            ..Default::default()
        };
        let retry = || clean_sqlite(&path, &sources, || Ok(false), &mut BTreeSet::new());
        let read = || {
            db.query_row(
                "SELECT meta_json, accounting_json, detail_json FROM conversations JOIN steps USING (cascade_id)",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)),
            ).unwrap()
        };
        let original = (meta, "[19]".into(), detail);
        for value in [None, Some("damaged"), Some("9223372036854775807")] {
            if let Some(value) = value {
                db.execute(
                    "INSERT OR REPLACE INTO ledger_meta VALUES (?1, ?2)",
                    [EPOCH_KEY, value],
                )
                .unwrap();
            }
            let error = retry().err().unwrap();
            assert!(
                error.to_string().contains("ledger epoch"),
                "{value:?}: {error}"
            );
            assert_eq!(read(), original, "{value:?}");
        }

        db.execute(
            "UPDATE ledger_meta SET value = '1' WHERE key = ?1",
            [EPOCH_KEY],
        )
        .unwrap();
        for _ in 0..2 {
            retry().unwrap();
            let (meta, accounting, detail) = read();
            assert_eq!(
                serde_json::from_str::<Value>(&meta).unwrap()["title"],
                DELETED
            );
            assert_eq!(accounting, "[19]");
            assert_eq!(detail, r#"{"ttftSec":2}"#);
            let epoch: String = db
                .query_row(
                    "SELECT value FROM ledger_meta WHERE key = ?1",
                    [EPOCH_KEY],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(epoch, "2");
        }
    }

    #[test]
    fn redacts_readable_ledger_rows_and_both_caches_while_retrying_damaged_rows() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(cli.join("conversations")).unwrap();
        let data = panel_data(&cli);
        let db = open_test_ledger(&data.join(LEDGER));
        let (mut row, _) = fixture();
        row.as_object_mut().unwrap().remove("diskMtimeMs");
        let mut unknown = row.clone();
        unknown["appSource"] = json!({"future":true});
        unknown["diskMtimeMs"] = 1.into();
        let bad_meta = r#"{"appSource":"cli","#;
        let bad_detail = r#"{"turnPrompt":"private","#;
        db.execute("INSERT INTO ledger_meta VALUES (?1, '1')", [EPOCH_KEY])
            .unwrap();
        for (id, meta) in [(GONE, row.to_string()), (LIVE, bad_meta.to_owned())] {
            db.execute(
                "INSERT INTO conversations VALUES (?1, 1, ?2)",
                params![id, meta],
            )
            .unwrap();
        }
        let detail = json!({"turnPrompt":"private", "ttftSec":2}).to_string();
        let unknown_detail = r#"[{"turnPrompt":"private"}]"#;
        for (pos, details) in [(0, detail.as_str()), (1, bad_detail), (2, unknown_detail)] {
            db.execute(
                "INSERT INTO steps VALUES (?1, ?2, '[19]', ?3)",
                params![GONE, pos, details],
            )
            .unwrap();
        }
        for name in [CACHE, BACKUP] {
            fs::write(data.join(name), json!({GONE:row, LIVE:unknown}).to_string()).unwrap();
        }

        let error = sweep(home, || Ok(false)).err().unwrap().to_string();
        assert!(error.contains(&format!("invalid session metadata for {LIVE}")));
        assert!(error.contains(&format!("invalid step details for {GONE}")));
        for name in [CACHE, BACKUP] {
            let after = read_cache(&data.join(name));
            assert_eq!(after[GONE]["title"], DELETED);
            assert!(after[GONE]["steps"][0].get("turnPrompt").is_none());
            assert_eq!(after[LIVE], unknown);
        }
        let read_step = |pos| {
            db.query_row(
                "SELECT accounting_json, detail_json FROM steps WHERE pos = ?1",
                [pos],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .unwrap()
        };
        assert_eq!(read_step(0), ("[19]".into(), r#"{"ttftSec":2}"#.into()));
        assert_eq!(read_step(1), ("[19]".into(), bad_detail.into()));
        assert_eq!(read_step(2), ("[19]".into(), unknown_detail.into()));
        let stored_meta: String = db
            .query_row(
                "SELECT meta_json FROM conversations WHERE cascade_id = ?1",
                [LIVE],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_meta, bad_meta);

        db.execute("UPDATE steps SET detail_json = ?1 WHERE pos = 1", [&detail])
            .unwrap();
        let error = sweep(home, || Ok(false)).err().unwrap().to_string();
        assert!(error.contains(&format!("invalid step details for {GONE}")));
        assert_eq!(read_step(1), read_step(0));
        assert_eq!(read_step(2), ("[19]".into(), unknown_detail.into()));
        db.execute("UPDATE steps SET detail_json = ?1 WHERE pos = 2", [&detail])
            .unwrap();
        db.execute(
            "UPDATE conversations SET meta_json = ?2 WHERE cascade_id = ?1",
            params![LIVE, row.to_string()],
        )
        .unwrap();
        assert!(matches!(
            sweep(home, || Ok(false)).unwrap(),
            CacheCleanup::Complete
        ));
        assert_eq!(read_step(1), read_step(0));
        assert_eq!(read_step(2), read_step(0));
    }

    #[test]
    fn sweeps_sqlite_and_backup_without_changing_live_sessions_or_usage() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let cli = home.join(".gemini/antigravity-cli");
        let data = panel_data(&cli);
        let other = home.join(".cc-switch/agy/work/antigravity-cli/conversations");
        fs::create_dir_all(cli.join("conversations")).unwrap();
        fs::create_dir_all(other.parent().unwrap().join("brain")).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join(format!("{LIVE}.pb")), [1]).unwrap();
        let path = data.join(LEDGER);
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE ledger_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO ledger_meta VALUES ('schema_version', '1'), ('ledger_epoch', '1');
             CREATE TABLE conversations (cascade_id TEXT PRIMARY KEY, lower_id TEXT NOT NULL UNIQUE,
                 is_archived INTEGER NOT NULL, step_count INTEGER NOT NULL, write_seq INTEGER NOT NULL,
                 updated_at_ms INTEGER NOT NULL, meta_json TEXT NOT NULL);
             CREATE TABLE steps (cascade_id TEXT NOT NULL, pos INTEGER NOT NULL,
                 accounting_json TEXT NOT NULL, detail_json TEXT, PRIMARY KEY (cascade_id, pos));",
        )
        .unwrap();
        let meta = json!({"title":"private title", "appSource":"cli", "swarmMeta":{"title":"private swarm"},
            "workspaceUri":"file:///privateworkspace",
            "remoteIncMeta":{"trajectoryMetadata":{"subagentSpec":{"role":"private question"}}}});
        let accounting = "[1,1794124800000,0,\"M\",\"\",\"\",\"\",\"\",null,19,3,7,1,6]";
        let details = json!({"turnPrompt":"private prompt", "turnPromptClean":"clean prompt",
            "userPrompt":"private user prompt", "ttftSec":2});
        for id in [GONE, LIVE] {
            db.execute(
                "INSERT INTO conversations VALUES (?1, ?1, 1, 1, 2, 3, ?2)",
                params![id, meta.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO steps VALUES (?1, 0, ?2, ?3)",
                params![id, accounting, details.to_string()],
            )
            .unwrap();
        }
        drop(db);
        let mut backup_row = meta.clone();
        check_cli_search(home, &data, true);
        backup_row["steps"] = json!([{"turnPrompt":"old prompt", "inputTokens":19}]);
        let backup = data.join(BACKUP);
        fs::write(
            &backup,
            json!({GONE:backup_row, LIVE:backup_row}).to_string(),
        )
        .unwrap();

        let brain = cli.join("brain");
        fs::create_dir_all(&brain).unwrap();
        let key = format!("cli:{GONE}");
        let deep_step = json!({"ts":"2026-12-01T10:00:00Z", "inp":40, "out":2});
        let deep = json!({"perConvo":{&key:{"entries":[&deep_step,&deep_step]}},
            "titleMap":{&key:"old CLI title"}});
        fs::write(brain.join(DEEP_STATS), deep.to_string()).unwrap();

        assert!(matches!(
            sweep(home, || Ok(true)).unwrap(),
            CacheCleanup::Pending
        ));
        let sources = Sources {
            cli: true,
            live: [LIVE.to_owned()].into(),
            ..Default::default()
        };
        assert!(clean_sqlite(
            &path.canonicalize().unwrap(),
            &sources,
            || Ok(true),
            &mut BTreeSet::new(),
        )
        .unwrap()
        .is_none());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("BEGIN").unwrap();
        let still_private: String = db
            .query_row(
                "SELECT meta_json FROM conversations WHERE cascade_id = ?1",
                [GONE],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(still_private, meta.to_string());
        assert!(matches!(
            sweep(home, || Ok(false)).unwrap(),
            CacheCleanup::Pending
        ));
        let after = read_cache(&backup);
        assert_eq!(after[GONE]["title"], DELETED);
        assert_eq!(after[LIVE], backup_row);
        drop(db);
        for _ in 0..2 {
            assert!(matches!(
                sweep(home, || Ok(false)).unwrap(),
                CacheCleanup::Complete
            ));
        }
        let db = Connection::open(&path).unwrap();
        for id in [GONE, LIVE] {
            let (stored_meta, stored_details, stored_accounting): (String, String, String) = db
                .query_row(
                    "SELECT meta_json, detail_json, accounting_json FROM conversations
                     JOIN steps USING (cascade_id) WHERE cascade_id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(stored_accounting, accounting);
            if id == GONE {
                let mut redacted = meta.clone();
                redacted["title"] = json!(DELETED);
                redacted["archived"] = true.into();
                redacted["swarmMeta"] = json!({});
                redacted.as_object_mut().unwrap().remove("remoteIncMeta");
                assert_eq!(
                    serde_json::from_str::<Value>(&stored_meta).unwrap(),
                    redacted
                );
                assert_eq!(
                    serde_json::from_str::<Value>(&stored_details).unwrap(),
                    json!({"ttftSec":2})
                );
            } else {
                assert_eq!(stored_meta, meta.to_string());
                assert_eq!(stored_details, details.to_string());
            }
        }
        let epoch: String = db
            .query_row(
                "SELECT value FROM ledger_meta WHERE key = 'ledger_epoch'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(epoch, "2");
        let after = read_cache(&backup);
        assert_eq!(after[GONE]["title"], DELETED);
        assert_eq!(after[GONE]["steps"][0], json!({"inputTokens":19}));
        assert!(after[GONE].get("remoteIncMeta").is_none());
        assert_eq!(after[LIVE], backup_row);

        let after = read_cache(&brain.join(DEEP_STATS));
        assert_eq!(after["titleMap"][&key], DELETED);
        assert_eq!(after["perConvo"], deep["perConvo"]);
        check_cli_history(home, &data, &["--include-deleted"], 84);
        check_cli_search(home, &data, false);

        // A SQLite orphan does not authorize masking an IDE record in the migration backup
        backup_row["appSource"] = "ide".into();
        let ide_backup = json!({GONE:backup_row}).to_string();
        fs::write(&backup, &ide_backup).unwrap();
        sweep(home, || Ok(false)).unwrap();
        assert_eq!(fs::read_to_string(backup).unwrap(), ide_backup);
    }

    #[test]
    fn scrubs_search_without_losing_usage_or_exposing_protected_sessions() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().canonicalize().unwrap().join(LEDGER);
        let db = open_test_ledger(&path);
        db.execute_batch(
            "INSERT INTO ledger_meta VALUES ('ledger_epoch', '1');
             ALTER TABLE conversations ADD COLUMN lower_id TEXT;
             ALTER TABLE conversations ADD COLUMN write_seq INTEGER DEFAULT 3;
             CREATE TABLE session_search_docs (
                doc_id INTEGER PRIMARY KEY, lower_id TEXT UNIQUE, app_source TEXT,
                title TEXT, workspace_path TEXT, prompts_text TEXT, prompt_turns_json TEXT,
                artifact_names TEXT, is_archived INTEGER, is_redacted INTEGER, source_write_seq INTEGER
             );
             CREATE VIRTUAL TABLE session_search_fts USING fts5(
                title, prompts_text, artifact_names, workspace_path,
                content='session_search_docs', content_rowid='doc_id', tokenize='trigram'
             );
             CREATE TRIGGER session_search_docs_au AFTER UPDATE ON session_search_docs BEGIN
                INSERT INTO session_search_fts(session_search_fts, rowid, title, prompts_text, artifact_names, workspace_path)
                VALUES ('delete', old.doc_id, old.title, old.prompts_text, old.artifact_names, old.workspace_path);
             END;",
        )
        .unwrap();
        let ide = "00000000-0000-4000-8000-000000000003";
        let orphan = "00000000-0000-4000-8000-000000000004";
        for (id, source, word) in [
            (GONE, "cli", "retired"),
            (LIVE, "cli", "current"),
            (ide, "ide", "unselected"),
            (orphan, "app", "leftover"),
        ] {
            if id != orphan {
                let meta = json!({"appSource":source, "title":"已删除会话 / Deleted session",
                    "workspaceUri":"file:///private", "archived":true});
                db.execute(
                    "INSERT INTO conversations VALUES (upper(?1), 1, ?2, ?1, 3)",
                    params![id, meta.to_string()],
                )
                .unwrap();
                db.execute(
                    "INSERT INTO steps VALUES (upper(?1), 0, '[19]', '{}')",
                    [id],
                )
                .unwrap();
            }
            db.execute(
                "INSERT INTO session_search_docs VALUES (NULL, ?1, ?2, ?3, '/private', ?3, '[[0,7,1]]',
                 'plan.txt', 0, 0, 1)",
                params![id, source, word],
            ).unwrap();
        }
        db.execute(
            "INSERT INTO session_search_fts(session_search_fts) VALUES ('rebuild')",
            [],
        )
        .unwrap();
        let sources = Sources {
            cli: true,
            live: [LIVE.to_owned()].into(),
            deleted: [GONE, LIVE, ide, orphan].map(str::to_owned).into(),
            ..Default::default()
        };
        let clean = |running| clean_sqlite(&path, &sources, running, &mut BTreeSet::new());
        let hits = |word: &str| {
            db.query_row(
                "SELECT count(*) FROM session_search_fts WHERE session_search_fts MATCH ?1",
                [word],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert!(clean(|| Ok(true)).unwrap().is_none());
        assert_eq!(hits("retired"), 1);
        assert_eq!(hits("leftover"), 1);
        for _ in 0..2 {
            clean(|| Ok(false)).unwrap().unwrap();
            assert_eq!(hits("retired"), 0);
            assert_eq!(hits("leftover"), 0);
            assert_eq!(hits("current"), 1);
            assert_eq!(hits("unselected"), 1);
            assert!(db.query_row(
                "SELECT title='' AND prompts_text='' AND workspace_path='' AND artifact_names=''
                 AND prompt_turns_json='[]' AND is_redacted=1 AND is_archived=1 AND source_write_seq=3
                 FROM session_search_docs WHERE lower_id=?1", [GONE], |row| row.get::<_, bool>(0)
            ).unwrap());
            assert_eq!(
                db.query_row(
                    "SELECT value FROM ledger_meta WHERE key='ledger_epoch'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "2"
            );
            assert_eq!(
                db.query_row(
                    "SELECT accounting_json FROM steps WHERE cascade_id=upper(?1)",
                    [GONE],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
                "[19]"
            );
        }
        // An unknown index layout must roll back the plaintext and epoch updates
        db.execute_batch(
            "DROP TRIGGER session_search_docs_au; DROP TABLE session_search_fts;
            CREATE TABLE session_search_fts(session_search_fts TEXT);
            UPDATE session_search_docs SET prompts_text='stale' WHERE is_redacted=1;",
        )
        .unwrap();
        assert!(clean(|| Ok(false)).is_err());
        assert!(db.query_row(
            "SELECT prompts_text='stale' AND (SELECT value FROM ledger_meta WHERE key='ledger_epoch')='2'
             FROM session_search_docs WHERE lower_id=?1", [GONE], |row| row.get::<_, bool>(0)
        ).unwrap());
        // The plugin can also store substring search documents without FTS5
        db.execute_batch("DROP TABLE session_search_fts").unwrap();
        clean(|| Ok(false)).unwrap().unwrap();
        assert_eq!(
            db.query_row(
                "SELECT prompts_text FROM session_search_docs WHERE lower_id=?1",
                [GONE],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            ""
        );
    }

    #[test]
    fn archives_unverified_records_without_losing_usage_or_attribution() {
        let (mut row, archive) = fixture();
        row["subagentSpec"] = json!({"typeName":" Side_Question ", "initialPrompt":"private prompt",
            "role":"private role","model":"retained"});
        let mut entries = Map::from_iter([
            (GONE.into(), row.clone()),
            (LIVE.into(), row.clone()),
            (history_key(GONE), archive.clone()),
            ("future:entry".into(), json!([1])),
        ]);
        let sources = Sources {
            live: [LIVE.into()].into(),
            cli: true,
            external_complete: true,
            ..Sources::default()
        };
        assert!(clean_records(&mut entries, &sources, &BTreeSet::new(), false).0);
        let mut expected = row.clone();
        expected["title"] = DELETED.into();
        expected["archived"] = true.into();
        expected["subagentSpec"] = json!({"typeName":" Side_Question ", "model":"retained"});
        expected["swarmMeta"]
            .as_object_mut()
            .unwrap()
            .remove("title");
        let step = expected["steps"][0].as_object_mut().unwrap();
        step.remove("turnPrompt");
        step.remove("turnPromptClean");
        assert_eq!(entries[GONE], expected);
        assert_eq!(entries[LIVE], row);
        assert_eq!(entries[&history_key(GONE)], archive);
        assert_eq!(entries["future:entry"], json!([1]));
        assert!(!clean_records(&mut entries, &sources, &BTreeSet::new(), false).0);
    }

    #[test]
    fn bridge_copies_protect_shared_records_without_cleaning_bridge_caches() {
        for store in [
            ".t3/userdata/providers/antigravity/demo/antigravity-acp",
            ".local/state/magpie-agy-bridge/agy-home/antigravity-cli",
        ] {
            let temp = tempfile::tempdir().unwrap();
            let home = &temp.path().canonicalize().unwrap();
            let cli = home.join(".gemini/antigravity-cli");
            fs::create_dir_all(cli.join("conversations")).unwrap();
            let bridge = home.join(store);
            fs::create_dir_all(bridge.join("conversations")).unwrap();
            fs::write(bridge.join(format!("conversations/{LIVE}.pb")), b"copy").unwrap();
            let cache = panel_data(&cli).join(CACHE);
            let other = panel_data(&bridge).join(CACHE);
            let (record, _) = fixture();
            let entries = json!({LIVE:record, GONE:record});
            for file in [&cache, &other] {
                fs::write(file, entries.to_string()).unwrap();
            }
            sweep(home, || Ok(false)).unwrap();
            let after = read_cache(&cache);
            assert_eq!(after[LIVE], record);
            assert_eq!(after[GONE]["title"], DELETED);
            assert_eq!(read_cache(&other), entries);
        }
    }

    #[test]
    fn keeps_monitor_history_when_the_legacy_ide_still_indexes_the_session() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let data = panel_data(&home.join(".gemini/antigravity-cli"));
        fs::create_dir_all(home.join(".gemini/antigravity-cli/conversations")).unwrap();
        let ide = home.join(".gemini/antigravity-ide");
        fs::create_dir(&ide).unwrap();
        let mut index = vec![10, 40, 10, 36];
        index.extend_from_slice(LIVE.as_bytes());
        index.extend([18, 0]);
        fs::write(ide.join("agyhub_summaries_proto.pb"), index).unwrap();
        let row = json!({"title":"Still indexed", "appSource":"cli", "diskMtimeMs":1});
        let cache = data.join(CACHE);
        fs::write(&cache, json!({LIVE:row, GONE:row}).to_string()).unwrap();
        sweep(home, || Ok(false)).unwrap();
        let after = read_cache(&cache);
        assert_eq!(after[LIVE], row);
        assert_eq!(after[GONE]["title"], DELETED);
    }

    #[test]
    fn cleans_a_vscode_session_only_when_it_was_selected() {
        let (mut row, _) = fixture();
        row["appSource"] = "ide".into();
        let dir = PathBuf::from("app/conversations");
        row["localStoreDirs"] = json!([dir]);
        let mut entries = Map::from_iter([(GONE.into(), row.clone())]);
        let mut sources = Sources {
            deleted: [GONE.to_owned()].into(),
            dirs: [dir].into(),
            app: true,
            ..Sources::default()
        };
        let ledger_ids = BTreeSet::from([GONE.to_owned()]);
        for ids in [&BTreeSet::new(), &ledger_ids] {
            assert!(!clean_records(&mut entries, &sources, ids, false).0);
            assert_eq!(entries[GONE], row);
        }
        sources.selected.insert(GONE.to_owned());
        assert!(clean_records(&mut entries, &sources, &BTreeSet::new(), false).0);
        assert_eq!(entries[GONE]["title"], DELETED);
        assert!(entries[GONE]["steps"][0].get("turnPrompt").is_none());
        row["appSource"] = "ssh".into();
        entries.insert(GONE.into(), row);
        assert!(!clean_records(&mut entries, &sources, &ledger_ids, false).0);
    }

    #[test]
    fn a_truncated_emoji_in_another_record_does_not_block_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join(CACHE);
        let (row, _) = fixture();
        let live = row.to_string().replace("private title", r"cut \ud83d…");
        fs::write(&path, format!(r#"{{"{GONE}":{row},"{LIVE}":{live}}}"#)).unwrap();
        let sources = Sources {
            live: [LIVE.into()].into(),
            cli: true,
            external_complete: true,
            ..Sources::default()
        };
        let cleaned = clean_json_cache(
            &path,
            &sources,
            &BTreeSet::new(),
            false,
            &mut BTreeSet::new(),
            || Ok(false),
        );
        assert!(matches!(cleaned.unwrap(), CacheCleanup::Complete));
        let after = read_cache(&path);
        assert_eq!(after[GONE]["title"], DELETED);
        assert_eq!(after[LIVE]["title"], "cut \u{fffd}…");
        assert_eq!(after[LIVE]["steps"], row["steps"]);
    }

    #[test]
    fn retires_only_an_exact_usage_copy_with_the_same_attribution() {
        let (row, archive) = fixture();
        let sources = Sources {
            cli: true,
            external_complete: true,
            ..Sources::default()
        };
        let key = history_key(GONE);
        for (field, value) in [
            ("inputTokens", json!(1)),
            ("accountName", json!("other")),
            ("createdAtMs", json!(0)),
            ("modelKey", json!("other")),
            ("outputTokens", json!(1)),
        ] {
            let mut bad = archive.clone();
            bad[0]["steps"][0][field] = value;
            let mut entries =
                Map::from_iter([(GONE.into(), row.clone()), (key.clone(), bad.clone())]);
            assert!(clean_records(&mut entries, &sources, &BTreeSet::new(), true).0);
            assert_eq!(entries[GONE]["title"], DELETED);
            assert_eq!(entries[&key], bad);
        }
        assert!(!covers_usage(&row, &json!([{"steps":[]}])));
        let mut entries = Map::from_iter([
            (GONE.to_uppercase(), row.clone()),
            (key.clone(), archive.clone()),
        ]);
        assert!(clean_records(&mut entries, &sources, &BTreeSet::new(), true).0);
        assert_eq!(entries, Map::from_iter([(key.clone(), archive.clone())]));
        assert!(!clean_records(&mut entries, &sources, &BTreeSet::new(), true).0);
        for grouped in [true, false] {
            entries.insert(GONE.into(), row.clone());
            if grouped {
                entries.get_mut(GONE).unwrap()["rootConversationId"] = LIVE.into();
            }
            let external = if grouped {
                HashSet::new()
            } else {
                [GONE.into()].into()
            };
            let overlapping = Sources {
                cli: true,
                external_complete: true,
                external,
                ..Sources::default()
            };
            clean_records(&mut entries, &overlapping, &BTreeSet::new(), true);
            assert!(entries.contains_key(GONE));
        }
    }
    #[test]
    #[ignore = "requires Node and checkouts of the original and archive-capable Usage Monitor readers"]
    fn real_readers_keep_the_same_usage_and_cost() {
        use std::process::Command;
        for (variable, capable) in [
            ("USAGE_MONITOR_LEGACY_SRC", false),
            ("USAGE_MONITOR_ARCHIVE_SRC", true),
        ] {
            let source = PathBuf::from(std::env::var_os(variable).expect(variable))
                .canonicalize()
                .unwrap();
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            let plugin = home.join(PLUGIN);
            let backend = plugin.join("sidecars/panel/backend");
            fs::create_dir_all(&backend).unwrap();
            fs::copy(source.join("plugin.json"), plugin.join("plugin.json")).unwrap();
            for file in ["config.mjs", "usage-aggregator.mjs"] {
                fs::copy(
                    source.join("sidecars/panel/backend").join(file),
                    backend.join(file),
                )
                .unwrap();
            }
            assert_eq!(reads_history(home), capable);
            let root = home.join(".gemini/antigravity-cli");
            let data = panel_data(&root);
            fs::create_dir_all(root.join("conversations")).unwrap();
            let (row, archive) = fixture();
            let before = json!({GONE:row, (history_key(GONE)):archive});
            let original = home.join("before.json");
            let cache = data.join(CACHE);
            fs::write(&original, serde_json::to_vec(&before).unwrap()).unwrap();
            fs::copy(&original, &cache).unwrap();
            clean(
                home,
                &Cleaned {
                    root,
                    ids: [GONE.to_owned()].into(),
                },
                &[GONE.to_owned()].into(),
                || Ok(false),
            )
            .unwrap();
            let after = read_cache(&cache);
            assert_eq!(after.get(GONE).is_none(), capable);
            assert_eq!(after[history_key(GONE)], archive);
            let script = r#"
                import assert from 'node:assert/strict';
                import {readFileSync} from 'node:fs';
                import {backendHarness} from './sidecars/panel/test/backend-harness.mjs';
                const reports = [];
                for (const file of process.argv.slice(1)) {
                    const h = backendHarness({cache:JSON.parse(readFileSync(file)),clock:()=>1794124805000});
                    const totals = [];
                    for (const range of ['all','24h','7d']) {
                        const report = await h.buildTelemetryPayloadInternal('',true,{range});
                        assert.equal(report.consumption.account.totalTokens, 100000);
                        assert.ok(report.consumption.account.costUsd > 0);
                        totals.push(report.consumption.account);
                        for (const [name, preset] of Object.entries(report.consumption.presets)) {
                            assert.ok(preset.account);
                            totals.push([name, preset.account]);
                        }
                    }
                    reports.push(JSON.stringify(totals));
                }
                assert.equal(reports[0],reports[1]);
            "#;
            assert!(Command::new("node")
                .current_dir(source)
                .args(["--input-type=module", "-e", script])
                .arg(original)
                .arg(cache)
                .status()
                .unwrap()
                .success());
        }
    }
}
