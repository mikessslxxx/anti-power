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

pub(super) fn apply(panel: &Path) -> Result<bool> {
    let assets = panel.join(LINK_DIR);
    match fs::symlink_metadata(&assets) {
        Ok(_) => return Ok(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let mut updates: Vec<(PathBuf, String)> = Vec::new();
    for hook in serde_json::from_str::<Vec<Hook>>(ASSETS[0].1)? {
        let file = panel.join(&hook.path);
        let entry = if let Some(existing) = updates.iter_mut().find(|(path, _)| *path == file) {
            existing
        } else {
            let source = match fs::read_to_string(&file) {
                Ok(source) => source,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    return Ok(false)
                }
                Err(error) => return Err(error.into()),
            };
            updates.push((file, source));
            updates.last_mut().unwrap()
        };
        let Some(pos) = hook.try_position(&entry.1)? else {
            return Ok(false);
        };
        entry.1.insert_str(pos, &hook.block(ASSETS[1].1));
    }
    for (file, source) in updates {
        fs::write(file, source)?;
    }
    fs::create_dir(&assets)?;
    for (name, source) in ASSETS {
        fs::write(assets.join(name), source)?;
    }
    Ok(true)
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
    checked_file(panel, Path::new(PENDING)).is_ok_and(|pending| pending.is_some())
        || installed_assets(panel).is_ok_and(|installed| {
            installed.is_some_and(|installed| {
                installed
                    .iter()
                    .zip(ASSETS)
                    .any(|(old, (_, new))| old != new)
            })
        })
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
    let mut installed = installed_assets(panel)?.ok_or("Anti-Power links are not installed")?;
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
        previous: installed.clone(),
        target: ASSETS.map(|(_, source)| source.to_owned()),
    };
    if refresh_assets(panel, &installed, &transaction, true)? {
        fs::remove_file(panel.join(PENDING))?;
    }
    Ok(())
}

fn refresh_assets(
    panel: &Path,
    installed: &PatchAssets,
    transaction: &RefreshTransaction,
    record_pending: bool,
) -> Result<bool> {
    let RefreshTransaction { previous, target } = transaction;
    for (index, (name, _)) in ASSETS.into_iter().enumerate() {
        if installed[index] != previous[index] && installed[index] != target[index] {
            return Err(format!("Existing Anti-Power patch asset was modified: {name}").into());
        }
    }
    let prior_hooks: Vec<Hook> = serde_json::from_str(&previous[0])?;
    let current: Vec<Hook> = serde_json::from_str(&target[0])?;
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
        return Ok(false);
    }
    if record_pending {
        // Retain both generations if rollback fails or another release resumes this refresh
        let mut journal = tempfile::NamedTempFile::new_in(panel.join(LINK_DIR))?;
        serde_json::to_writer(&mut journal, transaction)?;
        journal.flush()?;
        journal.as_file().sync_all()?;
        journal.persist_noclobber(panel.join(PENDING))?;
    }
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
            if record_pending {
                let _ = fs::remove_file(panel.join(PENDING));
            }
            return Err(error);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completes_interrupted_refresh_from_an_earlier_release() {
        let temp = tempfile::tempdir().unwrap();
        let panel = temp.path();
        fs::create_dir(panel.join("shared")).unwrap();
        fs::create_dir(panel.join("backend")).unwrap();
        for (file, source) in [
            ("app.js", "return { el: shellEl, };"),
            (
                "shared/window-bridge-protocol.mjs",
                "BRIDGE_API_ROUTE_DEFS = Object.freeze([]);",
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
        ] {
            fs::write(panel.join(file), source).unwrap();
        }
        assert!(apply(panel).unwrap());
        let current = ASSETS.map(|(_, source)| source.to_owned());
        let app = panel.join("app.js");
        let current_app = fs::read_to_string(&app).unwrap();
        let mut pending = current.clone();
        pending[1] = "// Intermediate panel script".into();
        fs::write(&app, current_app.replace(&current[1], &pending[1])).unwrap();
        fs::write(
            panel.join(LINK_DIR).join("panel.js"),
            "// Original panel script",
        )
        .unwrap();
        fs::write(panel.join(PENDING), serde_json::to_vec(&pending).unwrap()).unwrap();

        assert!(needs_refresh(panel));
        refresh(panel).unwrap();
        assert_eq!(fs::read_to_string(&app).unwrap(), current_app);
        assert_eq!(installed_assets(panel).unwrap().unwrap(), current);
        assert!(!panel.join(PENDING).exists());
        assert!(!needs_refresh(panel));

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
        assert!(needs_refresh(panel));
        refresh(panel).unwrap();
        assert_eq!(fs::read_to_string(app).unwrap(), current_app);
        assert!(!needs_refresh(panel));
    }
}
