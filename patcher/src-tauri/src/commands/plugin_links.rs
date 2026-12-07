//! Install and refresh Anti-Power navigation links in Usage Monitor
use super::{
    antigravity_store::{checked_file, checked_path},
    cleanup_extras::replace_file,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const INSTALLING: &str = "installing.json";
const LINK_DIR: &str = "anti-power";
const PENDING: &str = "anti-power/refresh.json";
type PatchAssets = [String; 3];

const ASSETS: [(&str, &str); 3] = [
    (
        "hooks.json",
        include_str!("../../usage-monitor-links/hooks.json"),
    ),
    (
        "panel.js",
        include_str!("../../usage-monitor-links/panel.js"),
    ),
    (
        "adapter.mjs",
        include_str!("../../usage-monitor-links/adapter.mjs"),
    ),
];

#[derive(Deserialize)]
struct Hook {
    path: String,
    before: Option<String>,
    after: Option<String>,
    code: String,
    modular: Option<HookLocation>,
}

#[derive(Deserialize)]
struct HookLocation {
    path: String,
    code: String,
}

fn hooks(panel: &Path, manifest: &str) -> Result<Vec<Hook>> {
    let mut hooks: Vec<Hook> = serde_json::from_str(manifest)?;
    if checked_file(panel, "backend/api/router.mjs")?.is_some() {
        for hook in &mut hooks {
            if let Some(location) = hook.modular.take() {
                hook.path = location.path;
                hook.code = location.code;
            }
        }
    }
    Ok(hooks)
}

impl Hook {
    fn try_position(&self, source: &str) -> Result<Option<usize>> {
        let pattern = Regex::new(
            self.before
                .as_ref()
                .or(self.after.as_ref())
                .ok_or("Missing link hook")?,
        )?;
        let mut matches = pattern.find_iter(source);
        let Some(insertion) = matches.next().filter(|_| matches.next().is_none()) else {
            return Ok(None);
        };
        Ok(Some(if self.after.is_some() {
            insertion.end()
        } else {
            insertion.start()
        }))
    }

    fn position(&self, source: &str) -> Result<usize> {
        self.try_position(source)?.ok_or_else(|| {
            io::Error::other(format!("Incompatible Anti-Power link hook: {}", self.path)).into()
        })
    }

    fn block(&self, panel_script: &str) -> String {
        let code = if self.code == "@panel" {
            panel_script
        } else {
            &self.code
        };
        format!("\n{code}\n")
    }

    fn block_start(&self, source: &str, anchor: usize, block: &str) -> Option<usize> {
        if self.after.is_some() {
            source[anchor..].starts_with(block).then_some(anchor)
        } else {
            source[..anchor]
                .ends_with(block)
                .then(|| anchor - block.len())
        }
    }
}

// Hash stock hook targets for fresh installs and unpatched updates
fn unpatched_hashes(panel: &Path) -> Result<Option<Vec<String>>> {
    let mut hashes = Vec::new();
    for hook in hooks(panel, ASSETS[0].1)? {
        let path = PathBuf::from(&hook.path);
        let Some(file) = checked_file(panel, &path)? else {
            return Ok(None);
        };
        let before = fs::read_to_string(file)?;
        if hook.try_position(&before)?.is_none() {
            return Ok(None);
        }
        if before.contains("/api/open-anti-power")
            || before.contains("anti-power/adapter.mjs")
            || (hook.code == "@panel" && before.contains("antipower://plugins"))
        {
            return Ok(None);
        }
        hashes.push(source_hash(&before));
    }
    Ok(Some(hashes))
}

pub(super) fn apply(panel: &Path) -> Result<bool> {
    if checked_path(panel, Path::new(LINK_DIR))?.is_some() {
        return Ok(false);
    }
    let Some(hashes) = unpatched_hashes(panel)? else {
        return Ok(false);
    };
    // Publish assets and a retry marker together before replacing any live files
    let staged = tempfile::tempdir_in(panel)?;
    for (name, source) in ASSETS {
        fs::write(staged.path().join(name), source)?;
    }
    fs::write(staged.path().join(INSTALLING), serde_json::to_vec(&hashes)?)?;
    super::plugin_install::publish_directory(staged.path(), &panel.join(LINK_DIR))?;
    resume_install(panel)?;
    Ok(true)
}

fn source_hash(source: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(source.as_bytes()))
}

fn resume_install(panel: &Path) -> Result<()> {
    let dir = checked_path(panel, Path::new(LINK_DIR))?.ok_or("Missing Anti-Power patch")?;
    let marker = checked_file(&dir, INSTALLING)?.ok_or("Missing install marker")?;
    let hashes: Vec<String> = serde_json::from_slice(&fs::read(&marker)?)?;
    let installed = installed_assets(panel)?.ok_or("Missing Anti-Power patch")?;
    if installed
        .iter()
        .zip(ASSETS)
        .any(|(source, (_, expected))| source != expected)
    {
        return Err(
            "The interrupted installation contains different Anti-Power patch assets".into(),
        );
    }
    let installed_hooks = hooks(panel, ASSETS[0].1)?;
    if installed_hooks.len() != hashes.len() {
        return Err("Incomplete Anti-Power install marker".into());
    }
    let mut edits = Vec::new();
    for (hook, hash) in installed_hooks.into_iter().zip(hashes) {
        let path = PathBuf::from(&hook.path);
        let file = checked_file(panel, &path)?.ok_or("Missing Usage Monitor hook file")?;
        let source = fs::read_to_string(file)?;
        let anchor = hook.position(&source)?;
        let block = hook.block(ASSETS[1].1);
        if source_hash(&source) == hash {
            let mut after = source.clone();
            after.insert_str(anchor, &block);
            edits.push(Edit {
                path,
                before: source,
                after,
            });
        } else {
            let mut original = source.clone();
            if let Some(at) = hook.block_start(&source, anchor, &block) {
                original.replace_range(at..at + block.len(), "");
            }
            if source_hash(&original) != hash {
                return Err(format!("Usage Monitor changed at {}", path.display()).into());
            }
        }
    }
    // The host can reload the plugin as soon as its entry point changes
    edits.sort_by_key(|edit| edit.path == Path::new("main.mjs"));
    commit_edits(panel, &edits, None)?;
    fs::remove_file(marker)?;
    Ok(())
}

fn installed_assets(panel: &Path) -> Result<Option<PatchAssets>> {
    let Some(dir) = checked_path(panel, Path::new(LINK_DIR))? else {
        return Ok(None);
    };
    let [hooks, script, adapter] = ASSETS.map(|(name, _)| {
        let path = checked_file(&dir, Path::new(name))?.ok_or("Missing Anti-Power patch asset")?;
        Ok::<_, Box<dyn std::error::Error>>(fs::read_to_string(path)?)
    });
    Ok(Some([hooks?, script?, adapter?]))
}

pub(super) fn needs_refresh(panel: &Path) -> bool {
    checked_file(panel, &Path::new(LINK_DIR).join(INSTALLING)).is_ok_and(|p| p.is_some())
        || checked_file(panel, Path::new(PENDING)).is_ok_and(|pending| pending.is_some())
        || installed_assets(panel).is_ok_and(|installed| {
            installed.map_or_else(
                || {
                    can_add_links(panel)
                        && unpatched_hashes(panel).is_ok_and(|hashes| hashes.is_some())
                },
                |installed| {
                    installed
                        .iter()
                        .zip(ASSETS)
                        .any(|(old, (_, new))| old != new)
                },
            )
        })
}

fn can_add_links(panel: &Path) -> bool {
    panel
        .parent()
        .and_then(Path::parent)
        .is_some_and(|root| checked_path(root, Path::new(".git")).is_ok_and(|git| git.is_none()))
}

struct Edit {
    path: PathBuf,
    before: String,
    after: String,
}

#[derive(Deserialize, Serialize)]
struct RefreshTransaction {
    previous: PatchAssets,
    target: PatchAssets,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PendingRefresh {
    Transaction(RefreshTransaction),
    Legacy(PatchAssets),
}

fn write_edit(panel: &Path, edit: &Edit, original: &str, updated: &str) -> Result<()> {
    let path = checked_file(panel, &edit.path)?.ok_or("The Usage Monitor file disappeared")?;
    if fs::read_to_string(&path)? != original {
        return Err(format!("Usage Monitor changed at {}", edit.path.display()).into());
    }
    replace_file(&path, updated.as_bytes())?;
    Ok(())
}

pub(super) fn refresh(panel: &Path) -> Result<()> {
    if installed_assets(panel)?.is_none() {
        return if can_add_links(panel) && apply(panel)? {
            Ok(())
        } else {
            Err("Cannot add navigation links to this Usage Monitor installation".into())
        };
    }
    if checked_file(panel, &Path::new(LINK_DIR).join(INSTALLING))?.is_some() {
        resume_install(panel)?;
    }
    let mut installed = installed_assets(panel)?.ok_or("Missing Anti-Power patch")?;
    if let Some(path) = checked_file(panel, Path::new(PENDING))? {
        let pending = match serde_json::from_slice(&fs::read(path)?)? {
            PendingRefresh::Transaction(transaction) => transaction,
            PendingRefresh::Legacy(target) => RefreshTransaction {
                previous: installed.clone(),
                target,
            },
        };
        refresh_assets(panel, &installed, &pending, false)?;
        fs::remove_file(panel.join(PENDING))?;
        installed = pending.target;
    }
    let transaction = RefreshTransaction {
        previous: installed,
        target: ASSETS.map(|(_, source)| source.to_owned()),
    };
    refresh_assets(panel, &transaction.previous, &transaction, true)
}

fn refresh_assets(
    panel: &Path,
    installed: &PatchAssets,
    transaction: &RefreshTransaction,
    record_pending: bool,
) -> Result<()> {
    let RefreshTransaction { previous, target } = transaction;
    for (index, (name, _)) in ASSETS.into_iter().enumerate() {
        if installed[index] != previous[index] && installed[index] != target[index] {
            return Err(format!("Existing Anti-Power patch asset was modified: {name}").into());
        }
    }
    let prior_hooks = hooks(panel, &previous[0])?;
    let current = hooks(panel, &target[0])?;
    if prior_hooks.len() != current.len() {
        return Err("Unexpected Anti-Power link hooks".into());
    }

    let mut edits: Vec<Edit> = Vec::new();
    for (old, new) in prior_hooks.iter().zip(&current) {
        if old.path != new.path || old.before != new.before || old.after != new.after {
            return Err("Unexpected Anti-Power link hook location".into());
        }
        let path = PathBuf::from(&new.path);
        let index = match edits.iter().position(|edit| edit.path == path) {
            Some(index) => index,
            None => {
                let file = checked_file(panel, &path)?.ok_or("Missing Usage Monitor hook file")?;
                let before = fs::read_to_string(file)?;
                edits.push(Edit {
                    path,
                    after: before.clone(),
                    before,
                });
                edits.len() - 1
            }
        };
        let before = &mut edits[index].after;
        let anchor = new.position(before)?;
        let next = new.block(&target[1]);
        if new.block_start(before, anchor, &next).is_some() {
            continue;
        }
        let prior = old.block(&previous[1]);
        let position = old.block_start(before, anchor, &prior).ok_or_else(|| {
            io::Error::other(format!(
                "Existing Anti-Power link patch was modified: {}",
                old.path
            ))
        })?;
        before.replace_range(position..position + prior.len(), &next);
    }
    edits.retain(|edit| edit.before != edit.after);

    // Publish the hook manifest after the injected files and companion scripts
    for (index, (name, _)) in ASSETS.into_iter().enumerate().rev() {
        if installed[index] != target[index] {
            edits.push(Edit {
                path: Path::new(LINK_DIR).join(name),
                before: installed[index].clone(),
                after: target[index].clone(),
            });
        }
    }
    if edits.is_empty() {
        return Ok(());
    }
    if record_pending {
        // Retain both generations if rollback fails or another release resumes this refresh
        let mut journal = tempfile::NamedTempFile::new_in(panel.join(LINK_DIR))?;
        serde_json::to_writer(&mut journal, transaction)?;
        journal.flush()?;
        journal.as_file().sync_all()?;
        journal.persist_noclobber(panel.join(PENDING))?;
    }
    commit_edits(panel, &edits, record_pending.then(|| panel.join(PENDING)))?;
    if record_pending {
        fs::remove_file(panel.join(PENDING))?;
    }
    Ok(())
}

fn commit_edits(
    panel: &Path,
    edits: &[Edit],
    remove_after_rollback: Option<PathBuf>,
) -> Result<()> {
    for (index, edit) in edits.iter().enumerate() {
        if let Err(error) = write_edit(panel, edit, &edit.before, &edit.after) {
            let mut rollback_error = None;
            for prior in edits[..index].iter().rev() {
                if let Err(error) = write_edit(panel, prior, &prior.after, &prior.before) {
                    rollback_error = Some(error);
                }
            }
            if let Some(rollback_error) = rollback_error {
                return Err(format!(
                    "{error}. Could not fully restore the patch: {rollback_error}"
                )
                .into());
            }
            if let Some(marker) = remove_after_rollback {
                let _ = fs::remove_file(marker);
            }
            return Err(error);
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) const STOCK_APP_JS: &str = "function setup() { return { el: shellEl, }; }";

#[cfg(test)]
pub(super) const STOCK_HOOK_FILES: [(&str, &str); 5] = [
    ("app.js", STOCK_APP_JS),
    (
        "shared/window-bridge-protocol.mjs",
        "const BRIDGE_API_ROUTE_DEFS = Object.freeze([]);",
    ),
    (
        "main.mjs",
        "const out = await forwardApiCall(pathname, method, data);",
    ),
    (
        "backend/api-actions.mjs",
        "switch (action) { case 'telemetry': break; }",
    ),
    (
        "backend/plugin-updater.mjs",
        "await verifyPluginJsSyntax(extractedRoot);",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_missing_buttons_after_an_interrupted_install() {
        let temp = tempfile::tempdir().unwrap();
        let panel = temp.path().join("sidecars/panel");
        for (file, source) in STOCK_HOOK_FILES {
            let path = panel.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, source).unwrap();
        }
        let hashes = unpatched_hashes(&panel).unwrap().unwrap();
        fs::create_dir(temp.path().join(".git")).unwrap();
        assert!(!needs_refresh(&panel));
        assert!(refresh(&panel).is_err());
        fs::remove_dir(temp.path().join(".git")).unwrap();
        assert!(needs_refresh(&panel));
        refresh(&panel).unwrap();
        let file = panel.join("main.mjs");
        let expected = fs::read(&file).unwrap();
        let marker = panel.join(LINK_DIR).join(INSTALLING);
        fs::write(&marker, serde_json::to_vec(&hashes).unwrap()).unwrap();
        fs::write(&file, "locally edited").unwrap();
        assert!(refresh(&panel).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "locally edited");
        assert!(needs_refresh(&panel));
        fs::write(&file, STOCK_HOOK_FILES[2].1).unwrap();
        refresh(&panel).unwrap();
        assert!(!needs_refresh(&panel));
        assert_eq!(fs::read(file).unwrap(), expected);
        assert!(!marker.exists());
    }

    #[test]
    fn completes_interrupted_refresh_from_an_earlier_release() {
        let temp = tempfile::tempdir().unwrap();
        let panel = temp.path();
        fs::create_dir(panel.join("shared")).unwrap();
        fs::create_dir(panel.join("backend")).unwrap();
        for (file, source) in STOCK_HOOK_FILES {
            fs::write(panel.join(file), source).unwrap();
        }
        assert!(apply(panel).unwrap());
        let current = ASSETS.map(|(_, source)| source.to_owned());
        let app = panel.join("app.js");
        let current_app = fs::read_to_string(&app).unwrap();
        let finish_refresh = || {
            assert!(needs_refresh(panel));
            refresh(panel).unwrap();
            assert_eq!(fs::read_to_string(&app).unwrap(), current_app);
            assert_eq!(installed_assets(panel).unwrap().unwrap(), current);
            assert!(!panel.join(PENDING).exists());
            assert!(!needs_refresh(panel));
        };

        let mut pending = current.clone();
        pending[1] = "// Intermediate panel script".into();
        fs::write(&app, current_app.replace(&current[1], &pending[1])).unwrap();
        fs::write(
            panel.join(LINK_DIR).join("panel.js"),
            "// Original panel script",
        )
        .unwrap();
        fs::write(panel.join(PENDING), serde_json::to_vec(&pending).unwrap()).unwrap();

        finish_refresh();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut broken = current.clone();
            broken[0] = current[0].replace("open_anti_power", "open_anti_power_next");
            broken[1] = "// Rolled back panel script".into();
            let shared = panel.join("shared");
            let permissions = fs::metadata(&shared).unwrap().permissions();
            fs::set_permissions(&shared, fs::Permissions::from_mode(0o555)).unwrap();
            if tempfile::NamedTempFile::new_in(&shared).is_err() {
                let transaction = RefreshTransaction {
                    previous: current.clone(),
                    target: broken,
                };
                assert!(refresh_assets(panel, &current, &transaction, true).is_err());
                assert_eq!(fs::read_to_string(&app).unwrap(), current_app);
                assert!(!panel.join(PENDING).exists());
                assert!(!needs_refresh(panel));
            }
            fs::set_permissions(shared, permissions).unwrap();
        }

        // The backup asset can remain newer after an incomplete rollback
        let mut previous = current.clone();
        previous[1] = "// Previous injected script".into();
        fs::write(&app, current_app.replace(&current[1], &previous[1])).unwrap();
        let transaction = RefreshTransaction {
            previous,
            target: current.clone(),
        };
        fs::write(
            panel.join(PENDING),
            serde_json::to_vec(&transaction).unwrap(),
        )
        .unwrap();
        finish_refresh();
    }
}
