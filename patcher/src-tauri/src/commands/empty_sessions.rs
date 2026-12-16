//! Verify empty standalone sessions for display and Magpie probe checks

use super::antigravity_clean::{has_column, require_matching_artifact_spelling, session_files};
use super::antigravity_scan::{history_matches, open_db, require_idle_store};
use super::antigravity_store::{checked_file, valid_id};
use super::index_only::require_empty_path;
use super::subagents::AgentMetadata;
use super::Result;
use rusqlite::{Connection, Row};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

// Both callers hold a read snapshot; listing must not create a cleanup lock file
pub(super) fn verified_ids(
    store: &Path,
    db: &Connection,
    accept: impl Fn(&str, &Row<'_>) -> bool,
) -> Result<BTreeSet<String>> {
    require_idle_store(store)?;
    let mut ids = candidate_ids(store, db, accept)?;
    // Scan directory spellings once unless a conflict needs to be isolated
    if !ids.is_empty() && require_matching_artifact_spelling(store, &ids).is_err() {
        ids.retain(|id| {
            require_matching_artifact_spelling(store, &BTreeSet::from([id.clone()])).is_ok()
        });
    }
    ids.retain(|id| require_empty_artifacts(store, id).is_ok());
    Ok(ids)
}

pub(super) fn candidate_ids(
    root: &Path,
    db: &Connection,
    accept: impl Fn(&str, &Row<'_>) -> bool,
) -> Result<BTreeSet<String>> {
    let mut query = db.prepare(
        "WITH unique_ids AS (
             SELECT lower(conversation_id) AS id FROM conversation_summaries
             GROUP BY lower(conversation_id) HAVING COUNT(*) = 1
         )
         SELECT s.* FROM conversation_summaries AS s
         JOIN unique_ids ON unique_ids.id = lower(s.conversation_id)
         WHERE s.step_count = 0 AND s.last_user_input_step_index = -1
           AND s.title = '' AND s.preview = ''
           AND s.nesting_depth = 0 AND s.parent_conversation_id = ''
           AND unique_ids.id NOT IN (
               SELECT lower(parent_conversation_id) FROM conversation_summaries
               WHERE parent_conversation_id IS NOT NULL AND parent_conversation_id != ''
           )",
    )?;
    let mut rows = query.query([])?;
    let mut ids = BTreeSet::new();
    while let Some(row) = rows.next()? {
        let id: String = row.get("conversation_id")?;
        if valid_id(&id) && accept(&id, row) {
            let (metadata, parsed) = AgentMetadata::from_summary(row, &id);
            if parsed.is_ok() && !metadata.is_fork() && metadata.subagent().is_none() {
                ids.insert(id);
            }
        }
    }
    if ids.is_empty() {
        return Ok(ids);
    }
    let keys = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
    let mut protected = history_matches(root, &keys)?;
    if has_column(db, "conversation_parents", "parent_id")? {
        let mut links = db.prepare(
            "SELECT conversation_id, parent_id FROM conversation_parents
             WHERE parent_id IS NOT NULL AND parent_id != ''",
        )?;
        let mut rows = links.query([])?;
        while let Some(row) = rows.next()? {
            for column in [0, 1] {
                if let Some(id) = row.get::<_, Option<String>>(column)? {
                    protected.insert(id.to_ascii_lowercase());
                }
            }
        }
    }
    ids.retain(|id| !protected.contains(&id.to_ascii_lowercase()));
    Ok(ids)
}

pub(super) fn require_empty_artifacts(root: &Path, id: &str) -> Result<()> {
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

pub(super) fn empty_database(db: &Connection, id: &str) -> Result<bool> {
    // Require the steps table and reject content in any non-metadata table
    let mut has_steps = false;
    let mut tables = db.prepare(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT GLOB 'sqlite_*'
         AND name NOT IN ('trajectory_meta', 'trajectory_metadata_blob')",
    )?;
    let mut rows = tables.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        has_steps |= name == "steps";
        let identifier = name.replace('"', "\"\"");
        if db.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM \"{identifier}\")"),
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
    }
    let mut meta = AgentMetadata::default();
    meta.read_trajectory_metadata(db, id)?;
    meta.read_origin(db, id);
    Ok(
        has_steps
            && !meta.is_fork()
            && meta.fork_parent_id().is_none()
            && meta.subagent().is_none(),
    )
}
