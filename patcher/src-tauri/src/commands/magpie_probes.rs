//! Locate Magpie's agy store and validate empty model probes

use super::antigravity_clean::{
    has_column, require_matching_artifact_spelling, session_files, store_read_lock,
};
use super::antigravity_scan::{
    has_conversation_data, history_matches, open_db, require_idle_store,
};
use super::antigravity_store::{checked_file, checked_path, valid_id, INDEX_DB};
use super::index_only::require_empty_path;
use super::sessions::MagpieProbePreview;
use super::subagents::AgentMetadata;
use rusqlite::Connection;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn root(home: &Path) -> Result<Option<PathBuf>> {
    resolve_root(
        home,
        std::env::var_os("AGY_BRIDGE_GEMINI_DIR").as_deref(),
        std::env::var_os("XDG_STATE_HOME").as_deref(),
    )
}

fn resolve_root(
    home: &Path,
    bridge_dir: Option<&OsStr>,
    state_home: Option<&OsStr>,
) -> Result<Option<PathBuf>> {
    let (base, relative) = if let Some(dir) = bridge_dir.filter(|dir| !dir.is_empty()) {
        if matches!(
            dir.to_ascii_lowercase().to_str(),
            Some("default" | "0" | "false" | "off" | "no" | "disabled")
        ) {
            return Ok(None);
        }
        let dir = Path::new(dir);
        if !dir.is_absolute() {
            return Err("AGY_BRIDGE_GEMINI_DIR must be an absolute path".into());
        }
        (dir, "antigravity-cli")
    } else if let Some(state) = state_home
        .map(Path::new)
        .filter(|state| state.is_absolute())
    {
        (state, "magpie-agy-bridge/agy-home/antigravity-cli")
    } else {
        (
            home,
            ".local/state/magpie-agy-bridge/agy-home/antigravity-cli",
        )
    };
    let Some(store) = checked_path(base, Path::new(relative))? else {
        return Ok(None);
    };
    if !store.is_dir() {
        return Err("Expected a Magpie session store directory".into());
    }
    let store = store.canonicalize()?;
    // Skip stores shared with normal CLI or CC Switch
    let normal_cli = home.join(".gemini/antigravity-cli");
    let cc_switch = home.join(".cc-switch/agy");
    if normal_cli.canonicalize().is_ok_and(|path| path == store)
        || cc_switch
            .canonicalize()
            .is_ok_and(|path| store.starts_with(path))
    {
        return Ok(None);
    }
    Ok(Some(store))
}

pub(super) fn preview(store: PathBuf) -> Result<MagpieProbePreview> {
    let _lock = store_read_lock(&store)?;
    require_idle_store(&store)?;
    let mut ids = Vec::new();
    if let Some(index) = checked_file(&store, INDEX_DB)? {
        let candidates = probe_ids(&open_db(&index)?)?;
        ids.extend(
            without_history(&store, candidates)?
                .into_iter()
                .filter(|id| {
                    require_matching_artifact_spelling(&store, &BTreeSet::from([id.clone()]))
                        .is_ok()
                        && require_empty_artifacts(&store, id).is_ok()
                }),
        );
    }
    Ok(MagpieProbePreview { store, ids })
}

pub(super) fn require_probes(root: &Path, db: &Connection, ids: &BTreeSet<String>) -> Result<()> {
    let candidates = without_history(root, ids.intersection(&probe_ids(db)?).cloned().collect())?;
    for id in ids {
        if !candidates.contains(id) {
            return Err(format!("Session {id} is no longer an empty Magpie model probe").into());
        }
        require_empty_artifacts(root, id)?;
    }
    Ok(())
}

fn probe_ids(db: &Connection) -> Result<BTreeSet<String>> {
    let mut query = db.prepare(
        "WITH unique_ids AS (
             SELECT lower(conversation_id) AS id FROM conversation_summaries
             GROUP BY lower(conversation_id) HAVING COUNT(*) = 1
         )
         SELECT probe.* FROM conversation_summaries AS probe
         JOIN unique_ids ON unique_ids.id = lower(probe.conversation_id)
         WHERE probe.step_count = 0 AND probe.last_user_input_step_index = -1
           AND probe.title = '' AND probe.preview = ''
           AND probe.nesting_depth = 0 AND probe.parent_conversation_id = ''
           AND probe.workspace_uris LIKE '%magpie-agy-models-%'
           AND unique_ids.id NOT IN (
               SELECT lower(parent_conversation_id) FROM conversation_summaries
               WHERE parent_conversation_id IS NOT NULL AND parent_conversation_id != ''
           )",
    )?;
    let mut rows = query.query([])?;
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get("conversation_id")?;
        if valid_id(&id) && probe_workspace(&row.get::<_, String>("workspace_uris")?) {
            let (metadata, parsed) = AgentMetadata::from_summary(row, &id);
            if parsed.is_ok() && !metadata.is_fork() {
                ids.insert(id);
            }
        }
    }
    if has_column(db, "conversation_parents", "parent_id")? {
        let mut links = db.prepare(
            "SELECT conversation_id, parent_id FROM conversation_parents
             WHERE parent_id IS NOT NULL AND parent_id != ''",
        )?;
        let mut rows = links.query([])?;
        let mut linked = HashSet::new();
        while let Some(row) = rows.next()? {
            for column in [0, 1] {
                if let Some(id) = row.get::<_, Option<String>>(column)? {
                    linked.insert(id.to_ascii_lowercase());
                }
            }
        }
        ids.retain(|id| !linked.contains(&id.to_ascii_lowercase()));
    }
    Ok(ids)
}

fn probe_workspace(value: &str) -> bool {
    let Ok(uris) = serde_json::from_str::<Vec<String>>(value) else {
        return false;
    };
    let mut name = None;
    !uris.is_empty()
        && uris.iter().all(|uri| {
            let Some(path) = tauri::Url::parse(uri)
                .ok()
                .and_then(|url| url.to_file_path().ok())
            else {
                return false;
            };
            let Some(suffix) = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("magpie-agy-models-"))
            else {
                return false;
            };
            // macOS can record both /var and /private/var for the same workspace
            suffix.len() == 6
                && suffix.bytes().all(|byte| byte.is_ascii_alphanumeric())
                && name.get_or_insert_with(|| suffix.to_owned()).as_str() == suffix
        })
}

fn without_history(root: &Path, mut candidates: BTreeSet<String>) -> Result<BTreeSet<String>> {
    let keys: HashSet<_> = candidates
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let protected = history_matches(root, &keys)?;
    candidates.retain(|id| !protected.contains(&id.to_ascii_lowercase()));
    Ok(candidates)
}

fn require_empty_artifacts(root: &Path, id: &str) -> Result<()> {
    let relative = format!("conversations/{id}.db");
    let nonempty_db = checked_file(root, &relative)?
        .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.len() > 0));
    for path in session_files(root, &BTreeSet::from([id.to_owned()]))? {
        if nonempty_db.as_ref() == Some(&path) {
            let db = open_db(&path)?;
            if !empty_database(&db, id)? {
                return Err(format!("Session data is present at {}", path.display()).into());
            }
        } else if !(path.starts_with(root.join("presence"))
            || nonempty_db.is_some()
                && matches!(
                    path.extension().and_then(|ext| ext.to_str()),
                    Some("db-wal" | "db-shm")
                ))
        {
            require_empty_path(&path)?;
        }
    }
    Ok(())
}

fn empty_database(db: &Connection, id: &str) -> Result<bool> {
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'steps')",
        [],
        |row| row.get::<_, bool>(0),
    )? || has_conversation_data(db)?
    {
        return Ok(false);
    }
    let mut meta = AgentMetadata::default();
    meta.read_trajectory_metadata(db, id)?;
    if meta.is_fork() {
        return Ok(false);
    }
    let mut tables = db.prepare(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*'
         AND name NOT IN ('steps', 'gen_metadata', 'trajectory_meta', 'trajectory_metadata_blob')",
    )?;
    let mut rows = tables.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let identifier = name.replace('"', "\"\"");
        if db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{identifier}\")"),
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_clean::HISTORY;

    #[test]
    fn preview_and_deletion_respect_decoded_history_owners_and_fork_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = "aaaaaaaa-0000-4000-8000-000000000001";
        let fork = "bbbbbbbb-0000-4000-8000-000000000002";
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT, workspace_uris TEXT, step_count INTEGER DEFAULT 0,
                last_user_input_step_index INTEGER DEFAULT -1, title TEXT DEFAULT '',
                preview TEXT DEFAULT '', nesting_depth INTEGER DEFAULT 0,
                parent_conversation_id TEXT DEFAULT ''
            )",
        )
        .unwrap();
        let workspace = tauri::Url::from_file_path(root.join("magpie-agy-models-Ab12Cd")).unwrap();
        db.execute(
            "INSERT INTO conversation_summaries (conversation_id,workspace_uris) VALUES (?1,?2)",
            [id, &serde_json::json!([workspace.as_str()]).to_string()],
        )
        .unwrap();
        let targets = BTreeSet::from([id.to_owned()]);
        assert_eq!(preview(root.to_owned()).unwrap().ids, [id]);
        let escaped = id.replace('a', r"\u0041");
        fs::write(
            root.join(HISTORY),
            format!(r#"{{"conversationId":"{escaped}","display":"keep me"}}"#),
        )
        .unwrap();
        assert!(require_probes(root, &db, &targets).is_err());
        assert!(preview(root.to_owned()).unwrap().ids.is_empty());

        fs::write(
            root.join(HISTORY),
            format!(r#"{{"conversationId":"{fork}","display":"mentions {id}"}}"#),
        )
        .unwrap();
        require_probes(root, &db, &targets).unwrap();
        db.execute("INSERT INTO conversation_summaries (conversation_id,parent_conversation_id) VALUES (?1,?2)",
            [fork, &id.to_ascii_uppercase()]).unwrap();
        assert!(preview(root.to_owned()).unwrap().ids.is_empty());
        assert!(require_probes(root, &db, &targets).is_err());
    }

    #[test]
    fn preview_and_recheck_reject_duplicate_rows_parent_links_and_unrecognized_session_data() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = "aaaaaaaa-0000-4000-8000-000000000001";
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT, workspace_uris TEXT, step_count INTEGER DEFAULT 0,
                last_user_input_step_index INTEGER DEFAULT -1, title TEXT DEFAULT '',
                preview TEXT DEFAULT '', nesting_depth INTEGER DEFAULT 0,
                parent_conversation_id TEXT DEFAULT ''
             );
             CREATE TABLE conversation_parents (conversation_id TEXT, parent_id TEXT);",
        )
        .unwrap();
        let workspace = tauri::Url::from_file_path(root.join("magpie-agy-models-Ab12Cd")).unwrap();
        let workspace = serde_json::json!([workspace.as_str()]).to_string();
        db.execute(
            "INSERT INTO conversation_summaries (conversation_id, workspace_uris) VALUES (?1, ?2)",
            [id, &workspace],
        )
        .unwrap();
        let check = |eligible: bool| {
            let ids = preview(root.to_owned()).unwrap().ids;
            assert_eq!(ids, if eligible { vec![id] } else { Vec::new() });
            let target = BTreeSet::from([id.to_owned()]);
            assert_eq!(require_probes(root, &db, &target).is_ok(), eligible);
        };
        check(true);
        for copy in [id.to_owned(), id.to_ascii_uppercase()] {
            db.execute(
                "INSERT INTO conversation_summaries (conversation_id, step_count) VALUES (?1, 1)",
                [copy],
            )
            .unwrap();
            check(false);
            db.execute(
                "DELETE FROM conversation_summaries WHERE step_count = 1",
                [],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO conversation_parents VALUES (?1, ?2)",
            [
                "bbbbbbbb-0000-4000-8000-000000000002",
                &id.to_ascii_uppercase(),
            ],
        )
        .unwrap();
        check(false);
        db.execute("DELETE FROM conversation_parents", []).unwrap();
        db.execute(
            "ALTER TABLE conversation_summaries ADD raw_summary BLOB",
            [],
        )
        .unwrap();
        let forked_from = "bbbbbbbb-0000-4000-8000-000000000002";
        let marker = [&[194, 1, 36], forked_from.as_bytes()].concat();
        db.execute(
            "UPDATE conversation_summaries SET raw_summary = ?1",
            [marker],
        )
        .unwrap();
        check(false);
        db.execute(
            "UPDATE conversation_summaries SET raw_summary = X'8A010178'",
            [],
        )
        .unwrap();
        check(false);
        db.execute("UPDATE conversation_summaries SET raw_summary = NULL", [])
            .unwrap();

        fs::create_dir(root.join("conversations")).unwrap();
        let session = Connection::open(root.join(format!("conversations/{id}.db"))).unwrap();
        session
            .execute_batch("CREATE TABLE steps (id INTEGER); CREATE TABLE newer_data (body TEXT);")
            .unwrap();
        check(true);
        session
            .execute("INSERT INTO newer_data VALUES ('keep')", [])
            .unwrap();
        check(false);
    }

    #[test]
    fn preview_and_recheck_preserve_probes_marked_as_forks_in_session_database() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let id = "aaaaaaaa-0000-4000-8000-000000000001";
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries (
                conversation_id TEXT, workspace_uris TEXT, step_count INTEGER DEFAULT 0,
                last_user_input_step_index INTEGER DEFAULT -1, title TEXT DEFAULT '',
                preview TEXT DEFAULT '', nesting_depth INTEGER DEFAULT 0,
                parent_conversation_id TEXT DEFAULT ''
             )",
        )
        .unwrap();
        let workspace = tauri::Url::from_file_path(root.join("magpie-agy-models-Ab12Cd")).unwrap();
        let workspace = serde_json::json!([workspace.as_str()]).to_string();
        db.execute(
            "INSERT INTO conversation_summaries (conversation_id, workspace_uris) VALUES (?1, ?2)",
            [id, &workspace],
        )
        .unwrap();
        fs::create_dir(root.join("conversations")).unwrap();
        let session = Connection::open(root.join(format!("conversations/{id}.db"))).unwrap();
        session
            .execute_batch(
                "CREATE TABLE steps (id INTEGER);
                 CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB);",
            )
            .unwrap();
        let target = BTreeSet::from([id.to_owned()]);
        assert_eq!(preview(root.to_owned()).unwrap().ids, [id]);
        require_probes(root, &db, &target).unwrap();

        session
            .execute(
                "INSERT INTO trajectory_metadata_blob VALUES ('main', X'80')",
                [],
            )
            .unwrap();
        assert!(preview(root.to_owned()).unwrap().ids.is_empty());
        assert!(require_probes(root, &db, &target).is_err());
        session
            .execute("DELETE FROM trajectory_metadata_blob", [])
            .unwrap();

        session
            .execute(
                "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
                [vec![120u8, 1]],
            )
            .unwrap();
        assert!(preview(root.to_owned()).unwrap().ids.is_empty());
        assert!(require_probes(root, &db, &target).is_err());
    }

    #[test]
    fn explicit_magpie_store_precedes_state_home_and_the_default() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let custom = home.join("custom");
        let state = home.join("state");
        let default = home.join(".local/state/magpie-agy-bridge/agy-home/antigravity-cli");
        let xdg_store = state.join("magpie-agy-bridge/agy-home/antigravity-cli");
        let custom_store = custom.join("antigravity-cli");
        for store in [&default, &xdg_store, &custom_store] {
            fs::create_dir_all(store).unwrap();
        }
        let state = Some(state.as_os_str());
        assert_eq!(
            resolve_root(home, Some(custom.as_os_str()), state).unwrap(),
            Some(custom_store.canonicalize().unwrap()),
        );
        assert_eq!(
            resolve_root(home, Some(OsStr::new("")), state).unwrap(),
            Some(xdg_store.canonicalize().unwrap()),
        );
        assert_eq!(
            resolve_root(home, None, None).unwrap(),
            Some(default.canonicalize().unwrap()),
        );
        assert_eq!(
            resolve_root(home, Some(OsStr::new("OFF")), state).unwrap(),
            None
        );
        assert_eq!(
            resolve_root(home, Some(home.join("missing").as_os_str()), state).unwrap(),
            None
        );
    }

    #[test]
    fn skips_explicit_paths_that_share_the_normal_cli_store() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        for dir in [home.join(".gemini"), home.join(".cc-switch/agy/profile")] {
            fs::create_dir_all(dir.join("antigravity-cli")).unwrap();
            assert_eq!(
                resolve_root(home, Some(dir.as_os_str()), None).unwrap(),
                None
            );
        }
        assert!(resolve_root(home, Some(OsStr::new("relative")), None).is_err());
    }
}
