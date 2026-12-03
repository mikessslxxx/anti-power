//! Install the upstream Usage Monitor release into the Antigravity plugin directory

use super::antigravity_store::{checked_file, checked_path};
use super::{plugin_links, vscode_quota_patch};
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PLUGINS: &str = ".gemini/config/plugins";
const NAME: &str = "usage-monitor";
const RELEASE: &str = "https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest/download/usage-monitor.zip";
const DOWNLOAD_LIMIT: usize = 16 * 1024 * 1024;
const EXTRACT_LIMIT: u64 = 64 * 1024 * 1024;
const MEMBER_LIMIT: usize = 8192;
const INSTALL_PREFIX: &str = ".usage-monitor-install-";
const UNINSTALL_PREFIX: &str = ".usage-monitor-uninstall-";
const STAGE_SUFFIX_LEN: usize = 12;
const STAGE_MARKER: &str = ".anti-power-usage-monitor-stage";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    path: String,
    installed_version: Option<String>,
    macos_launcher: bool,
    foreign: bool,
    saved_folder: Option<String>,
    vscode_patches: Vec<vscode_quota_patch::PatchStatus>,
    vscode_overlay: bool,
    link_patch_outdated: bool,
    links_skipped: bool,
}

fn version(dir: &Path) -> Result<String> {
    let path = checked_file(dir, Path::new("plugin.json"))?.ok_or("Missing plugin manifest")?;
    let manifest: Value = serde_json::from_slice(&fs::read(path)?)?;
    if manifest["name"] != NAME {
        return Err("The folder belongs to a different plugin".into());
    }
    Ok(semver::Version::parse(
        manifest["version"]
            .as_str()
            .ok_or("Missing plugin version")?,
    )?
    .to_string())
}

pub(super) fn installed(home: &Path) -> Result<Option<String>> {
    checked_path(home, &Path::new(PLUGINS).join(NAME))?
        .map(|dir| version(&dir))
        .transpose()
}

fn installed_panel(home: &Path) -> io::Result<Option<PathBuf>> {
    checked_path(home, &Path::new(PLUGINS).join(NAME).join("sidecars/panel"))
}

fn status(home: &Path) -> PluginStatus {
    let current = installed(home);
    PluginStatus {
        path: home.join(PLUGINS).join(NAME).display().to_string(),
        macos_launcher: cfg!(target_os = "macos"),
        foreign: current.is_err(),
        saved_folder: None,
        vscode_patches: vscode_quota_patch::list(home),
        vscode_overlay: cfg!(target_os = "macos") && supports_vscode_overlay(home),
        link_patch_outdated: matches!(current, Ok(Some(_)))
            && installed_panel(home)
                .ok()
                .flatten()
                .is_some_and(|panel| plugin_links::needs_refresh(&panel)),
        links_skipped: false,
        installed_version: current.ok().flatten(),
    }
}

fn supports_vscode_overlay(home: &Path) -> bool {
    if !matches!(installed(home), Ok(Some(_))) {
        return false;
    }
    let backend = Path::new(PLUGINS).join(NAME).join("sidecars/panel/backend");
    ["vscode-host-support.mjs", "vscode-overlay.mjs"]
        .into_iter()
        .any(|module| {
            checked_path(home, &backend.join(module))
                .ok()
                .flatten()
                .is_some_and(|path| path.is_file())
        })
}

fn plugins_dir(home: &Path) -> Result<PathBuf> {
    let mut relative = PathBuf::new();
    for name in Path::new(PLUGINS) {
        relative.push(name);
        if checked_path(home, &relative)?.is_none() {
            match fs::create_dir(home.join(&relative)) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e.into()),
            }
        }
        if !checked_path(home, &relative)?.is_some_and(|p| p.is_dir()) {
            return Err(format!("Invalid plugin directory: {}", relative.display()).into());
        }
    }
    Ok(home.join(relative))
}

pub(super) fn lock_file(root: &Path, relative: &Path) -> Result<fs::File> {
    checked_file(root, relative)?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(relative))?;
    if !lock.metadata()?.is_file() {
        return Err("Invalid lock file".into());
    }
    lock.lock()?;
    Ok(lock)
}

fn change_lock(plugins: &Path) -> Result<fs::File> {
    if !fs::symlink_metadata(plugins)?.is_dir() {
        return Err(format!("Invalid plugin directory: {}", plugins.display()).into());
    }
    let config = plugins.parent().ok_or("Missing config folder")?;
    lock_file(config, Path::new(".anti-power-usage-monitor.lock"))
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn publish_directory(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{renameat_with, RenameFlags, CWD};

    Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn publish_directory(from: &Path, to: &Path) -> io::Result<()> {
    match fs::symlink_metadata(to) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::rename(from, to),
        Err(error) => Err(error),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Plugin destination already exists",
        )),
    }
}

fn unpack(bytes: &[u8], stage: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
    if archive.len() > MEMBER_LIMIT {
        return Err("Release contains too many archive members".into());
    }
    let mut remaining = EXTRACT_LIMIT;
    for i in 0..archive.len() {
        let member = archive.by_index(i)?;
        let raw = member.name().trim_end_matches('/');
        let mut parts = raw.split('/');
        if parts.next() != Some(NAME)
            || parts.any(|s| {
                s.is_empty()
                    || s == "."
                    || s == ".."
                    || s.ends_with(['.', ' '])
                    || s.contains(['\\', ':'])
            })
        {
            return Err("Invalid release archive path".into());
        }
        let path = stage.join(member.enclosed_name().ok_or("Invalid release path")?);
        if member.is_symlink() {
            return Err("Unexpected symlink in release".into());
        }
        if member.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        let size = member.size();
        if size > remaining {
            return Err("Release exceeds unpacked size limit".into());
        }
        fs::create_dir_all(path.parent().ok_or("Invalid release path")?)?;
        let mut file = fs::File::create_new(path)?;
        if io::copy(&mut member.take(size + 1), &mut file)? != size {
            return Err("Incomplete release member".into());
        }
        remaining -= size;
    }
    let plugin = stage.join(NAME);
    version(&plugin)?;
    for required in [
        "mcp_config.json",
        "sidecars/panel/main.mjs",
        "sidecars/panel/sidecar.json",
        "sidecars/panel/app.js",
    ] {
        if !plugin.join(required).is_file() {
            return Err(format!("Missing release file: {required}").into());
        }
    }
    Ok(())
}

fn plugin_stage(plugins: &Path, prefix: &str) -> io::Result<tempfile::TempDir> {
    let stage = tempfile::Builder::new()
        .prefix(prefix)
        .rand_bytes(STAGE_SUFFIX_LEN)
        .tempdir_in(plugins)?;
    fs::File::create_new(stage.path().join(STAGE_MARKER))?;
    Ok(stage)
}

fn remove_stage(path: &Path) -> io::Result<()> {
    // Remove marker last so locked payload files can be retried
    if let Err(error) = fs::remove_dir_all(path.join(NAME)) {
        if error.kind() != io::ErrorKind::NotFound {
            return Err(error);
        }
    }
    fs::remove_file(path.join(STAGE_MARKER))?;
    fs::remove_dir(path)
}

fn sweep_stale(plugins: &Path) {
    let (Some(config), Ok(entries)) = (plugins.parent(), fs::read_dir(plugins)) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let suffix = name
            .strip_prefix(INSTALL_PREFIX)
            .or_else(|| name.strip_prefix(UNINSTALL_PREFIX));
        if !suffix.is_some_and(|s| {
            s.len() == STAGE_SUFFIX_LEN && s.bytes().all(|b| b.is_ascii_alphanumeric())
        }) || !entry.file_type().is_ok_and(|kind| kind.is_dir())
        {
            continue;
        }
        let path = entry.path();
        if fs::symlink_metadata(path.join(STAGE_MARKER)).is_ok_and(|m| m.is_file() && m.len() == 0)
        {
            if name.starts_with(UNINSTALL_PREFIX) && save_retired(&path, config).is_err() {
                continue;
            }
            let _ = remove_stage(&path);
        }
    }
}

fn install(home: &Path, bytes: &[u8]) -> Result<PluginStatus> {
    let plugins = plugins_dir(home)?;
    let _lock = change_lock(&plugins)?;
    sweep_stale(&plugins);
    let mut links_skipped = false;
    if installed(home)?.is_none() {
        let stage = plugin_stage(&plugins, INSTALL_PREFIX)?;
        unpack(bytes, stage.path())?;
        links_skipped = !plugin_links::apply(&stage.path().join(NAME).join("sidecars/panel"))?;
        publish_directory(&stage.path().join(NAME), &plugins.join(NAME))?;
    }
    let mut result = status(home);
    result.links_skipped = links_skipped;
    Ok(result)
}

fn refresh_links(home: &Path) -> Result<PluginStatus> {
    let plugins = checked_path(home, Path::new(PLUGINS))?.ok_or("Install Usage Monitor first")?;
    let _lock = change_lock(&plugins)?;
    if installed(home)?.is_none() {
        return Err("Install Usage Monitor first".into());
    }
    let panel = installed_panel(home)?.ok_or("Could not find the installed Usage Monitor panel")?;
    plugin_links::refresh(&panel)?;
    Ok(status(home))
}

fn has_local_files(dir: &Path) -> io::Result<bool> {
    Ok(checked_path(dir, Path::new(".git"))?.is_some()
        || checked_path(dir, Path::new("sidecars/panel/.data"))?.is_some())
}

fn save_retired(retired: &Path, config: &Path) -> Result<Option<PathBuf>> {
    let Some(dir) = checked_path(retired, Path::new(NAME))? else {
        return Ok(None);
    };
    if !has_local_files(&dir)? {
        return Ok(None);
    }
    let backup = tempfile::Builder::new()
        .prefix("usage-monitor-backup-")
        .tempdir_in(config)?;
    let saved = backup.path().join(NAME);
    publish_directory(&dir, &saved)?;
    Ok(Some(backup.keep().join(NAME)))
}

fn uninstall(home: &Path) -> Result<PluginStatus> {
    let Some(plugins) = checked_path(home, Path::new(PLUGINS))? else {
        return Ok(status(home));
    };
    let _lock = change_lock(&plugins)?;
    sweep_stale(&plugins);
    if installed(home)?.is_some() {
        let dir = plugins.join(NAME);
        let config = plugins.parent().ok_or("Missing config folder")?;
        let retired = plugin_stage(&plugins, UNINSTALL_PREFIX)?;
        publish_directory(&dir, &retired.path().join(NAME))?;
        let retired = retired.keep();
        let saved = match save_retired(&retired, config) {
            Ok(saved) => saved,
            Err(error) => {
                if let Err(restore) = publish_directory(&retired.join(NAME), &dir) {
                    return Err(format!(
                        "{error}. Could not restore Usage Monitor: {restore}. Files remain in {}",
                        retired.display()
                    )
                    .into());
                }
                let _ = remove_stage(&retired);
                return Err(error);
            }
        };
        let _ = remove_stage(&retired);
        let mut result = status(home);
        result.saved_folder = saved.map(|path| path.display().to_string());
        return Ok(result);
    }
    Ok(status(home))
}

async fn download() -> std::result::Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .timeout(Duration::from_secs(120))
        .user_agent("Anti-Power")
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(RELEASE)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if chunk.len() > DOWNLOAD_LIMIT - bytes.len() {
            return Err("Release download exceeds size limit".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn status_if_installed(home: &Path) -> Result<Option<PluginStatus>> {
    let Some(plugins) = checked_path(home, Path::new(PLUGINS))? else {
        return Ok(None);
    };
    let _lock = change_lock(&plugins)?;
    Ok(installed(home)?.map(|_| status(home)))
}

fn home_dir() -> std::result::Result<PathBuf, String> {
    std::env::home_dir().ok_or_else(|| "Cannot find the home directory".into())
}

#[tauri::command(async)]
pub fn plugin_status() -> std::result::Result<PluginStatus, String> {
    Ok(status(&home_dir()?))
}

#[tauri::command]
pub async fn install_plugin() -> std::result::Result<PluginStatus, String> {
    let home = home_dir()?;
    let existing_home = home.clone();
    if let Some(current) = tauri::async_runtime::spawn_blocking(move || {
        status_if_installed(&existing_home).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??
    {
        return Ok(current);
    }
    let bytes = download().await?;
    tauri::async_runtime::spawn_blocking(move || install(&home, &bytes).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
pub fn uninstall_plugin() -> std::result::Result<PluginStatus, String> {
    uninstall(&home_dir()?).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn refresh_plugin_links() -> std::result::Result<PluginStatus, String> {
    refresh_links(&home_dir()?).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn set_vscode_quota_patch(
    insiders: bool,
    version: String,
    enabled: bool,
) -> std::result::Result<PluginStatus, String> {
    let home = home_dir()?;
    vscode_quota_patch::set(&home, insiders, &version, enabled)
        .map_err(|error| error.to_string())?;
    Ok(status(&home))
}

#[tauri::command(async)]
pub fn launch_vscode_overlay(insiders: bool) -> std::result::Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        if !supports_vscode_overlay(&home_dir()?) {
            return Err(
                "Install a Usage Monitor release with VS Code overlay support first".into(),
            );
        }
        let (process, bundle) = if insiders {
            ("Code - Insiders", "com.microsoft.VSCodeInsiders")
        } else {
            ("Code", "com.microsoft.VSCode")
        };
        // macOS pgrep skips ancestor processes without -a
        match Command::new("/usr/bin/pgrep")
            .args(["-a", "-x", process])
            .output()
            .map_err(|error| error.to_string())?
            .status
            .code()
        {
            Some(0) => return Ok(false),
            Some(1) => {}
            _ => return Err("Could not check whether VS Code is running".into()),
        }
        let launch = Command::new("/usr/bin/open")
            .args([
                "-b",
                bundle,
                "--args",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
            ])
            .output()
            .map_err(|error| error.to_string())?;
        if !launch.status.success() {
            return Err(String::from_utf8_lossy(&launch.stderr).trim().to_owned());
        }
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = insiders;
        Err("This launcher requires macOS".into())
    }
}

/// Launch Services only passes Chromium flags to a cold application
#[tauri::command(async)]
pub fn launch_antigravity() -> std::result::Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        use std::process::Command;
        if installed(&home_dir()?)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            return Err("Install Usage Monitor first".into());
        }
        let running = Command::new("/usr/bin/pgrep")
            .args(["-a", "-x", "Antigravity"])
            .output()
            .map_err(|e| e.to_string())?;
        match running.status.code() {
            Some(0) => return Ok(false),
            Some(1) => {}
            _ => return Err("Could not check whether Antigravity is running".into()),
        }
        let launch = Command::new("/usr/bin/open")
            .args([
                "-b",
                "com.google.antigravity",
                "--args",
                "--remote-debugging-address=127.0.0.1",
                "--remote-debugging-port=0",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !launch.status.success() {
            return Err(String::from_utf8_lossy(&launch.stderr).trim().to_owned());
        }
        Ok(true)
    }
    #[cfg(not(target_os = "macos"))]
    Err("This launcher requires macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn archive(extra: &str) -> Vec<u8> {
        release_fixture(extra, "function setup() { return { el: shellEl, }; }", "")
    }

    fn release_fixture(extra: &str, app_source: &str, omit: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in [
            (
                "usage-monitor/plugin.json",
                r#"{"name":"usage-monitor","version":"1.5.3"}"#,
            ),
            ("usage-monitor/mcp_config.json", "{}"),
            (
                "usage-monitor/sidecars/panel/main.mjs",
                "const out = await forwardApiCall(pathname, method, data);",
            ),
            (
                "usage-monitor/sidecars/panel/shared/window-bridge-protocol.mjs",
                "const BRIDGE_API_ROUTE_DEFS = Object.freeze([]);",
            ),
            (
                "usage-monitor/sidecars/panel/backend/api-actions.mjs",
                "switch (action) { case 'telemetry': break; }",
            ),
            (
                "usage-monitor/sidecars/panel/backend/plugin-updater.mjs",
                "await verifyPluginJsSyntax(extractedRoot);",
            ),
            ("usage-monitor/sidecars/panel/sidecar.json", "{}"),
            ("usage-monitor/sidecars/panel/app.js", app_source),
            (extra, "extra"),
        ] {
            if name == omit {
                continue;
            }
            writer
                .start_file(name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn only_complete_releases_are_published_and_uninstall_preserves_data() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let history = home.join(".gemini/antigravity/sidecar_data/usage-monitor/panel/data");
        fs::create_dir_all(&history).unwrap();
        fs::write(history.join("trajectory_usage_cache.json"), "history").unwrap();
        assert!(install(home, &archive("usage-monitor/../escape")).is_err());
        assert!(!home.join(PLUGINS).join(NAME).exists());
        let release = archive("usage-monitor/LICENSE");
        assert_eq!(
            install(home, &release)
                .unwrap()
                .installed_version
                .as_deref(),
            Some("1.5.3")
        );
        let dir = home.join(PLUGINS).join(NAME);
        assert!(dir.join("sidecars/panel/anti-power/adapter.mjs").is_file());
        assert!(fs::read_to_string(dir.join("sidecars/panel/app.js"))
            .unwrap()
            .contains("antipower://session/"));
        fs::create_dir(dir.join(".git")).unwrap();
        let saved = uninstall(home).unwrap().saved_folder.unwrap();
        assert!(Path::new(&saved).join(".git").is_dir());
        install(home, &release).unwrap();
        assert!(uninstall(home).unwrap().installed_version.is_none());
        assert!(history.join("trajectory_usage_cache.json").is_file());
        fs::create_dir(&dir).unwrap();
        assert!(status(home).foreign);
        assert!(install(home, &release).is_err());
        assert!(uninstall(home).is_err());
    }

    #[test]
    fn incompatible_links_do_not_prevent_installing_a_complete_release() {
        for (app_source, omitted) in [
            ("function setup() { return { root: shellEl }; }", ""),
            (
                "function setup() { return { el: shellEl, }; }",
                "usage-monitor/sidecars/panel/backend/api-actions.mjs",
            ),
        ] {
            let temp = tempfile::tempdir().unwrap();
            let release = release_fixture("usage-monitor/LICENSE", app_source, omitted);
            let installed = install(temp.path(), &release).unwrap();
            assert_eq!(installed.installed_version.as_deref(), Some("1.5.3"));
            assert!(installed.links_skipped);
            let panel = installed_panel(temp.path()).unwrap().unwrap();
            assert!(!panel.join("anti-power").exists());
            assert_eq!(
                fs::read_to_string(panel.join("app.js")).unwrap(),
                app_source
            );
            assert_eq!(
                fs::read_to_string(panel.join("main.mjs")).unwrap(),
                "const out = await forwardApiCall(pathname, method, data);"
            );
        }
        let temp = tempfile::tempdir().unwrap();
        let release = release_fixture(
            "usage-monitor/LICENSE",
            "",
            "usage-monitor/sidecars/panel/main.mjs",
        );
        assert!(install(temp.path(), &release).is_err());
        assert!(installed(temp.path()).unwrap().is_none());
    }

    #[test]
    fn install_and_uninstall_sweep_only_owned_stages() {
        let home = tempfile::tempdir().unwrap();
        let plugins = plugins_dir(home.path()).unwrap();
        let manual = plugins.join(format!("{INSTALL_PREFIX}manual-backup"));
        let unmarked = plugins.join(format!("{UNINSTALL_PREFIX}123456789abc"));
        for dir in [&manual, &unmarked] {
            fs::create_dir_all(dir.join(NAME)).unwrap();
            fs::write(dir.join(NAME).join("notes"), b"keep").unwrap();
        }
        // Even a copied marker does not make an arbitrary name a staging directory
        fs::write(manual.join(STAGE_MARKER), []).unwrap();
        for prefix in [INSTALL_PREFIX, UNINSTALL_PREFIX] {
            let stale = plugin_stage(&plugins, prefix).unwrap().keep();
            fs::create_dir(stale.join(NAME)).unwrap();
            fs::write(stale.join(NAME).join("partial"), b"remove").unwrap();
            if prefix == INSTALL_PREFIX {
                install(home.path(), &archive("usage-monitor/LICENSE")).unwrap();
            } else {
                uninstall(home.path()).unwrap();
            }
            assert!(!stale.exists());
            for dir in [&manual, &unmarked] {
                assert_eq!(fs::read(dir.join(NAME).join("notes")).unwrap(), b"keep");
            }
        }
    }

    #[test]
    fn interrupted_uninstall_preserves_retired_local_data() {
        let home = tempfile::tempdir().unwrap();
        let release = archive("usage-monitor/LICENSE");
        install(home.path(), &release).unwrap();
        let plugins = plugins_dir(home.path()).unwrap();
        let retired = plugin_stage(&plugins, UNINSTALL_PREFIX).unwrap().keep();
        let history = retired.join(NAME).join("sidecars/panel/.data/history");
        fs::rename(plugins.join(NAME), retired.join(NAME)).unwrap();
        fs::create_dir(history.parent().unwrap()).unwrap();
        fs::write(&history, "local data").unwrap();

        install(home.path(), &release).unwrap();
        let config = plugins.parent().unwrap();
        let saved = fs::read_dir(config)
            .unwrap()
            .map(|entry| entry.unwrap())
            .find(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("usage-monitor-backup-")
            })
            .unwrap();
        assert_eq!(
            fs::read_to_string(saved.path().join(NAME).join("sidecars/panel/.data/history"))
                .unwrap(),
            "local data"
        );
        assert!(!retired.exists());
    }

    #[test]
    fn simultaneous_installs_publish_one_complete_plugin() {
        let home = tempfile::tempdir().unwrap();
        let release = archive("usage-monitor/LICENSE");
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for _ in 0..2 {
                scope.spawn(|| {
                    barrier.wait();
                    assert_eq!(
                        install(home.path(), &release)
                            .unwrap()
                            .installed_version
                            .as_deref(),
                        Some("1.5.3")
                    );
                });
            }
        });
        let plugins = plugins_dir(home.path()).unwrap();
        assert_eq!(fs::read_dir(plugins).unwrap().count(), 1);
        assert!(status_if_installed(home.path()).unwrap().is_some());
    }

    #[test]
    fn publishing_or_restoring_never_replaces_an_existing_directory() {
        let temp = tempfile::tempdir().unwrap();
        let staged = temp.path().join("staged");
        let destination = temp.path().join(NAME);
        fs::create_dir(&staged).unwrap();
        fs::write(staged.join("plugin.json"), "staged").unwrap();
        fs::create_dir(&destination).unwrap();
        assert_eq!(
            publish_directory(&staged, &destination).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(staged.join("plugin.json").is_file());
        assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
    }

    #[test]
    fn uninstall_without_a_plugin_directory_leaves_home_untouched() {
        let home = tempfile::tempdir().unwrap();
        assert!(uninstall(home.path()).unwrap().installed_version.is_none());
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 0);

        let plugins = home.path().join(PLUGINS);
        let config = plugins.parent().unwrap();
        fs::create_dir_all(config).unwrap();
        fs::write(&plugins, "unrelated file").unwrap();
        assert!(uninstall(home.path()).is_err());
        assert_eq!(fs::read_to_string(&plugins).unwrap(), "unrelated file");
        assert_eq!(fs::read_dir(config).unwrap().count(), 1);
    }

    #[test]
    fn archive_member_limit_applies_to_empty_files() {
        let stage = tempfile::tempdir().unwrap();
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for index in 0..=MEMBER_LIMIT {
            writer
                .start_file(
                    format!("usage-monitor/{index}"),
                    SimpleFileOptions::default(),
                )
                .unwrap();
        }
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(
            unpack(&bytes, stage.path()).unwrap_err().to_string(),
            "Release contains too many archive members"
        );
        assert_eq!(fs::read_dir(stage.path()).unwrap().count(), 0);
    }

    #[test]
    fn detects_upstream_and_local_vscode_overlay_modules() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        install(home, &archive("usage-monitor/LICENSE")).unwrap();
        let backend = home.join(PLUGINS).join(NAME).join("sidecars/panel/backend");
        assert!(!supports_vscode_overlay(home));
        for module in ["vscode-host-support.mjs", "vscode-overlay.mjs"] {
            let file = backend.join(module);
            fs::write(&file, "").unwrap();
            assert!(supports_vscode_overlay(home));
            fs::remove_file(file).unwrap();
        }
    }

    #[test]
    fn refreshes_legacy_links_in_place_and_resumes_a_partial_refresh() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let release = archive("usage-monitor/LICENSE");
        assert!(!install(home, &release).unwrap().link_patch_outdated);
        let panel = installed_panel(home).unwrap().unwrap();
        let app_file = panel.join("app.js");
        let api_file = panel.join("backend/api-actions.mjs");
        let hooks_file = panel.join("anti-power/hooks.json");
        let script_file = panel.join("anti-power/panel.js");
        let app = fs::read_to_string(&app_file).unwrap();
        let api = fs::read_to_string(&api_file).unwrap();
        let hooks = fs::read_to_string(&hooks_file).unwrap();
        let script = fs::read_to_string(&script_file).unwrap();
        let current_check = "resolveEndpointContext(id).endpoint?.isLocalVsCode";
        let old_check = "resolveEndpointContext(id).endpoint?.client === 'vscode'";
        let old_api = api.replace(current_check, old_check);
        let old_script = "// Earlier Anti-Power panel script\n";
        let old_app = app.replace(&script, old_script);
        fs::write(&hooks_file, hooks.replace(current_check, old_check)).unwrap();
        fs::write(&script_file, old_script).unwrap();
        fs::write(&app_file, &old_app).unwrap();
        fs::write(&api_file, old_api.replace(old_check, "false")).unwrap();
        fs::create_dir(panel.join(".data")).unwrap();
        fs::write(panel.join(".data/history"), "local data").unwrap();

        assert!(status(home).link_patch_outdated);
        assert!(refresh_links(home).is_err());
        assert_eq!(fs::read_to_string(&app_file).unwrap(), old_app);

        // Simulate an interruption after app.js was replaced but before the hook manifest was updated
        fs::write(&app_file, &app).unwrap();
        fs::write(&api_file, old_api).unwrap();
        let refreshed = refresh_links(home).unwrap();
        assert!(!refreshed.link_patch_outdated);
        assert_eq!(refreshed.installed_version.as_deref(), Some("1.5.3"));
        assert_eq!(fs::read_to_string(&app_file).unwrap(), app);
        assert_eq!(fs::read_to_string(&api_file).unwrap(), api);
        assert_eq!(fs::read_to_string(&hooks_file).unwrap(), hooks);
        assert_eq!(fs::read_to_string(&script_file).unwrap(), script);
        assert_eq!(
            fs::read_to_string(panel.join(".data/history")).unwrap(),
            "local data"
        );
        assert!(!refresh_links(home).unwrap().link_patch_outdated);
    }

    #[test]
    #[ignore = "uses USAGE_MONITOR_TEST_ARCHIVE or downloads the current GitHub release"]
    fn release_archive_installs_and_uninstalls_in_a_temporary_home() {
        let temp = tempfile::tempdir().unwrap();
        let bytes = match std::env::var_os("USAGE_MONITOR_TEST_ARCHIVE") {
            Some(path) => fs::read(path).unwrap(),
            None => tauri::async_runtime::block_on(download()).unwrap(),
        };
        assert!(install(temp.path(), &bytes)
            .unwrap()
            .installed_version
            .is_some());
        // The built-in updater and desktop installer must produce identical plugin files
        let staging = tempfile::tempdir().unwrap();
        unpack(&bytes, staging.path()).unwrap();
        let installed = temp.path().join(PLUGINS).join(NAME).join("sidecars/panel");
        let root = staging.path().join(NAME);
        let script = r#"
            import assert from 'node:assert/strict';
            import { execFileSync } from 'node:child_process';
            import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
            import fsPromises from 'node:fs/promises';
            import { syncBuiltinESMExports } from 'node:module';
            import { basename, join } from 'node:path';
            import { pathToFileURL } from 'node:url';
            import { mock } from 'node:test';
            import { runInNewContext } from 'node:vm';
            const [assets, root] = process.argv.slice(1);
            const panel = readFileSync(join(assets, 'panel.js'), 'utf8');
            const id = '10000000-0000-4000-8000-000000000001';
            const otherId = '10000000-0000-4000-8000-000000000002';
            const bridge = { endpointId: 'local', isVsCodeHost: true, forceTopbarMode: false };
            const state = {
                hostRouteConversationId: id,
                telemetry: {
                    conversations: [id, otherId].map(cascadeId => ({ cascadeId, appSource: 'ide' })),
                },
            };
            let link, sync;
            runInNewContext(panel, {
                shellEl: { querySelector: selector => selector === '.session-right' ? { insertBefore() {} } : null },
                document: { createElement: () => link = {
                    setAttribute(name, value) { this[name] = value; },
                    removeAttribute(name) { delete this[name]; },
                    addEventListener() {},
                } },
                telemetryStore: { getState: () => state, subscribe(_, callback) { sync = callback; } },
                getWindowBridgeConfig: () => bridge,
                onCleanup() {},
            });
            assert.equal(link.href, `antipower://session/vscode/${id}`);
            state.selectedConversationId = otherId;
            sync();
            assert.equal(link.href, 'antipower://plugins');
            state.selectedConversationId = id;
            bridge.forceTopbarMode = true;
            sync();
            assert.equal(link.href, 'antipower://plugins');
            bridge.forceTopbarMode = false;
            bridge.endpointId = 'remote:vscode-local-http-50001';
            state.telemetry.endpoint = { id: bridge.endpointId, isRemote: false };
            sync();
            assert.equal(link.hidden, false);
            assert.equal(link.href, `antipower://session/vscode/${id}`);
            bridge.endpointId = 'remote:ssh';
            sync();
            assert.ok(link.hidden);
            assert.equal(link.href, undefined);
            state.telemetry.endpoint = { id: bridge.endpointId, isRemote: true };
            sync();
            assert.ok(link.hidden);
            assert.equal(link.href, undefined);
            const adapter = join(assets, 'adapter.mjs');
            const { prepareUpdate } = await import(pathToFileURL(adapter));
            const updatePanel = join(root, 'sidecars/panel');
            const dest = join(updatePanel, 'anti-power');
            const hooks = JSON.parse(readFileSync(join(assets, 'hooks.json'), 'utf8'));
            const original = hooks.map(hook => readFileSync(join(updatePanel, hook.path)));
            const assertUnpatched = () => hooks.forEach((hook, i) =>
                assert.deepEqual(readFileSync(join(updatePanel, hook.path)), original[i]));
            const optionalFile = join(updatePanel, 'backend/api-actions.mjs');
            renameSync(optionalFile, optionalFile + '.saved');
            assert.equal(await prepareUpdate(root), false);
            renameSync(optionalFile + '.saved', optionalFile);
            assertUnpatched();
            mkdirSync(dest);
            assert.equal(await prepareUpdate(root), false);
            assertUnpatched();
            rmSync(dest, { recursive: true });

            // A rename failure after the first patched file must reach the upstream updater
            const hook = hooks.find(hook => hook.path === 'backend/plugin-updater.mjs');
            const harness = join(assets, '../backend/update-hook-test.mjs');
            writeFileSync(harness, `export async function update(extractedRoot) { ${hook.code} }`);
            const { update } = await import(pathToFileURL(harness));
            const rename = fsPromises.rename;
            const fault = mock.method(fsPromises, 'rename', (from, to) => {
                if (basename(to) === 'main.mjs') throw new Error('staging rename failed');
                return rename(from, to);
            });
            syncBuiltinESMExports();
            try {
                await assert.rejects(update(root), /staging rename failed/);
                assertUnpatched();
                assert.equal(existsSync(dest), false);
            } finally {
                fault.mock.restore();
                syncBuiltinESMExports();
            }
            rmSync(harness);
            assert.equal(await prepareUpdate(root), true);
            for (const { path } of hooks) execFileSync(process.execPath, ['--check', join(updatePanel, path)]);
            const backend = join(root, 'sidecars/panel/backend');
            if (existsSync(join(backend, 'vscode-host-support.mjs'))) {
                process.env.USAGE_MONITOR_DATA_DIR = join(root, 'test-data');
                const { registerRemoteEndpoint } = await import(pathToFileURL(join(backend, 'endpoint-registry.mjs')));
                const { dispatchBridgeApiRequest } = await import(pathToFileURL(join(backend, 'api-actions.mjs')));
                const local = registerRemoteEndpoint({ origin: 'http://127.0.0.1:50001', isLocalVsCode: true });
                const ssh = registerRemoteEndpoint({ origin: 'http://127.0.0.1:50002', stableHostKey: 'test-ssh' });
                const request = endpointId => dispatchBridgeApiRequest('/api/open-anti-power', 'POST',
                    { url: 'invalid', endpointId: local.id }, { endpointId });
                assert.equal((await request(local.id)).status, 400);
                assert.equal((await request(ssh.id)).status, 403);
            }
        "#;
        let check = std::process::Command::new("node")
            .args(["--input-type=module", "-e", script])
            .arg(installed.join("anti-power"))
            .arg(&root)
            .env("HOME", temp.path())
            .env("USERPROFILE", temp.path())
            .current_dir(temp.path())
            .status()
            .unwrap();
        assert!(check.success());
        for entry in zip::ZipArchive::new(Cursor::new(&bytes))
            .unwrap()
            .file_names()
        {
            let Some(file) = entry.strip_prefix("usage-monitor/sidecars/panel/") else {
                continue;
            };
            if !file.is_empty() && !file.ends_with('/') {
                assert_eq!(
                    fs::read(installed.join(file)).unwrap(),
                    fs::read(root.join("sidecars/panel").join(file)).unwrap(),
                    "{file}"
                );
            }
        }
        assert!(uninstall(temp.path()).unwrap().installed_version.is_none());
    }
}
