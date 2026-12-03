//! Publish session exports to the user's preferred directory

use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;
use tempfile::NamedTempFile;

type ResultFile<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(serde::Serialize)]
pub struct ExportDirectory {
    path: PathBuf,
    custom: bool,
}

fn setting_file(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_config_dir()
        .map(|p| p.join("export-directory.json"))
        .map_err(|e| e.to_string())
}

fn saved_directory(file: &Path) -> ResultFile<Option<PathBuf>> {
    let read_error =
        |e: io::Error| format!("Cannot access export settings at {}: {e}", file.display());
    match fs::metadata(file) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            return Err(format!("Expected an export settings file at {}", file.display()).into())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(read_error(e).into()),
    }
    match File::open(file) {
        Ok(input) => {
            let dir: PathBuf = serde_json::from_reader(BufReader::new(input))
                .map_err(|e| format!("Cannot read export settings at {}: {e}", file.display()))?;
            if !dir.is_absolute() {
                return Err("Expected an absolute export directory".into());
            }
            Ok(Some(dir))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(read_error(e).into()),
    }
}

fn set_directory(file: &Path, dir: Option<&Path>) -> ResultFile<()> {
    if let Some(dir) = dir {
        if !dir.is_absolute() {
            return Err("Expected an absolute export directory".into());
        }
        // Check writability before replacing the previous preference
        NamedTempFile::new_in(dir)?.close()?;
        let parent = file.parent().ok_or("Invalid settings path")?;
        fs::create_dir_all(parent)?;
        let mut tmp = NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, dir)?;
        tmp.as_file().sync_all()?;
        tmp.persist(file)?;
    } else if let Err(e) = fs::remove_file(file) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(e.into());
        }
    }
    Ok(())
}

fn downloads(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    app.path()
        .download_dir()
        .or_else(|_| app.path().home_dir().map(|home| home.join("Downloads")))
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub fn get_export_directory(app: tauri::AppHandle) -> Result<ExportDirectory, String> {
    match saved_directory(&setting_file(&app)?).map_err(|e| e.to_string())? {
        Some(path) => Ok(ExportDirectory { path, custom: true }),
        None => Ok(ExportDirectory {
            path: downloads(&app)?,
            custom: false,
        }),
    }
}

#[tauri::command(async)]
pub fn configure_export_directory(
    window: tauri::Window,
    restore_default: bool,
) -> Result<Option<ExportDirectory>, String> {
    let app = window.app_handle();
    let file = setting_file(app)?;
    let dir = if restore_default {
        None
    } else {
        let mut picker = app.dialog().file().set_parent(&window);
        if let Ok(current) = get_export_directory(app.clone()) {
            if current.path.is_dir() {
                picker = picker.set_directory(current.path);
            }
        }
        let Some(picked) = picker.blocking_pick_folder() else {
            return Ok(None);
        };
        Some(picked.into_path().map_err(|e| e.to_string())?)
    };
    set_directory(&file, dir.as_deref()).map_err(|e| e.to_string())?;
    get_export_directory(app.clone()).map(Some)
}

fn output_directory(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let dest = get_export_directory(app.clone())?;
    if dest.custom {
        let metadata = fs::metadata(&dest.path).map_err(|e| {
            format!(
                "Cannot access export directory {}: {e}",
                dest.path.display()
            )
        })?;
        if !metadata.is_dir() {
            return Err(format!(
                "Export directory unavailable: {}",
                dest.path.display()
            ));
        }
    } else {
        fs::create_dir_all(&dest.path).map_err(|e| {
            format!(
                "Cannot create export directory {}: {e}",
                dest.path.display()
            )
        })?;
    }
    Ok(dest.path)
}

#[tauri::command(async)]
pub fn export_session_markdown(
    app: tauri::AppHandle,
    title: String,
    markdown: String,
) -> Result<PathBuf, String> {
    save_markdown(&output_directory(&app)?, &title, &markdown).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn export_session_archive(
    app: tauri::AppHandle,
    provider_id: String,
    source_path: PathBuf,
    title: String,
) -> Result<PathBuf, String> {
    let home = std::env::home_dir().ok_or("Cannot find the home directory")?;
    tauri::async_runtime::spawn_blocking(move || {
        let dir = output_directory(&app)?;
        save_export(&dir, &title, "zip", |out| {
            super::session_archive::write_archive(&home, &provider_id, &source_path, &dir, out)
        })
        .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn save_markdown(dir: &Path, title: &str, markdown: &str) -> ResultFile<PathBuf> {
    if markdown.trim().is_empty() {
        return Err("Empty transcript".into());
    }
    save_export(dir, title, "md", |out| {
        Ok(out.write_all(markdown.as_bytes())?)
    })
}

fn save_export(
    dir: &Path,
    title: &str,
    ext: &str,
    write: impl FnOnce(&mut File) -> ResultFile<()>,
) -> ResultFile<PathBuf> {
    let title: String = title
        .trim()
        .chars()
        .take(48)
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let title = title.trim_matches([' ', '.', '-']);
    let name = if title.is_empty() {
        "Antigravity".to_owned()
    } else {
        format!("Antigravity - {title}")
    };
    let mut temp = NamedTempFile::new_in(dir)
        .map_err(|e| format!("Cannot create a temporary export in {}: {e}", dir.display()))?;
    write(temp.as_file_mut())?;
    temp.as_file()
        .sync_all()
        .map_err(|e| format!("Cannot sync the temporary export in {}: {e}", dir.display()))?;
    let mut filename = format!("{name}.{ext}");
    let mut n = 0u64;
    loop {
        let path = dir.join(&filename);
        let published = match temp.persist_noclobber(&path) {
            Err(e) if e.error.kind() == io::ErrorKind::Unsupported => {
                persist_reserved(e.file, dir, &filename)
            }
            result => result,
        };
        match published {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => temp = e.file,
            Err(e) => return Err(format!("Cannot publish {}: {}", path.display(), e.error).into()),
        }
        n += 1;
        filename = format!("{name} ({n}).{ext}");
    }
}

// Reserve an exact name on filesystems such as exFAT that lack exclusive rename
fn persist_reserved(
    temp: NamedTempFile,
    dir: &Path,
    filename: &str,
) -> Result<File, tempfile::PersistError> {
    let mut reservation = match tempfile::Builder::new()
        .prefix(filename)
        .rand_bytes(0)
        .tempfile_in(dir)
    {
        Ok(file) => file.into_temp_path(),
        Err(error) => return Err(tempfile::PersistError { error, file: temp }),
    };
    let file = temp.persist(&reservation)?;
    reservation.disable_cleanup(true);
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_custom_folder_for_both_formats_and_resets_to_default() {
        let base = tempfile::tempdir().unwrap();
        let config = base.path().join("config/export-directory.json");
        assert!(saved_directory(&config).unwrap().is_none());
        let custom = tempfile::tempdir_in(base.path()).unwrap();
        set_directory(&config, Some(custom.path())).unwrap();
        assert!(set_directory(&config, Some(&base.path().join("missing"))).is_err());
        assert_eq!(custom.path().read_dir().unwrap().count(), 0);
        let remembered = saved_directory(&config).unwrap().unwrap();
        assert_eq!(remembered, custom.path());
        assert_eq!(
            save_markdown(&remembered, "chat", "# hi").unwrap().parent(),
            Some(custom.path())
        );
        assert_eq!(
            save_export(&remembered, "chat", "zip", |_| Ok(()))
                .unwrap()
                .parent(),
            Some(custom.path())
        );
        custom.close().unwrap();
        assert!(save_markdown(&remembered, "chat", "# hi").is_err());
        assert!(!remembered.exists());
        set_directory(&config, None).unwrap();
        assert!(saved_directory(&config).unwrap().is_none());
    }

    #[test]
    fn reserved_export_releases_its_name_on_failure_and_preserves_existing_files() {
        let dir = tempfile::tempdir().unwrap();
        let name = "session.zip";
        let path = dir.path().join(name);
        let missing = NamedTempFile::new_in(dir.path()).unwrap();
        fs::rename(missing.path(), dir.path().join("moved")).unwrap();
        assert!(persist_reserved(missing, dir.path(), name).is_err());
        assert!(!path.exists());

        let mut temp = NamedTempFile::new_in(dir.path()).unwrap();
        temp.write_all(b"export").unwrap();
        fs::write(&path, b"existing").unwrap();
        let collision = persist_reserved(temp, dir.path(), name).unwrap_err();
        assert_eq!(collision.error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"existing");
        persist_reserved(collision.file, dir.path(), "session (1).zip").unwrap();
        assert_eq!(
            fs::read(dir.path().join("session (1).zip")).unwrap(),
            b"export"
        );
    }

    #[test]
    fn reports_invalid_export_settings_with_the_file_path() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("export-directory.json");
        fs::create_dir(&settings).unwrap();
        let err = saved_directory(&settings).unwrap_err().to_string();
        assert!(err.contains("Expected an export settings file"), "{err}");
        assert!(err.contains("export-directory.json"), "{err}");
        fs::remove_dir(&settings).unwrap();
        fs::write(&settings, "{").unwrap();
        let err = saved_directory(&settings).unwrap_err().to_string();
        assert!(err.contains("Cannot read export settings"), "{err}");
        assert!(err.contains("export-directory.json"), "{err}");
    }

    #[test]
    fn failed_export_preserves_the_previous_backup_and_removes_partial_output() {
        let dir = tempfile::tempdir().unwrap();
        let backup = save_export(dir.path(), "chat", "zip", |out| {
            Ok(out.write_all(b"original")?)
        })
        .unwrap();
        let err = save_export(dir.path(), "chat", "zip", |out| {
            out.write_all(b"partial")?;
            Err(io::Error::other("Synthetic write failure").into())
        })
        .unwrap_err();
        assert_eq!(err.to_string(), "Synthetic write failure");
        assert_eq!(fs::read(backup).unwrap(), b"original");
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn simultaneous_exports_publish_each_transcript_under_its_own_name() {
        let dir = tempfile::tempdir().unwrap();
        let start = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            let writes: Vec<_> = (0..4)
                .map(|i| {
                    let (dir, start) = (dir.path(), &start);
                    scope.spawn(move || {
                        start.wait();
                        let text = format!("transcript {i}");
                        let path = save_markdown(dir, "same title", &text).unwrap();
                        (path, text)
                    })
                })
                .collect();
            for write in writes {
                let (path, text) = write.join().unwrap();
                assert_eq!(fs::read_to_string(path).unwrap(), text);
            }
        });
        assert_eq!(dir.path().read_dir().unwrap().count(), 4);
    }

    #[test]
    fn saves_complete_utf8_transcripts_under_unique_portable_names() {
        let dir = tempfile::tempdir().unwrap();
        let title = "../相同:标题?\\chat";
        let first = save_markdown(dir.path(), title, "# 一\n\n```rs\nfn main() {}\n```\n").unwrap();
        let second = save_markdown(dir.path(), title, "# 二\n").unwrap();
        assert_eq!(first, dir.path().join("Antigravity - 相同-标题--chat.md"));
        assert_eq!(
            second,
            dir.path().join("Antigravity - 相同-标题--chat (1).md")
        );
        assert!(fs::read_to_string(first)
            .unwrap()
            .ends_with("fn main() {}\n```\n"));
        assert_eq!(fs::read_to_string(second).unwrap(), "# 二\n");
        assert!(save_markdown(dir.path(), "empty", "").is_err());
        assert_eq!(dir.path().read_dir().unwrap().count(), 2);
    }
}
