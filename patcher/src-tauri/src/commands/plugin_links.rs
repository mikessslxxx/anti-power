//! Install and refresh Anti-Power navigation links in Usage Monitor
use super::{antigravity_store::checked_path, cleanup_extras::replace_file};
use regex::Regex;
use serde::Deserialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LINK_DIR: &str = "anti-power";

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
    if assets.try_exists()? {
        return Ok(false);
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

fn installed_assets(panel: &Path) -> Result<Option<[String; 3]>> {
    let Some(dir) = checked_path(panel, Path::new(LINK_DIR))? else {
        return Ok(None);
    };
    let [hooks, script, adapter] = ASSETS.map(|(name, _)| {
        let path = checked_path(&dir, Path::new(name))?.ok_or("Missing Anti-Power patch asset")?;
        Ok::<_, Box<dyn std::error::Error>>(fs::read_to_string(path)?)
    });
    Ok(Some([hooks?, script?, adapter?]))
}

pub(super) fn needs_refresh(panel: &Path) -> bool {
    installed_assets(panel).is_ok_and(|installed| {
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

fn write_edit(panel: &Path, edit: &Edit, original: &str, updated: &str) -> Result<()> {
    let path = checked_path(panel, &edit.path)?.ok_or("The Usage Monitor file disappeared")?;
    if fs::read_to_string(&path)? != original {
        return Err(format!("Usage Monitor changed at {}", edit.path.display()).into());
    }
    replace_file(&path, updated.as_bytes())?;
    Ok(())
}

pub(super) fn refresh(panel: &Path) -> Result<()> {
    let installed = installed_assets(panel)?.ok_or("Anti-Power links are not installed")?;
    let previous: Vec<Hook> = serde_json::from_str(&installed[0])?;
    let current: Vec<Hook> = serde_json::from_str(ASSETS[0].1)?;
    if previous.len() != current.len() {
        return Err("Unexpected Anti-Power link hooks".into());
    }

    let mut edits = Vec::new();
    for (old, new) in previous.iter().zip(&current) {
        if old.path != new.path || old.before != new.before || old.after != new.after {
            return Err("Unexpected Anti-Power link hook location".into());
        }
        let path = PathBuf::from(&new.path);
        let file = checked_path(panel, &path)?.ok_or("Missing Usage Monitor hook file")?;
        let before = fs::read_to_string(file)?;
        let anchor = new.position(&before)?;
        let next = new.block(ASSETS[1].1);
        if new.block_start(&before, anchor, &next).is_some() {
            continue;
        }
        let prior = old.block(&installed[1]);
        let position = old.block_start(&before, anchor, &prior).ok_or_else(|| {
            io::Error::other(format!(
                "Existing Anti-Power link patch was modified: {}",
                old.path
            ))
        })?;
        let mut after = before.clone();
        after.replace_range(position..position + prior.len(), &next);
        edits.push(Edit {
            path,
            before,
            after,
        });
    }

    // Keep the old hook manifest until every injected file and companion script is current
    for (index, (name, after)) in ASSETS.into_iter().enumerate().rev() {
        if installed[index] != after {
            edits.push(Edit {
                path: Path::new(LINK_DIR).join(name),
                before: installed[index].clone(),
                after: after.to_owned(),
            });
        }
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
            return Err(error);
        }
    }
    Ok(())
}
