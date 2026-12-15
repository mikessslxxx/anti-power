use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub(super) const DESKTOP: &str = "antigravity";
pub(super) const CLI: &str = "agy";
pub(super) const T3: &str = "t3code";
const T3_STORE: &str = "antigravity-acp";
pub(super) const MAGPIE: &str = "magpie";
pub(super) const TOKEN_MONITOR_CACHE: &str = ".token-monitor/rpc-cache/v1";
pub(super) const INDEX_DB: &str = "conversation_summaries.db";
pub(super) const METADATA: &str = "cache/conversation_metadata.json";

pub(super) fn is_t3_store(root: &Path) -> bool {
    root.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(T3_STORE))
}

// Synthetic homes must never inherit paths to the user's real bridge stores
pub(super) fn store_override(name: &str) -> Option<std::ffi::OsString> {
    if cfg!(test) {
        return None;
    }
    std::env::var_os(name)
}

// Electron data folder of the Antigravity App, relative to the home directory
#[cfg(target_os = "macos")]
pub(super) const APP_DATA: &str = "Library/Application Support/Antigravity";
#[cfg(windows)]
pub(super) const APP_DATA: &str = "AppData/Roaming/Antigravity";
#[cfg(not(any(target_os = "macos", windows)))]
pub(super) const APP_DATA: &str = ".config/Antigravity";

pub(super) fn roots(home: &Path, provider_id: &str) -> io::Result<Vec<PathBuf>> {
    listing_roots(home, provider_id, &mut Vec::new())
}

pub(super) fn listing_roots(
    home: &Path,
    provider_id: &str,
    warnings: &mut Vec<String>,
) -> io::Result<Vec<PathBuf>> {
    store_roots(home, provider_id, ProfileScan::Listing, warnings)
}

pub(super) fn strict_roots(home: &Path, provider_id: &str) -> io::Result<Vec<PathBuf>> {
    store_roots(home, provider_id, ProfileScan::RequireAll, &mut Vec::new())
}

// Linked profiles are outside ledger discovery, but inaccessible directories need a retry
pub(super) fn ledger_roots(home: &Path) -> io::Result<Vec<PathBuf>> {
    let mut stores = roots(home, DESKTOP)?;
    stores.extend(store_roots(
        home,
        CLI,
        ProfileScan::FindLedgers,
        &mut Vec::new(),
    )?);
    Ok(stores)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileScan {
    Listing,
    FindLedgers,
    RequireAll,
}

fn store_roots(
    home: &Path,
    provider_id: &str,
    scan: ProfileScan,
    warnings: &mut Vec<String>,
) -> io::Result<Vec<PathBuf>> {
    let gemini = home.join(".gemini");
    let mut roots = Vec::new();
    match provider_id {
        DESKTOP => return Ok(vec![session_store_path(gemini.join("antigravity"))?]),
        MAGPIE => {
            let notices = (scan == ProfileScan::Listing).then_some(warnings);
            return super::magpie_probes::roots(home, notices)
                .map_err(|error| io::Error::other(error.to_string()))?
                .into_iter()
                .map(session_store_path)
                .collect();
        }
        CLI => roots.push(session_store_path(gemini.join("antigravity-cli"))?),
        T3 => {}
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Unknown Antigravity session source",
            ))
        }
    }
    let (relative, child) = if provider_id == T3 {
        let base = store_override("T3CODE_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".t3"));
        let base = base
            .strip_prefix(home)
            .map_err(|_| io::Error::other("T3CODE_HOME is outside the home directory"))?;
        (base.join("userdata/providers/antigravity"), T3_STORE)
    } else {
        (PathBuf::from(".cc-switch/agy"), "antigravity-cli")
    };
    let first_profile = roots.len();
    let entries = match resolve_path(home, &relative, true)
        .and_then(|path| path.map(fs::read_dir).transpose())
    {
        Ok(Some(entries)) => entries,
        Ok(None) => return Ok(roots),
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || (scan == ProfileScan::FindLedgers
                    && error.kind() == io::ErrorKind::InvalidData) =>
        {
            return Ok(roots);
        }
        Err(error) if scan == ProfileScan::Listing => {
            warnings.push(format!("{}: {error}", home.join(&relative).display()));
            return Ok(roots);
        }
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if scan == ProfileScan::Listing => {
                warnings.push(format!("{}: {error}", home.join(&relative).display()));
                continue;
            }
            Err(error) => return Err(error),
        };
        match profile_store(entry, child, scan) {
            Ok(Some(path)) => roots.push(path),
            Ok(None) => {}
            Err(error) if scan == ProfileScan::Listing => warnings.push(error.to_string()),
            Err(error) => return Err(error),
        }
    }
    roots[first_profile..].sort();
    Ok(roots)
}

fn profile_store(
    entry: fs::DirEntry,
    child: &str,
    scan: ProfileScan,
) -> io::Result<Option<PathBuf>> {
    let kind = entry.file_type().map_err(|error| {
        io::Error::new(error.kind(), format!("{}: {error}", entry.path().display()))
    })?;
    if scan == ProfileScan::RequireAll && kind.is_symlink() {
        return Err(io::Error::other(format!(
            "Cannot inspect linked profile: {}",
            entry.path().display()
        )));
    }
    if !kind.is_dir() {
        return Ok(None);
    }
    let root = entry.path().join(child);
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => session_store_path(root).map(Some),
        Ok(meta) if meta.is_symlink() && scan != ProfileScan::RequireAll => Ok(None),
        Ok(_) if scan == ProfileScan::FindLedgers => Ok(None),
        Ok(_) => Err(io::Error::other(format!(
            "Invalid profile store: {}",
            root.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("{}: {error}", root.display()),
        )),
    }
}

// The viewer returns this path over JSON to select data for deletion
fn session_store_path(root: PathBuf) -> io::Result<PathBuf> {
    if root.to_str().is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "Session store path cannot be represented as Unicode: {}",
                root.display()
            ),
        ));
    }
    Ok(root)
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

pub(super) fn conversation_path(root: &Path, id: &str) -> PathBuf {
    root.join("conversations").join(format!("{id}.db"))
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
        .find(|root| conversation_path(root, id) == source_path)
        .ok_or("Unexpected Antigravity conversation path")?;
    Ok((root, id.to_owned()))
}

pub(super) fn checked_file(
    root: &Path,
    relative: &(impl AsRef<Path> + ?Sized),
) -> io::Result<Option<PathBuf>> {
    let path = checked_path(root, relative.as_ref())?;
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
    let mut components = relative.components().peekable();
    if components.peek().is_none()
        || !components
            .clone()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid store path",
        ));
    }
    let mut path = root.to_path_buf();
    while let Some(part) = components.next() {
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
    }
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_the_entire_relative_path_before_accepting_a_missing_entry() {
        let root = tempfile::tempdir().unwrap();
        for relative in ["", "missing/../other", "../missing"] {
            let error = checked_path(root.path(), Path::new(relative)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        assert!(checked_path(root.path(), Path::new("missing/other"))
            .unwrap()
            .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn does_not_address_a_different_store_through_a_lossy_profile_name() {
        use std::os::unix::ffi::OsStringExt;
        let invalid = PathBuf::from(std::ffi::OsString::from_vec(
            b"profiles/\xff/antigravity-cli".to_vec(),
        ));
        let other = PathBuf::from(invalid.to_string_lossy().as_ref());
        assert_ne!(invalid, other);
        assert!(session_store_path(invalid).is_err());
        assert_eq!(session_store_path(other.clone()).unwrap(), other);
    }

    #[test]
    fn lists_usable_cli_stores_when_a_profile_is_invalid() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let main = home.join(".gemini/antigravity-cli");
        let profiles = home.join(".cc-switch/agy");
        let good = profiles.join("good/antigravity-cli");
        let broken = profiles.join("broken/antigravity-cli");
        fs::create_dir_all(&good).unwrap();
        fs::create_dir_all(broken.parent().unwrap()).unwrap();
        fs::write(&broken, b"not a store").unwrap();
        let mut warnings = Vec::new();
        assert_eq!(
            listing_roots(home, CLI, &mut warnings).unwrap(),
            [main.clone(), good]
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(broken.to_str().unwrap()));
        assert!(strict_roots(home, CLI).is_err());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let permissions = fs::metadata(&profiles).unwrap().permissions();
            fs::set_permissions(&profiles, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::read_dir(&profiles).is_err() {
                warnings.clear();
                assert_eq!(
                    listing_roots(home, CLI, &mut warnings).unwrap(),
                    std::slice::from_ref(&main)
                );
                assert!(!warnings.is_empty());
                let id = "aaaaaaaa-0000-4000-8000-000000000001";
                let source = main.join("conversations").join(format!("{id}.db"));
                assert_eq!(locate(home, CLI, &source).unwrap().0, main);
                assert!(strict_roots(home, CLI).is_err());
            }
            fs::set_permissions(profiles, permissions).unwrap();
        }
    }
}
