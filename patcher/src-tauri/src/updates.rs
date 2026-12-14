//! Download signed stable releases in the background and install only on quit or request

use semver::Version;
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{ipc::Channel, AppHandle, ExitRequestApi, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

struct Package {
    update: Update,
    bytes: Vec<u8>,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Checking,
    Ready(Box<Package>),
    Installing,
}

#[derive(Default)]
pub struct Updates(Mutex<Stage>);

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum Check {
    Idle,
    Current,
    Manual { version: String },
    Ready { version: String },
}

fn newer_stable(current: &Version, candidate: &Version) -> bool {
    candidate.pre.is_empty() && candidate.cmp_precedence(current).is_gt()
}

fn packaged(_app: &AppHandle) -> bool {
    if tauri::is_dev() || cfg!(debug_assertions) {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        std::env::current_exe().is_ok_and(|exe| {
            exe.parent()
                .is_some_and(|dir| dir.ends_with("Contents/MacOS"))
                && exe
                    .ancestors()
                    .nth(3)
                    .and_then(|p| p.extension())
                    .is_some_and(|ext| ext == "app")
        })
    }
    #[cfg(windows)]
    {
        tauri::utils::platform::bundle_type() == Some(tauri::utils::config::BundleType::Nsis)
    }
    #[cfg(target_os = "linux")]
    {
        _app.env().appimage.is_some()
    }
}

// Older releases have no updater manifest
async fn check_release(current: &Version) -> Result<Check, Box<dyn std::error::Error>> {
    let response = reqwest::Client::new()
        .get("https://api.github.com/repos/mikessslxxx/anti-power/releases/latest")
        .header("User-Agent", "Anti-Power")
        .timeout(Duration::from_secs(15))
        .send()
        .await?
        .error_for_status()?;
    #[derive(serde::Deserialize)]
    struct Release {
        tag_name: String,
    }
    let release: Release = serde_json::from_slice(&response.bytes().await?)?;
    let version = Version::parse(release.tag_name.trim_start_matches('v'))?;
    Ok(if newer_stable(current, &version) {
        Check::Manual {
            version: version.to_string(),
        }
    } else {
        Check::Current
    })
}

async fn download(
    app: &AppHandle,
    progress: Channel<Option<u8>>,
) -> Result<Option<Package>, tauri_plugin_updater::Error> {
    let updater = app
        .updater_builder()
        .version_comparator(|current, release| newer_stable(&current, &release.version))
        .timeout(Duration::from_secs(15))
        .build()?;
    let Some(mut update) = updater.check().await? else {
        return Ok(None);
    };
    update.timeout = Some(Duration::from_secs(300));
    let _ = progress.send(None);
    let mut downloaded = 0;
    let mut last = 0;
    let bytes = update
        .download(
            |len, total| {
                downloaded += len as u64;
                if let Some(total) = total.filter(|n| *n > 0) {
                    let percent = (100 * downloaded / total).min(100) as u8;
                    if percent != last {
                        last = percent;
                        let _ = progress.send(Some(percent));
                    }
                }
            },
            || {},
        )
        .await?;
    Ok(Some(Package { update, bytes }))
}

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    state: State<'_, Updates>,
    manual: bool,
    progress: Channel<Option<u8>>,
) -> Result<Check, String> {
    if !packaged(&app) {
        return if manual {
            check_release(&app.package_info().version)
                .await
                .map_err(|e| e.to_string())
        } else {
            Ok(Check::Idle)
        };
    }
    {
        let mut stage = state.0.lock().unwrap();
        match &*stage {
            Stage::Ready(package) => {
                return Ok(Check::Ready {
                    version: package.update.version.clone(),
                })
            }
            Stage::Idle => *stage = Stage::Checking,
            _ => return Err("Update in progress".into()),
        }
    }
    let result = match download(&app, progress).await {
        Ok(Some(package)) => {
            let version = package.update.version.clone();
            *state.0.lock().unwrap() = Stage::Ready(Box::new(package));
            return Ok(Check::Ready { version });
        }
        Ok(None) => Ok(Check::Current),
        Err(tauri_plugin_updater::Error::ReleaseNotFound) => {
            check_release(&app.package_info().version)
                .await
                .map_err(|e| e.to_string())
        }
        Err(error) => Err(error.to_string()),
    };
    *state.0.lock().unwrap() = Stage::Idle;
    result
}

// Claim a verified package once, even if quit and the restart button race
impl Updates {
    fn take(&self) -> Result<Option<Box<Package>>, &'static str> {
        let mut stage = self.0.lock().unwrap();
        match std::mem::replace(&mut *stage, Stage::Installing) {
            Stage::Ready(package) => Ok(Some(package)),
            Stage::Installing => Err("Already installing"),
            other => {
                *stage = other;
                Ok(None)
            }
        }
    }
}

async fn install(app: AppHandle, package: Box<Package>, restart: bool) -> Result<(), String> {
    // macOS may need the main event loop to request install permissions
    let result = tauri::async_runtime::spawn_blocking(move || {
        package
            .update
            .restart_after_install(restart)
            .install(package.bytes)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|result| result.map_err(|e| e.to_string()));
    *app.state::<Updates>().0.lock().unwrap() = Stage::Idle;
    result?;
    if restart {
        app.request_restart();
    } else {
        app.exit(0);
    }
    Ok(())
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    state: State<'_, Updates>,
    restart: bool,
) -> Result<(), String> {
    let package = state.take()?.ok_or("No update ready")?;
    install(app, package, restart).await
}

pub fn on_exit(app: &AppHandle, api: ExitRequestApi) {
    match app.state::<Updates>().take() {
        Ok(None) => (),
        Err(_) => api.prevent_exit(),
        Ok(Some(package)) => {
            api.prevent_exit();
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = install(app.clone(), package, false).await {
                    eprintln!("Could not install update on quit: {error}");
                    app.exit(0);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_newer_stable_releases_are_offered() {
        let stable = Version::new(5, 7, 0);
        for version in ["5.6.6", "5.7.0-beta.2", "5.7.0-rc.1"] {
            assert!(newer_stable(&version.parse().unwrap(), &stable));
        }
        for version in ["5.7.0", "5.7.1-beta.1", "5.10.0"] {
            assert!(!newer_stable(&version.parse().unwrap(), &stable));
        }
        for version in ["5.7.0+build", "5.7.1-beta.3", "6.0.0-rc.1"] {
            assert!(!newer_stable(&stable, &version.parse().unwrap()));
        }
    }

    #[test]
    fn quit_does_not_wait_for_a_download_or_interrupt_an_install() {
        let updates = Updates::default();
        assert!(updates.take().unwrap().is_none());
        *updates.0.lock().unwrap() = Stage::Checking;
        assert!(updates.take().unwrap().is_none());
        assert!(matches!(*updates.0.lock().unwrap(), Stage::Checking));
        *updates.0.lock().unwrap() = Stage::Installing;
        assert!(updates.take().is_err());
    }
}
