//! Preview subagent descendants and cross-store index targets before deletion

use super::antigravity_clean::{
    locate_store, require_matching_artifact_spelling, selected_spellings, store_read_lock,
    NestedSessions, StoreLock,
};
use super::antigravity_scan::require_idle_store;
use super::index_only::{self, index_target_path};
use super::sessions::SessionRef;
use super::Result;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub(super) type StoreIds = BTreeMap<PathBuf, BTreeSet<String>>;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePreview {
    pub(super) full_ids: BTreeSet<String>,
    pub(super) selected_children: StoreIds,
    pub(super) matching_ids: StoreIds,
    pub(super) matching_indexes: Vec<SessionRef>,
    pub(super) orphan_indexes: Vec<SessionRef>,
    #[serde(default, skip_serializing_if = "StoreIds::is_empty")]
    pub(super) skipped_matching_roots: StoreIds,
    subagent_count: usize,
    matching_index_count: usize,
    skipped_matching: Vec<String>,
    index_warning: Option<String>,
    cascade_warnings: Vec<String>,
}

fn nested_sessions(root: &Path) -> Result<(StoreLock, NestedSessions)> {
    let lock = store_read_lock(root)?;
    require_idle_store(root)?;
    Ok((lock, NestedSessions::read_store(root)?))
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

pub(super) fn source_path(root: &Path, id: &str) -> PathBuf {
    root.join("conversations")
        .join(format!("{}.db", id.to_ascii_lowercase()))
}

pub(super) fn preview(home: &Path, selected: &[SessionRef]) -> DeletePreview {
    let mut plan = DeletePreview::default();
    let mut covered: BTreeSet<_> = selected.iter().map(index_target_path).collect();
    // Keep unchecked branches out of the leftover sweep even when their children have no data
    let mut skipped_paths = BTreeSet::new();
    let mut skipped_stores = BTreeSet::new();
    for (root, rows) in by_store(home, selected, &mut plan.cascade_warnings) {
        let (_lock, tree) = match nested_sessions(&root) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                plan.cascade_warnings
                    .push(format!("{}: {error}", root.display()));
                skipped_stores.insert(root);
                continue;
            }
        };
        let direct: Vec<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        let checked = |roots: &[&str]| -> Result<BTreeSet<String>> {
            let ids = tree.checked_branch(roots, &direct)?;
            let spellings = selected_spellings(&ids, direct.iter().copied());
            require_matching_artifact_spelling(&root, &spellings)?;
            Ok(ids)
        };
        // Walk the tree and scan artifact spellings once unless a branch needs to be isolated
        let related = match checked(&direct) {
            Ok(ids) => ids,
            Err(_) => {
                let mut healthy = BTreeSet::new();
                for row in &rows {
                    let roots = [row.session_id.as_str()];
                    match checked(&roots) {
                        Ok(ids) => healthy.extend(ids),
                        Err(error) => {
                            plan.cascade_warnings
                                .push(format!("{}: {error}", row.source_path.display()));
                            skipped_paths.extend(
                                tree.related(&roots).iter().map(|id| source_path(&root, id)),
                            );
                        }
                    }
                }
                healthy
            }
        };
        let mut descendants = related.clone();
        for id in &direct {
            descendants.remove(*id);
        }
        for id in &descendants {
            if covered.insert(source_path(&root, id)) {
                plan.subagent_count += 1;
            }
        }
        if !descendants.is_empty() {
            plan.selected_children.insert(root.clone(), descendants);
        }
        let placeholders: BTreeSet<_> = rows
            .iter()
            .filter(|row| row.index_only)
            .map(|row| row.session_id.to_ascii_lowercase())
            .collect();
        for id in related {
            let key = id.to_ascii_lowercase();
            if placeholders.contains(&key) {
                continue;
            }
            match index_only::session_has_data(&root, &id) {
                Ok(true) => {
                    plan.full_ids.insert(key);
                }
                Ok(false) => {}
                Err(error) => plan
                    .cascade_warnings
                    .push(format!("{}/conversations/{id}.db: {error}", root.display())),
            }
        }
    }

    let (indexes, warning) = index_only::discover(home, selected, &plan.full_ids);
    plan.index_warning = warning;
    let selected_paths = covered.clone();
    for (root, rows) in by_store(home, &indexes.matching, &mut plan.skipped_matching) {
        let (_lock, tree) = match nested_sessions(&root) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                plan.skipped_matching
                    .push(format!("{}: {error}", root.display()));
                plan.skipped_matching_roots.insert(
                    root.clone(),
                    rows.iter().map(|row| row.session_id.clone()).collect(),
                );
                skipped_stores.insert(root);
                continue;
            }
        };
        // Check shared files once under the store lock, keeping eligibility branch-specific
        let roots: Vec<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        let mut remaining = tree.related(&roots);
        remaining.retain(|id| !selected_paths.contains(&source_path(&root, id)));
        let conflicts = index_only::preview_matching_indexes(&root, &remaining);
        for row in rows {
            let roots = [row.session_id.as_str()];
            let related = tree.checked_related(&roots).and_then(|related| {
                if let Ok(blocked) = &conflicts {
                    if let Some(reason) = related
                        .iter()
                        .find_map(|id| blocked.get(&id.to_ascii_lowercase()))
                    {
                        return Err(reason.clone().into());
                    }
                } else {
                    // Isolate a bad file or spelling conflict to the affected branches
                    let branch = related.intersection(&remaining).cloned().collect();
                    index_only::require_matching_index_targets(&root, &branch)?;
                }
                Ok(related)
            });
            let related = match related {
                Ok(ids) => ids,
                Err(error) => {
                    plan.skipped_matching
                        .push(format!("{}: {error}", row.source_path.display()));
                    plan.skipped_matching_roots
                        .entry(root.clone())
                        .or_default()
                        .insert(row.session_id.clone());
                    skipped_paths
                        .extend(tree.related(&roots).iter().map(|id| source_path(&root, id)));
                    continue;
                }
            };
            plan.matching_indexes.push(row.clone());
            for id in &related {
                if covered.insert(source_path(&root, id)) {
                    plan.matching_index_count += 1;
                }
            }
            plan.matching_ids
                .entry(root.clone())
                .or_default()
                .extend(related);
        }
    }
    plan.orphan_indexes = indexes
        .historical
        .into_iter()
        .filter(|row| {
            let path = index_target_path(row);
            !covered.contains(&path)
                && !skipped_paths.contains(&path)
                && !path
                    .parent()
                    .and_then(Path::parent)
                    .is_some_and(|root| skipped_stores.contains(root))
        })
        .collect();
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::antigravity_clean::{delete_with_indexes, ConfirmChange};
    use crate::commands::antigravity_store::{CLI, DESKTOP, INDEX_DB, T3};
    use crate::commands::sessions::DeleteReport;
    use rusqlite::{params, Connection};
    use std::{cell::Cell, fs};

    const P: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const C: &str = "bbbbbbbb-0000-4000-8000-000000000002";
    const D: &str = "dddddddd-0000-4000-8000-000000000003";
    const E: &str = "eeeeeeee-0000-4000-8000-000000000004";
    const F: &str = "ffffffff-0000-4000-8000-000000000005";
    const G: &str = "11111111-0000-4000-8000-000000000006";

    fn row(home: &Path, provider: &str, id: &str, parent: Option<&str>, full: bool) -> SessionRef {
        let root = home.join(if provider == T3 {
            ".t3/userdata/providers/antigravity/sample/antigravity-acp"
        } else if provider == CLI {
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
        let row = SessionRef::in_store(&root, provider, id, !full);
        if full {
            fs::write(row.source_path.with_extension("pb"), b"session").unwrap();
        }
        row
    }

    #[test]
    fn t3_only_removes_matching_indexes_and_preserves_unrelated_records() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let copy = row(home, T3, P, None, false);
        let unrelated = row(home, T3, D, None, false);
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);
        assert!(plan.orphan_indexes.is_empty());
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None]);
        assert!(
            report.recovery.warnings.is_empty(),
            "{:?}",
            report.recovery.warnings
        );
        assert!(!indexed(home, &copy));
        assert!(indexed(home, &unrelated));
        let selected = [unrelated.clone()];
        assert_eq!(
            delete_confirmed(home, &selected, &preview(home, &selected)).errors,
            [None]
        );
        assert!(!indexed(home, &unrelated));
    }

    #[test]
    fn selected_and_matching_t3_indexes_leave_plugin_files_untouched() {
        for direct in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path();
            let index = row(home, T3, P, None, false);
            let panel = locate_store(home, &index)
                .unwrap()
                .join("sidecar_data/demo/panel");
            let event = panel.join("events/123.json");
            let log = panel.join("logs/sidecar.log");
            fs::create_dir_all(event.parent().unwrap()).unwrap();
            fs::create_dir_all(log.parent().unwrap()).unwrap();
            let bytes = serde_json::json!({"payload":{"conversationMetadata":{"metadata":{"rootConversationId":P}}}}).to_string();
            let lines = format!("session {P}\nkeep\n");
            fs::write(&event, &bytes).unwrap();
            fs::write(&log, &lines).unwrap();
            let selected = [if direct {
                index.clone()
            } else {
                row(home, DESKTOP, P, None, true)
            }];
            let report = delete_confirmed(home, &selected, &preview(home, &selected));
            assert_eq!(report.errors, [None]);
            assert!(!indexed(home, &index));
            assert_eq!(fs::read_to_string(event).unwrap(), bytes);
            assert_eq!(fs::read_to_string(log).unwrap(), lines);
        }
    }

    #[test]
    fn shared_preview_checks_keep_protected_branches_and_allow_unrelated_indexes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, D, E, F].map(|id| row(home, DESKTOP, id, None, true));
        let [parent, cached, archived, empty] =
            [P, D, E, F].map(|id| row(home, CLI, id, None, false));
        let child = row(home, CLI, C, Some(P), false);
        let root = locate_store(home, &parent).unwrap();
        let cache = root
            .join(crate::commands::antigravity_store::TOKEN_MONITOR_CACHE)
            .join(D);
        let backups = home.join(".gemini/.um-session-migration-backups/archived-sources/cli");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&backups).unwrap();
        fs::write(cache.join("manifest.json"), "{}").unwrap();
        fs::write(backups.join(format!("{E}.protected.json")), "{}").unwrap();
        fs::write(
            root.join("history.jsonl"),
            format!(r#"{{"conversationId":"{}"}}"#, C.to_ascii_uppercase()),
        )
        .unwrap();
        fs::write(&empty.source_path, []).unwrap();

        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);
        assert_eq!(plan.matching_indexes[0].session_id, F);
        assert_eq!(plan.skipped_matching.len(), 3);
        assert!(plan.orphan_indexes.is_empty());
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None, None, None, None]);
        assert!(!indexed(home, &empty));
        for kept in [parent, child, cached, archived] {
            assert!(indexed(home, &kept));
        }
    }

    #[test]
    fn token_monitor_files_protect_matching_and_historical_indexes() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let matching = row(home, CLI, P, None, false);
        let historical = row(home, CLI, D, None, false);
        let root = locate_store(home, &matching).unwrap();
        let before = preview(home, &selected);
        assert_eq!(
            (before.matching_index_count, before.orphan_indexes.len()),
            (1, 1)
        );
        for id in [P, D] {
            let dir = root
                .join(crate::commands::antigravity_store::TOKEN_MONITOR_CACHE)
                .join(id.to_ascii_uppercase());
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("usage.jsonl"), "{}").unwrap();
        }
        let after = preview(home, &selected);
        assert_eq!(after.matching_index_count, 0);
        assert!(after.orphan_indexes.is_empty());
        let report = delete_confirmed(home, &selected, &before);
        assert_eq!(report.errors, [None]);
        assert!(indexed(home, &matching) && indexed(home, &historical));
    }

    #[test]
    fn rechecks_t3_copies_and_refuses_forged_index_flags_and_live_children() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let mut copy = row(home, T3, P, None, false);
        let plan = preview(home, &selected);
        fs::write(copy.source_path.with_extension("pb"), b"new").unwrap();
        let report = delete_confirmed(home, &selected, &plan);
        assert!(!report.recovery.warnings.is_empty());
        assert!(indexed(home, &copy));
        copy.index_only = false;
        assert!(locate_store(home, &copy).is_err());
        copy.index_only = true;
        let parent = row(home, T3, D, None, false);
        let child = row(home, T3, E, Some(D), true);
        let targets = [copy, parent];
        let report = delete_confirmed(home, &targets, &preview(home, &targets));
        assert!(report.errors.iter().all(Option::is_some));
        assert!(targets.iter().all(|r| indexed(home, r)));
        assert_eq!(
            fs::read(child.source_path.with_extension("pb")).unwrap(),
            b"session"
        );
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
        assert_eq!(orphan_ids(&plan), [D, E]);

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

        let (report, stores) =
            delete_confirming_changes(home, &selected, &plan, &|store, extra, indexes| {
                assert_eq!(store, root);
                assert!(!indexes);
                assert_eq!(extra, &BTreeSet::from([D.to_owned()]));
                assert!(store_read_lock(store).is_ok());
                Err("Canceled".into())
            });
        assert!(stores.is_empty());
        assert_eq!(report.errors, [Some("Canceled".into())]);
        assert!(selected[0].source_path.with_extension("pb").is_file());
        assert!(added.source_path.with_extension("pb").is_file());

        let prompts = Cell::new(0);
        let (report, _) = delete_confirming_changes(home, &selected, &plan, &|_, extra, _| {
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
        });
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
        let (report, _) =
            delete_confirming_changes(home, &selected, &plan, &|root, ids, indexes| {
                assert!(indexes);
                assert_eq!(root, locate_store(home, &copy)?);
                assert_eq!(ids, &BTreeSet::from([D.to_owned()]));
                prompts.set(prompts.get() + 1);
                Ok(())
            });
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
        reparent(&root, E, P, 1);
        let (report, _) = delete_confirming_changes(home, &selected, &plan, &|_, extra, _| {
            assert_eq!(extra, &BTreeSet::from([E.to_owned()]));
            Ok(())
        });
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
    }

    fn orphan_ids(plan: &DeletePreview) -> Vec<&str> {
        plan.orphan_indexes
            .iter()
            .map(|row| row.session_id.as_str())
            .collect()
    }

    fn delete_confirmed(home: &Path, rows: &[SessionRef], plan: &DeletePreview) -> DeleteReport {
        delete_confirming_changes(home, rows, plan, &|_, _, _| panic!("Unexpected change")).0
    }

    fn delete_confirming_changes(
        home: &Path,
        rows: &[SessionRef],
        plan: &DeletePreview,
        confirm: &ConfirmChange<'_>,
    ) -> (DeleteReport, BTreeSet<PathBuf>) {
        delete_with_indexes(home, rows, plan, Default::default(), |_| Ok(()), confirm)
    }

    fn reparent(root: &Path, child: &str, parent: &str, depth: i64) {
        Connection::open(root.join(INDEX_DB))
            .unwrap()
            .execute(
                "UPDATE conversation_summaries SET parent_conversation_id = ?1, nesting_depth = ?2
                 WHERE conversation_id = ?3",
                params![parent, depth, child],
            )
            .unwrap();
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
        reparent(&store, C, P, 1);
        let (report, _) =
            delete_confirming_changes(home, &selected, &plan, &|root, extra, indexes| {
                assert_eq!(root, store);
                assert_eq!(extra, &BTreeSet::from([C.to_owned()]));
                assert!(!indexes);
                Err("Canceled".into())
            });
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
            |_| Err("client running".into()),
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
        let (report, _) =
            delete_confirming_changes(home, &selected, &plan, &|root, ids, indexes| {
                assert_eq!(ids, &BTreeSet::from([C.to_owned()]));
                calls.set(calls.get() + 1);
                if indexes {
                    assert_eq!(root, locate_store(home, &remote)?);
                    Err("Canceled".into())
                } else {
                    assert_eq!(root, locate_store(home, &child)?);
                    Ok(())
                }
            });
        assert_eq!(calls.get(), 2);
        assert_eq!(report.errors, [None]);
        assert_eq!(report.orphan_indexes_deleted, 0);
        assert!(!indexed(home, &child) && indexed(home, &remote));
    }

    #[test]
    fn preview_skips_only_matching_branches_with_local_session_data() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, E].map(|id| row(home, DESKTOP, id, None, true));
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

    fn write_truncated_trajectory(row: &SessionRef) {
        Connection::open(&row.source_path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE trajectory_metadata_blob (id TEXT PRIMARY KEY, data BLOB);
                 INSERT INTO trajectory_metadata_blob VALUES ('main', X'80');",
            )
            .unwrap();
    }

    #[test]
    fn unreadable_selected_branch_keeps_its_children_and_previews_healthy_branches() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, D].map(|id| row(home, DESKTOP, id, None, true));
        let broken = row(home, DESKTOP, C, Some(P), true);
        write_truncated_trajectory(&broken);
        let sibling = row(home, DESKTOP, E, Some(P), false);
        let healthy = row(home, DESKTOP, F, Some(D), true);
        let leftover = row(home, DESKTOP, G, None, false);

        let plan = preview(home, &selected);
        let root = locate_store(home, &selected[0]).unwrap();
        assert_eq!(plan.subagent_count, 1);
        assert_eq!(
            plan.selected_children[&root],
            BTreeSet::from([F.to_owned()])
        );
        assert_eq!(plan.full_ids, BTreeSet::from([D.to_owned(), F.to_owned()]));
        assert_eq!(plan.cascade_warnings.len(), 1);
        assert!(plan.cascade_warnings[0].contains(C));
        assert_eq!(plan.orphan_indexes.len(), 1);
        assert_eq!(plan.orphan_indexes[0].source_path, leftover.source_path);

        let report = delete_confirmed(home, &selected, &plan);
        assert!(report.errors[0]
            .as_ref()
            .unwrap()
            .contains("Cannot verify fork metadata"));
        assert_eq!(report.errors[1], None);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
        for row in [&selected[0], &broken, &sibling] {
            assert!(indexed(home, row));
        }
        assert!(broken.source_path.is_file());
        for row in [&selected[1], &healthy, &leftover] {
            assert!(!indexed(home, row));
            assert!(!row.source_path.with_extension("pb").exists());
        }
    }

    #[test]
    fn batch_retry_honors_explicit_child_selection_in_either_order() {
        for child_first in [false, true] {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path();
            let parent = row(home, DESKTOP, P, None, true);
            let child = row(home, DESKTOP, C, Some(P), true);
            write_truncated_trajectory(&child);
            let grandchild = row(home, DESKTOP, E, Some(C), false);
            let stale = row(home, DESKTOP, D, None, false);
            let root = locate_store(home, &parent).unwrap();
            let mut selected = [parent, child, stale];
            if child_first {
                selected.swap(0, 1);
            }
            let plan = preview(home, &selected);
            assert!(plan.cascade_warnings.is_empty());
            assert_eq!(plan.subagent_count, 1);
            assert_eq!(
                plan.selected_children[&root],
                BTreeSet::from([E.to_owned()])
            );
            assert_eq!(plan.full_ids, BTreeSet::from([P.to_owned(), C.to_owned()]));
            assert!(plan.orphan_indexes.is_empty());

            let data = selected[2].source_path.with_extension("pb");
            fs::write(&data, b"new data after confirmation").unwrap();
            let report = delete_confirmed(home, &selected, &plan);
            assert_eq!(
                report.errors[..2],
                [None, None],
                "child_first={child_first}"
            );
            assert!(report.errors[2]
                .as_ref()
                .is_some_and(|error| error.contains("Session data is present")));
            for row in [&selected[0], &selected[1], &grandchild] {
                assert!(!indexed(home, row));
                assert!(!row.source_path.exists());
                assert!(!row.source_path.with_extension("pb").exists());
            }
            assert!(indexed(home, &selected[2]));
            assert_eq!(fs::read(data).unwrap(), b"new data after confirmation");
        }
    }

    #[test]
    fn unreadable_matching_branch_keeps_its_summary_only_children() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, E].map(|id| row(home, DESKTOP, id, None, true));
        let parent = row(home, CLI, P, None, false);
        let broken = row(home, CLI, C, Some(P), true);
        write_truncated_trajectory(&broken);
        let sibling = row(home, CLI, D, Some(P), false);
        let healthy = row(home, CLI, E, None, false);
        let healthy_child = row(home, CLI, F, Some(E), false);
        let leftover = row(home, CLI, G, None, false);

        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 2);
        assert_eq!(plan.matching_indexes.len(), 1);
        assert_eq!(plan.matching_indexes[0].source_path, healthy.source_path);
        assert_eq!(plan.skipped_matching.len(), 1);
        assert!(plan.skipped_matching[0].contains(C));
        assert_eq!(plan.orphan_indexes.len(), 1);
        assert_eq!(plan.orphan_indexes[0].source_path, leftover.source_path);

        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None, None]);
        assert!(report.recovery.warnings.is_empty());
        assert_eq!(report.orphan_indexes_deleted, 1);
        for row in [&parent, &broken, &sibling] {
            assert!(indexed(home, row));
        }
        assert!(broken.source_path.is_file());
        for row in [
            &selected[0],
            &selected[1],
            &healthy,
            &healthy_child,
            &leftover,
        ] {
            assert!(!indexed(home, row));
        }
    }

    #[test]
    fn historical_cleanup_preserves_indexes_reparented_into_blocked_branches() {
        for (provider, blocked_at_preview) in [(DESKTOP, true), (CLI, true), (CLI, false)] {
            let temp = tempfile::tempdir().unwrap();
            let home = temp.path();
            let selected = [P, D].map(|id| row(home, DESKTOP, id, None, true));
            let parent = if provider == CLI {
                row(home, CLI, P, None, false)
            } else {
                selected[0].clone()
            };
            let broken = row(home, provider, C, Some(P), false);
            if blocked_at_preview {
                write_truncated_trajectory(&broken);
            }
            let existing_child = row(home, provider, E, Some(P), false);
            let reparented = row(home, provider, F, None, false);
            let unrelated = row(home, provider, G, None, false);

            let plan = preview(home, &selected);
            assert_eq!(
                plan.matching_indexes.len(),
                usize::from(provider == CLI && !blocked_at_preview)
            );
            assert_eq!(
                plan.skipped_matching.len(),
                usize::from(provider == CLI && blocked_at_preview)
            );
            assert_eq!(orphan_ids(&plan), [G, F]);
            let plan = serde_json::from_value(serde_json::to_value(plan).unwrap()).unwrap();
            if !blocked_at_preview {
                write_truncated_trajectory(&broken);
            }
            let root = locate_store(home, &parent).unwrap();
            reparent(&root, F, &E.to_ascii_uppercase(), 2);

            let report = delete_confirmed(home, &selected, &plan);
            assert_eq!(report.errors[0].is_some(), provider == DESKTOP);
            assert_eq!(report.errors[1], None);
            assert_eq!(report.orphan_indexes_deleted, 1);
            assert!(report
                .recovery
                .warnings
                .iter()
                .any(|warning| warning.contains(F) && warning.contains("belongs to a branch")));
            for row in [&parent, &broken, &existing_child, &reparented] {
                assert!(indexed(home, row));
            }
            assert!(!indexed(home, &unrelated));
            assert!(!indexed(home, &selected[1]));
        }
    }

    #[test]
    fn batch_retry_keeps_conflicting_uuid_spellings_out_of_parent_and_direct_deletions() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let parent = row(home, DESKTOP, P, None, true);
        let lower = row(home, DESKTOP, C, Some(P), true);
        let mut upper = lower.clone();
        upper.session_id = C.to_ascii_uppercase();
        upper.source_path = upper
            .source_path
            .with_file_name(format!("{}.db", upper.session_id));
        let independent = row(home, DESKTOP, D, None, true);
        let selected = [parent, lower, upper, independent];
        let report = delete_confirmed(home, &selected, &preview(home, &selected));
        for (index, error) in report.errors[..3].iter().enumerate() {
            assert!(
                error
                    .as_ref()
                    .is_some_and(|message| message.contains("different ID spelling")),
                "target {index}: {error:?}"
            );
            if index != 2 {
                assert!(indexed(home, &selected[index]));
                assert!(selected[index].source_path.with_extension("pb").is_file());
            }
        }
        assert!(report.errors[3].is_none());
        assert!(!indexed(home, &selected[3]));
        fs::remove_file(selected[1].source_path.with_extension("pb")).unwrap();
        let mut indexes = selected[1..3].to_vec();
        for row in &mut indexes {
            row.index_only = true;
        }
        assert_eq!(
            delete_confirmed(home, &indexes, &preview(home, &indexes)).errors,
            [None, None]
        );
    }

    #[test]
    fn locked_fork_metadata_blocks_the_parent_but_not_unrelated_targets() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, D].map(|id| row(home, DESKTOP, id, None, true));
        let child = row(home, DESKTOP, C, Some(P), true);
        let db = Connection::open(&child.source_path).unwrap();
        db.execute_batch(
            "CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB);
            INSERT INTO trajectory_metadata_blob VALUES ('main', X'7801');",
        )
        .unwrap();
        let plan = preview(home, &selected);
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let locked_preview = preview(home, &selected);
        assert!(locked_preview
            .cascade_warnings
            .iter()
            .any(|warning| warning.contains(C)));
        let report = delete_confirmed(home, &selected, &plan);
        assert!(report.errors[0]
            .as_ref()
            .unwrap()
            .contains("Cannot verify fork metadata"));
        assert!(report.errors[1].is_none());
        assert!(indexed(home, &selected[0]) && indexed(home, &child));
        assert!(child.source_path.is_file());
        db.execute_batch("ROLLBACK").unwrap();
        let parent = &selected[..1];
        assert_eq!(
            delete_confirmed(home, parent, &preview(home, parent)).errors,
            [None]
        );
        assert!(indexed(home, &child) && child.source_path.is_file());
    }

    #[test]
    fn batch_retry_keeps_the_index_only_guard_for_an_explicitly_selected_child() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [
            row(home, DESKTOP, P, None, true),
            row(home, DESKTOP, C, Some(P), false),
            row(home, DESKTOP, D, None, true),
        ];
        let plan = preview(home, &selected);
        let data = selected[1].source_path.with_extension("pb");
        fs::write(&data, b"new session data").unwrap();

        let report = delete_confirmed(home, &selected, &plan);
        assert!(report.errors[..2].iter().all(Option::is_some));
        assert_eq!(report.errors[2], None);
        assert!(indexed(home, &selected[0]) && indexed(home, &selected[1]));
        assert!(!indexed(home, &selected[2]));
        assert_eq!(fs::read(data).unwrap(), b"new session data");
    }

    #[test]
    fn preview_and_cleanup_keep_marked_forks_and_children_with_ambiguous_ownership() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let marked_fork = row(home, DESKTOP, C, Some(P), true);
        let ambiguous = row(home, DESKTOP, D, Some(P), true);
        let nested = row(home, DESKTOP, E, Some(P), true);
        row(home, DESKTOP, &D.to_ascii_uppercase(), None, false);
        let root = locate_store(home, &selected[0]).unwrap();
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute(
            "ALTER TABLE conversation_summaries ADD raw_summary BLOB",
            [],
        )
        .unwrap();
        let marker = [&[194, 1, 36], P.as_bytes()].concat();
        db.execute(
            "UPDATE conversation_summaries SET raw_summary = ?1 WHERE conversation_id = ?2",
            params![marker, C],
        )
        .unwrap();
        drop(db);

        let plan = preview(home, &selected);
        assert_eq!(plan.subagent_count, 1);
        assert!(plan.orphan_indexes.is_empty());
        assert_eq!(delete_confirmed(home, &selected, &plan).errors, [None]);
        for row in [&marked_fork, &ambiguous] {
            assert!(indexed(home, row));
            assert!(row.source_path.with_extension("pb").is_file());
        }
        assert!(!indexed(home, &nested));
    }

    #[test]
    fn leftover_preview_propagates_protection_from_a_nested_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, E, None, true)];
        let parent = row(home, CLI, P, None, false);
        let middle = row(home, CLI, C, Some(P), false);
        let child = row(home, CLI, D, Some(C), false);
        let root = locate_store(home, &selected[0]).unwrap();
        fs::write(
            root.join("history.jsonl"),
            format!(r#"{{"conversationId":"{D}","display":"keep"}}"#),
        )
        .unwrap();

        let plan = preview(home, &selected);
        assert!(plan.orphan_indexes.is_empty());
        assert_eq!(delete_confirmed(home, &selected, &plan).errors, [None]);
        for row in [&parent, &middle, &child] {
            assert!(indexed(home, row));
        }
    }

    #[test]
    fn matching_index_is_counted_once_and_kept_if_local_history_appears() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let remote = row(home, CLI, P, None, false);
        let upper = row(home, CLI, &P.to_ascii_uppercase(), None, false);
        let root = locate_store(home, &remote).unwrap();
        let history = root.join("history.jsonl");
        let prompt = format!(r#"{{"conversationId":"{P}","display":"keep"}}"#);
        fs::write(&history, &prompt).unwrap();
        let blocked = preview(home, &selected);
        assert_eq!(blocked.matching_index_count, 0);
        assert_eq!(blocked.skipped_matching.len(), 1);
        fs::remove_file(&history).unwrap();
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);
        assert_eq!(plan.matching_indexes.len(), 1);

        let (report, _) = delete_with_indexes(
            home,
            &selected,
            &plan,
            Default::default(),
            |_| {
                if fs::read_dir(&root)?.any(|entry| {
                    entry
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(crate::commands::antigravity_clean::STAGE_PREFIX)
                }) {
                    fs::write(&history, &prompt)?;
                }
                Ok(())
            },
            &|_, _, _| panic!("Unexpected change"),
        );
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings[0].contains("prompt history"));
        assert!(indexed(home, &remote) && indexed(home, &upper));
        assert_eq!(fs::read_to_string(history).unwrap(), prompt);
    }

    #[test]
    fn matching_index_keeps_a_placeholder_with_a_new_migration_protection_marker() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [row(home, DESKTOP, P, None, true)];
        let remote = row(home, CLI, P, None, false);
        fs::write(&remote.source_path, []).unwrap();
        let plan = preview(home, &selected);
        assert_eq!(plan.matching_index_count, 1);

        let backups = home.join(".gemini/.um-session-migration-backups/archived-sources/cli");
        fs::create_dir_all(&backups).unwrap();
        let marker = backups.join(format!("{P}.protected.json"));
        fs::write(&marker, b"{}").unwrap();
        let report = delete_confirmed(home, &selected, &plan);
        assert_eq!(report.errors, [None]);
        assert!(report.recovery.warnings[0].contains("migration archive"));
        assert!(indexed(home, &remote) && remote.source_path.is_file());
        assert!(marker.is_file());
    }

    #[test]
    fn unrelated_damaged_cache_allows_verified_matches_and_preserves_orphans() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let selected = [P, E].map(|id| row(home, DESKTOP, id, None, true));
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
