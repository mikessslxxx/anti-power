//! Remove deleted sessions from Cockpit Tools' per-source v6 scan cache

use super::antigravity_store::{checked_file, is_t3_store};
use super::cleanup_extras::Cleaned;
use super::usage_monitor::CacheCleanup;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use std::collections::BTreeSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

// Match AntigravityScanner::cache_file_path, including canonical T3 paths
fn relative_cache(home: &Path, source: &Path) -> Result<Option<PathBuf>> {
    let mut dir = PathBuf::from("antigravity_token_usage");
    let mut hash = DefaultHasher::new();
    if is_t3_store(source) {
        dir.push("t3_cache");
        source.canonicalize()?.to_string_lossy().hash(&mut hash);
    } else {
        if source == home.join(".gemini/antigravity-cli") {
            dir.push("cli_cache");
        } else if source != home.join(".gemini/antigravity") {
            return Ok(None);
        }
        source.to_string_lossy().hash(&mut hash);
    }
    Ok(Some(dir.join(format!(
        "scan-cache-v6-{:016x}.sqlite",
        hash.finish()
    ))))
}

pub(super) fn clean(
    home: &Path,
    group: &Cleaned,
    running: fn() -> Result<bool>,
) -> Result<CacheCleanup> {
    if group.ids.is_empty() {
        return Ok(CacheCleanup::Complete);
    }
    let Some(relative) = relative_cache(home, &group.root)? else {
        return Ok(CacheCleanup::Complete);
    };
    // The first scan can still be in memory before either cache file exists
    if running()? {
        return Ok(CacheCleanup::Pending);
    }
    // Check both physical names independently without following the migration alias
    for base in [".cockpit_tools", ".antigravity_cockpit"] {
        let dir = home.join(base);
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.file_type().is_symlink() => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            _ => {}
        }
        let Some(path) = checked_file(home, &Path::new(base).join(&relative))? else {
            continue;
        };
        if !purge(&path, &group.ids, running)? {
            return Ok(CacheCleanup::Pending);
        }
    }
    Ok(CacheCleanup::Complete)
}

fn purge(path: &Path, ids: &BTreeSet<String>, running: fn() -> Result<bool>) -> Result<bool> {
    let dir = path.parent().ok_or("Invalid Cockpit cache directory")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid cache name")?;
    for suffix in ["-wal", "-shm", "-journal"] {
        checked_file(dir, &format!("{name}{suffix}"))?;
    }
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_secs(2))?;
    db.pragma_update(None, "trusted_schema", false)?;
    db.pragma_update(None, "secure_delete", true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let schema_ok: bool = tx.query_row(
        "SELECT (SELECT group_concat(name) FROM pragma_table_info('conversation'))
            = 'id,payload,checkpoint_kind,checkpoint'
         AND (SELECT group_concat(name) FROM pragma_table_info('auxiliary')) = 'id,data'
         AND NOT EXISTS (SELECT 1 FROM sqlite_schema WHERE type IN ('trigger','view')
             OR (type='table' AND name NOT IN ('conversation','auxiliary')))
         AND NOT EXISTS (SELECT 1 FROM auxiliary WHERE id != 1 OR length(data) > 16777216)",
        [],
        |row| row.get(0),
    )?;
    if !schema_ok {
        return Err("Unrecognized Cockpit v6 cache layout".into());
    }
    let keys: BTreeSet<_> = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
    let data: Option<Vec<u8>> = tx
        .query_row("SELECT data FROM auxiliary WHERE id=1", [], |r| r.get(0))
        .optional()?;
    if let Some(data) = data {
        let mut aux: Value = serde_json::from_slice(&data)?;
        if aux["schemaVersion"] != 5 {
            return Err("Unsupported Cockpit metadata version".into());
        }
        let mut changed = false;
        for key in ["annotations", "rpcSessions", "swarmDirs"] {
            let map = aux[key].as_object_mut().ok_or("Invalid Cockpit metadata")?;
            let before = map.len();
            map.retain(|id, _| !keys.contains(&id.to_ascii_lowercase()));
            changed |= before != map.len();
        }
        let directories = aux["swarmDirs"]
            .as_object_mut()
            .ok_or("Invalid Cockpit swarm metadata")?;
        for entry in directories.values_mut() {
            if entry["cid"]
                .as_str()
                .is_some_and(|id| keys.contains(&id.to_ascii_lowercase()))
            {
                entry["cid"] = Value::Null;
                changed = true;
            }
            let workers = entry
                .get_mut("w")
                .and_then(Value::as_array_mut)
                .ok_or("Invalid Cockpit worker list")?;
            let before = workers.len();
            workers.retain(|worker| {
                !worker["wid"]
                    .as_str()
                    .is_some_and(|id| keys.contains(&id.to_ascii_lowercase()))
            });
            changed |= before != workers.len();
        }
        if changed {
            tx.execute(
                "UPDATE auxiliary SET data=?1 WHERE id=1",
                [serde_json::to_vec(&aux)?],
            )?;
        }
    }
    {
        let mut remove = tx.prepare("DELETE FROM conversation WHERE id=?1 COLLATE NOCASE")?;
        for id in keys {
            remove.execute([id])?;
        }
    }
    if running()? {
        return Ok(false);
    }
    tx.commit()?;
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    Ok(busy == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_clean::{delete_with_indexes, replay_extras};
    use crate::commands::antigravity_store::{APP_DATA, DESKTOP, METADATA, RPC_CACHE, T3};
    use crate::commands::deletion_preview::preview;
    use crate::commands::sessions::{CleanOptions, SessionRef};
    use serde_json::json;

    const TARGET: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const KEEP: &str = "bbbbbbbb-0000-4000-8000-000000000002";

    fn fixture(home: &Path, source: &str) -> (Cleaned, PathBuf) {
        let root = home.join(source);
        fs::create_dir_all(&root).unwrap();
        let path = home
            .join(".antigravity_cockpit")
            .join(relative_cache(home, &root).unwrap().unwrap());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation(id TEXT PRIMARY KEY, payload BLOB NOT NULL,
                checkpoint_kind INTEGER, checkpoint BLOB);
            CREATE TABLE auxiliary(id INTEGER PRIMARY KEY, data BLOB NOT NULL)",
        )
        .unwrap();
        let aux = json!({
            "schemaVersion": 5, "annotations": {TARGET: {"t":"Test title"}, KEEP: {"t":"Keep"}},
            "rpcSessions": {TARGET: {"t":"Test RPC"}},
            "swarmDirs": {KEEP: {"cid":TARGET, "w":[{"wid":TARGET}, {"wid":KEEP}]}},
            "dynamicEnumMap": {"one":"model"}
        });
        db.execute(
            "INSERT INTO auxiliary VALUES(1,?1)",
            [serde_json::to_vec(&aux).unwrap()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO conversation VALUES(?1,x'00',1,x'aa'),(?2,x'01',NULL,NULL)",
            [TARGET, KEEP],
        )
        .unwrap();
        (
            Cleaned {
                root,
                ids: BTreeSet::from([TARGET.to_uppercase()]),
            },
            path,
        )
    }

    fn count(path: &Path) -> i64 {
        Connection::open(path)
            .unwrap()
            .query_row("SELECT count(*) FROM conversation", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn keeps_other_sources_and_removes_only_target_usage_titles_and_worker_references() {
        let tmp = tempfile::tempdir().unwrap();
        let home = &tmp.path().canonicalize().unwrap();
        let (group, file) = fixture(home, ".gemini/antigravity");
        let (_, cli) = fixture(home, ".gemini/antigravity-cli");
        let (_, t3) = fixture(
            home,
            ".t3/userdata/providers/antigravity/demo/antigravity-acp",
        );
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            home.join(".antigravity_cockpit"),
            home.join(".cockpit_tools"),
        )
        .unwrap();
        for _ in 0..2 {
            assert!(matches!(
                clean(home, &group, || Ok(false)).unwrap(),
                CacheCleanup::Complete
            ));
        }
        assert_eq!((count(&file), count(&cli), count(&t3)), (1, 2, 2));
        let db = Connection::open(file).unwrap();
        let bytes: Vec<u8> = db
            .query_row("SELECT data FROM auxiliary", [], |r| r.get(0))
            .unwrap();
        let aux: Value = serde_json::from_slice(&bytes).unwrap();
        assert!(!aux.to_string().contains(TARGET));
        assert_eq!(aux["annotations"][KEEP]["t"], "Keep");
        assert_eq!(aux["swarmDirs"][KEEP]["w"], json!([{"wid":KEEP}]));
        assert_eq!(aux["dynamicEnumMap"]["one"], "model");
    }

    fn delete_target(home: &Path, root: &Path, provider: &str, rpc_cache: bool) {
        let source = root.join("conversations").join(format!("{TARGET}.db"));
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        if provider == DESKTOP {
            fs::write(source.with_extension("pb"), b"sample").unwrap();
        }
        let selected = [SessionRef {
            provider_id: provider.into(),
            session_id: TARGET.into(),
            index_only: provider == T3,
            source_path: source.clone(),
        }];
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &preview(home, &selected),
            CleanOptions {
                cockpit: true,
                rpc_cache,
                ..Default::default()
            },
            |_| Ok(()),
            &|_, _, _| panic!("Unexpected change"),
        );
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert!(!source.with_extension("pb").exists());
    }

    #[test]
    fn replay_defers_busy_cache_then_rechecks_for_restored_sessions() {
        for restored in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let home = &tmp.path().canonicalize().unwrap();
            let (group, file) = fixture(home, ".gemini/antigravity");
            let root = group.root;
            let source = root.join("conversations").join(format!("{TARGET}.db"));
            delete_target(home, &root, DESKTOP, false);
            let busy = replay_extras(home, &root, false, || Ok(false), || Ok(true)).unwrap();
            assert!(busy.cockpit_cleanup_pending && busy.warnings.is_empty());
            assert_eq!(count(&file), 2);
            if restored {
                fs::write(source.with_extension("pb"), b"restored").unwrap();
            }
            let done = replay_extras(home, &root, false, || Ok(false), || Ok(false)).unwrap();
            assert!(!done.cockpit_cleanup_pending && done.warnings.is_empty());
            assert_eq!(count(&file), if restored { 2 } else { 1 });
            assert!(!fs::read_dir(root).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".anti-power-extras-")));
        }
    }

    #[test]
    fn rpc_retention_is_independent_of_cockpit_and_window_cleanup() {
        for remove_rpc in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let home = &tmp.path().canonicalize().unwrap();
            let (group, file) = fixture(home, ".gemini/antigravity");
            let rpc = group
                .root
                .join(RPC_CACHE)
                .join(TARGET)
                .join("manifest.json");
            let state = home.join(APP_DATA).join("app_storage.json");
            fs::create_dir_all(rpc.parent().unwrap()).unwrap();
            fs::create_dir_all(state.parent().unwrap()).unwrap();
            fs::write(&rpc, "{}").unwrap();
            let layout = format!("antigravity-multi-conversation-layout-v3-{TARGET}");
            fs::write(&state, json!({layout:"open"}).to_string()).unwrap();
            delete_target(home, &group.root, DESKTOP, remove_rpc);
            let done = replay_extras(home, &group.root, false, || Ok(false), || Ok(false)).unwrap();
            assert!(done.warnings.is_empty() && !done.cockpit_cleanup_pending);
            assert_eq!(rpc.exists(), !remove_rpc);
            assert_eq!(count(&file), 1);
            assert!(!fs::read_to_string(state).unwrap().contains(TARGET));
        }
    }

    #[test]
    fn first_cache_flush_can_arrive_after_deletion() {
        let tmp = tempfile::tempdir().unwrap();
        let home = &tmp.path().canonicalize().unwrap();
        let root = home.join(".gemini/antigravity");
        delete_target(home, &root, DESKTOP, false);
        let busy = replay_extras(home, &root, false, || Ok(false), || Ok(true)).unwrap();
        assert!(busy.warnings.is_empty() && busy.cockpit_cleanup_pending);
        let (_, file) = fixture(home, ".gemini/antigravity");
        let done = replay_extras(home, &root, false, || Ok(false), || Ok(false)).unwrap();
        assert!(done.warnings.is_empty() && !done.cockpit_cleanup_pending);
        assert_eq!(count(&file), 1);
    }

    #[test]
    fn t3_replay_distinguishes_an_empty_placeholder_from_a_restored_copy() {
        for restored in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let home = &tmp.path().canonicalize().unwrap();
            let (group, file) = fixture(
                home,
                ".t3/userdata/providers/antigravity/demo/antigravity-acp",
            );
            let root = &group.root;
            let index = root.join(METADATA);
            let placeholder = root.join(format!("conversations/{TARGET}.db"));
            fs::create_dir_all(index.parent().unwrap()).unwrap();
            fs::create_dir_all(placeholder.parent().unwrap()).unwrap();
            fs::write(&index, json!({"conversations":{TARGET:{}}}).to_string()).unwrap();
            fs::write(&placeholder, []).unwrap();
            delete_target(home, root, T3, false);
            assert!(!fs::read_to_string(&index).unwrap().contains(TARGET));
            assert!(placeholder.exists());
            if restored {
                fs::write(&placeholder, b"restored").unwrap();
            }
            let done = replay_extras(home, root, false, || Ok(false), || Ok(false)).unwrap();
            assert!(done.warnings.is_empty() && !done.cockpit_cleanup_pending);
            assert_eq!(count(&file), if restored { 2 } else { 1 });
        }
    }

    #[test]
    fn refuses_unknown_metadata_and_rolls_back_if_cockpit_starts() {
        let tmp = tempfile::tempdir().unwrap();
        let home = &tmp.path().canonicalize().unwrap();
        let (group, file) = fixture(home, ".gemini/antigravity");
        assert!(matches!(
            clean(home, &group, || Ok(true)).unwrap(),
            CacheCleanup::Pending
        ));
        assert!(!purge(&file, &group.ids, || Ok(true)).unwrap());
        assert_eq!(count(&file), 2);
        for invalid in [
            json!({}),
            json!({"schemaVersion":5, "annotations":{}, "rpcSessions":{}, "swarmDirs":{KEEP:"invalid"}}),
        ] {
            Connection::open(&file)
                .unwrap()
                .execute(
                    "UPDATE auxiliary SET data=?1",
                    [serde_json::to_vec(&invalid).unwrap()],
                )
                .unwrap();
            assert!(clean(home, &group, || Ok(false)).is_err());
            assert_eq!(count(&file), 2);
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_cache_files() {
        let tmp = tempfile::tempdir().unwrap();
        let home = &tmp.path().canonicalize().unwrap();
        let (group, file) = fixture(home, ".gemini/antigravity");
        let other = tmp.path().join("unrelated.sqlite");
        fs::rename(&file, &other).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        assert!(clean(home, &group, || Ok(false)).is_err());
        assert_eq!(count(&other), 2);
    }
}
