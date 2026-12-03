//! Portable single-session stores, including nested agents and local attachments

use super::antigravity_clean::{
    index_name, related_ids, session_index_subset, store_read_lock, HISTORY, RECENTS,
};
use super::antigravity_scan::{
    checked_root, contains_id, history_row_id, open_db, require_idle_store,
};
use super::antigravity_store::{
    checked_file, checked_path, locate, valid_id, DESKTOP, INDEX_DB, METADATA,
};
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, OptionalExtension};
use same_file::Handle;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use zip::{write::SimpleFileOptions, ZipWriter};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) fn write_archive(
    home: &Path,
    provider: &str,
    source: &Path,
    destination: &Path,
    output: &mut File,
) -> Result<()> {
    let (root, id) = locate(home, provider, source)?;
    checked_root(home, &root)?;
    let _lock = store_read_lock(&root)?;
    require_idle_store(&root)?;
    let store = root.file_name().ok_or("Missing store name")?;
    let prefix = Path::new(store);
    let scratch = tempfile::tempdir()?;
    // SQLite also applies NOFOLLOW to the VACUUM destination (macOS /var is a symlink)
    let scratch_path = scratch.path().canonicalize()?;
    let (ids, summary_snapshot) = {
        let catalog = checked_file(&root, INDEX_DB)?
            .map(|p| open_db(&p))
            .transpose()?;
        let tx = catalog
            .as_ref()
            .map(Connection::unchecked_transaction)
            .transpose()?;
        let ids = related_ids(&root, tx.as_deref(), &[&id])?;
        let summary_snapshot = if let Some(tx) = tx {
            let path = scratch_path.join(INDEX_DB);
            copy_summary_rows(&tx, &path, &ids)?;
            Some(path)
        } else {
            None
        };
        (ids, summary_snapshot)
    };
    let destination = Handle::from_path(destination)?;
    let mut zip = ZipWriter::new(output);
    let mut skipped_links = Vec::new();

    let mut main_found = false;
    for (relative, cid) in session_entries(
        &root,
        "conversations",
        &[".db", ".pb"],
        &ids,
        &mut skipped_links,
    )? {
        let path = checked_file(&root, &relative)?.ok_or("Conversation file disappeared")?;
        if fs::symlink_metadata(&path)?.len() == 0 {
            continue;
        }
        main_found |= id.eq_ignore_ascii_case(&cid);
        if relative.ends_with(".db") {
            let snapshot = scratch_path.join(format!("{cid}.db"));
            let target = snapshot.to_str().ok_or("Invalid snapshot path")?;
            // Snapshot DB including committed WAL pages
            open_db(&path)
                .and_then(|db| db.execute("VACUUM INTO ?1", [target]))
                .map_err(|error| format!("Cannot snapshot {}: {error}", path.display()))?;
            add_file(&mut zip, &prefix.join(relative), &snapshot)?;
            fs::remove_file(snapshot)?;
        } else {
            add_file(&mut zip, &prefix.join(relative), &path)?;
        }
    }
    if !main_found {
        return Err("Missing original conversation database (.db or .pb) in this store".into());
    }
    for (relative, _) in
        session_entries(&root, "annotations", &[".pbtxt"], &ids, &mut skipped_links)?
    {
        let path = checked_file(&root, &relative)?.ok_or("Annotation disappeared")?;
        add_file(&mut zip, &prefix.join(relative), &path)?;
    }
    for (relative, _) in session_entries(&root, "brain", &[""], &ids, &mut skipped_links)? {
        add_brain(
            &mut zip,
            &root,
            prefix,
            Path::new(&relative),
            &destination,
            &mut skipped_links,
        )?;
    }
    if let Some(path) = summary_snapshot {
        add_file(&mut zip, &prefix.join(INDEX_DB), &path)?;
    }
    let proto = index_name(provider);
    if let Some(path) = checked_file(&root, proto)? {
        let data = session_index_subset(&fs::read(path)?, &ids, provider == DESKTOP)?;
        zip.start_file_from_path(prefix.join(proto), SimpleFileOptions::default())?;
        zip.write_all(&data)?;
    }
    add_session_caches(&mut zip, &root, prefix, &ids)?;
    zip.start_file("manifest.json", SimpleFileOptions::default())?;
    serde_json::to_writer_pretty(
        &mut zip,
        &json!({
            "format": "anti-power-session", "version": 1, "providerId": provider,
            "store": prefix, "sessionId": id, "sessionIds": ids, "skippedSymlinks": skipped_links
        }),
    )?;
    zip.finish()?;
    Ok(())
}

// Match UUIDs case-insensitively while retaining the actual artifact names in the ZIP
fn session_entries(
    root: &Path,
    directory: &str,
    suffixes: &[&str],
    ids: &BTreeSet<String>,
    skipped_links: &mut Vec<PathBuf>,
) -> Result<Vec<(String, String)>> {
    let Some(path) = checked_path(root, Path::new(directory))? else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if let Some(id) = suffixes
            .iter()
            .find_map(|suffix| name.strip_suffix(*suffix))
        {
            if valid_id(id) && contains_id(ids, id) {
                let relative = format!("{directory}/{name}");
                if entry.file_type()?.is_symlink() {
                    skipped_links.push(relative.into());
                } else {
                    if !names.insert(name.to_ascii_lowercase()) {
                        return Err(format!(
                            "Ambiguous session artifact spelling at {}",
                            root.join(relative).display()
                        )
                        .into());
                    }
                    entries.push((relative, id.to_owned()));
                }
            }
        }
    }
    entries.sort_unstable();
    Ok(entries)
}

fn add_file(zip: &mut ZipWriter<&mut File>, name: &Path, source: &Path) -> Result<()> {
    let mut file = File::open(source)?;
    let before = file.metadata()?;
    let options = SimpleFileOptions::default().large_file(before.len() >= u32::MAX as u64);
    zip.start_file_from_path(name, options)?;
    let copied = io::copy(&mut (&mut file).take(before.len()), zip)?;
    if copied != before.len() {
        return Err(format!("File changed during export: {}", source.display()).into());
    }
    require_unchanged(&file, &before, source)?;
    Ok(())
}

fn add_brain(
    zip: &mut ZipWriter<&mut File>,
    root: &Path,
    prefix: &Path,
    brain: &Path,
    destination: &Handle,
    skipped: &mut Vec<PathBuf>,
) -> Result<()> {
    let mut pending = vec![brain.to_owned()];
    while let Some(dir) = pending.pop() {
        let path = checked_path(root, &dir)?.ok_or("Attachment directory disappeared")?;
        // The same directory can have different spellings on case-insensitive volumes
        if Handle::from_path(&path)? == *destination {
            return Err("Choose an export directory outside this session's attachments".into());
        }
        zip.add_directory_from_path(prefix.join(&dir), SimpleFileOptions::default())?;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().ok_or("Attachment name is not UTF-8")?;
            if name.contains(['\\', ':']) {
                return Err(
                    format!("Cannot represent attachment name in a portable ZIP: {name}").into(),
                );
            }
            let relative = dir.join(name);
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                let folder = dir.to_string_lossy().replace('\\', "/");
                skipped.push(format!("{folder}/{name}").into());
            } else if kind.is_dir() {
                pending.push(relative);
            } else if kind.is_file() {
                let path = checked_file(root, relative.to_str().ok_or("Invalid attachment path")?)?
                    .ok_or("Attachment disappeared")?;
                add_file(zip, &prefix.join(&relative), &path)?;
            } else {
                return Err(format!("Unsupported attachment type: {}", relative.display()).into());
            }
        }
    }
    Ok(())
}

fn require_unchanged(file: &File, before: &fs::Metadata, source: &Path) -> Result<()> {
    let after = file.metadata()?;
    if after.len() != before.len() || before.modified()? != after.modified()? {
        return Err(format!("File changed during export: {}", source.display()).into());
    }
    Ok(())
}

fn copy_summary_rows(source: &Connection, path: &Path, ids: &BTreeSet<String>) -> Result<()> {
    let mut dest = Connection::open(path)?;
    let tx = dest.transaction()?;
    let selected = serde_json::to_string(ids)?;
    let mut writable_tables = Vec::new();
    for table in [
        "conversation_summaries",
        "conversation_parents",
        "conversations_fts",
        "search_schema_version",
    ] {
        let schema: Option<String> = source
            .query_row(
                "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1",
                [table],
                |row| row.get(0),
            )
            .optional()?;
        let Some(schema) = schema else { continue };
        tx.execute(&schema, [])?;
        // External-content FTS addresses summary rows by their original SQLite rowids
        let has_rowid: bool = source.query_row(
            "SELECT NOT wr FROM pragma_table_list WHERE schema = 'main' AND name = ?1",
            [table],
            |row| row.get(0),
        )?;
        let mut info =
            source.prepare("SELECT name, hidden FROM pragma_table_xinfo(?1) ORDER BY cid")?;
        let fields = info
            .query_map([table], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let rowid_aliases = ["rowid", "_rowid_", "oid"].into_iter().filter(|alias| {
            has_rowid
                && fields
                    .iter()
                    .all(|(field, _)| !field.eq_ignore_ascii_case(alias))
        });
        let quote = |name: &str| format!("\"{}\"", name.replace('"', "\"\""));
        let writable = fields
            .iter()
            .filter(|(_, hidden)| *hidden == 0)
            .map(|(name, _)| quote(name));
        if matches!(table, "conversation_summaries" | "conversation_parents") {
            writable_tables.push((
                table,
                writable.clone().collect::<Vec<_>>(),
                rowid_aliases.clone().map(quote).collect::<Vec<_>>(),
            ));
        }
        let columns = rowid_aliases
            .take(1)
            .map(quote)
            .chain(writable)
            .collect::<Vec<_>>()
            .join(",");
        let filter = if table == "search_schema_version" {
            ""
        } else {
            "WHERE conversation_id COLLATE NOCASE IN (SELECT value FROM json_each(?1))"
        };
        let mut read = source.prepare(&format!("SELECT {columns} FROM {table} {filter}"))?;
        let count = read.column_count();
        let placeholders = vec!["?"; count].join(",");
        let mut insert = tx.prepare(&format!(
            "INSERT INTO {table} ({columns}) VALUES ({placeholders})"
        ))?;
        let mut rows = read.query(params_from_iter((!filter.is_empty()).then_some(&selected)))?;
        while let Some(row) = rows.next()? {
            let values = (0..count)
                .map(|i| row.get::<_, SqlValue>(i))
                .collect::<rusqlite::Result<Vec<_>>>()?;
            insert.execute(params_from_iter(values))?;
        }
    }
    let mut objects = source.prepare(
        "SELECT sql FROM sqlite_schema WHERE type IN ('index', 'trigger')
        AND tbl_name IN ('conversation_summaries', 'conversation_parents') AND sql IS NOT NULL
        ORDER BY CASE type WHEN 'index' THEN 0 ELSE 1 END",
    )?;
    for sql in objects.query_map([], |row| row.get::<_, String>(0))? {
        tx.execute(&sql?, [])?;
    }
    // SQLite resolves trigger dependencies when it compiles writes against the restored schema
    for (table, columns, rowid_aliases) in writable_tables {
        let prepare = |operation: &str, sql: &str| {
            tx.prepare(sql).map(|_| ()).map_err(|error| {
                format!("Cannot snapshot {INDEX_DB}: {operation} on {table}: {error}")
            })
        };
        prepare(
            "INSERT",
            &format!("EXPLAIN INSERT INTO {table} DEFAULT VALUES"),
        )?;
        // UPDATE OF matches the spelling of a column or rowid alias in the SET clause
        for columns in [columns, rowid_aliases]
            .into_iter()
            .filter(|cols| !cols.is_empty())
        {
            let assignments = columns
                .iter()
                .map(|column| format!("{column} = {column}"))
                .collect::<Vec<_>>()
                .join(", ");
            prepare(
                "UPDATE",
                &format!("EXPLAIN UPDATE {table} SET {assignments}"),
            )?;
        }
        prepare("DELETE", &format!("EXPLAIN DELETE FROM {table}"))?;
    }
    tx.commit()?;
    Ok(())
}

fn add_session_caches(
    zip: &mut ZipWriter<&mut File>,
    root: &Path,
    prefix: &Path,
    ids: &BTreeSet<String>,
) -> Result<()> {
    for name in [METADATA, RECENTS] {
        let Some(path) = checked_file(root, name)? else {
            continue;
        };
        let mut data: Value = serde_json::from_reader(BufReader::new(File::open(&path)?))
            .map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
        let entries = if name == METADATA {
            data.get_mut("conversations").and_then(Value::as_object_mut)
        } else {
            data.as_object_mut()
        }
        .ok_or_else(|| format!("Unknown conversation cache format: {}", path.display()))?;
        entries.retain(|key, value| {
            if name == METADATA {
                contains_id(ids, key)
            } else {
                value.as_str().is_some_and(|id| contains_id(ids, id))
            }
        });
        if !entries.is_empty() {
            zip.start_file_from_path(prefix.join(name), SimpleFileOptions::default())?;
            if name == METADATA {
                serde_json::to_writer(zip.by_ref(), &BTreeMap::from([("conversations", entries)]))?;
            } else {
                serde_json::to_writer(zip.by_ref(), entries)?;
            }
        }
    }
    if let Some(path) = checked_file(root, HISTORY)? {
        let file = File::open(&path)?;
        let before = file.metadata()?;
        let mut reader = BufReader::new((&file).take(before.len()));
        let mut started = false;
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? != 0 {
            if history_row_id(&line, Some(ids))?.is_some_and(|id| contains_id(ids, &id)) {
                if !started {
                    let options =
                        SimpleFileOptions::default().large_file(before.len() >= u32::MAX as u64);
                    zip.start_file_from_path(prefix.join(HISTORY), options)?;
                    started = true;
                }
                zip.write_all(&line)?;
            }
            line.clear();
        }
        require_unchanged(&file, &before, &path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_scan::{load_messages, scan};
    use crate::commands::antigravity_store::CLI;
    use rusqlite::params;
    use std::io::{Seek, SeekFrom};

    const MAIN: &str = "10000000-0000-4000-8000-000000000001";
    const CHILD: &str = "10000000-0000-4000-8000-000000000002";
    const FORK: &str = "10000000-0000-4000-8000-000000000003";

    #[test]
    fn restores_a_scannable_store_with_wal_attachments_and_only_related_rows() {
        let home = tempfile::tempdir().unwrap();
        let restored = tempfile::tempdir().unwrap();
        let root = home.path().join(".cc-switch/agy/test/antigravity-cli");
        for name in ["conversations", "annotations", "cache"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        let log_dir = root.join("brain").join(MAIN).join(".system_generated/logs");
        fs::create_dir_all(&log_dir).unwrap();
        fs::write(
            log_dir.join("transcript.jsonl"),
            r#"{"role":"user","content":"你好"}"#,
        )
        .unwrap();
        fs::write(
            root.join("brain").join(MAIN).join("attachment.png"),
            [0, 1, 2, 255],
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            root.join("cache"),
            root.join("brain").join(MAIN).join("outside"),
        )
        .unwrap();
        fs::write(
            root.join(format!("annotations/{MAIN}.pbtxt")),
            "title: 'Session'",
        )
        .unwrap();

        let catalog = Connection::open(root.join(INDEX_DB)).unwrap();
        catalog.execute_batch("PRAGMA journal_mode=WAL;
            CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, nesting_depth INTEGER, parent_conversation_id TEXT, raw_summary BLOB);
            CREATE TABLE conversation_parents (conversation_id TEXT PRIMARY KEY, parent_id TEXT);
            CREATE VIRTUAL TABLE conversations_fts USING fts5(conversation_id UNINDEXED, title);
            CREATE TABLE search_schema_version (version INTEGER PRIMARY KEY);
            INSERT INTO search_schema_version VALUES (3);
            CREATE INDEX by_title ON conversation_summaries(title);").unwrap();
        for (id, depth, parent) in [(MAIN, 0, ""), (CHILD, 1, MAIN), (FORK, 0, MAIN)] {
            catalog
                .execute(
                    "INSERT INTO conversation_summaries VALUES (?1, ?1, ?2, ?3, X'1202FF00')",
                    params![id, depth, parent],
                )
                .unwrap();
            catalog
                .execute(
                    "INSERT INTO conversations_fts VALUES (?1, 'searchable')",
                    [id],
                )
                .unwrap();
            catalog
                .execute(
                    "INSERT INTO conversation_parents VALUES (?1, ?2)",
                    [id, parent],
                )
                .unwrap();
        }
        catalog
            .execute(
                "UPDATE conversations_fts SET rowid = 101 WHERE conversation_id = ?1",
                [MAIN],
            )
            .unwrap();
        catalog
            .execute_batch(
                "CREATE TRIGGER sync_parent AFTER UPDATE OF parent_conversation_id ON conversation_summaries BEGIN
                    UPDATE conversation_parents SET parent_id = new.parent_conversation_id
                    WHERE conversation_id = new.conversation_id;
                END;",
            )
            .unwrap();
        let source = root.join(format!("conversations/{MAIN}.db"));
        let live = Connection::open(&source).unwrap();
        live.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
            CREATE TABLE steps (idx INTEGER PRIMARY KEY); INSERT INTO steps VALUES (1),(2);",
        )
        .unwrap();
        fs::write(
            root.join(format!("conversations/{CHILD}.pb")),
            b"legacy child",
        )
        .unwrap();
        fs::write(
            root.join(format!("conversations/{FORK}.pb")),
            b"other conversation",
        )
        .unwrap();
        fs::write(
            root.join(METADATA),
            json!({"conversations":{MAIN:{"x":1}, FORK:{"x":2}}}).to_string(),
        )
        .unwrap();
        fs::write(
            root.join(RECENTS),
            json!({"keep":MAIN,"other":FORK}).to_string(),
        )
        .unwrap();
        fs::write(
            root.join(HISTORY),
            format!("{{\"conversationId\":\"{MAIN}\"}}\n{{\"conversationId\":\"{FORK}\"}}\n"),
        )
        .unwrap();

        let mut file = tempfile::tempfile().unwrap();
        assert!(write_archive(home.path(), CLI, &source, &log_dir, &mut file).is_err());
        let alias = root.join("BRAIN").join(MAIN);
        if alias.is_dir() {
            assert!(write_archive(home.path(), CLI, &source, &alias, &mut file).is_err());
        }
        write_archive(home.path(), CLI, &source, restored.path(), &mut file).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut zip = zip::ZipArchive::new(file).unwrap();
        assert!(!zip.file_names().any(|name| name.contains(FORK)
            || name.ends_with("-wal")
            || name.ends_with("outside/")));
        zip.extract(restored.path().join(".gemini")).unwrap();
        let copy = restored.path().join(".gemini/antigravity-cli");
        let restored_catalog = Connection::open(copy.join(INDEX_DB)).unwrap();
        assert_eq!(
            restored_catalog
                .query_row("SELECT version FROM search_schema_version", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            3
        );
        assert!(restored_catalog
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='by_title')",
                [],
                |row| row.get::<_, bool>(0)
            )
            .unwrap());
        assert_eq!(restored_catalog.query_row("SELECT rowid FROM conversations_fts WHERE conversations_fts MATCH 'searchable' AND conversation_id = ?1", [MAIN], |row| row.get::<_, i64>(0)).unwrap(), 101);
        for table in [
            "conversation_summaries",
            "conversation_parents",
            "conversations_fts",
        ] {
            let ids: Vec<String> = restored_catalog
                .prepare(&format!(
                    "SELECT conversation_id FROM {table} ORDER BY conversation_id"
                ))
                .unwrap()
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert_eq!(ids, [MAIN, CHILD]);
        }
        for name in [METADATA, RECENTS, HISTORY] {
            let text = fs::read_to_string(copy.join(name)).unwrap();
            assert!(text.contains(MAIN) && !text.contains(FORK));
        }
        let rows = scan(restored.path(), CLI).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].session_id, CHILD);
        assert_eq!(
            rows[1].subagent.as_ref().unwrap().parent_id.as_deref(),
            Some(MAIN)
        );
        assert_eq!(rows[0].session_id, MAIN);
        let db_path = Path::new(&rows[0].source_path);
        assert_eq!(
            load_messages(restored.path(), CLI, db_path).unwrap()[0].content,
            "你好"
        );
        let count: i64 = Connection::open(db_path)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM steps", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            fs::read(copy.join("brain").join(MAIN).join("attachment.png")).unwrap(),
            [0, 1, 2, 255]
        );
        assert_eq!(
            fs::read(copy.join(format!("conversations/{CHILD}.pb"))).unwrap(),
            b"legacy child"
        );
        restored_catalog
            .execute(
                "UPDATE conversation_summaries SET parent_conversation_id = '' WHERE conversation_id = ?1",
                [CHILD],
            )
            .unwrap();
        assert_eq!(
            restored_catalog
                .query_row(
                    "SELECT parent_id FROM conversation_parents WHERE conversation_id = ?1",
                    [CHILD],
                    |row| row.get::<_, String>(0),
                )
                .unwrap(),
            ""
        );
    }

    #[test]
    fn summary_snapshot_preserves_external_fts_rowids_and_writable_columns() {
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join(INDEX_DB);
        let source = Connection::open_in_memory().unwrap();
        source.execute_batch("
            CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT,
                derived TEXT GENERATED ALWAYS AS (upper(title)));
            CREATE VIRTUAL TABLE conversations_fts USING fts5(conversation_id UNINDEXED, title,
                content='conversation_summaries');
            CREATE TRIGGER summaries_ai AFTER INSERT ON conversation_summaries BEGIN
                INSERT INTO conversations_fts(rowid, conversation_id, title)
                VALUES (new.rowid, new.conversation_id, new.title);
            END;
            CREATE TRIGGER summaries_ad AFTER DELETE ON conversation_summaries BEGIN
                INSERT INTO conversations_fts(conversations_fts, rowid, conversation_id, title)
                VALUES ('delete', old.rowid, old.conversation_id, old.title);
            END;
            CREATE TRIGGER summaries_au AFTER UPDATE ON conversation_summaries BEGIN
                INSERT INTO conversations_fts(conversations_fts, rowid, conversation_id, title)
                VALUES ('delete', old.rowid, old.conversation_id, old.title);
                INSERT INTO conversations_fts(rowid, conversation_id, title)
                VALUES (new.rowid, new.conversation_id, new.title);
            END;
            CREATE TABLE conversation_parents (conversation_id TEXT, rowid TEXT GENERATED ALWAYS AS (upper(conversation_id)));
            CREATE TABLE search_schema_version (version INTEGER PRIMARY KEY, label TEXT NOT NULL) WITHOUT ROWID;
            INSERT INTO search_schema_version VALUES (3, 'current');
        ").unwrap();
        for (rowid, id) in [(1, FORK), (42, MAIN)] {
            source.execute("INSERT INTO conversation_summaries (rowid, conversation_id, title) VALUES (?1, ?2, 'searchable')",
                params![rowid, id]).unwrap();
        }
        source
            .execute(
                "INSERT INTO conversations_fts(conversations_fts) VALUES('rebuild')",
                [],
            )
            .unwrap();
        source
            .execute(
                "INSERT INTO conversation_parents (_rowid_, conversation_id) VALUES (73, ?1)",
                [MAIN],
            )
            .unwrap();
        copy_summary_rows(&source, &path, &[MAIN.to_owned()].into()).unwrap();
        let restored = Connection::open(path).unwrap();
        let found: (i64, String) = restored.query_row(
            "SELECT rowid, conversation_id FROM conversations_fts WHERE conversations_fts MATCH 'searchable'",
            [], |row| Ok((row.get(0)?, row.get(1)?)),
        ).unwrap();
        assert_eq!(
            restored
                .query_row("SELECT _rowid_ FROM conversation_parents", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            73
        );
        assert_eq!(found, (42, MAIN.to_owned()));
        assert_eq!(
            restored
                .query_row("SELECT label FROM search_schema_version", [], |row| row
                    .get::<_, String>(
                    0
                ))
                .unwrap(),
            "current"
        );
        restored
            .execute(
                "UPDATE conversation_summaries SET title = 'renamed' WHERE conversation_id = ?1",
                [MAIN],
            )
            .unwrap();
        let old_hits: i64 = restored
            .query_row(
                "SELECT COUNT(*) FROM conversations_fts WHERE conversations_fts MATCH 'searchable'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(old_hits, 0);
        let renamed: (i64, String) = restored
            .query_row(
                "SELECT rowid, conversation_id FROM conversations_fts WHERE conversations_fts MATCH 'renamed'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(renamed, (42, MAIN.to_owned()));
        restored
            .execute(
                "INSERT INTO conversation_summaries (conversation_id, title) VALUES (?1, 'fresh')",
                [CHILD],
            )
            .unwrap();
        let inserted: String = restored
            .query_row(
                "SELECT conversation_id FROM conversations_fts WHERE conversations_fts MATCH 'fresh'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(inserted, CHILD);
        restored
            .execute(
                "DELETE FROM conversation_summaries WHERE conversation_id = ?1",
                [MAIN],
            )
            .unwrap();
        let renamed_hits: i64 = restored
            .query_row(
                "SELECT COUNT(*) FROM conversations_fts WHERE conversations_fts MATCH 'renamed'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(renamed_hits, 0);
        let remaining: String = restored
            .query_row(
                "SELECT conversation_id FROM conversations_fts WHERE conversations_fts MATCH 'fresh'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(remaining, CHILD);
    }

    #[test]
    fn rejects_trigger_dependencies_outside_the_snapshot_before_writing_the_zip() {
        let home = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let source = root.join(format!("conversations/{MAIN}.db"));
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(source.with_extension("pb"), b"conversation").unwrap();
        let catalog = Connection::open(root.join(INDEX_DB)).unwrap();
        catalog
            .execute_batch(
                "CREATE TABLE conversation_summaries (conversation_id TEXT);
                 CREATE TABLE conversation_parents (conversation_id TEXT, \"parent\"\"id\" TEXT);
                 CREATE TABLE private_history (entry TEXT);
                 INSERT INTO private_history VALUES ('unrelated data');",
            )
            .unwrap();

        for (event, operation, table) in [
            ("INSERT", "INSERT", "conversation_summaries"),
            (
                "UPDATE OF \"parent\"\"id\"",
                "UPDATE",
                "conversation_parents",
            ),
            ("UPDATE OF oid", "UPDATE", "conversation_summaries"),
            ("DELETE", "DELETE", "conversation_parents"),
        ] {
            catalog
                .execute_batch(&format!(
                    "DROP TRIGGER IF EXISTS log_change;
                     CREATE TRIGGER log_change AFTER {event} ON {table} BEGIN
                         INSERT INTO private_history VALUES ('changed');
                     END;"
                ))
                .unwrap();
            let mut output = tempfile::NamedTempFile::new_in(destination.path()).unwrap();
            let result = write_archive(
                home.path(),
                CLI,
                &source,
                destination.path(),
                output.as_file_mut(),
            );
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains(&format!("{operation} on {table}")),
                "{error}"
            );
            assert!(error.contains("main.private_history"), "{error}");
            assert_eq!(output.as_file().metadata().unwrap().len(), 0);
            output.close().unwrap();
            assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn lists_linked_session_artifacts_in_the_manifest_without_reading_them() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        for dir in ["conversations", "annotations", "brain"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join(format!("conversations/{MAIN}.pb")), b"main").unwrap();
        let relative = [
            format!("brain/{MAIN}"),
            format!("annotations/{MAIN}.pbtxt"),
            format!("conversations/{MAIN}.db"),
        ];
        for path in &relative {
            std::os::unix::fs::symlink(home.path().join("absent"), root.join(path)).unwrap();
        }
        let mut output = tempfile::tempfile().unwrap();
        write_archive(
            home.path(),
            CLI,
            &root.join(&relative[2]),
            home.path(),
            &mut output,
        )
        .unwrap();
        output.rewind().unwrap();
        let mut zip = zip::ZipArchive::new(output).unwrap();
        let manifest: Value =
            serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
        let links = manifest["skippedSymlinks"].as_array().unwrap();
        assert_eq!(links.len(), relative.len());
        for path in relative {
            assert!(links.contains(&Value::String(path.clone())));
            assert!(zip.by_name(&format!("antigravity-cli/{path}")).is_err());
        }
    }

    #[test]
    fn exports_history_despite_an_unrelated_torn_row_and_reports_selected_damage() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let conversations = root.join("conversations");
        fs::create_dir_all(&conversations).unwrap();
        fs::write(conversations.join(format!("{MAIN}.pb")), b"conversation").unwrap();
        let source = conversations.join(format!("{MAIN}.db"));
        let export = || {
            let mut file = tempfile::tempfile().unwrap();
            write_archive(home.path(), CLI, &source, home.path(), &mut file)?;
            file.rewind()?;
            Ok::<_, Box<dyn std::error::Error>>(zip::ZipArchive::new(file)?)
        };
        let row = format!("{{\"conversationId\":\"{MAIN}\",\"display\":\"prompt\"}}\n");
        let mut history = row.as_bytes().to_vec();
        history.extend(format!("{{\"conversationId\":\"{FORK}\",\"display\":\"").bytes());
        history.push(0xff);
        fs::write(root.join(HISTORY), history).unwrap();
        let mut zip = export().unwrap();
        let mut saved = String::new();
        zip.by_name("antigravity-cli/history.jsonl")
            .unwrap()
            .read_to_string(&mut saved)
            .unwrap();
        assert_eq!(saved, row);
        fs::write(
            root.join(HISTORY),
            format!("{row}{{\"conversationId\":\"{FORK}\",\"display\":\"Review {MAIN}"),
        )
        .unwrap();
        let mut zip = export().unwrap();
        saved.clear();
        zip.by_name("antigravity-cli/history.jsonl")
            .unwrap()
            .read_to_string(&mut saved)
            .unwrap();
        assert_eq!(saved, row);
        fs::write(
            root.join(HISTORY),
            format!("{row}{{\"conversationId\":\"{MAIN}\""),
        )
        .unwrap();
        assert!(export().unwrap_err().to_string().contains(HISTORY));
    }

    #[test]
    fn a_case_variant_fork_cannot_hide_a_different_database_in_the_parent_archive() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let conversations = root.join("conversations");
        fs::create_dir_all(&conversations).unwrap();
        let source = conversations.join(format!("{MAIN}.db"));
        fs::write(source.with_extension("pb"), b"parent").unwrap();
        let child = "abcdefab-0000-4000-8000-000000000099";
        let lower = conversations.join(format!("{child}.db"));
        let upper = conversations.join(format!("{}.db", child.to_ascii_uppercase()));
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch("CREATE TABLE conversation_summaries (conversation_id TEXT, nesting_depth INTEGER, parent_conversation_id TEXT)").unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 1, ?2)",
            [child, MAIN],
        )
        .unwrap();
        Connection::open(&upper)
            .unwrap()
            .execute_batch(
                "CREATE TABLE trajectory_metadata_blob(id TEXT, data BLOB);
             INSERT INTO trajectory_metadata_blob VALUES ('main', X'7801')",
            )
            .unwrap();
        let export = |file: &mut File| write_archive(home.path(), CLI, &source, home.path(), file);
        let mut output = tempfile::tempfile().unwrap();
        if !lower.exists() {
            Connection::open(&lower)
                .unwrap()
                .execute_batch("PRAGMA user_version=1")
                .unwrap();
            let error = export(&mut output).unwrap_err();
            assert!(error.to_string().contains("Ambiguous"), "{error}");
            assert_eq!(output.metadata().unwrap().len(), 0);
            fs::remove_file(upper).unwrap();
        } else {
            // A single fork on a case-insensitive volume still stays out of its parent's ZIP
            export(&mut output).unwrap();
            let archive = zip::ZipArchive::new(output).unwrap();
            assert!(!archive
                .file_names()
                .any(|name| name.ends_with(".db") && name.contains("conversations/")));
            return;
        }
        export(&mut output).unwrap();
        let archive = zip::ZipArchive::new(output).unwrap();
        assert!(archive
            .file_names()
            .any(|name| name == format!("antigravity-cli/conversations/{child}.db")));
    }

    #[test]
    fn preserves_selected_artifacts_and_index_entries_with_mixed_case_ids() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let selected = "abcdef12-abcd-4abc-8abc-abcdef123456";
        let child = "abcdef12-abcd-4abc-8abc-abcdef123457";
        let upper = selected.to_ascii_uppercase();
        let child_upper = child.to_ascii_uppercase();
        let child_pb = format!("conversations/{child_upper}.pb");
        let annotation = format!("annotations/{upper}.pbtxt");
        let attachment = format!("brain/{child_upper}/file.txt");
        for (path, bytes) in [
            (format!("conversations/{upper}.pb"), "main database"),
            (child_pb.clone(), "child database"),
            (annotation.clone(), "annotation"),
            (attachment.clone(), "attachment"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute("CREATE TABLE conversation_summaries (conversation_id TEXT, nesting_depth INTEGER, parent_conversation_id TEXT)", []).unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, 1, ?2)",
            [child, &upper],
        )
        .unwrap();
        drop(db);
        fs::create_dir(root.join("cache")).unwrap();
        let metadata = json!({"conversations":{upper.clone(): {"title":"selected"}}});
        fs::write(root.join(METADATA), metadata.to_string()).unwrap();
        let recents = json!({"selected":child_upper});
        fs::write(root.join(RECENTS), recents.to_string()).unwrap();
        let proto_entry = |id: &str| {
            let mut entry = vec![10, 40, 10, 36];
            entry.extend_from_slice(id.as_bytes());
            entry.extend([18, 0]);
            entry
        };
        let proto = index_name(CLI);
        fs::write(
            root.join(proto),
            [proto_entry(FORK), proto_entry(&upper)].concat(),
        )
        .unwrap();
        let row = json!({"conversationId":upper}).to_string();
        let history = format!("{row}\r\n{row}");
        fs::write(
            root.join(HISTORY),
            format!("{{\"conversationId\":\"{FORK}\"}}\n{history}"),
        )
        .unwrap();

        let mut output = tempfile::tempfile().unwrap();
        let source = root.join(format!("conversations/{selected}.db"));
        write_archive(home.path(), CLI, &source, home.path(), &mut output).unwrap();
        output.rewind().unwrap();
        let mut zip = zip::ZipArchive::new(output).unwrap();
        let mut read = |relative: &str| {
            let mut bytes = Vec::new();
            zip.by_name(&format!("antigravity-cli/{relative}"))
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            bytes
        };
        assert_eq!(read(&format!("conversations/{upper}.pb")), b"main database");
        assert_eq!(read(&child_pb), b"child database");
        assert_eq!(read(&annotation), b"annotation");
        assert_eq!(read(&attachment), b"attachment");
        assert_eq!(read(proto), proto_entry(&upper));
        assert_eq!(read(METADATA), metadata.to_string().as_bytes());
        assert_eq!(read(RECENTS), recents.to_string().as_bytes());
        assert_eq!(read(HISTORY), history.as_bytes());
    }

    #[cfg(unix)]
    #[test]
    fn reports_an_attachment_type_that_the_zip_cannot_preserve() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let conversations = root.join("conversations");
        let brain = root.join("brain").join(MAIN);
        fs::create_dir_all(&conversations).unwrap();
        fs::create_dir_all(&brain).unwrap();
        fs::write(conversations.join(format!("{MAIN}.pb")), b"conversation").unwrap();
        let socket = home.path().join("socket");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        fs::rename(socket, brain.join("unsupported")).unwrap();

        let source = conversations.join(format!("{MAIN}.db"));
        let mut output = tempfile::tempfile().unwrap();
        let error = write_archive(home.path(), CLI, &source, home.path(), &mut output)
            .unwrap_err()
            .to_string();
        assert!(error.contains("Unsupported attachment type"), "{error}");
        assert!(error.contains("unsupported"), "{error}");
    }

    #[test]
    fn rejects_an_index_without_a_database_or_an_unrelated_store_path() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!("conversations/{MAIN}.db"));
        let mut file = tempfile::tempfile().unwrap();
        assert!(write_archive(home.path(), DESKTOP, &path, home.path(), &mut file).is_err());
        assert!(write_archive(home.path(), CLI, &path, home.path(), &mut file).is_err());
    }

    #[test]
    fn reports_the_path_of_a_conversation_database_that_cannot_be_snapshotted() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let path = root.join(format!("conversations/{MAIN}.db"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"invalid SQLite database").unwrap();
        let mut output = tempfile::tempfile().unwrap();
        let error = write_archive(home.path(), DESKTOP, &path, home.path(), &mut output)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains(&format!("Cannot snapshot {}", path.display())),
            "{error}"
        );
    }
}
