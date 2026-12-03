//! Manage session metrics and quota on the official VS Code extension status item

use super::{
    antigravity_store::{checked_file, checked_path},
    cleanup_extras::replace_file,
    client_versions::{vscode_extensions_dir, VSCODE_EXTENSION_ID},
    plugin_install::lock_file,
};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    ops::Range,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const VERSION: &str = "1.13.0";
const ANCHOR: &str = "return{csrfToken:u.csrfToken,get port(){return u.port}}";
const START: &str = "/* Anti-Power VS Code quota begin */";
const END: &str = "/* Anti-Power VS Code quota end */";
const SCRIPT: &str = include_str!("../../vscode-quota/status.js");
const LEGACY_PATCH_SHA256: [&str; 6] = [
    "81ea851b07470974e600c14e84e2f78dc09725189c4c33bcb76ca1a47edc01a5",
    "c1ed02ec4e9d353b4a63446a5da6d1c57f010a843ae99f281fc704e2d97cbe7d",
    "6bc8d49218bcdb244d78c43ca8c19b6cd331a6a65cb8bc9b836bfcb908fd3414",
    "cfaa004b474fe756027cf0c70f2c4a7aa1352f9d6711530726063c909749a8ed",
    "bb3a8038b5679d24cb51d2e33d81ee05d4577f0916d085a5ca67d333b5bdc655",
    "3ff18a8504fd1b96f905ea98143ffd1a597fb9bf019588e0b061ade3482c28df",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PatchStatus {
    version: String,
    supported_version: &'static str,
    insiders: bool,
    available: bool,
    enabled: bool,
    needs_update: bool,
}

fn find_extension(home: &Path, insiders: bool) -> Result<Option<(PathBuf, String)>> {
    let directory = vscode_extensions_dir(insiders);
    let Some(registry) = checked_file(home, &directory.join("extensions.json"))? else {
        return Ok(None);
    };
    let entries: Vec<Value> = serde_json::from_slice(&fs::read(registry)?)?;
    let mut matching = entries.iter().filter(|entry| {
        entry["identifier"]["id"]
            .as_str()
            .is_some_and(|id| id.eq_ignore_ascii_case(VSCODE_EXTENSION_ID))
    });
    let Some(entry) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Err("Multiple Antigravity extension entries".into());
    }
    let version = entry["version"]
        .as_str()
        .ok_or("Missing Antigravity extension version")?;
    let version = semver::Version::parse(version)?.to_string();
    let location = entry["relativeLocation"]
        .as_str()
        .ok_or("Missing Antigravity extension location")?;
    let expected = format!("{VSCODE_EXTENSION_ID}-{version}");
    if !location.eq_ignore_ascii_case(&expected) {
        return Err("Unexpected Antigravity extension location".into());
    }
    let relative = directory.join(location);
    let manifest =
        checked_file(home, &relative.join("package.json"))?.ok_or("Missing extension manifest")?;
    let manifest: Value = serde_json::from_slice(&fs::read(manifest)?)?;
    if !manifest["publisher"]
        .as_str()
        .is_some_and(|owner| owner.eq_ignore_ascii_case("google"))
        || manifest["name"] != "google-antigravity"
        || manifest["version"] != version
        || manifest["main"] != "./extension.js"
    {
        return Err("Unexpected Antigravity extension manifest".into());
    }
    let source = checked_file(home, &relative.join("extension.js"))?
        .ok_or("Missing extension entry point")?;
    Ok(Some((source, version)))
}

fn patch_text() -> String {
    format!("{START}\ntry {{\n{SCRIPT}}} catch {{}}\n{END}\n")
}

fn installed_patch(source: &str, current: &str) -> Result<Option<(Range<usize>, bool)>> {
    let mut starts = source.match_indices(START);
    let mut ends = source.match_indices(END);
    let (start, end) = match (starts.next(), ends.next()) {
        (None, None) => return Ok(None),
        (Some((start, _)), Some((end, _))) if starts.next().is_none() && ends.next().is_none() => {
            (start, end)
        }
        _ => return Err("Invalid quota patch markers".into()),
    };
    let newline = end + END.len();
    if end < start || source.as_bytes().get(newline) != Some(&b'\n') {
        return Err("The existing quota patch was modified".into());
    }
    let range = start..newline + 1;
    let patch = &source[range.clone()];
    let needs_update = patch != current;
    if needs_update
        && !LEGACY_PATCH_SHA256
            .contains(&format!("{:x}", Sha256::digest(patch.as_bytes())).as_str())
    {
        return Err("The existing quota patch was modified".into());
    }
    Ok(Some((range, needs_update)))
}

fn activation_anchor(source: &str, installed: Option<&(Range<usize>, bool)>) -> Option<usize> {
    let mut anchors = source.match_indices(ANCHOR);
    anchors
        .next()
        .filter(|(pos, _)| {
            anchors.next().is_none() && installed.is_none_or(|(range, _)| range.end == *pos)
        })
        .map(|(pos, _)| pos)
}

fn rewrite(source: &str, enabled: bool) -> Result<Option<String>> {
    let patch = patch_text();
    let installed = installed_patch(source, &patch)?;
    let range = if enabled {
        let position = activation_anchor(source, installed.as_ref())
            .ok_or("This Antigravity extension build has an incompatible activation function")?;
        match installed {
            Some((_, false)) => return Ok(None),
            Some((range, true)) => range,
            None => position..position,
        }
    } else if let Some((range, _)) = installed {
        range
    } else {
        return Ok(None);
    };
    let mut updated = source.to_owned();
    updated.replace_range(range, if enabled { &patch } else { "" });
    Ok(Some(updated))
}

pub(super) fn list(home: &Path) -> Vec<PatchStatus> {
    [false, true]
        .into_iter()
        .filter_map(|insiders| {
            let (path, version) = find_extension(home, insiders).ok()??;
            let source = fs::read_to_string(path).ok()?;
            let installed = installed_patch(&source, &patch_text());
            let available = version == VERSION
                && installed
                    .as_ref()
                    .is_ok_and(|found| activation_anchor(&source, found.as_ref()).is_some());
            let enabled = matches!(&installed, Ok(Some(_)));
            let needs_update = available && matches!(&installed, Ok(Some((_, true))));
            Some(PatchStatus {
                version,
                supported_version: VERSION,
                insiders,
                available,
                enabled,
                needs_update,
            })
        })
        .collect()
}

pub(super) fn set(
    home: &Path,
    insiders: bool,
    expected_version: &str,
    enabled: bool,
) -> Result<()> {
    let directory = vscode_extensions_dir(insiders);
    if checked_path(home, directory)?.is_none() {
        return Err("VS Code extensions directory is missing".into());
    }
    let _lock = lock_file(home, &directory.join(".anti-power-quota.lock"))?;
    let (path, version) =
        find_extension(home, insiders)?.ok_or("Install Google Antigravity in VS Code first")?;
    if version != expected_version || (enabled && version != VERSION) {
        return Err(
            "The installed extension changed or is unsupported; reopen the Usage Monitor page"
                .into(),
        );
    }
    let original = fs::read_to_string(&path)?;
    if let Some(next) = rewrite(&original, enabled)? {
        if find_extension(home, insiders)? != Some((path.clone(), version))
            || fs::read_to_string(&path)? != original
        {
            return Err("The extension changed while preparing the patch".into());
        }
        replace_file(&path, next.as_bytes())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enable_and_restore_exact_source() {
        let before = format!("function activate(a, p, u) {{{ANCHOR}}}\n");
        let patched = rewrite(&before, true).unwrap().unwrap();
        assert!(rewrite(&patched, true).unwrap().is_none());
        assert_eq!(rewrite(&patched, false).unwrap().unwrap(), before);
        assert!(rewrite(&format!("{ANCHOR} {ANCHOR}"), true).is_err());
        for invalid in [
            format!("{START}{END}"),
            format!("{END}\n{START}"),
            format!("{START}{START}{END}\n"),
        ] {
            assert!(rewrite(&invalid, false).is_err(), "{invalid}");
        }
    }

    #[test]
    fn updates_and_uninstalls_the_previous_patch() {
        let (prefix, rest) = SCRIPT.split_once("        routeId = '';\n").unwrap();
        let (_, suffix) = rest.split_once("        routeId = id;\n").unwrap();
        let previous_route = "        routeId = '';
        render();
        if (!id || view !== routeView) {
          detachRouteView();
          if (id) {
            const subscription = { dispose() {
              if (routeSubscription !== subscription) return;
              routeView = undefined;
              routeSubscription = undefined;
              routeId = '';
              clearSessionMetrics();
              try { render(); } catch {}
            } };
            view.subscriptions.push(subscription);
            routeSubscription = subscription;
            routeView = view;
          }
        }
        routeId = id;
";
        let previous =
            format!("{START}\ntry {{\n{prefix}{previous_route}{suffix}}} catch {{}}\n{END}\n");
        assert_eq!(
            format!("{:x}", Sha256::digest(previous.as_bytes())),
            "3ff18a8504fd1b96f905ea98143ffd1a597fb9bf019588e0b061ade3482c28df"
        );

        let stock = format!("function activate(a, p, u) {{{ANCHOR}}}\n");
        let old_install = stock.replace(ANCHOR, &format!("{previous}{ANCHOR}"));
        assert_eq!(
            rewrite(&old_install, true).unwrap(),
            rewrite(&stock, true).unwrap()
        );
        assert_eq!(rewrite(&old_install, false).unwrap().unwrap(), stock);
    }

    #[test]
    fn rejects_enabling_a_recognized_patch_at_the_wrong_location() {
        let before = format!("function activate() {{{ANCHOR}}}\n");
        let patch = patch_text();
        for (invalid, restored) in [
            (format!("{patch}{before}"), before),
            (format!("{ANCHOR}\n{patch}"), format!("{ANCHOR}\n")),
        ] {
            assert!(rewrite(&invalid, true).is_err());
            assert_eq!(rewrite(&invalid, false).unwrap().unwrap(), restored);
        }
    }

    #[test]
    fn only_the_selected_registered_extension_is_modified() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(vscode_extensions_dir(false));
        let location = format!("{VSCODE_EXTENSION_ID}-{VERSION}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let registry = serde_json::json!([{ "identifier": { "id": VSCODE_EXTENSION_ID }, "version": VERSION, "relativeLocation": location }]);
        let manifest = serde_json::json!({ "publisher": "Google", "name": "google-antigravity", "version": VERSION, "main": "./extension.js" });
        fs::write(root.join("extensions.json"), registry.to_string()).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        let source = dir.join("extension.js");
        fs::write(&source, "incompatible build").unwrap();
        let status = serde_json::to_value(&list(home.path())[0]).unwrap();
        assert_eq!(status["available"], false);
        assert_eq!(status["supportedVersion"], VERSION);

        fs::write(&source, ANCHOR).unwrap();
        assert!(set(home.path(), false, "1.14.0", true).is_err());
        assert!(set(home.path(), true, VERSION, true).is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), ANCHOR);
        set(home.path(), false, VERSION, true).unwrap();
        assert!(list(home.path())[0].enabled);
        set(home.path(), false, VERSION, false).unwrap();
        assert!(!list(home.path())[0].enabled);
        assert_eq!(fs::read_to_string(source).unwrap(), ANCHOR);
    }
}
