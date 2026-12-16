//! Locate Magpie's shared and per-account agy stores and validate empty model probes

use super::antigravity_clean::store_read_lock;
use super::antigravity_scan::{open_db, protect_fallbacks, workspace_uris};
use super::antigravity_store::{checked_file, checked_path, store_override, INDEX_DB};
use super::empty_sessions;
use super::sessions::MagpieProbePreview;
use super::Result;
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn roots(home: &Path, warnings: Option<&mut Vec<String>>) -> Result<Vec<PathBuf>> {
    resolve_roots(
        home,
        store_override("AGY_BRIDGE_GEMINI_DIR").as_deref(),
        store_override("XDG_STATE_HOME").as_deref(),
        warnings,
    )
}

fn resolve_roots(
    home: &Path,
    bridge_dir: Option<&OsStr>,
    state_home: Option<&OsStr>,
    mut warnings: Option<&mut Vec<String>>,
) -> Result<Vec<PathBuf>> {
    let state = state_home
        .map(Path::new)
        .filter(|state| state.is_absolute())
        .map(Path::to_owned)
        .unwrap_or_else(|| home.join(".local/state"));
    let legacy = state.join("magpie-agy-bridge/agy-home");
    let shared = state.join("agy-bridge/agy-home");
    if let Some(dir) = bridge_dir.filter(|dir| !dir.is_empty()) {
        if matches!(
            dir.to_ascii_lowercase().to_str(),
            Some("default" | "0" | "false" | "off" | "no" | "disabled")
        ) {
            return Ok(Vec::new());
        }
        let dir = Path::new(dir);
        if !dir.is_absolute() {
            return Err("AGY_BRIDGE_GEMINI_DIR must be an absolute path".into());
        }
        // A launcher may still export the old default after the bridge moves to accounts
        if dir != legacy && dir != shared {
            let base = if dir.starts_with(home) { home } else { dir };
            let relative = dir.strip_prefix(base)?.join("antigravity-cli");
            return Ok(independent_store(home, base, &relative)?
                .into_iter()
                .collect());
        }
    }

    let base = if state.starts_with(home) {
        home
    } else {
        &state
    };
    let mut dirs = vec![legacy, shared];
    let accounts = state.join("agy-bridge/accounts");
    let collect_accounts = || -> Result<Vec<PathBuf>> {
        let Some(path) = checked_path(base, accounts.strip_prefix(base)?)? else {
            return Ok(Vec::new());
        };
        let mut profiles = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() || kind.is_symlink() {
                profiles.push(entry.path().join(".gemini"));
            }
        }
        profiles.sort();
        Ok(profiles)
    };
    match collect_accounts() {
        Ok(profiles) => dirs.extend(profiles),
        Err(error) => match &mut warnings {
            Some(warnings) => warnings.push(format!("{}: {error}", accounts.display())),
            None => return Err(error),
        },
    }
    let mut stores = Vec::new();
    for dir in dirs {
        let relative = dir.strip_prefix(base)?.join("antigravity-cli");
        match independent_store(home, base, &relative) {
            Ok(Some(store)) if !stores.contains(&store) => stores.push(store),
            Ok(_) => (),
            Err(error) => match &mut warnings {
                Some(warnings) => warnings.push(format!("{}: {error}", dir.display())),
                None => return Err(error),
            },
        }
    }
    Ok(stores)
}

fn independent_store(home: &Path, base: &Path, relative: &Path) -> Result<Option<PathBuf>> {
    let Some(store) = checked_path(base, relative)? else {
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
    let ids = match checked_file(&store, INDEX_DB)? {
        Some(index) => {
            let mut ids = empty_sessions::verified_ids(&store, &open_db(&index)?, |_, row| {
                probe_workspace(&workspace_uris(row))
            })?;
            protect_fallbacks(&store, &mut ids)?;
            ids.into_iter().collect()
        }
        None => Vec::new(),
    };
    Ok(MagpieProbePreview { store, ids })
}

pub(super) fn require_probes(root: &Path, db: &Connection, ids: &BTreeSet<String>) -> Result<()> {
    let mut candidates = empty_sessions::candidate_ids(root, db, |id, row| {
        ids.contains(id) && probe_workspace(&workspace_uris(row))
    })?;
    protect_fallbacks(root, &mut candidates)?;
    for id in ids {
        if !candidates.contains(id) {
            return Err(format!("Session {id} is no longer an empty Magpie model probe").into());
        }
        empty_sessions::require_empty_artifacts(root, id)?;
    }
    Ok(())
}

pub(super) fn probe_workspace(uris: &[String]) -> bool {
    let mut paths = uris.iter().map(|uri| {
        let path = tauri::Url::parse(uri).ok()?.to_file_path().ok()?;
        // macOS records both /var and /private/var for the same workspace
        #[cfg(target_os = "macos")]
        if let Ok(rest) = path.strip_prefix("/private/var") {
            return Some(Path::new("/var").join(rest));
        }
        Some(path)
    });
    let Some(Some(path)) = paths.next() else {
        return false;
    };
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let suffix = name
        .strip_prefix("magpie-")
        .unwrap_or(name)
        .strip_prefix("agy-models-");
    suffix.is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
        && paths.all(|other| other.as_ref() == Some(&path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_clean::{index_name, HISTORY};
    use crate::commands::antigravity_scan::scan;
    use crate::commands::antigravity_store::{CLI, DESKTOP, MAGPIE, METADATA, T3};
    use crate::commands::sessions::SessionOrigin;

    const PROBE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const OTHER: &str = "bbbbbbbb-0000-4000-8000-000000000002";

    fn probe_summary(root: &Path) -> Connection {
        summary_in(root, "magpie-agy-models-Ab12Cd")
    }

    fn summary_in(root: &Path, directory: &str) -> Connection {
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
        let workspace = tauri::Url::from_file_path(root.join(directory)).unwrap();
        db.execute(
            "INSERT INTO conversation_summaries (conversation_id, workspace_uris) VALUES (?1, ?2)",
            [PROBE, &serde_json::json!([workspace.as_str()]).to_string()],
        )
        .unwrap();
        db
    }

    fn session_database(root: &Path) -> Connection {
        fs::create_dir(root.join("conversations")).unwrap();
        let db = Connection::open(root.join(format!("conversations/{PROBE}.db"))).unwrap();
        db.execute("CREATE TABLE steps (id INTEGER)", []).unwrap();
        db
    }

    fn assert_eligible(root: &Path, summary: &Connection, eligible: bool) {
        let ids = preview(root.to_owned()).unwrap().ids;
        let expected: &[&str] = if eligible { &[PROBE] } else { &[] };
        assert_eq!(ids, expected);
        let result = require_probes(root, summary, &BTreeSet::from([PROBE.to_owned()]));
        assert_eq!(result.is_ok(), eligible, "{result:?}");
    }

    #[test]
    fn only_one_known_probe_workspace_qualifies() {
        let uri = |name: &str| {
            tauri::Url::from_file_path(std::env::temp_dir().join(name))
                .unwrap()
                .to_string()
        };
        let current = "agy-models-6pGUiD";
        let legacy = "magpie-agy-models-6pGUiD";
        for name in [current, legacy] {
            assert!(probe_workspace(&[uri(name)]));
        }
        #[cfg(target_os = "macos")]
        assert!(probe_workspace(&[
            "file:///var/tmp/agy-models-6pGUiD".into(),
            "file:///private/var/tmp/agy-models-6pGUiD".into(),
        ]));
        for other in [legacy, "other/agy-models-6pGUiD", "agy-models-Ab12Cd"] {
            assert!(!probe_workspace(&[uri(current), uri(other)]));
        }
        for name in [
            "agy-probe-Ab12Cd",
            "agy-bridge-Ab12Cd",
            "my-agy-models-Ab12Cd",
            "agy-models-12345",
            "agy-models-1234567",
            "agy-models-12345_",
        ] {
            assert!(!probe_workspace(&[uri(name)]), "{name}");
        }
        assert!(!probe_workspace(&[]));
    }

    #[test]
    fn empty_sessions_are_filtered_across_clients_without_becoming_probes() {
        use SessionOrigin::{App, Cli, Vscode};
        for (provider, dir, source, origin) in [
            (DESKTOP, ".gemini/antigravity", 1, App),
            (DESKTOP, ".gemini/antigravity", 22, Vscode),
            (CLI, ".gemini/antigravity-cli", 17, Cli),
            (
                T3,
                ".t3/userdata/providers/antigravity/demo/antigravity-acp",
                17,
                Cli,
            ),
            (
                MAGPIE,
                ".local/state/agy-bridge/agy-home/antigravity-cli",
                17,
                Cli,
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path().canonicalize().unwrap();
            let root = home.join(dir);
            fs::create_dir_all(&root).unwrap();
            let summary = summary_in(&root, "agy-bridge-Ab12Cd");
            let db = session_database(&root);
            db.execute("CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER)", []).unwrap();
            db.execute(
                "INSERT INTO trajectory_meta VALUES (?1, 4, ?2)",
                rusqlite::params![PROBE, source],
            )
            .unwrap();
            let row = scan(&home, provider).unwrap().pop().unwrap();
            assert_eq!(row.origin, origin);
            assert!(row.empty_session && !row.background_request && !row.index_only);
            assert!(!root.join(".anti-power-clean.lock").exists());
            if provider == MAGPIE {
                assert_eligible(&root, &summary, false);
            }
            db.execute("INSERT INTO steps VALUES (1)", []).unwrap();
            assert!(!scan(&home, provider).unwrap()[0].empty_session);
        }
    }

    #[test]
    fn only_empty_probes_without_history_files_or_links_are_hidden_and_cleanable() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join(".local/state/agy-bridge/accounts/test/.gemini/antigravity-cli");
        fs::create_dir_all(root.join("cache")).unwrap();
        let summary = summary_in(&root, "agy-models-6pGUiD");
        let index = scan(&home, MAGPIE).unwrap().pop().unwrap();
        assert!(index.index_only && index.empty_session && index.background_request);
        let db = session_database(&root);
        let check = |empty| {
            let row = scan(&home, MAGPIE).unwrap().pop().unwrap();
            assert!(!row.index_only);
            assert_eq!((row.empty_session, row.background_request), (empty, empty));
            assert_eligible(&root, &summary, empty);
        };
        assert!(!root.join(".anti-power-clean.lock").exists());
        check(true);
        for field in [
            "title = 'note'",
            "preview = 'text'",
            "step_count = 1",
            "last_user_input_step_index = 0",
            "nesting_depth = 1",
        ] {
            summary
                .execute(&format!("UPDATE conversation_summaries SET {field}"), [])
                .unwrap();
            check(false);
            summary
                .execute_batch(
                    "UPDATE conversation_summaries SET title = '', preview = '',
                     step_count = 0, last_user_input_step_index = -1, nesting_depth = 0",
                )
                .unwrap();
        }

        let attachment = root.join("brain").join(PROBE).join("attachment");
        fs::create_dir_all(attachment.parent().unwrap()).unwrap();
        let history = serde_json::json!({"conversationId": PROBE});
        let cache =
            serde_json::json!({"conversations": { (PROBE): { "summary": { "Title": "Cached" } } }});
        let fork = [
            &[10, 79, 10, 36],
            PROBE.as_bytes(),
            &[18, 39, 194, 1, 36],
            OTHER.as_bytes(),
        ]
        .concat();
        for (path, data) in [
            (root.join(HISTORY), history.to_string().into_bytes()),
            (root.join(METADATA), cache.to_string().into_bytes()),
            (root.join(index_name(MAGPIE)), fork),
            (attachment, b"keep".to_vec()),
        ] {
            fs::write(&path, data).unwrap();
            check(false);
            fs::remove_file(path).unwrap();
        }
        db.execute_batch(
            "CREATE TABLE gen_metadata (id INTEGER); INSERT INTO gen_metadata VALUES (1)",
        )
        .unwrap();
        check(false);
        db.execute_batch("DELETE FROM gen_metadata;
            CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER)").unwrap();
        db.execute("INSERT INTO trajectory_meta VALUES (?1, 4, 16)", [PROBE])
            .unwrap();
        check(false);
        db.execute("UPDATE trajectory_meta SET source = 17", [])
            .unwrap();
        check(true);
        db.execute("INSERT INTO steps VALUES (1)", []).unwrap();
        check(false);
    }

    #[test]
    fn preview_and_deletion_respect_decoded_history_owners_and_fork_links() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let db = probe_summary(root);
        assert_eligible(root, &db, true);
        let escaped = PROBE.replace('a', r"\u0041");
        fs::write(
            root.join(HISTORY),
            format!(r#"{{"conversationId":"{escaped}","display":"keep me"}}"#),
        )
        .unwrap();
        assert_eligible(root, &db, false);

        fs::write(
            root.join(HISTORY),
            format!(r#"{{"conversationId":"{OTHER}","display":"mentions {PROBE}"}}"#),
        )
        .unwrap();
        assert_eligible(root, &db, true);
        db.execute("INSERT INTO conversation_summaries (conversation_id,parent_conversation_id) VALUES (?1,?2)",
            [OTHER, &PROBE.to_ascii_uppercase()]).unwrap();
        assert_eligible(root, &db, false);
    }

    #[test]
    fn preview_and_recheck_reject_duplicate_rows_parent_links_and_unrecognized_session_data() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let db = probe_summary(root);
        db.execute(
            "CREATE TABLE conversation_parents (conversation_id TEXT, parent_id TEXT);",
            [],
        )
        .unwrap();
        let check = |eligible| assert_eligible(root, &db, eligible);
        check(true);
        for copy in [PROBE.to_owned(), PROBE.to_ascii_uppercase()] {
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
            [OTHER, &PROBE.to_ascii_uppercase()],
        )
        .unwrap();
        check(false);
        db.execute("DELETE FROM conversation_parents", []).unwrap();
        db.execute(
            "ALTER TABLE conversation_summaries ADD raw_summary BLOB",
            [],
        )
        .unwrap();
        let marker = [&[194, 1, 36], OTHER.as_bytes()].concat();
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

        let session = session_database(root);
        session
            .execute("CREATE TABLE newer_data (body TEXT)", [])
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
        let db = probe_summary(root);
        let session = session_database(root);
        session
            .execute(
                "CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB)",
                [],
            )
            .unwrap();
        assert_eligible(root, &db, true);

        // Truncated metadata and a valid fork marker each disqualify the probe
        for marker in [&[0x80u8][..], &[120u8, 1]] {
            session
                .execute(
                    "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
                    [marker],
                )
                .unwrap();
            assert_eligible(root, &db, false);
            session
                .execute("DELETE FROM trajectory_metadata_blob", [])
                .unwrap();
        }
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
            resolve_roots(home, Some(custom.as_os_str()), state, None).unwrap(),
            vec![custom_store.canonicalize().unwrap()],
        );
        assert_eq!(
            resolve_roots(home, Some(OsStr::new("")), state, None).unwrap(),
            vec![xdg_store.canonicalize().unwrap()],
        );
        assert_eq!(
            resolve_roots(home, None, None, None).unwrap(),
            vec![default.canonicalize().unwrap()],
        );
        assert_eq!(
            resolve_roots(home, Some(OsStr::new("OFF")), state, None).unwrap(),
            Vec::<PathBuf>::new()
        );
        assert_eq!(
            resolve_roots(home, Some(home.join("missing").as_os_str()), state, None).unwrap(),
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn discovers_account_stores_even_when_the_launcher_exports_the_legacy_default() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let state = home.join(".local/state");
        let legacy = state.join("magpie-agy-bridge/agy-home");
        let stores = [
            state.join("agy-bridge/agy-home/antigravity-cli"),
            state.join("agy-bridge/accounts/one/.gemini/antigravity-cli"),
            state.join("agy-bridge/accounts/two/.gemini/antigravity-cli"),
        ];
        for store in &stores {
            fs::create_dir_all(store).unwrap();
            probe_summary(store);
        }
        let roots = resolve_roots(&home, Some(legacy.as_os_str()), None, None).unwrap();
        assert_eq!(roots, stores);
        for store in roots {
            let item = preview(store.clone()).unwrap();
            assert_eq!(item.store, store);
            assert_eq!(item.ids, [PROBE]);
        }
        assert!(resolve_roots(&home, Some(OsStr::new("off")), None, None)
            .unwrap()
            .is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn account_links_never_redirect_magpie_reads_or_probe_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let accounts = home.join(".local/state/agy-bridge/accounts");
        let good = accounts.join("good/.gemini/antigravity-cli");
        fs::create_dir_all(&good).unwrap();
        fs::create_dir(accounts.join("other")).unwrap();
        std::os::unix::fs::symlink(accounts.join("good"), accounts.join("link")).unwrap();
        std::os::unix::fs::symlink(good.parent().unwrap(), accounts.join("other/.gemini")).unwrap();
        let mut warnings = Vec::new();
        assert_eq!(roots(&home, Some(&mut warnings)).unwrap(), [good]);
        assert_eq!(warnings.len(), 2);
        assert!(roots(&home, None).is_err());
    }

    #[test]
    fn skips_explicit_paths_that_share_the_normal_cli_store() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        for dir in [home.join(".gemini"), home.join(".cc-switch/agy/profile")] {
            fs::create_dir_all(dir.join("antigravity-cli")).unwrap();
            assert_eq!(
                resolve_roots(home, Some(dir.as_os_str()), None, None).unwrap(),
                Vec::<PathBuf>::new()
            );
        }
        assert!(resolve_roots(home, Some(OsStr::new("relative")), None, None).is_err());
    }
}
