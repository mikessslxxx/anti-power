//! Detect installed session sources and client versions

use super::antigravity_store::{MAGPIE, T3};
use semver::Version;
use serde::Serialize;
use serde_json::Value;
use std::env;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;

pub(super) const VSCODE_EXTENSION_ID: &str = "google.google-antigravity";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientVersions {
    antigravity: Option<Version>,
    agy: Option<Version>,
    vscode: Option<Version>,
    show_log_guard: bool,
    log_guard_error: Option<String>,
}

fn version(text: &str) -> Option<Version> {
    Version::parse(text.trim().trim_start_matches('v')).ok()
}

pub(super) fn vscode_extensions_dir(insiders: bool) -> &'static Path {
    Path::new(if insiders {
        ".vscode-insiders/extensions"
    } else {
        ".vscode/extensions"
    })
}

fn vscode_version(home: &Path) -> Option<Version> {
    [false, true].into_iter().find_map(|insiders| {
        let path = home
            .join(vscode_extensions_dir(insiders))
            .join("extensions.json");
        if !fs::metadata(&path).ok()?.is_file() {
            return None;
        }
        let extensions: Vec<Value> =
            serde_json::from_reader(BufReader::new(File::open(path).ok()?)).ok()?;
        extensions.iter().find_map(|extension| {
            if extension["identifier"]["id"]
                .as_str()?
                .eq_ignore_ascii_case(VSCODE_EXTENSION_ID)
            {
                version(extension["version"].as_str()?)
            } else {
                None
            }
        })
    })
}

// Read just the root package.json from Electron's packed resources
fn desktop_version(resources: &Path) -> Option<Version> {
    let path = resources.join("app.asar");
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut archive = File::open(path).ok()?;
    let mut word = || {
        let mut bytes = [0; 4];
        archive.read_exact(&mut bytes).ok()?;
        Some(u32::from_le_bytes(bytes) as u64)
    };
    if word()? != 4 {
        return None;
    }
    let header_size = word()?;
    let payload_size = word()?;
    let json_size = word()?;
    if header_size != payload_size + 4
        || json_size + 4 > payload_size
        || header_size > 8 * 1024 * 1024
    {
        return None;
    }
    let mut header = vec![0; json_size as usize];
    archive.read_exact(&mut header).ok()?;
    let header: Value = serde_json::from_slice(&header).ok()?;
    let entry = &header["files"]["package.json"];
    let offset: u64 = entry["offset"].as_str()?.parse().ok()?;
    let size = entry["size"].as_u64()?;
    if size > 1024 * 1024 {
        return None;
    }
    archive
        .seek(SeekFrom::Start((8 + header_size).checked_add(offset)?))
        .ok()?;
    let mut manifest = vec![0; size as usize];
    archive.read_exact(&mut manifest).ok()?;
    let package: Value = serde_json::from_slice(&manifest).ok()?;
    if package["name"] != "antigravity" || package["productName"] != "Antigravity" {
        return None;
    }
    version(package["version"].as_str()?)
}

fn resources() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        let mut dirs = Vec::new();
        if let Some(home) = env::home_dir() {
            dirs.push(home.join("Applications/Antigravity.app/Contents/Resources"));
        }
        dirs.push("/Applications/Antigravity.app/Contents/Resources".into());
        dirs
    }
    #[cfg(windows)]
    {
        let mut dirs = Vec::new();
        if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Programs/Antigravity/resources"));
            dirs.push(local.join("Antigravity/resources"));
        }
        for root in ["ProgramFiles", "ProgramFiles(x86)"]
            .into_iter()
            .filter_map(env::var_os)
        {
            dirs.push(PathBuf::from(root).join("Antigravity/resources"));
        }
        dirs
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let mut dirs: Vec<_> = path_dirs()
            .into_iter()
            .filter_map(|dir| {
                let exe = dir.join("antigravity").canonicalize().ok()?;
                Some(exe.parent()?.join("resources"))
            })
            .collect();
        dirs.extend(
            [
                "/opt/Antigravity/resources",
                "/opt/antigravity/resources",
                "/usr/share/antigravity/resources",
            ]
            .map(PathBuf::from),
        );
        dirs
    }
}

fn path_dirs() -> Vec<PathBuf> {
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect()
}

// Session stores can outlive an uninstall
pub(super) fn external_apps(home: &Path) -> Vec<&'static str> {
    #[cfg(target_os = "macos")]
    let dirs = [home.join("Applications"), PathBuf::from("/Applications")];
    #[cfg(windows)]
    let dirs = {
        let mut dirs = path_dirs();
        if let Some(local) = env::var_os("LOCALAPPDATA").map(PathBuf::from) {
            dirs.push(local.join("Programs"));
            dirs.push(local);
        }
        dirs.extend(
            ["ProgramFiles", "ProgramFiles(x86)"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from),
        );
        dirs.push(home.join("scoop/apps/t3code/current"));
        dirs
    };
    #[cfg(not(any(target_os = "macos", windows)))]
    let dirs = {
        let mut dirs = path_dirs();
        dirs.extend([
            home.join(".local/bin"),
            home.join("Applications"),
            PathBuf::from("/opt"),
        ]);
        dirs
    };
    installed_in(&dirs)
}

fn installed_in(dirs: &[PathBuf]) -> Vec<&'static str> {
    let has = |file: &str| dirs.iter().any(|dir| dir.join(file).is_file());
    #[cfg(any(target_os = "macos", windows))]
    let names = ["T3 Code", "T3 Code (Beta)", "T3 Code (Nightly)"];
    #[cfg(target_os = "macos")]
    let (t3, magpie) = (
        names
            .iter()
            .any(|name| has(&format!("{name}.app/Contents/MacOS/{name}"))),
        has("magpie.app/Contents/MacOS/magpie"),
    );
    #[cfg(windows)]
    let (t3, magpie) = (
        names
            .iter()
            .any(|name| has(&format!("{name}/{name}.exe")) || has(&format!("{name}.exe")))
            || has("t3-code/T3 Code.exe"),
        has("magpie.exe") || has("magpie/magpie.exe"),
    );
    #[cfg(not(any(target_os = "macos", windows)))]
    let (t3, magpie) = (
        [
            "t3",
            "t3code",
            "t3-code",
            "T3 Code/t3-code",
            "T3-Code.AppImage",
        ]
        .into_iter()
        .any(has),
        has("magpie") || has("magpie/magpie"),
    );
    [(T3, t3), (MAGPIE, magpie)]
        .into_iter()
        .filter_map(|(id, installed)| installed.then_some(id))
        .collect()
}

async fn cli_version() -> Option<Version> {
    let mut dirs = path_dirs();
    // Finder and the Dock do not inherit the user's interactive shell PATH
    if let Some(home) = env::home_dir() {
        dirs.push(home.join(".local/bin"));
    }
    #[cfg(target_os = "macos")]
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    let name = if cfg!(windows) { "agy.exe" } else { "agy" };
    let exe = dirs
        .iter()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())?;
    query_cli_version(&exe).await
}

async fn query_cli_version(exe: &Path) -> Option<Version> {
    const MAX_OUTPUT: u64 = 8192;
    let mut command = tokio::process::Command::new(exe);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    let mut child = command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let probe = async {
        let mut output = Vec::new();
        child
            .stdout
            .take()?
            .take(MAX_OUTPUT + 1)
            .read_to_end(&mut output)
            .await
            .ok()?;
        if output.len() as u64 > MAX_OUTPUT {
            let _ = child.kill().await;
            return None;
        }
        if !child.wait().await.ok()?.success() {
            return None;
        }
        std::str::from_utf8(&output)
            .ok()?
            .split_whitespace()
            .find_map(version)
    };
    tokio::time::timeout(Duration::from_secs(3), probe)
        .await
        .ok()?
}

// Refreshing the installed clients also retires the guard on supported App versions
#[tauri::command]
pub async fn client_versions() -> Result<ClientVersions, String> {
    let cli = tauri::async_runtime::spawn(cli_version());
    let mut clients = super::sessions::session_worker(|home| {
        let antigravity = resources().iter().find_map(|dir| desktop_version(dir));
        let guard = super::log_guard::show_or_restore(home, antigravity.as_ref());
        Ok(ClientVersions {
            antigravity,
            agy: None,
            vscode: vscode_version(home),
            show_log_guard: matches!(guard, Ok(true)),
            log_guard_error: guard.err().map(|e| e.to_string()),
        })
    })
    .await?;
    clients.agy = cli.await.unwrap_or_default();
    Ok(clients)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_sources_follow_installs_even_with_empty_or_leftover_stores() {
        let home = tempfile::tempdir().unwrap();
        let dirs = [home.path().to_path_buf()];
        #[cfg(target_os = "macos")]
        let apps = [
            "T3 Code (Beta).app/Contents/MacOS/T3 Code (Beta)",
            "magpie.app/Contents/MacOS/magpie",
        ];
        #[cfg(windows)]
        let apps = ["T3 Code/T3 Code.exe", "magpie/magpie.exe"];
        #[cfg(not(any(target_os = "macos", windows)))]
        let apps = ["t3-code", "magpie"];
        let [t3, magpie] = apps.map(|app| home.path().join(app));
        for app in [&t3, &magpie] {
            fs::create_dir_all(app.parent().unwrap()).unwrap();
            fs::write(app, b"app").unwrap();
        }
        assert_eq!(installed_in(&dirs), [T3, MAGPIE]);
        fs::create_dir_all(home.path().join(".t3/userdata/providers/antigravity")).unwrap();
        fs::remove_file(t3).unwrap();
        assert_eq!(installed_in(&dirs), [MAGPIE]);
        fs::remove_file(magpie).unwrap();
        assert!(installed_in(&dirs).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn cli_probe_bounds_stdout_and_uses_only_successful_version_output() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("agy");
        let probe = |script: &str| {
            fs::write(&exe, format!("#!/bin/sh\n{script}")).unwrap();
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
            tauri::async_runtime::block_on(query_cli_version(&exe))
        };
        assert_eq!(
            probe("printf '%9000s' x >&2; echo 'agy v1.2.3'"),
            Some(Version::new(1, 2, 3))
        );
        assert_eq!(probe("echo 'agy v1.2.3'; printf '%9000s' x"), None);
        assert_eq!(probe("echo 'agy v1.2.3'; exit 1"), None);
    }

    #[test]
    fn reads_the_registered_google_extension_version() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".vscode/extensions");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("extensions.json"),
            r#"[
            {"identifier":{"id":"another.antigravity"},"version":"9.0.0"},
            {"identifier":{"id":"Google.google-antigravity"},"version":"1.14.0"}
        ]"#,
        )
        .unwrap();
        assert_eq!(vscode_version(home.path()), Some(Version::new(1, 14, 0)));
    }

    #[test]
    fn reads_the_desktop_manifest_at_its_archive_offset() {
        let resources = tempfile::tempdir().unwrap();
        let package = br#"{"name":"antigravity","productName":"Antigravity","version":"2.34.0"}"#;
        let header =
            serde_json::json!({"files":{"package.json":{"size":package.len(),"offset":"7"}}})
                .to_string();
        let payload_size = (4 + header.len()).next_multiple_of(4);
        let mut archive = Vec::new();
        for word in [4, payload_size + 4, payload_size, header.len()] {
            archive.extend((word as u32).to_le_bytes());
        }
        archive.extend(header.as_bytes());
        archive.resize(12 + payload_size + 7, 0);
        archive.extend(package);
        let path = resources.path().join("app.asar");
        fs::write(&path, &archive).unwrap();
        assert_eq!(
            desktop_version(resources.path()),
            Some(Version::new(2, 34, 0))
        );
        fs::write(&path, &archive[..archive.len() - 3]).unwrap();
        assert!(desktop_version(resources.path()).is_none());
        // A complete JSON value can still be shorter than its declared ASAR member
        let size = format!(r#""size":{}"#, package.len());
        let at = archive
            .windows(size.len())
            .position(|part| part == size.as_bytes())
            .unwrap();
        archive[at..at + size.len()]
            .copy_from_slice(format!(r#""size":{}"#, package.len() + 1).as_bytes());
        fs::write(&path, archive).unwrap();
        assert!(desktop_version(resources.path()).is_none());
    }
}
