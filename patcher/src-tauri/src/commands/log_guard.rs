//! Install the bundled rules and optional command hook

use super::antigravity_store::{checked_file, checked_path};
use super::plugin_install::{plugins_dir, publish_directory, PLUGINS};
use super::sessions::session_worker;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Mutex;

const NAME: &str = "anti-power-log-guard";
static CHANGE: Mutex<()> = Mutex::new(());

macro_rules! asset {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!("../../anti-power-log-guard/", $name)),
        )
    };
}

type Asset = (&'static str, &'static [u8]);
const RULES: &[Asset] = &[
    asset!("plugin.json"),
    asset!("logo.svg"),
    asset!("rules/AGENTS.md"),
];
const HOOK: &[Asset] = &[asset!("hooks.json"), asset!("guard.mjs")];

// SHA-256 of file digests in bundle order, including earlier 1.0.0 builds
const LEGACY: &str = "47815236bb218eb5bf5c0813f417a294dee4886526e07f02d4295feeb935dd5f";
const PREVIOUS_GENTLE: &str = "330efbc8c838b2ab071681582d6308472bac820d1501ba3a2fd890807d8d931c";
const PREVIOUS_STRICT: &str = "f619161fe06b00e5e34cbe715d725840099a390493301c7d7d3c037bbe5004ad";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GuardStatus {
    ReadOnly,
    Gentle,
    Strict,
    Legacy,
    Conflict,
}

use GuardStatus::*;

fn files(mode: GuardStatus) -> impl Iterator<Item = &'static Asset> {
    RULES.iter().chain(if mode == Strict { HOOK } else { &[] })
}

fn inspect(dir: &Path) -> io::Result<GuardStatus> {
    if !fs::symlink_metadata(dir)?.is_dir() {
        return Ok(Conflict);
    }
    let mode = match fs::read_dir(dir)?.count() {
        n if n == RULES.len() => Gentle,
        n if n == RULES.len() + HOOK.len() => Strict,
        _ => return Ok(Conflict),
    };
    let mut digest = Sha256::new();
    let mut matches = true;
    for &(name, data) in files(mode) {
        let Some(path) = checked_file(dir, name)? else {
            return Ok(Conflict);
        };
        if fs::symlink_metadata(&path)?.len() > 64 * 1024 {
            return Ok(Conflict);
        }
        let content = fs::read(path)?;
        matches &= content == data;
        digest.update(Sha256::digest(&content));
    }
    if fs::read_dir(dir.join("rules"))?.count() != 1 {
        return Ok(Conflict);
    }
    if matches {
        return Ok(mode);
    }
    Ok(match (mode, format!("{:x}", digest.finalize()).as_str()) {
        (Strict, LEGACY) => Legacy,
        (Gentle, PREVIOUS_GENTLE) | (Strict, PREVIOUS_STRICT) => mode,
        _ => Conflict,
    })
}

fn status(home: &Path) -> GuardStatus {
    match checked_path(home, &Path::new(PLUGINS).join(NAME)) {
        Ok(None) => ReadOnly,
        Ok(Some(dir)) => inspect(&dir).unwrap_or(Conflict),
        Err(_) => Conflict,
    }
}

// Only older or undetected Apps need the guard; 2.40.1 reduced background disk writes
pub(super) fn show_or_restore(home: &Path, app: Option<&Version>) -> super::Result<bool> {
    if app.is_none_or(|v| v.cmp_precedence(&Version::new(2, 40, 1)).is_lt()) {
        return Ok(true);
    }
    change(home, None, ReadOnly)?;
    Ok(false)
}

fn change(
    home: &Path,
    expected: Option<GuardStatus>,
    mode: GuardStatus,
) -> super::Result<GuardStatus> {
    let _guard = CHANGE
        .lock()
        .map_err(|_| "Task log plugin lock unavailable")?;
    let current = status(home);
    if current == Conflict || matches!(mode, Legacy | Conflict) {
        return Err("Unverified task log plugin files or mode".into());
    }
    if expected.is_some_and(|previous| previous != current) {
        return Err("The plugin changed; refresh and try again".into());
    }
    if mode == current {
        return Ok(current);
    }
    let plugins = plugins_dir(home)?;
    let live = plugins.join(NAME);
    let stage = tempfile::Builder::new()
        .prefix(".anti-power-guard-")
        .tempdir_in(plugins.parent().ok_or("Missing config directory")?)?;
    let next = stage.path().join("next");
    let old = stage.path().join("previous");
    if mode != ReadOnly {
        fs::create_dir_all(next.join("rules"))?;
        for &(name, data) in files(mode) {
            fs::write(next.join(name), data)?;
        }
    }
    if current != ReadOnly {
        publish_directory(&live, &old)?;
    }
    // A concurrent edit may have landed between inspection and rename
    let result = if current != ReadOnly && inspect(&old).ok() != Some(current) {
        Err(io::Error::other(
            "Task log plugin changed during replacement",
        ))
    } else if mode == ReadOnly {
        Ok(())
    } else {
        publish_directory(&next, &live)
    };
    if let Err(error) = result {
        if current != ReadOnly && publish_directory(&old, &live).is_err() {
            let saved = stage.keep();
            return Err(format!("Previous plugin saved in {} ({error})", saved.display()).into());
        }
        return Err(error.into());
    }
    stage.close()?;
    Ok(status(home))
}

#[tauri::command]
pub async fn log_guard_status() -> Result<GuardStatus, String> {
    session_worker(|home| {
        let _guard = CHANGE
            .lock()
            .map_err(|_| "Task log plugin lock unavailable")?;
        Ok(status(home))
    })
    .await
}

#[tauri::command]
pub async fn set_log_guard(
    expected: GuardStatus,
    mode: GuardStatus,
) -> Result<GuardStatus, String> {
    session_worker(move |home| change(home, Some(expected), mode).map_err(|e| e.to_string())).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_strict_mode_installs_the_hook() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        assert_eq!(status(home), ReadOnly);
        change(home, Some(ReadOnly), ReadOnly).unwrap();
        assert!(!home.join(".gemini").exists());
        let hooks = home.join(".gemini/config/hooks.json");
        fs::create_dir_all(hooks.parent().unwrap()).unwrap();
        fs::write(&hooks, "user hooks").unwrap();
        let dir = home.join(PLUGINS).join(NAME);
        let mut previous = ReadOnly;
        for mode in [Gentle, Gentle, Strict, Gentle, ReadOnly, Strict, ReadOnly] {
            assert_eq!(change(home, Some(previous), mode).unwrap(), mode);
            assert_eq!(dir.join("rules/AGENTS.md").is_file(), mode != ReadOnly);
            assert_eq!(dir.join("hooks.json").exists(), mode == Strict);
            assert_eq!(dir.join("guard.mjs").exists(), mode == Strict);
            assert_eq!(fs::read_to_string(&hooks).unwrap(), "user hooks");
            previous = mode;
        }
        assert!(!dir.exists());
    }

    #[test]
    fn app_upgrade_removes_only_the_bundled_guard() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let visible = |app: &str| show_or_restore(home, Version::parse(app).ok().as_ref()).unwrap();
        assert!(!visible("2.40.1"));
        assert!(!home.join(".gemini").exists());
        for mode in [Gentle, Strict] {
            change(home, Some(ReadOnly), mode).unwrap();
            for app in ["unknown", "2.9.9", "2.40.0", "2.40.1-rc.1"] {
                assert!(visible(app));
                assert_eq!(status(home), mode);
            }
            for app in ["2.40.1", "2.40.1+build", "2.41.1", "2.100.0", "3.0.0"] {
                assert!(!visible(app));
                assert_eq!(status(home), ReadOnly);
            }
        }
    }

    #[test]
    fn rejects_stale_and_invalid_modes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        change(home, Some(ReadOnly), Gentle).unwrap();
        assert!(change(home, Some(ReadOnly), Strict).is_err());
        assert!(change(home, Some(Strict), ReadOnly).is_err());
        assert!(change(home, Some(Gentle), Conflict).is_err());
        assert!(change(home, Some(Gentle), Legacy).is_err());
        assert_eq!(status(home), Gentle);
    }

    #[test]
    fn preserves_unknown_and_edited_files() {
        for name in ["unrelated", "rules/other", "guard.mjs", "rules/AGENTS.md"] {
            let tmp = tempfile::tempdir().unwrap();
            let home = tmp.path();
            change(home, Some(ReadOnly), Strict).unwrap();
            let custom = home.join(PLUGINS).join(NAME).join(name);
            fs::write(&custom, "changed").unwrap();
            assert_eq!(status(home), Conflict);
            assert!(show_or_restore(home, Some(&Version::new(2, 40, 1))).is_err());
            assert!(change(home, Some(Strict), Gentle).is_err());
            assert!(change(home, Some(Conflict), ReadOnly).is_err());
            assert_eq!(fs::read_to_string(custom).unwrap(), "changed");
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_linked_config_or_plugin_contents() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let elsewhere = tempfile::tempdir().unwrap();
        symlink(elsewhere.path(), home.join(".gemini")).unwrap();
        assert!(change(home, Some(ReadOnly), Gentle).is_err());
        assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        fs::remove_file(home.join(".gemini")).unwrap();
        change(home, Some(ReadOnly), Gentle).unwrap();
        let rules = home.join(PLUGINS).join(NAME).join("rules");
        let moved = elsewhere.path().join("rules");
        fs::rename(&rules, &moved).unwrap();
        symlink(&moved, &rules).unwrap();
        assert!(change(home, Some(Gentle), ReadOnly).is_err());
        assert!(show_or_restore(home, Some(&Version::new(2, 41, 1))).is_err());
        assert!(moved.join("AGENTS.md").exists());
    }
}
