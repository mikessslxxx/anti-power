//! Install the upstream Usage Monitor release into the Antigravity plugin directory

use super::antigravity_store::checked_path;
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
}

fn version(dir: &Path) -> Result<String> {
    let path = checked_path(dir, Path::new("plugin.json"))?.ok_or("Missing plugin manifest")?;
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

fn change_lock(plugins: &Path) -> Result<fs::File> {
    let config = plugins.parent().ok_or("Missing config folder")?;
    let name = ".anti-power-usage-monitor.lock";
    checked_path(config, Path::new(name))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(config.join(name))?;
    lock.lock()?;
    Ok(lock)
}

fn unpack(bytes: &[u8], stage: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))?;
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

fn install(home: &Path, bytes: &[u8]) -> Result<PluginStatus> {
    let plugins = plugins_dir(home)?;
    let _lock = change_lock(&plugins)?;
    if installed(home)?.is_none() {
        let stage = tempfile::Builder::new()
            .prefix(".usage-monitor-install-")
            .tempdir_in(&plugins)?;
        unpack(bytes, stage.path())?;
        plugin_links::apply(&stage.path().join(NAME).join("sidecars/panel"))?;
        fs::rename(stage.path().join(NAME), plugins.join(NAME))?;
    }
    Ok(status(home))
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

fn uninstall(home: &Path) -> Result<PluginStatus> {
    let plugins = plugins_dir(home)?;
    let _lock = change_lock(&plugins)?;
    if installed(home)?.is_some() {
        let dir = plugins.join(NAME);
        if checked_path(&dir, Path::new(".git"))?.is_some()
            || checked_path(&dir, Path::new("sidecars/panel/.data"))?.is_some()
        {
            let backup = tempfile::Builder::new()
                .prefix("usage-monitor-backup-")
                .tempdir_in(plugins.parent().ok_or("Missing config folder")?)?;
            let saved = backup.path().join(NAME);
            fs::rename(dir, &saved)?;
            let _ = backup.keep();
            let mut result = status(home);
            result.saved_folder = Some(saved.display().to_string());
            return Ok(result);
        }
        let retired = tempfile::Builder::new()
            .prefix(".usage-monitor-uninstall-")
            .tempdir_in(&plugins)?;
        fs::rename(dir, retired.path().join(NAME))?;
        retired.close()?;
    }
    Ok(status(home))
}

async fn download() -> std::result::Result<Vec<u8>, String> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .timeout(Duration::from_secs(90))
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
    if installed(&home).map_err(|e| e.to_string())?.is_some() {
        return Ok(status(&home));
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
            (
                "usage-monitor/sidecars/panel/app.js",
                "function setup() { return { el: shellEl, }; }",
            ),
            (extra, "extra"),
        ] {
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
            import { existsSync, readFileSync } from 'node:fs';
            import { join } from 'node:path';
            import { pathToFileURL } from 'node:url';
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
            await (await import(pathToFileURL(join(assets, 'adapter.mjs')))).prepareUpdate(root);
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
