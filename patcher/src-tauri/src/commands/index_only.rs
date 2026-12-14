//! Select and validate index-only cleanup targets

use super::antigravity_clean::{
    require_matching_artifact_spelling, session_files, store_read_lock, store_wide, NestedSessions,
};
use super::antigravity_scan::{
    cached_index, catalog_ids, history_matches, index_artifact_ids, mentions_id,
    require_idle_store, token_cache_ids, CachedIndex,
};
use super::antigravity_store::{
    checked_path, conversation_path, roots, strict_roots, valid_id, CLI, DESKTOP, T3,
};
use super::sessions::SessionRef;
use super::usage_monitor;
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub(super) struct Targets {
    pub matching: Vec<SessionRef>,
    pub historical: Vec<SessionRef>,
}

pub(super) fn index_target_path(row: &SessionRef) -> PathBuf {
    row.source_path
        .with_file_name(format!("{}.db", row.session_id.to_ascii_lowercase()))
}

/// Discover matching copies and historical indexes before asking for confirmation
pub(super) fn discover(
    home: &Path,
    selected: &[SessionRef],
    full_ids: &BTreeSet<String>,
) -> (Targets, Option<String>) {
    let mut targets = Targets {
        matching: Vec::new(),
        historical: Vec::new(),
    };
    if !selected.is_empty() && selected.iter().all(|row| row.provider_id == T3) {
        return (targets, None);
    }
    let selected_ids: HashSet<_> = selected
        .iter()
        .map(|row| row.session_id.to_ascii_lowercase())
        .collect();
    let selected_paths: HashSet<_> = selected.iter().map(index_target_path).collect();
    let mut historical = Vec::new();
    let mut sources = Vec::new();
    let mut warnings = Vec::new();
    let mut artifacts = HashSet::new();
    for provider in [DESKTOP, CLI, T3] {
        let stores = strict_roots(home, provider).unwrap_or_else(|error| {
            warnings.push(error.to_string());
            roots(home, provider).unwrap_or_default()
        });
        for root in stores {
            sources.push(root.clone());
            let Inventory {
                artifacts: local,
                ids,
                nested,
            } = match index_inventory(home, &root, provider, full_ids, &mut warnings) {
                Ok(records) => records,
                Err(error) => {
                    warnings.push(format!("{}: {error}", root.display()));
                    continue;
                }
            };
            let mut seen = HashSet::new();
            let mut candidates = Vec::new();
            for id in ids.into_iter().filter(|id| valid_id(id)) {
                let key = id.to_ascii_lowercase();
                if !seen.insert(key.clone()) {
                    continue;
                }
                let row = SessionRef {
                    provider_id: provider.to_owned(),
                    source_path: conversation_path(&root, &id),
                    session_id: id,
                    index_only: true,
                };
                if full_ids.contains(&key) && !selected_paths.contains(&index_target_path(&row)) {
                    if !local.contains(&key)
                        || require_no_session_data(&root, &BTreeSet::from([row.session_id.clone()]))
                            .is_ok()
                    {
                        targets.matching.push(row);
                    }
                } else if provider != T3 && !selected_ids.contains(&key) {
                    candidates.push(row);
                }
            }
            if !candidates.is_empty() {
                historical.push((nested, candidates));
            }
            artifacts.extend(local);
        }
    }
    if warnings.is_empty() {
        let ids = historical
            .iter()
            .flat_map(|(nested, candidates)| {
                let roots: Vec<_> = candidates
                    .iter()
                    .map(|row| row.session_id.as_str())
                    .collect();
                nested.related(&roots)
            })
            .map(|id| id.to_ascii_lowercase())
            .filter(|id| !artifacts.contains(id))
            .collect();
        match protected_ids(home, &sources, &ids) {
            Ok(mut protected) => {
                protected.extend(artifacts);
                for (nested, candidates) in historical {
                    let ancestors = nested.ancestors_of(&protected);
                    targets
                        .historical
                        .extend(candidates.into_iter().filter(|row| {
                            let id = row.session_id.to_ascii_lowercase();
                            !protected.contains(&id) && !ancestors.contains(id.as_str())
                        }));
                }
            }
            Err(error) => warnings.push(error.to_string()),
        }
    }
    targets
        .matching
        .sort_by(|a, b| a.source_path.cmp(&b.source_path));
    targets
        .historical
        .sort_by(|a, b| a.source_path.cmp(&b.source_path));
    (targets, (!warnings.is_empty()).then(|| warnings.join("\n")))
}

#[derive(Default)]
struct Inventory {
    artifacts: HashSet<String>,
    ids: BTreeSet<String>,
    nested: NestedSessions,
}

fn index_inventory(
    home: &Path,
    root: &Path,
    provider: &str,
    full_ids: &BTreeSet<String>,
    warnings: &mut Vec<String>,
) -> Result<Inventory> {
    let Some(root) = existing_store(home, root)? else {
        return Ok(Default::default());
    };
    let _lock = store_read_lock(&root)?;
    require_idle_store(&root)?;
    let artifacts = index_artifact_ids(&root)?;
    let mut ids = catalog_ids(&root, provider)?;
    match cached_index(&root)? {
        CachedIndex::Ids(cached) => ids.extend(cached),
        CachedIndex::Damaged(bytes, error) => {
            // Only independently verified, unrelated matches can survive a damaged cache
            ids.retain(|id| {
                full_ids.contains(&id.to_ascii_lowercase()) && !mentions_id(&bytes, id)
            });
            warnings.push(format!("{}: {error}", root.display()));
        }
    }
    Ok(Inventory {
        artifacts,
        ids: ids.into_iter().collect(),
        nested: NestedSessions::read_store(&root)?,
    })
}

pub(super) fn targets_after_deletion(
    sessions: &[SessionRef],
    deleted_ids: &BTreeSet<String>,
    matching_indexes: &[SessionRef],
    orphan_indexes: &[SessionRef],
) -> Targets {
    let mut selected_paths: BTreeSet<_> = sessions.iter().map(index_target_path).collect();
    let matching = matching_indexes
        .iter()
        .filter(|session| {
            deleted_ids.contains(&session.session_id.to_ascii_lowercase())
                && selected_paths.insert(index_target_path(session))
        })
        .cloned()
        .collect();
    let selected_ids: HashSet<_> = sessions
        .iter()
        .map(|session| session.session_id.to_ascii_lowercase())
        .collect();
    let historical = orphan_indexes
        .iter()
        .filter(|session| {
            !selected_ids.contains(&session.session_id.to_ascii_lowercase())
                && selected_paths.insert(index_target_path(session))
        })
        .cloned()
        .collect();
    Targets {
        matching,
        historical,
    }
}

pub(super) fn session_has_data(root: &Path, id: &str) -> Result<bool> {
    Ok(session_data_path(root, &BTreeSet::from([id.to_owned()]))?.is_some())
}

fn session_data_path(root: &Path, ids: &BTreeSet<String>) -> Result<Option<PathBuf>> {
    let presence = root.join("presence");
    for path in session_files(root, ids)? {
        if path.parent() != Some(presence.as_path()) {
            if let Some(data) = nonempty_path(&path)? {
                return Ok(Some(data));
            }
        }
    }
    Ok(None)
}

pub(super) fn require_no_session_data(root: &Path, ids: &BTreeSet<String>) -> Result<()> {
    if let Some(path) = session_data_path(root, ids)? {
        return Err(format!("Session data is present at {}", path.display()).into());
    }
    Ok(())
}

pub(super) fn require_matching_index_targets(root: &Path, ids: &BTreeSet<String>) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    require_matching_artifact_spelling(root, ids)?;
    require_no_session_data(root, ids)?;
    let keys = ids.iter().map(|id| id.to_ascii_lowercase()).collect();
    if let Some(id) = token_cache_ids(root, Some(&keys))?.into_iter().next() {
        return Err(format!("Session {id} still has cached Token Monitor data").into());
    }
    if let Some(id) = history_matches(root, &keys)?.into_iter().next() {
        return Err(format!("Session {id} has prompt history in {}", root.display()).into());
    }
    if let Some((id, _)) = usage_monitor::migration_archives(root, &keys)?.first() {
        return Err(format!("Session {id} has a Usage Monitor migration archive").into());
    }
    Ok(())
}

pub(super) fn require_empty_path(path: &Path) -> Result<()> {
    if let Some(data) = nonempty_path(path)? {
        return Err(format!("Session data is present at {}", data.display()).into());
    }
    Ok(())
}

pub(super) fn nonempty_path(path: &Path) -> Result<Option<PathBuf>> {
    let mut paths = vec![path.to_owned()];
    while let Some(path) = paths.pop() {
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() {
            for entry in fs::read_dir(&path)? {
                paths.push(entry?.path());
            }
        } else if !metadata.is_file() || metadata.len() != 0 {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

pub(super) fn lock_historical_sources(
    home: &Path,
    current: &Path,
    related: &BTreeSet<String>,
) -> Result<Vec<File>> {
    let sources = orphan_sources(home).map_err(store_wide)?;
    let ids: HashSet<_> = related.iter().map(|id| id.to_ascii_lowercase()).collect();
    let mut locks = Vec::new();
    for root in &sources {
        let Some(root) = existing_store(home, root).map_err(store_wide)? else {
            continue;
        };
        if root.canonicalize().map_err(store_wide)? != current {
            locks.push(store_read_lock(&root).map_err(store_wide)?);
            require_idle_store(&root).map_err(store_wide)?;
        }
        let artifacts = index_artifact_ids(&root).map_err(store_wide)?;
        if let Some(id) = ids.intersection(&artifacts).next() {
            return Err(format!("Session data for {id} is present in {}", root.display()).into());
        }
    }
    if let Some(id) = protected_ids(home, &sources, &ids)
        .map_err(store_wide)?
        .into_iter()
        .next()
    {
        return Err(format!(
            "Session {id} has prompt history or a Usage Monitor migration archive"
        )
        .into());
    }
    Ok(locks)
}

fn orphan_sources(home: &Path) -> Result<Vec<PathBuf>> {
    let mut sources = Vec::new();
    for provider in [DESKTOP, CLI, T3] {
        sources.extend(strict_roots(home, provider)?);
    }
    Ok(sources)
}

fn existing_store(home: &Path, root: &Path) -> Result<Option<PathBuf>> {
    let path = checked_path(home, root.strip_prefix(home)?)?;
    if path.as_ref().is_some_and(|path| !path.is_dir()) {
        return Err(format!("Expected session store directory at {}", root.display()).into());
    }
    Ok(path)
}

fn protected_ids(
    home: &Path,
    sources: &[PathBuf],
    ids: &HashSet<String>,
) -> Result<HashSet<String>> {
    let mut protected = HashSet::new();
    if ids.is_empty() {
        return Ok(protected);
    }
    for root in sources {
        protected.extend(
            usage_monitor::migration_archives(root, ids)?
                .into_iter()
                .map(|(id, _)| id),
        );
        if let Some(root) = existing_store(home, root)? {
            protected.extend(history_matches(&root, ids)?);
        }
    }
    Ok(protected)
}
