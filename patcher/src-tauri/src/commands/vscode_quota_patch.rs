//! Manage session metrics and quota on the official VS Code extension status item

use super::Result;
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

struct ExtensionBuild {
    version: &'static str,
    anchor: &'static str,
    arguments: &'static str,
}

const BUILDS: [ExtensionBuild; 2] = [
    ExtensionBuild {
        version: "1.13.0",
        anchor: "return{csrfToken:u.csrfToken,get port(){return u.port}}",
        arguments: "a, p, u, l, $a",
    },
    ExtensionBuild {
        version: "1.14.0",
        anchor: "return{csrfToken:v.csrfToken,get port(){return v.port}}",
        arguments: "a, q, v, l, cc",
    },
];
const START: &str = "/* Anti-Power VS Code quota begin */";
const END: &str = "/* Anti-Power VS Code quota end */";
const SCRIPT: &str = include_str!("../../vscode-quota/status.js");
const LEGACY_PATCH_SHA256: [&str; 8] = [
    "81ea851b07470974e600c14e84e2f78dc09725189c4c33bcb76ca1a47edc01a5",
    "c1ed02ec4e9d353b4a63446a5da6d1c57f010a843ae99f281fc704e2d97cbe7d",
    "6bc8d49218bcdb244d78c43ca8c19b6cd331a6a65cb8bc9b836bfcb908fd3414",
    "cfaa004b474fe756027cf0c70f2c4a7aa1352f9d6711530726063c909749a8ed",
    "bb3a8038b5679d24cb51d2e33d81ee05d4577f0916d085a5ca67d333b5bdc655",
    "3ff18a8504fd1b96f905ea98143ffd1a597fb9bf019588e0b061ade3482c28df",
    "e51fdd0e354ab662438673a34290b13787ba02aa62dc499465eb59c9ecf1e16a",
    "ac6f9645d7b1c68e5f56f60f4e2923c1549f635fc3dde8a22e7aad20c096b754",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PatchStatus {
    version: String,
    supported_versions: [&'static str; BUILDS.len()],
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

fn build_for(version: &str) -> Option<&'static ExtensionBuild> {
    BUILDS.iter().find(|build| build.version == version)
}

impl ExtensionBuild {
    fn patch_text(&self) -> String {
        format!(
            "{START}\ntry {{\n{}({});\n}} catch {{}}\n{END}\n",
            SCRIPT.trim_end(),
            self.arguments
        )
    }

    fn activation_anchor(&self, source: &str, installed: Option<&Range<usize>>) -> Option<usize> {
        let mut anchors = source.match_indices(self.anchor);
        let (position, _) = anchors.next()?;
        (anchors.next().is_none() && installed.is_none_or(|range| range.end == position))
            .then_some(position)
    }
}

fn installed_patch(source: &str) -> Result<Option<Range<usize>>> {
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
    if !BUILDS.iter().any(|build| patch == build.patch_text())
        && !LEGACY_PATCH_SHA256
            .contains(&format!("{:x}", Sha256::digest(patch.as_bytes())).as_str())
    {
        return Err("The existing quota patch was modified".into());
    }
    Ok(Some(range))
}

fn rewrite(source: &str, version: &str, enabled: bool) -> Result<Option<String>> {
    let installed = installed_patch(source)?;
    let (range, replacement) = if enabled {
        let build = build_for(version).ok_or("Unsupported Antigravity extension version")?;
        let position = build
            .activation_anchor(source, installed.as_ref())
            .ok_or("This Antigravity extension build has an incompatible activation function")?;
        let range = installed.unwrap_or(position..position);
        let patch = build.patch_text();
        if source[range.clone()] == patch {
            return Ok(None);
        }
        (range, patch)
    } else if let Some(range) = installed {
        (range, String::new())
    } else {
        return Ok(None);
    };
    let mut updated = source.to_owned();
    updated.replace_range(range, &replacement);
    Ok(Some(updated))
}

pub(super) fn list(home: &Path) -> Vec<PatchStatus> {
    [false, true]
        .into_iter()
        .filter_map(|insiders| {
            let (path, version) = find_extension(home, insiders).ok()??;
            let source = fs::read_to_string(path).ok()?;
            let installed = installed_patch(&source);
            let build = build_for(&version).filter(|build| {
                installed
                    .as_ref()
                    .is_ok_and(|found| build.activation_anchor(&source, found.as_ref()).is_some())
            });
            let installed = installed.ok().flatten();
            let needs_update = build
                .zip(installed.as_ref())
                .is_some_and(|(build, range)| source[range.clone()] != build.patch_text());
            Some(PatchStatus {
                version,
                supported_versions: BUILDS.each_ref().map(|build| build.version),
                insiders,
                available: build.is_some(),
                enabled: installed.is_some(),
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
    if version != expected_version {
        return Err(
            "The installed extension changed or is unsupported; reopen the Usage Monitor page"
                .into(),
        );
    }
    let original = fs::read_to_string(&path)?;
    if let Some(next) = rewrite(&original, &version, enabled)? {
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

    const V13: &str = "1.13.0";
    const V14: &str = "1.14.0";

    #[test]
    fn enable_and_restore_exact_source() {
        for (version, server, call) in [
            (V13, "u", "})(a, p, u, l, $a);"),
            (V14, "v", "})(a, q, v, l, cc);"),
        ] {
            let anchor = format!(
                "return{{csrfToken:{server}.csrfToken,get port(){{return {server}.port}}}}"
            );
            let before = format!("function activate() {{{anchor}}}\n");
            let patched = rewrite(&before, version, true).unwrap().unwrap();
            assert!(patched.contains(&format!("{call}\n}} catch {{}}\n{END}\n{anchor}")));
            assert!(rewrite(&patched, version, true).unwrap().is_none());
            assert_eq!(rewrite(&patched, version, false).unwrap().unwrap(), before);
            assert!(rewrite(&format!("{anchor} {anchor}"), version, true).is_err());
            assert!(rewrite(&before, "1.15.0", true).is_err());
            assert_eq!(rewrite(&patched, "1.15.0", false).unwrap().unwrap(), before);
        }
        for invalid in [
            format!("{START}{END}"),
            format!("{END}\n{START}"),
            format!("{START}{START}{END}\n"),
            format!("{START}\nmodified\n{END}\n"),
        ] {
            assert!(rewrite(&invalid, V14, false).is_err(), "{invalid}");
        }
    }

    #[test]
    fn updates_and_uninstalls_the_previous_patch() {
        // Recreate the v5.7.1 single-request patch
        for build in &BUILDS {
            let current = build.patch_text();
            let mut previous = current.clone();
            let reader = previous.find("  function lastResponse").unwrap()
                ..previous.find("    const firstToken").unwrap();
            previous.replace_range(reader, "  function latestSessionMetrics(trajectory) {
    const steps = trajectory?.steps ?? [];
    const index = steps.findLastIndex(step => step.type === 'CORTEX_STEP_TYPE_PLANNER_RESPONSE' &&
      step.status === 'CORTEX_STEP_STATUS_DONE' && step.metadata?.modelUsage);
    if (index < 0) return null;
    const metadata = steps[index].metadata;
    const stepIndex = Number(metadata.sourceTrajectoryStepInfo?.stepIndex ?? index);
    const call = (metadata.generatorMetadata?.find(entry => entry.chatModel) ??
      trajectory.generatorMetadata?.findLast(entry => entry.stepIndices?.some(i => Number(i) === stepIndex)))?.chatModel;
");
            let start = previous.find("      const metrics = await").unwrap();
            let end = start + previous[start..].find("      render();").unwrap();
            previous.replace_range(start..end, "      const result = await callHub(serverUrl, 'GetCascadeTrajectory', { cascadeId: id, disableRehydration: true }, request);
      if (request.signal.aborted || status.authStatus !== auth || server.getServerUrl() !== serverUrl) return;
      sessionMetrics = latestSessionMetrics(result.trajectory);
");
            let stock = build.anchor;
            let installed = format!("{previous}{stock}");
            assert_eq!(
                rewrite(&installed, build.version, true).unwrap().unwrap(),
                format!("{current}{stock}")
            );
            assert_eq!(
                rewrite(&installed, build.version, false).unwrap().unwrap(),
                stock
            );
        }
    }

    #[test]
    fn rejects_enabling_a_recognized_patch_at_the_wrong_location() {
        let build = build_for(V14).unwrap();
        let before = format!("function activate() {{{}}}\n", build.anchor);
        let patch = build.patch_text();
        for (invalid, restored) in [
            (format!("{patch}{before}"), before),
            (
                format!("{}\n{patch}", build.anchor),
                format!("{}\n", build.anchor),
            ),
        ] {
            assert!(rewrite(&invalid, V14, true).is_err());
            assert_eq!(rewrite(&invalid, V14, false).unwrap().unwrap(), restored);
        }
    }

    #[test]
    fn only_the_selected_registered_extension_is_modified() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(vscode_extensions_dir(false));
        let location = format!("{VSCODE_EXTENSION_ID}-{V14}");
        let dir = root.join(&location);
        fs::create_dir_all(&dir).unwrap();
        let registry = serde_json::json!([{ "identifier": { "id": VSCODE_EXTENSION_ID }, "version": V14, "relativeLocation": location }]);
        let manifest = serde_json::json!({ "publisher": "Google", "name": "google-antigravity", "version": V14, "main": "./extension.js" });
        fs::write(root.join("extensions.json"), registry.to_string()).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        let source = dir.join("extension.js");
        fs::write(&source, build_for(V13).unwrap().anchor).unwrap();
        let status = serde_json::to_value(&list(home.path())[0]).unwrap();
        assert_eq!(status["available"], false);
        assert_eq!(status["supportedVersions"], serde_json::json!([V13, V14]));
        assert!(set(home.path(), false, V14, true).is_err());

        let anchor = build_for(V14).unwrap().anchor;
        fs::write(&source, anchor).unwrap();
        assert!(set(home.path(), false, V13, true).is_err());
        assert!(set(home.path(), true, V14, true).is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), anchor);
        set(home.path(), false, V14, true).unwrap();
        assert!(list(home.path())[0].enabled);
        set(home.path(), false, V14, false).unwrap();
        assert!(!list(home.path())[0].enabled);
        assert_eq!(fs::read_to_string(source).unwrap(), anchor);
    }

    #[test]
    #[ignore = "requires unpacked extension builds in VSCODE_ANTIGRAVITY_FIXTURES and Node.js"]
    fn round_trips_verified_extension_bundles() {
        let fixtures = PathBuf::from(std::env::var_os("VSCODE_ANTIGRAVITY_FIXTURES").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let copy = temp.path().join("extension.js");
        for build in &BUILDS {
            let dir = fixtures.join(format!("{VSCODE_EXTENSION_ID}-{}", build.version));
            let source = fs::read_to_string(dir.join("extension.js")).unwrap();
            let original = rewrite(&source, build.version, false).unwrap();
            let stock = original.as_deref().unwrap_or(&source);
            let patched = rewrite(stock, build.version, true).unwrap().unwrap();
            let updated = rewrite(&source, build.version, true).unwrap();
            assert_eq!(updated.as_deref().unwrap_or(&source), patched);
            fs::write(&copy, &patched).unwrap();
            assert!(std::process::Command::new("node")
                .arg("--check")
                .arg(&copy)
                .status()
                .unwrap()
                .success());
            assert!(rewrite(&patched, build.version, true).unwrap().is_none());
            assert_eq!(
                rewrite(&patched, build.version, false).unwrap().unwrap(),
                stock
            );
        }
    }
}
