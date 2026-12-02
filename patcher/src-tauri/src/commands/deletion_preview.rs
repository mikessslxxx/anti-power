//! Preview subagent descendants and cross-store index targets before deletion

use super::antigravity_clean::{locate_store, store_read_lock, NestedSessions};
use super::antigravity_scan::{open_db, require_idle_store};
use super::antigravity_store::{checked_file, INDEX_DB};
use super::index_only;
use super::sessions::SessionRef;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(super) type StoreIds = BTreeMap<PathBuf, BTreeSet<String>>;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePreview {
    pub(super) full_ids: BTreeSet<String>,
    pub(super) selected_children: StoreIds,
    pub(super) matching_ids: StoreIds,
    pub(super) matching_indexes: Vec<SessionRef>,
    pub(super) orphan_indexes: Vec<SessionRef>,
    subagent_count: usize,
    matching_index_count: usize,
    skipped_matching: Vec<String>,
    index_warning: Option<String>,
    cascade_warnings: Vec<String>,
}

fn nested_sessions(root: &Path) -> Result<NestedSessions> {
    let _lock = store_read_lock(root)?;
    require_idle_store(root)?;
    let db = checked_file(root, INDEX_DB)?
        .map(|path| open_db(&path))
        .transpose()?;
    NestedSessions::read(db.as_ref())
}

fn by_store<'a>(
    home: &Path,
    rows: &'a [SessionRef],
    warnings: &mut Vec<String>,
) -> BTreeMap<PathBuf, Vec<&'a SessionRef>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for row in rows {
        match locate_store(home, row) {
            Ok(root) => groups.entry(root).or_default().push(row),
            Err(error) => warnings.push(format!("{}: {error}", row.source_path.display())),
        }
    }
    groups
}

fn source_path(root: &Path, id: &str) -> PathBuf {
    root.join("conversations").join(format!("{id}.db"))
}

pub(super) fn preview(home: &Path, selected: &[SessionRef]) -> DeletePreview {
    let mut plan = DeletePreview::default();
    let mut covered: BTreeSet<_> = selected.iter().map(|row| row.source_path.clone()).collect();
    let mut full_ids: BTreeSet<_> = selected
        .iter()
        .filter(|row| !row.index_only)
        .map(|row| row.session_id.to_ascii_lowercase())
        .collect();
    for (root, rows) in by_store(home, selected, &mut plan.cascade_warnings) {
        let tree = match nested_sessions(&root) {
            Ok(tree) => tree,
            Err(error) => {
                plan.cascade_warnings
                    .push(format!("{}: {error}", root.display()));
                continue;
            }
        };
        let direct: Vec<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        let mut descendants = tree.related(&direct);
        for id in direct {
            descendants.remove(id);
        }
        for id in &descendants {
            let path = source_path(&root, id);
            if covered.insert(path.clone()) {
                plan.subagent_count += 1;
            }
            match index_only::session_has_data(&root, id) {
                Ok(true) => {
                    full_ids.insert(id.to_ascii_lowercase());
                }
                Ok(false) => {}
                Err(error) => plan
                    .cascade_warnings
                    .push(format!("{}: {error}", path.display())),
            }
        }
        if !descendants.is_empty() {
            plan.selected_children.insert(root, descendants);
        }
    }

    let (indexes, warning) = index_only::discover(home, selected, &full_ids);
    plan.full_ids = full_ids;
    plan.index_warning = warning;
    let selected_paths = covered.clone();
    let mut skipped_paths = BTreeSet::new();
    for (root, rows) in by_store(home, &indexes.matching, &mut plan.skipped_matching) {
        let tree = match nested_sessions(&root) {
            Ok(tree) => tree,
            Err(error) => {
                plan.skipped_matching
                    .push(format!("{}: {error}", root.display()));
                continue;
            }
        };
        for row in rows {
            let related = tree.related(&[&row.session_id]);
            let remaining = related
                .iter()
                .filter(|id| !selected_paths.contains(&source_path(&root, id)))
                .cloned()
                .collect();
            if let Err(error) = index_only::require_no_session_data(&root, &remaining) {
                plan.skipped_matching
                    .push(format!("{}: {error}", row.source_path.display()));
                skipped_paths.extend(related.iter().map(|id| source_path(&root, id)));
                continue;
            }
            plan.matching_indexes.push(row.clone());
            for id in related {
                if covered.insert(source_path(&root, &id)) {
                    plan.matching_index_count += 1;
                }

                plan.matching_ids
                    .entry(root.clone())
                    .or_default()
                    .insert(id);
            }
        }
    }
    plan.orphan_indexes = indexes
        .historical
        .into_iter()
        .filter(|row| {
            !covered.contains(&row.source_path) && !skipped_paths.contains(&row.source_path)
        })
        .collect();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_clean::delete_with_indexes;
    use crate::commands::antigravity_store::{CLI, DESKTOP};
    use rusqlite::{params, Connection};
    use std::{cell::Cell, fs};

    const P: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const C: &str = "bbbbbbbb-0000-4000-8000-000000000002";
    const D: &str = "dddddddd-0000-4000-8000-000000000003";
    const E: &str = "eeeeeeee-0000-4000-8000-000000000004";

    fn row(home: &Path, provider: &str, id: &str, parent: Option<&str>, full: bool) -> SessionRef {
        let root = home.join(if provider == CLI {
            ".gemini/antigravity-cli"
        } else {
            ".gemini/antigravity"
        });
        fs::create_dir_all(root.join("conversations")).unwrap();
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS conversation_summaries (
            conversation_id TEXT PRIMARY KEY, parent_conversation_id TEXT, nesting_depth INTEGER)",
        )
        .unwrap();
        db.execute(
            "INSERT INTO conversation_summaries VALUES (?1, ?2, ?3)",
            params![id, parent, i64::from(parent.is_some())],
        )
        .unwrap();
        let source_path = root.join("conversations").join(format!("{id}.db"));
        if full {
            fs::write(source_path.with_extension("pb"), b"session").unwrap();
        }
        SessionRef {
            provider_id: provider.to_owned(),
            session_id: id.to_owned(),
            source_path,
            index_only: !full,
        }
    }

    #[test]
    fn skips_leftover_indexes_while_another_store_is_being_modified() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let other = row(home, CLI, C, None, false);
        let root = locate_store(home, &other).unwrap();
        assert_eq!(preview(home, &selected).orphan_indexes.len(), 1);
        crate::commands::antigravity_clean::with_store_lock(&root, |_| {
            let plan = preview(home, &selected);
            assert!(plan.orphan_indexes.is_empty());
            assert!(plan.index_warning.is_some());
            Ok(())
        })
        .unwrap();
        assert_eq!(preview(home, &selected).orphan_indexes.len(), 1);
    }

    #[test]
    fn leftover_cleanup_preserves_prompts_in_any_store_including_after_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let remote_history = row(home, CLI, C, None, false);
        let late_history = row(home, CLI, D, None, false);
        let empty = row(home, CLI, E, None, false);
        let app = locate_store(home, &selected[0]).unwrap();
        let cli = locate_store(home, &late_history).unwrap();
        let line =
            |id: &str| format!(r#"{{"conversationId":"{id}","display":"saved prompt"}}"#) + "\n";
        let other_prompt = line(&C.to_ascii_uppercase());
        fs::write(app.join("history.jsonl"), line(P) + &other_prompt).unwrap();
        let plan = preview(home, &selected);
        assert_eq!(
            plan.orphan_indexes
                .iter()
                .map(|row| row.session_id.as_str())
                .collect::<Vec<_>>(),
            [D, E]
        );

        let late_prompt = line(D);
        fs::write(cli.join("history.jsonl"), &late_prompt).unwrap();
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None]);
        assert_eq!(report.orphan_indexes_deleted, 1);
        assert!(report
            .recovery
            .warnings
            .iter()
            .any(|warning| warning.contains(D)));
        assert!(indexed(home, &remote_history) && indexed(home, &late_history));
        assert!(!indexed(home, &empty));
        assert_eq!(
            fs::read_to_string(app.join("history.jsonl")).unwrap(),
            other_prompt
        );
        assert_eq!(
            fs::read_to_string(cli.join("history.jsonl")).unwrap(),
            late_prompt
        );
    }

    #[test]
    fn previews_new_children_and_rechecks_their_identity_after_each_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        assert_eq!(preview(home, &selected).subagent_count, 0);
        let child = row(home, DESKTOP, C, Some(P), true);
        let plan = preview(home, &selected);
        assert_eq!(plan.subagent_count, 1);
        let root = locate_store(home, &selected[0]).unwrap();
        Connection::open(root.join(INDEX_DB))
            .unwrap()
            .execute(
                "UPDATE conversation_summaries SET nesting_depth=0 WHERE conversation_id=?1",
                [C],
            )
            .unwrap();
        let added = row(home, DESKTOP, D, Some(P), true);

        let (report, stores) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|store, extra, indexes| {
                assert_eq!(store, root);
                assert!(!indexes);
                assert_eq!(extra, &BTreeSet::from([D.to_owned()]));
                assert!(store_read_lock(store).is_ok());
                Err("Canceled".into())
            },
        );
        assert!(stores.is_empty());
        assert_eq!(report.errors, [Some("Canceled".into())]);
        assert!(selected[0].source_path.with_extension("pb").is_file());
        assert!(added.source_path.with_extension("pb").is_file());

        let prompts = Cell::new(0);
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|_, extra, _| {
                match prompts.get() {
                    0 => {
                        assert_eq!(extra, &BTreeSet::from([D.to_owned()]));
                        row(home, DESKTOP, E, Some(D), true);
                    }
                    1 => assert_eq!(extra, &BTreeSet::from([E.to_owned()])),
                    _ => panic!("Unexpected confirmation"),
                }
                prompts.set(prompts.get() + 1);
                Ok(())
            },
        );
        assert_eq!(prompts.get(), 2);
        assert_eq!(report.errors, [None]);
        for id in [P, D, E] {
            assert!(!root.join(format!("conversations/{id}.pb")).exists());
        }
        assert!(child.source_path.with_extension("pb").is_file());
    }

    #[test]
    fn matching_store_previews_and_reconfirms_index_only_descendants() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let full = row(home, DESKTOP, C, None, true);
        let copy = row(home, CLI, P, None, false);
        row(home, CLI, C, Some(P), false);
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_indexes.len(), 1);
        assert_eq!(plan.matching_index_count, 2);
        assert_eq!(plan.subagent_count, 0);
        assert!(plan.orphan_indexes.is_empty());
        row(home, CLI, D, Some(C), false);
        let prompts = Cell::new(0);
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|root, ids, indexes| {
                assert!(indexes);
                assert_eq!(root, locate_store(home, &copy)?);
                assert_eq!(ids, &BTreeSet::from([D.to_owned()]));
                prompts.set(prompts.get() + 1);
                Ok(())
            },
        );
        assert_eq!(prompts.get(), 1);
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert!(full.source_path.with_extension("pb").is_file());
        let db = Connection::open(locate_store(home, &copy).unwrap().join(INDEX_DB)).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM conversation_summaries", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }

    #[test]
    fn counts_each_physical_index_once_including_children_linked_after_preview() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let child = row(home, DESKTOP, C, Some(P), false);
        row(home, DESKTOP, D, Some(C), false);
        let orphan = row(home, DESKTOP, E, None, false);
        let other = row(home, CLI, C, None, false);
        let plan = preview(home, &selected);
        assert_eq!(plan.subagent_count, 2);
        assert_eq!(plan.matching_index_count, 0);
        assert_eq!(
            plan.orphan_indexes
                .iter()
                .map(|s| &s.source_path)
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([&orphan.source_path, &other.source_path])
        );
        let batch = preview(home, &[selected[0].clone(), child]);
        assert_eq!(batch.subagent_count, 1);
        let root = locate_store(home, &selected[0]).unwrap();
        Connection::open(root.join(INDEX_DB)).unwrap()
            .execute("UPDATE conversation_summaries SET nesting_depth=1, parent_conversation_id=?1 WHERE conversation_id=?2", [P,E]).unwrap();
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|_, extra, _| {
                assert_eq!(extra, &BTreeSet::from([E.to_owned()]));
                Ok(())
            },
        );
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
    }

    fn delete_confirmed(
        home: &Path,
        rows: &[SessionRef],
        plan: &DeletePreview,
    ) -> crate::commands::sessions::DeleteReport {
        delete_with_indexes(
            home,
            rows,
            plan,
            Default::default(),
            || Ok(()),
            &|_, _, _| panic!("Unexpected change"),
        )
        .0
    }

    fn indexed(home: &Path, row: &SessionRef) -> bool {
        let db = Connection::open(locate_store(home, row).unwrap().join(INDEX_DB)).unwrap();
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversation_summaries WHERE conversation_id=?1)",
            [&row.session_id],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn canceling_a_batch_preserves_its_children_during_leftover_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [
            row(home, DESKTOP, P, None, true),
            row(home, CLI, D, None, true),
        ];
        let child = row(home, DESKTOP, C, None, false);
        let unrelated = row(home, DESKTOP, E, None, false);
        let plan = preview(home, &selected);
        assert_eq!((plan.subagent_count, plan.orphan_indexes.len()), (0, 2));
        let store = locate_store(home, &child).unwrap();
        Connection::open(store.join(INDEX_DB)).unwrap().execute(
            "UPDATE conversation_summaries SET nesting_depth=1, parent_conversation_id=?1 WHERE conversation_id=?2",
            [P, C]).unwrap();
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|root, extra, indexes| {
                assert_eq!(root, store);
                assert_eq!(extra, &BTreeSet::from([C.to_owned()]));
                assert!(!indexes);
                Err("Canceled".into())
            },
        );
        assert_eq!(report.errors, [Some("Canceled".into()), None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
        assert!(indexed(home, &selected[0]) && indexed(home, &child));
        assert!(!indexed(home, &unrelated));
    }

    #[test]
    fn mixed_case_parent_links_keep_original_filenames_in_archives_and_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let upper = C.to_ascii_uppercase();
        let child = row(home, DESKTOP, &upper, Some(&P.to_ascii_uppercase()), true);
        let grandchild = row(home, DESKTOP, D, Some(C), true);
        let plan = preview(home, &selected);
        assert_eq!(plan.subagent_count, 2);
        let output = home.join("backup.zip");
        let mut file = fs::File::create(&output).unwrap();
        crate::commands::session_archive::write_archive(
            home,
            DESKTOP,
            &selected[0].source_path,
            &output,
            &mut file,
        )
        .unwrap();
        let zip = zip::ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
        for id in [P, &upper, D] {
            assert!(zip
                .file_names()
                .any(|name| name == format!("antigravity/conversations/{id}.pb")));
        }
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None]);
        for row in [&child, &grandchild] {
            assert!(!indexed(home, row));
            assert!(!row.source_path.with_extension("pb").exists());
        }
    }

    #[test]
    fn matches_remote_indexes_only_after_the_complete_child_is_deleted() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let child = row(home, DESKTOP, C, Some(P), true);
        let remote = row(home, CLI, C, None, false);
        let plan = preview(home, &selected);
        assert_eq!((plan.subagent_count, plan.matching_index_count), (1, 1));
        let (failed, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Err("client running".into()),
            &|_, _, _| panic!("Unexpected change"),
        );
        assert!(failed.errors[0].is_some());
        assert!(indexed(home, &remote));
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert!(!child.source_path.with_extension("pb").exists());
        assert!(!indexed(home, &remote));
    }

    #[test]
    fn new_cross_store_matches_require_separate_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let remote = row(home, CLI, C, None, false);
        let plan = preview(home, &selected);
        assert_eq!(plan.orphan_indexes.len(), 1);
        let child = row(home, DESKTOP, C, Some(P), true);
        let calls = Cell::new(0);
        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            || Ok(()),
            &|root, ids, indexes| {
                assert_eq!(ids, &BTreeSet::from([C.to_owned()]));
                calls.set(calls.get() + 1);
                if indexes {
                    assert_eq!(root, locate_store(home, &remote)?);
                    Err("Canceled".into())
                } else {
                    assert_eq!(root, locate_store(home, &child)?);
                    Ok(())
                }
            },
        );
        assert_eq!(calls.get(), 2);
        assert_eq!(report.errors, [None]);
        assert_eq!(report.orphan_indexes_deleted, 0);
        assert!(!indexed(home, &child) && indexed(home, &remote));
    }

    #[test]
    fn preview_skips_only_matching_branches_with_local_session_data() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [
            row(home, DESKTOP, P, None, true),
            row(home, DESKTOP, E, None, true),
        ];
        let parent = row(home, CLI, P, None, false);
        let middle = row(home, CLI, C, Some(P), false);
        let child = row(home, CLI, D, Some(C), true);
        let other = row(home, CLI, E, None, false);
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);
        assert_eq!(plan.matching_indexes[0].source_path, other.source_path);
        assert!(plan.orphan_indexes.is_empty());
        assert_eq!(plan.skipped_matching.len(), 1);
        assert!(plan.skipped_matching[0].contains(P) && plan.skipped_matching[0].contains(D));
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None, None]);
        assert!(report.recovery.warnings.is_empty());
        assert!(indexed(home, &parent) && indexed(home, &middle) && indexed(home, &child));
        assert!(!indexed(home, &other));
    }

    #[test]
    fn unrelated_damaged_cache_allows_verified_matches_and_preserves_orphans() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [
            row(home, DESKTOP, P, None, true),
            row(home, DESKTOP, E, None, true),
        ];
        let remote = row(home, CLI, P, None, false);
        let leftover = row(home, CLI, D, None, false);
        let referenced = row(home, CLI, E, None, false);
        let cache = locate_store(home, &remote)
            .unwrap()
            .join("cache/conversation_metadata.json");
        fs::create_dir_all(cache.parent().unwrap()).unwrap();
        let damaged = format!("{{broken {}", E.to_ascii_uppercase());
        fs::write(&cache, &damaged).unwrap();
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);
        assert!(plan.index_warning.is_some() && plan.orphan_indexes.is_empty());
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None, None]);
        assert!(report.recovery.warnings.is_empty());
        assert!(!indexed(home, &remote) && indexed(home, &leftover));
        assert!(indexed(home, &referenced));
        assert_eq!(fs::read_to_string(cache).unwrap(), damaged);
    }
}
