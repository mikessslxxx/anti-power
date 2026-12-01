//! Portable single-session stores, including nested agents and local attachments

use super::antigravity_clean::{
    index_name, related_ids, session_index_subset, store_read_lock, HISTORY, RECENTS,
};
use super::antigravity_scan::{
    checked_root, contains_id, history_row_id, open_db, require_idle_store,
};
use super::antigravity_store::{checked_file, checked_path, locate, DESKTOP, INDEX_DB, METADATA};
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, OptionalExtension};
use same_file::Handle;
use serde_json::{json, Value};
use std::collections::BTreeSet;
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
    let catalog = checked_file(&root, INDEX_DB)?
        .map(|p| open_db(&p))
        .transpose()?;
    let tx = catalog
        .as_ref()
        .map(Connection::unchecked_transaction)
        .transpose()?;
    let ids = related_ids(tx.as_deref(), &[&id])?;
    let destination = Handle::from_path(destination)?;
    let mut zip = ZipWriter::new(output);
    let mut skipped_links = Vec::new();

    for cid in &ids {
        let db_rel = format!("conversations/{cid}.db");
        let pb_rel = format!("conversations/{cid}.pb");
        let db = original_file(&root, &db_rel)?;
        let pb = original_file(&root, &pb_rel)?;
        if cid == &id && db.is_none() && pb.is_none() {
            return Err("Missing original conversation database (.db or .pb) in this store".into());
        }
        if let Some(path) = db {
            let snapshot = scratch_path.join(format!("{cid}.db"));
            // Snapshot DB including committed WAL pages
            open_db(&path)?.execute(
                "VACUUM INTO ?1",
                [snapshot.to_str().ok_or("Invalid snapshot path")?],
            )?;
            add_file(&mut zip, &prefix.join(db_rel), &snapshot)?;
            fs::remove_file(snapshot)?;
        }
        if let Some(path) = pb {
            add_file(&mut zip, &prefix.join(pb_rel), &path)?;
        }
        let annotation = format!("annotations/{cid}.pbtxt");
        if let Some(path) = checked_file(&root, &annotation)? {
            add_file(&mut zip, &prefix.join(annotation), &path)?;
        }
        let brain = Path::new("brain").join(cid);
        if checked_path(&root, &brain)?.is_some() {
            add_brain(
                &mut zip,
                &root,
                prefix,
                &brain,
                &destination,
                &mut skipped_links,
            )?;
        }
    }
    if let Some(tx) = tx {
        let db_path = scratch_path.join(INDEX_DB);
        copy_summary_rows(&tx, &db_path, &ids)?;
        add_file(&mut zip, &prefix.join(INDEX_DB), &db_path)?;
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

fn original_file(root: &Path, relative: &str) -> Result<Option<PathBuf>> {
    match checked_file(root, relative)? {
        Some(path) if path.metadata()?.len() > 0 => Ok(Some(path)),
        _ => Ok(None),
    }
}

fn add_file(zip: &mut ZipWriter<&mut File>, name: &Path, source: &Path) -> Result<()> {
    let mut file = File::open(source)?;
    let before = file.metadata()?;
    let options = SimpleFileOptions::default().large_file(before.len() >= u32::MAX as u64);
    zip.start_file_from_path(name, options)?;
    let copied = io::copy(&mut (&mut file).take(before.len()), zip)?;
    let after = file.metadata()?;
    if copied != before.len()
        || after.len() != before.len()
        || before.modified()? != after.modified()?
    {
        return Err(format!("File changed during export: {}", source.display()).into());
    }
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
                skipped.push(relative);
            } else if kind.is_dir() {
                pending.push(relative);
            } else if kind.is_file() {
                let path = checked_path(root, &relative)?.ok_or("Attachment disappeared")?;
                add_file(zip, &prefix.join(&relative), &path)?;
            }
        }
    }
    Ok(())
}

fn copy_summary_rows(source: &Connection, path: &Path, ids: &BTreeSet<String>) -> Result<()> {
    let mut dest = Connection::open(path)?;
    let tx = dest.transaction()?;
    let selected = serde_json::to_string(ids)?;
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
        let fields = match table {
            "search_schema_version" => "version",
            "conversations_fts" => "rowid, *",
            _ => "*",
        };
        let filter = if table == "search_schema_version" {
            ""
        } else {
            "WHERE conversation_id COLLATE NOCASE IN (SELECT value FROM json_each(?1))"
        };
        let mut read = source.prepare(&format!("SELECT {fields} FROM {table} {filter}"))?;
        let columns = read
            .column_names()
            .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(",");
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
    let mut indexes = source.prepare(
        "SELECT sql FROM sqlite_schema WHERE type = 'index'
        AND tbl_name IN ('conversation_summaries', 'conversation_parents') AND sql IS NOT NULL",
    )?;
    for sql in indexes.query_map([], |row| row.get::<_, String>(0))? {
        tx.execute(&sql?, [])?;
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
        let data: Value = serde_json::from_reader(File::open(path)?)?;
        let mut entries = if name == METADATA {
            &data["conversations"]
        } else {
            &data
        }
        .as_object()
        .ok_or("Unknown conversation cache format")?
        .clone();
        entries.retain(|key, value| {
            if name == METADATA {
                ids.contains(key)
            } else {
                value.as_str().is_some_and(|id| ids.contains(id))
            }
        });
        if !entries.is_empty() {
            zip.start_file_from_path(prefix.join(name), SimpleFileOptions::default())?;
            let subset = if name == METADATA {
                json!({ "conversations": entries })
            } else {
                Value::Object(entries)
            };
            serde_json::to_writer(zip.by_ref(), &subset)?;
        }
    }
    if let Some(path) = checked_file(root, HISTORY)? {
        let mut started = false;
        for line in BufReader::new(File::open(path)?).split(b'\n') {
            let line = line?;
            if history_row_id(&line, Some(ids))?.is_some_and(|id| contains_id(ids, &id)) {
                if !started {
                    zip.start_file_from_path(prefix.join(HISTORY), SimpleFileOptions::default())?;
                    started = true;
                }
                zip.write_all(&line)?;
                zip.write_all(b"\n")?;
            }
        }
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
                    "INSERT INTO conversation_summaries VALUES (?1, ?1, ?2, ?3, X'00FF')",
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
    fn rejects_an_index_without_a_database_or_an_unrelated_store_path() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        fs::create_dir_all(&root).unwrap();
        let path = root.join(format!("conversations/{MAIN}.db"));
        let mut file = tempfile::tempfile().unwrap();
        assert!(write_archive(home.path(), DESKTOP, &path, home.path(), &mut file).is_err());
        assert!(write_archive(home.path(), CLI, &path, home.path(), &mut file).is_err());
    }
}
