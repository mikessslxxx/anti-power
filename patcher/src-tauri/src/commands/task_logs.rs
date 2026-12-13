//! Sample task log metadata without opening logs or running store recovery

use super::antigravity_store::{checked_path, listing_roots, valid_id, CLI, DESKTOP};
use super::sessions::session_worker;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

const LARGE: u64 = 5 * 1024 * 1024;

#[derive(Default)]
struct Snapshot {
    files: BTreeMap<String, (u64, SystemTime)>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
struct LargeLog {
    path: String,
    bytes: u64,
    changed: bool,
}

#[derive(Serialize)]
pub struct LogReport {
    count: usize,
    largest: u64,
    large: Vec<LargeLog>,
    warnings: Vec<String>,
}

fn scan_session(home: &Path, session: &Path, snapshot: &mut Snapshot) -> io::Result<()> {
    let Some(tasks) = checked_path(session, Path::new(".system_generated/tasks"))? else {
        return Ok(());
    };
    for entry in fs::read_dir(tasks)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with("task-") || !name.ends_with(".log") {
            continue;
        }
        let meta = entry.metadata()?;
        if meta.is_file() {
            let path = entry.path();
            let relative = path.strip_prefix(home).map_err(io::Error::other)?;
            snapshot.files.insert(
                relative.display().to_string(),
                (meta.len(), meta.modified()?),
            );
        }
    }
    Ok(())
}

fn scan_root(home: &Path, root: &Path, snapshot: &mut Snapshot) -> io::Result<()> {
    let relative = root
        .strip_prefix(home)
        .map_err(io::Error::other)?
        .join("brain");
    let Some(brain) = checked_path(home, &relative)? else {
        return Ok(());
    };
    for entry in fs::read_dir(brain)? {
        let entry = entry?;
        if !valid_id(&entry.file_name().to_string_lossy()) || !entry.file_type()?.is_dir() {
            continue;
        }
        if let Err(error) = scan_session(home, &entry.path(), snapshot) {
            snapshot
                .warnings
                .push(format!("{}: {error}", entry.path().display()));
        }
    }
    Ok(())
}

fn snapshot(home: &Path) -> Snapshot {
    let mut result = Snapshot::default();
    for provider in [DESKTOP, CLI] {
        let roots = match listing_roots(home, provider, &mut result.warnings) {
            Ok(roots) => roots,
            Err(error) => {
                result.warnings.push(error.to_string());
                continue;
            }
        };
        for root in roots {
            if let Err(error) = scan_root(home, &root, &mut result) {
                result.warnings.push(format!("{}: {error}", root.display()));
            }
        }
    }
    result
}

fn report(before: Snapshot, after: Snapshot) -> LogReport {
    let count = after.files.len();
    let mut largest = 0;
    let mut large = Vec::new();
    for (path, stamp) in after.files {
        // A rewrite may briefly truncate the log
        let previous = before.files.get(&path);
        let bytes = stamp.0.max(previous.map_or(0, |v| v.0));
        largest = largest.max(bytes);
        if bytes >= LARGE {
            large.push(LargeLog {
                path,
                bytes,
                changed: previous != Some(&stamp),
            });
        }
    }
    large.sort_by_key(|log| Reverse((log.changed, log.bytes)));
    let mut warnings = before.warnings;
    warnings.extend(after.warnings);
    warnings.sort();
    warnings.dedup();
    LogReport {
        count,
        largest,
        large,
        warnings,
    }
}

#[tauri::command]
pub async fn scan_task_logs() -> Result<LogReport, String> {
    let before = session_worker(|home| Ok(snapshot(home))).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    session_worker(move |home| Ok(report(before, snapshot(home)))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks(home: &Path, store: &str) -> std::path::PathBuf {
        let dir = home
            .join(store)
            .join("brain/00000000-1111-2222-3333-444444444444/.system_generated/tasks");
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn log(dir: &Path, name: &str, bytes: u64) -> fs::File {
        let file = fs::File::create(dir.join(name)).unwrap();
        file.set_len(bytes).unwrap();
        file
    }

    #[test]
    fn detects_same_size_rewrites_across_stores() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let dir = tasks(home, ".gemini/antigravity");
        let file = log(&dir, "task-1.log", LARGE);
        let cli = tasks(home, ".gemini/antigravity-cli");
        let work = tasks(home, ".cc-switch/agy/work/antigravity-cli");
        log(&cli, "task-1.log", LARGE + 1);
        log(&work, "task-1.log", LARGE + 2);
        fs::write(dir.join("other.log"), "ignored").unwrap();
        fs::write(dir.join("task-2.log.bak"), "ignored").unwrap();

        let before = snapshot(home);
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1))
            .unwrap();
        fs::write(dir.join("task-2.log"), "small").unwrap();
        let report = report(before, snapshot(home));
        assert_eq!(report.count, 4);
        assert_eq!(report.largest, LARGE + 2);
        assert_eq!(report.large.len(), 3);
        assert!(report.large[0].changed);
        assert_eq!(report.large[0].bytes, LARGE);
        assert!(!report.large[1].changed);
        assert!(report.large[1].path.contains("work"));
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn flags_new_and_temporarily_truncated_logs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tasks(tmp.path(), ".gemini/antigravity");
        let file = log(&dir, "task-1.log", LARGE * 2);
        let before = snapshot(tmp.path());
        file.set_len(0).unwrap();
        log(&dir, "task-2.log", LARGE);
        let result = report(before, snapshot(tmp.path()));
        assert_eq!(result.largest, LARGE * 2);
        assert_eq!(result.large.len(), 2);
        assert!(result.large.iter().all(|log| log.changed));
    }

    #[cfg(unix)]
    #[test]
    fn never_follows_links_to_logs_or_parent_directories() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let outside = tempfile::tempdir().unwrap();
        let dir = tasks(home, ".gemini/antigravity");
        let real = tasks(outside.path(), "elsewhere");
        fs::write(real.join("task-1.log"), "private").unwrap();
        symlink(real.join("task-1.log"), dir.join("task-1.log")).unwrap();
        symlink(
            outside.path().join("elsewhere"),
            home.join(".gemini/antigravity-cli"),
        )
        .unwrap();
        let result = snapshot(home);
        assert!(result.files.is_empty());
        assert!(!result.warnings.is_empty());
        fs::remove_file(dir.join("task-1.log")).unwrap();
        fs::remove_dir(&dir).unwrap();
        symlink(&real, &dir).unwrap();
        assert!(snapshot(home).files.is_empty());
    }
}
