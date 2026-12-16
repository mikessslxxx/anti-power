//! Subagent and fork relationships within a session store

use super::antigravity_clean::{next_field, varint};
use super::antigravity_store::valid_id;
use rusqlite::{types::ValueRef, Connection, Row};
use serde::Serialize;
use std::io;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subagent {
    pub name: Option<String>,
    pub parent_id: Option<String>,
    pub root_id: Option<String>,
    /// Removed and backed up with its parent; mirrors `antigravity_clean::related_ids`
    pub with_parent: bool,
}

#[derive(Default)]
pub(super) struct AgentMetadata {
    info: Subagent,
    nested: bool,
    // Legacy fork markers also protect sessions that have no recorded source ID
    fork: bool,
    fork_parent_id: Option<String>,
}

fn other_id(text: &str, id: &str) -> Option<String> {
    (valid_id(text) && !id.eq_ignore_ascii_case(text)).then(|| text.to_owned())
}

fn number(mut raw: &[u8]) -> Option<u64> {
    varint(&mut raw)?;
    varint(&mut raw)
}

impl AgentMetadata {
    pub fn from_summary(row: &Row<'_>, id: &str) -> (Self, io::Result<()>) {
        let mut meta = Self::default();
        let parsed = match row.get_ref("raw_summary") {
            Ok(ValueRef::Blob(bytes)) => meta.read_summary(bytes, id),
            Ok(ValueRef::Null) | Err(rusqlite::Error::InvalidColumnName(_)) => Ok(()),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Expected a raw_summary blob",
            )),
        };
        if let Ok(name) = row.get::<_, String>("agent_name") {
            if !name.trim().is_empty() {
                meta.info.name = Some(name);
            }
        }
        let nested = row
            .get::<_, i64>("nesting_depth")
            .is_ok_and(|depth| depth > 0);
        if let Ok(parent) = row.get::<_, String>("parent_conversation_id") {
            let parent_id = other_id(&parent, id);
            meta.info.with_parent = parent_id.is_some() && nested;
            meta.info.parent_id = parent_id.or(meta.info.parent_id);
        }
        meta.nested |= nested
            || row
                .get::<_, String>("source")
                .is_ok_and(|s| s == "CORTEX_TRAJECTORY_SOURCE_SUBAGENT");
        (meta, parsed)
    }

    fn read_summary(&mut self, mut bytes: &[u8], id: &str) -> io::Result<()> {
        let mut parsed = Ok(());
        while !bytes.is_empty() {
            let (tag, body, raw) = next_field(&mut bytes)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid raw_summary"))?;
            match tag {
                // Keep reading outer fields when embedded trajectory metadata is incomplete
                138 => parsed = parsed.and(self.read_metadata(body, id)),
                194 => {
                    // CascadeTrajectorySummary.fork_parent_conversation_id (field 24)
                    if let Ok(parent) = std::str::from_utf8(body) {
                        self.fork |= valid_id(parent);
                        self.fork_parent_id = other_id(parent, id);
                    }
                }
                160 => self.nested |= number(raw) == Some(16),
                176 => self.nested |= number(raw) == Some(22),
                _ => {}
            }
        }
        parsed
    }

    // Side questions and workers can carry fork references too
    fn standalone(&self) -> bool {
        !self.nested && self.info.parent_id.is_none() && self.info.root_id.is_none()
    }

    pub(super) fn read_indexed_fork(&mut self, summary: &[u8], id: &str) {
        if summary.is_empty() || self.fork_parent_id.is_some() || !self.standalone() {
            return;
        }
        let mut fallback = Self::default();
        if fallback.read_summary(summary, id).is_ok() && fallback.standalone() {
            self.fork_parent_id = fallback.fork_parent_id;
        }
    }

    fn read_metadata(&mut self, mut bytes: &[u8], id: &str) -> io::Result<()> {
        while !bytes.is_empty() {
            let (tag, body, raw) = next_field(&mut bytes).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "Invalid trajectory metadata")
            })?;
            match tag {
                34 | 66 => {
                    // Named agent config (field 4) or explicit subagent spec (field 8)
                    let mut spec = body;
                    while let Some((key, value, _)) = next_field(&mut spec) {
                        if key == 10 || (tag == 66 && key == 18) {
                            if let Ok(name) = std::str::from_utf8(value) {
                                if !name.trim().is_empty() {
                                    self.info.name.get_or_insert_with(|| name.trim().to_owned());
                                    self.nested |= tag == 66;
                                }
                            }
                        }
                    }
                }
                42 | 50 => {
                    let target = if tag == 42 {
                        &mut self.info.parent_id
                    } else {
                        &mut self.info.root_id
                    };
                    if target.is_none() {
                        *target = std::str::from_utf8(body).ok().and_then(|s| other_id(s, id));
                    }
                }
                120 => self.fork |= number(raw) == Some(1),
                136 => self.nested |= number(raw).is_some_and(|n| n > 0 && n <= i32::MAX as u64),
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn read_trajectory_metadata(
        &mut self,
        db: &Connection,
        id: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        // Legacy databases and empty metadata tables carry no fork marker
        let has_metadata: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema
             WHERE name = 'trajectory_metadata_blob' COLLATE NOCASE)",
            [],
            |row| row.get(0),
        )?;
        if !has_metadata {
            return Ok(());
        }
        let mut statement =
            db.prepare("SELECT data FROM trajectory_metadata_blob WHERE id = 'main'")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            self.read_metadata(row.get_ref(0)?.as_blob()?, id)?;
        }
        Ok(())
    }

    pub fn read_database(&mut self, db: &Connection, id: &str) -> Option<i64> {
        let _ = self.read_trajectory_metadata(db, id);
        self.read_origin(db, id)
    }

    pub(super) fn read_origin(&mut self, db: &Connection, id: &str) -> Option<i64> {
        let (first, last, nested) = db
            .query_row(
                "SELECT MIN(source) FILTER (WHERE trajectory_type = 4),
                    MAX(source) FILTER (WHERE trajectory_type = 4),
                    MAX(trajectory_type = 22 OR source = 16)
             FROM trajectory_meta WHERE cascade_id = ?1 COLLATE NOCASE
               AND trajectory_type IN (4, 22) HAVING COUNT(*) > 0",
                [id],
                |row| {
                    Ok((
                        row.get::<_, Option<i64>>(0)?,
                        row.get::<_, Option<i64>>(1)?,
                        row.get::<_, Option<bool>>(2)?,
                    ))
                },
            )
            .ok()?;
        self.nested |= nested == Some(true);
        if self.fork_parent_id.is_none() && self.standalone() && first.is_some() {
            self.fork_parent_id = reference_parent(db, id);
        }
        first.filter(|_| first == last)
    }

    pub(super) fn fork_parent_id(&self) -> Option<&str> {
        self.fork_parent_id.as_deref().filter(|_| self.standalone())
    }

    pub(super) fn cascade_parent(&self) -> Option<&str> {
        self.info
            .parent_id
            .as_deref()
            .filter(|_| self.info.with_parent && !self.fork)
    }

    pub(super) fn is_fork(&self) -> bool {
        self.fork
    }

    pub fn subagent(self) -> Option<Subagent> {
        // Some VS Code agents have depth zero and only a distinct root and agent name
        let named_worker = self.info.name.is_some()
            && self.info.root_id.is_some()
            && self.info.parent_id.is_none();
        (!self.fork && (self.nested || named_worker)).then_some(self.info)
    }
}

// A fork can have later references to its own trajectory after a rewind
fn reference_parent(db: &Connection, id: &str) -> Option<String> {
    let mut statement = db
        .prepare("SELECT data FROM parent_references ORDER BY idx DESC")
        .ok()?;
    let mut rows = statement.query([]).ok()?;
    while let Some(row) = rows.next().ok()? {
        let mut bytes = row.get_ref(0).ok()?.as_blob().ok()?;
        let mut parent = None;
        while !bytes.is_empty() {
            let (tag, body, _) = next_field(&mut bytes)?;
            if tag == 50 {
                parent = other_id(std::str::from_utf8(body).ok()?, id);
            }
        }
        if parent.is_some() {
            return parent;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD: &str = "10000000-0000-4000-8000-000000000002";
    const ROOT: &str = "10000000-0000-4000-8000-000000000001";

    #[test]
    fn database_fork_fallback_skips_self_references_and_workers() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER);
             CREATE TABLE parent_references (idx INTEGER PRIMARY KEY, data BLOB);",
        ).unwrap();
        db.execute("INSERT INTO trajectory_meta VALUES (?1, 4, 22)", [CHILD])
            .unwrap();
        let reference = |idx: i64, id: &str| {
            let data = [&[24, 4, 32, 15, 40, 2, 50, 36], id.as_bytes()].concat();
            db.execute(
                "INSERT INTO parent_references VALUES (?1, ?2)",
                rusqlite::params![idx, data],
            )
            .unwrap();
        };
        let read = || {
            let mut meta = AgentMetadata::default();
            meta.read_database(&db, CHILD);
            meta
        };
        reference(2, CHILD);
        assert_eq!(read().fork_parent_id(), None);
        reference(0, ROOT);
        assert_eq!(read().fork_parent_id(), Some(ROOT));
        assert!(read().subagent().is_none());
        db.execute("UPDATE trajectory_meta SET source = 16", [])
            .unwrap();
        assert_eq!(read().fork_parent_id(), None);
        assert!(read().subagent().is_some());
    }

    #[test]
    fn reads_agent_metadata_without_an_origin_row_or_table() {
        let db = Connection::open_in_memory().unwrap();
        db.execute(
            "CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB)",
            [],
        )
        .unwrap();
        let mut blob = vec![34, 8, 10, 6];
        blob.extend_from_slice(b"worker");
        blob.extend([50, 36]);
        blob.extend_from_slice(ROOT.as_bytes());
        db.execute(
            "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
            [&blob],
        )
        .unwrap();

        let check = |expected_origin| {
            let mut metadata = AgentMetadata::default();
            assert_eq!(metadata.read_database(&db, CHILD), expected_origin);
            let agent = metadata.subagent().unwrap();
            assert_eq!(agent.name.as_deref(), Some("worker"));
            assert_eq!(agent.root_id.as_deref(), Some(ROOT));
            assert!(!agent.with_parent);
        };
        check(None);
        db.execute("CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER)", [])
            .unwrap();
        check(None);
        db.execute("INSERT INTO trajectory_meta VALUES (?1, 4, 22)", [CHILD])
            .unwrap();
        check(Some(22));
    }
}
