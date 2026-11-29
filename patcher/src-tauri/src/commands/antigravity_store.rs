use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub(super) const DESKTOP: &str = "antigravity";
pub(super) const CLI: &str = "agy";
pub(super) const INDEX_DB: &str = "conversation_summaries.db";
pub(super) const METADATA: &str = "cache/conversation_metadata.json";

// Electron data folder of the Antigravity App, relative to the home directory
#[cfg(target_os = "macos")]
pub(super) const APP_DATA: &str = "Library/Application Support/Antigravity";
#[cfg(windows)]
pub(super) const APP_DATA: &str = "AppData/Roaming/Antigravity";
#[cfg(not(any(target_os = "macos", windows)))]
pub(super) const APP_DATA: &str = ".config/Antigravity";

pub(super) fn roots(home: &Path, provider_id: &str) -> io::Result<Vec<PathBuf>> {
    store_roots(home, provider_id, ProfileScan::Listing)
}

pub(super) fn strict_roots(home: &Path, provider_id: &str) -> io::Result<Vec<PathBuf>> {
    store_roots(home, provider_id, ProfileScan::RequireAll)
}

// Linked profiles are outside ledger discovery, but inaccessible directories need a retry
pub(super) fn ledger_roots(home: &Path) -> io::Result<Vec<PathBuf>> {
    let mut stores = roots(home, DESKTOP)?;
    stores.extend(store_roots(home, CLI, ProfileScan::FindLedgers)?);
    Ok(stores)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileScan {
    Listing,
    FindLedgers,
    RequireAll,
}

fn store_roots(home: &Path, provider_id: &str, scan: ProfileScan) -> io::Result<Vec<PathBuf>> {
    let strict = scan == ProfileScan::RequireAll;
    let gemini = home.join(".gemini");
    match provider_id {
        DESKTOP => Ok(vec![gemini.join("antigravity")]),
        CLI => {
            let mut roots = vec![gemini.join("antigravity-cli")];
            let profiles = match resolve_path(home, Path::new(".cc-switch/agy"), true) {
                Ok(Some(path)) => path,
                Ok(None) => return Ok(roots),
                Err(error) if !strict && error.kind() == io::ErrorKind::InvalidData => {
                    return Ok(roots);
                }
                Err(error) => return Err(error),
            };
            let entries = match fs::read_dir(profiles) {
                Ok(entries) => entries,
                // CC Switch profiles are optional, so a missing directory is not an error
                Err(error)
                    if error.kind() == io::ErrorKind::NotFound
                        || (!strict && error.kind() == io::ErrorKind::NotADirectory) =>
                {
                    return Ok(roots);
                }
                Err(error) => return Err(error),
            };
            for entry in entries {
                let entry = entry?;
                let kind = entry.file_type()?;
                if strict && kind.is_symlink() {
                    return Err(io::Error::other(format!(
                        "Cannot inspect linked profile: {}",
                        entry.path().display()
                    )));
                }
                if !kind.is_dir() {
                    continue;
                }
                let root = entry.path().join("antigravity-cli");
                match fs::symlink_metadata(&root) {
                    Ok(meta) if meta.is_dir() => roots.push(root),
                    Ok(_) if !strict => {}
                    Ok(_) => {
                        return Err(io::Error::other(format!(
                            "Invalid profile store: {}",
                            root.display()
                        )));
                    }
                    Err(error)
                        if scan == ProfileScan::Listing
                            || error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            roots[1..].sort();
            Ok(roots)
        }
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unknown Antigravity session source",
        )),
    }
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub(super) fn locate(
    home: &Path,
    provider_id: &str,
    source_path: &Path,
) -> Result<(PathBuf, String), String> {
    let id = source_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|id| valid_id(id))
        .ok_or("Invalid Antigravity conversation ID")?;
    let root = roots(home, provider_id)
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|root| root.join("conversations").join(format!("{id}.db")) == source_path)
        .ok_or("Unexpected Antigravity conversation path")?;
    Ok((root, id.to_owned()))
}

pub(super) fn checked_file(root: &Path, name: &str) -> io::Result<Option<PathBuf>> {
    let path = checked_path(root, Path::new(name))?;
    if let Some(file) = &path {
        if !fs::symlink_metadata(file)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Expected a file at {}", file.display()),
            ));
        }
    }
    Ok(path)
}

/// Resolve a known store path without traversing symlinks
pub(super) fn checked_path(root: &Path, relative: &Path) -> io::Result<Option<PathBuf>> {
    resolve_path(root, relative, false)
}

fn resolve_path(
    root: &Path,
    relative: &Path,
    require_directory: bool,
) -> io::Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(Component::Normal(part)) = components.next() {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(metadata)
                if !metadata.file_type().is_symlink()
                    && (metadata.is_dir()
                        || (!require_directory && components.peek().is_none())) => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Unexpected file at {}", path.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
        if components.peek().is_none() {
            return Ok(Some(path));
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "Invalid store path",
    ))
}
