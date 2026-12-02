//! Subagent identity and navigation metadata within a session store

use super::antigravity_clean::{next_field, varint};
use super::antigravity_store::valid_id;
use rusqlite::{Connection, Row};
use serde::Serialize;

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
    fork: bool,
}

fn other_id(text: &str, id: &str) -> Option<String> {
    (valid_id(text) && !id.eq_ignore_ascii_case(text)).then(|| text.to_owned())
}

fn number(mut raw: &[u8]) -> Option<u64> {
    varint(&mut raw)?;
    varint(&mut raw)
}

impl AgentMetadata {
    pub fn from_summary(row: &Row<'_>, id: &str) -> Self {
        let mut meta = Self::default();
        if let Some(mut bytes) = row
            .get_ref("raw_summary")
            .ok()
            .and_then(|value| value.as_blob().ok())
        {
            while let Some((tag, body, raw)) = next_field(&mut bytes) {
                match tag {
                    138 => meta.read_metadata(body, id), // Summary field 17 holds trajectory metadata
                    194 => meta.fork |= std::str::from_utf8(body).is_ok_and(valid_id),
                    160 => meta.nested |= number(raw) == Some(16),
                    176 => meta.nested |= number(raw) == Some(22),
                    _ => {}
                }
            }
        }
        if let Ok(name) = row.get::<_, String>("agent_name") {
            if !name.trim().is_empty() {
                meta.info.name = Some(name);
            }
        }
        let depth = row.get::<_, i64>("nesting_depth").ok();
        if let Ok(parent) = row.get::<_, String>("parent_conversation_id") {
            let parent_id = other_id(&parent, id);
            meta.info.with_parent = parent_id.is_some() && depth.is_some_and(|d| d > 0);
            meta.info.parent_id = parent_id.or(meta.info.parent_id);
        }
        meta.nested |= depth.is_some_and(|d| d > 0)
            || row
                .get::<_, String>("source")
                .is_ok_and(|s| s == "CORTEX_TRAJECTORY_SOURCE_SUBAGENT");
        meta
    }

    fn read_metadata(&mut self, mut bytes: &[u8], id: &str) {
        while let Some((tag, body, raw)) = next_field(&mut bytes) {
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
    }

    pub fn read_database(&mut self, db: &Connection, id: &str) -> Option<i64> {
        let _ = db.query_row(
            "SELECT data FROM trajectory_metadata_blob WHERE id = 'main'",
            [],
            |row| {
                if let Ok(bytes) = row.get_ref(0)?.as_blob() {
                    self.read_metadata(bytes, id);
                }
                Ok(())
            },
        );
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
        first.filter(|_| first == last)
    }

    pub fn subagent(self) -> Option<Subagent> {
        // Some VS Code agents have depth zero and only a distinct root and agent name
        let named_worker = self.info.name.is_some()
            && self.info.root_id.is_some()
            && self.info.parent_id.is_none();
        (!self.fork && (self.nested || named_worker)).then_some(self.info)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHILD: &str = "10000000-0000-4000-8000-000000000002";
    const ROOT: &str = "10000000-0000-4000-8000-000000000001";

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
