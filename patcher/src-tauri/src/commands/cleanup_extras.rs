//! Clean Antigravity App window state, browser caches and Anti-Power Usage totals

use super::antigravity_clean::{store_read_lock, with_store_lock};
use super::antigravity_scan::{contains_id, live_ids, mentions_any};
use super::antigravity_store::{checked_file, checked_path, strict_roots, APP_DATA, CLI, DESKTOP};
use super::usage_ledger;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const APP_STORAGE: &str = "app_storage.json";
const APP_CACHES: [&str; 2] = ["Cache", "Code Cache"];
const LAYOUT_PREFIX: &str = "antigravity-multi-conversation-layout-v3-";
const LAYOUT_INDEX: &str = "antigravity-multi-conversation-layout-v3-index";
const PANES: [&str; 2] = ["aux-pane-session", "aux-pane-v2-session"];

/// Sessions removed from one store, including nested agent runs
pub(super) struct Cleaned {
    pub root: PathBuf,
    pub ids: BTreeSet<String>,
}

pub(super) fn clean_local(
    home: &Path,
    cleaned: &Cleaned,
    deleted_databases: &BTreeSet<PathBuf>,
) -> Vec<String> {
    let mut warnings = Vec::new();
    if cleaned.ids.is_empty() {
        return warnings;
    }
    // The App also shows Antigravity CLI conversations, so its window state covers both stores
    if let Err(error) = clean_app_storage(home, cleaned) {
        warnings.push(format!("Antigravity App window state: {error}"));
    }
    if let Err(error) = usage_ledger::fold(home, cleaned, deleted_databases) {
        warnings.push(format!("Anti-Power Usage totals: {error}"));
    }
    warnings
}

pub(super) fn clean_caches(home: &Path) -> Vec<String> {
    let mut warnings = Vec::new();
    for name in APP_CACHES {
        if let Err(error) = remove_app_cache(home, name) {
            warnings.push(format!("Antigravity App {name}: {error}"));
        }
    }
    warnings
}

fn clean_app_storage(home: &Path, cleaned: &Cleaned) -> Result<()> {
    let Some(path) = checked_file(home, &Path::new(APP_DATA).join(APP_STORAGE))? else {
        return Ok(());
    };
    // Different source stores share this JSON file
    with_store_lock(path.parent().ok_or("Missing App data directory")?, |dir| {
        let Some(path) = checked_file(dir, APP_STORAGE)? else {
            return Ok(());
        };
        let bytes = fs::read(&path)?;
        let (filtered, damaged) = filtered_app_storage(&bytes, &cleaned.ids)?;
        if filtered.is_none() && damaged.is_empty() {
            return Ok(());
        }
        let mut gone = cleaned.ids.clone();
        let mut locks = Vec::new();
        for provider in [DESKTOP, CLI] {
            for root in strict_roots(home, provider)? {
                if cleaned.root == root || checked_path(home, root.strip_prefix(home)?)?.is_none() {
                    continue;
                }
                locks.push(store_read_lock(&root)?);
                let live = live_ids(home, &root, provider, Some(&gone))?;
                gone.retain(|id| !live.contains(&id.to_ascii_lowercase()));
                if gone.is_empty() {
                    return Ok(());
                }
            }
        }
        let (filtered, damaged) = if gone == cleaned.ids {
            (filtered, damaged)
        } else {
            filtered_app_storage(&bytes, &gone)?
        };
        if let Some(filtered) = filtered {
            if checked_file(dir, APP_STORAGE)?.is_none() || fs::read(&path)? != bytes {
                return Err("Antigravity App window state changed during cleanup".into());
            }
            replace_file(&path, &filtered)?;
        }
        if !damaged.is_empty() {
            return Err(format!("Invalid session state in {}", damaged.join(", ")).into());
        }
        Ok(())
    })
}

fn filtered_app_storage(
    bytes: &[u8],
    ids: &BTreeSet<String>,
) -> Result<(Option<Vec<u8>>, Vec<&'static str>)> {
    let mut state: Map<String, Value> = serde_json::from_slice(bytes)?;
    let mut damaged = Vec::new();
    let mut changed = false;
    state.retain(|key, _| {
        let keep = !key
            .strip_prefix(LAYOUT_PREFIX)
            .is_some_and(|id| contains_id(ids, id));
        changed |= !keep;
        keep
    });
    // These values are JSON documents stored as strings
    for key in PANES.into_iter().chain([LAYOUT_INDEX]) {
        let Some(entry) = state.get_mut(key) else {
            continue;
        };
        let Value::String(text) = entry else {
            if mentions_any(entry.to_string().as_bytes(), ids) {
                damaged.push(key);
            }
            continue;
        };
        let Ok(mut value) = serde_json::from_str::<Value>(text) else {
            if mentions_any(text.as_bytes(), ids) {
                damaged.push(key);
            }
            continue;
        };
        let (removed, unknown_reference) = match &mut value {
            Value::Object(pane) => match pane.get_mut("conversationPanes") {
                Some(Value::Object(panes)) => {
                    let before = panes.len();
                    panes.retain(|id, _| !contains_id(ids, id));
                    let removed = panes.len() != before;
                    let unknown_reference = pane.iter().any(|(k, v)| {
                        k != "conversationPanes" && mentions_any(v.to_string().as_bytes(), ids)
                    });
                    (removed, unknown_reference)
                }
                _ => (false, mentions_any(value.to_string().as_bytes(), ids)),
            },
            Value::Array(list) => {
                let before = list.len();
                let unknown_reference = list.iter().any(|item| {
                    !item.is_string() && mentions_any(item.to_string().as_bytes(), ids)
                });
                list.retain(|item| !item.as_str().is_some_and(|id| contains_id(ids, id)));
                (list.len() != before, unknown_reference)
            }
            _ => (false, mentions_any(value.to_string().as_bytes(), ids)),
        };
        if unknown_reference {
            damaged.push(key);
        }
        if removed {
            *text = serde_json::to_string(&value)?;
            changed = true;
        }
    }
    if !changed {
        return Ok((None, damaged));
    }
    let mut result = serde_json::to_vec_pretty(&state)?;
    if bytes.ends_with(b"\n") {
        result.push(b'\n');
    }
    Ok((Some(result), damaged))
}

pub(super) fn replace_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("Invalid file path")?;
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Err(format!("Expected a file at {}", path.display()).into());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.as_file().set_permissions(metadata.permissions())?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

/// Parse JSON written by Node, which keeps the lone surrogates of a truncated emoji
pub(super) fn parse_node_json<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(bytes).or_else(|error| {
        let mut text = bytes.to_vec();
        if replace_lone_surrogates(&mut text) {
            serde_json::from_slice(&text)
        } else {
            Err(error)
        }
    })
}

// Overwrite each unpaired surrogate escape with the equally long \ufffd
fn replace_lone_surrogates(text: &mut [u8]) -> bool {
    let unit = |text: &[u8], at: usize| {
        let escape = text.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(escape).ok()?, 16).ok()
    };
    let mut changed = false;
    let mut at = 0;
    while at < text.len() {
        if text[at] != b'\\' {
            at += 1;
            continue;
        }
        at += match unit(text, at) {
            Some(0xD800..=0xDBFF) if matches!(unit(text, at + 6), Some(0xDC00..=0xDFFF)) => 12,
            Some(0xD800..=0xDFFF) => {
                text[at..at + 6].copy_from_slice(b"\\ufffd");
                changed = true;
                6
            }
            Some(_) => 6,
            None => 2,
        };
    }
    changed
}

// Chromium rebuilds these caches, which cannot be filtered by conversation
fn remove_app_cache(home: &Path, name: &str) -> Result<()> {
    let Some(path) = checked_path(home, &Path::new(APP_DATA).join(name))? else {
        return Ok(());
    };
    if !path.is_dir() {
        return Err(format!("Expected a folder at {}", path.display()).into());
    }
    fs::remove_dir_all(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "00000000-0000-4000-8000-00000000000a";
    const FORK: &str = "00000000-0000-4000-8000-000000000002";

    fn ids(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn parses_node_json_with_a_truncated_emoji() {
        let parse = |text: &str| parse_node_json::<Value>(text.as_bytes());
        assert_eq!(
            parse(r#"{"a":"x\ud83d…","b":"\ude00y","c":"\ud83d\ud83d\ude00"}"#).unwrap(),
            serde_json::json!({"a":"x\u{fffd}…","b":"\u{fffd}y","c":"\u{fffd}😀"})
        );
        // An escaped backslash is not the start of a surrogate escape
        assert_eq!(
            parse(r#"["\\ud83d","\ud83d\ude00","\ud83d"]"#).unwrap(),
            serde_json::json!(["\\ud83d", "😀", "\u{fffd}"])
        );
        assert!(parse(r#"{"a":"\ud83d","b":}"#).is_err());
        assert!(parse(r#"{"a":"#).is_err());
    }

    fn app_storage() -> String {
        let panes = |version: bool| {
            let mut panes = serde_json::json!({"conversationPanes": {
                TARGET: {"tabs": []},
                FORK: {"tabs": []},
            }});
            if version {
                panes["version"] = 1.into();
            }
            panes.to_string()
        };
        let layout = |id: &str| format!(r#"{{"rootNode":{{"cascadeId":"{id}"}}}}"#);
        let state = serde_json::json!({
            "sidebarWidth": "320",
            "aux-pane-session": panes(false),
            "aux-pane-v2-session": panes(true),
            LAYOUT_INDEX: serde_json::json!([TARGET, FORK]).to_string(),
            format!("{LAYOUT_PREFIX}{TARGET}"): layout(TARGET),
            format!("{LAYOUT_PREFIX}{FORK}"): layout(FORK),
        });
        serde_json::to_string_pretty(&state).unwrap() + "\n"
    }

    #[test]
    fn shared_window_layout_survives_an_index_only_copy() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app_data = home.join(APP_DATA);
        let cli = home.join(".gemini/antigravity-cli/cache");
        fs::create_dir_all(&app_data).unwrap();
        fs::create_dir_all(&cli).unwrap();
        fs::write(app_data.join(APP_STORAGE), app_storage()).unwrap();
        let metadata = cli.join("conversation_metadata.json");
        fs::write(
            &metadata,
            serde_json::json!({"conversations":{TARGET:{}}}).to_string(),
        )
        .unwrap();
        let selected = Cleaned {
            root: home.join(".gemini/antigravity"),
            ids: ids(&[TARGET]),
        };
        assert!(clean_local(home, &selected, &BTreeSet::new()).is_empty());
        assert!(fs::read_to_string(app_data.join(APP_STORAGE))
            .unwrap()
            .contains(TARGET));
        fs::remove_file(metadata).unwrap();
        assert!(clean_local(home, &selected, &BTreeSet::new()).is_empty());
        assert!(!fs::read_to_string(app_data.join(APP_STORAGE))
            .unwrap()
            .contains(TARGET));
    }

    #[test]
    fn removes_window_state_for_removed_sessions_only() {
        let original = app_storage();
        let filtered = filtered_app_storage(original.as_bytes(), &ids(&[TARGET]))
            .unwrap()
            .0
            .unwrap();
        let text = String::from_utf8(filtered).unwrap();
        assert!(!text.contains(TARGET) && text.contains(FORK) && text.ends_with("}\n"));
        let state: Map<String, Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(state["sidebarWidth"], "320");
        assert!(state.contains_key(&format!("{LAYOUT_PREFIX}{FORK}")));
        let v2: Value =
            serde_json::from_str(state["aux-pane-v2-session"].as_str().unwrap()).unwrap();
        assert_eq!(v2["version"], 1);
        assert!(v2["conversationPanes"].get(FORK).is_some());

        let other = ids(&["00000000-0000-4000-8000-000000000009"]);
        assert!(filtered_app_storage(original.as_bytes(), &other)
            .unwrap()
            .0
            .is_none());
        assert!(filtered_app_storage(b"[]", &other).is_err());
    }

    #[test]
    fn retries_damaged_window_state_after_cleaning_valid_entries() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app_data = home.join(APP_DATA);
        let cli = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&app_data).unwrap();
        fs::create_dir_all(&cli).unwrap();
        let history = format!(r#"{{"conversationId":"{FORK}","display":"#);
        fs::write(cli.join("history.jsonl"), history).unwrap();
        let target = TARGET.to_ascii_uppercase();
        let partial = format!("[\"{target}\",");
        let mut state: Value =
            serde_json::from_str(&app_storage().replace(TARGET, &target)).unwrap();
        state[LAYOUT_INDEX] = partial.clone().into();
        let path = app_data.join(APP_STORAGE);
        fs::write(&path, state.to_string()).unwrap();
        let cleaned = Cleaned {
            root: home.join(".gemini/antigravity"),
            ids: ids(&[TARGET]),
        };

        let warnings = clean_local(home, &cleaned, &BTreeSet::new());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(LAYOUT_INDEX));
        let mut state: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(state[LAYOUT_INDEX], partial);
        assert_eq!(state.to_string().matches(&target).count(), 1);

        state[LAYOUT_INDEX] = serde_json::json!([target, FORK]).to_string().into();
        fs::write(&path, state.to_string()).unwrap();
        assert!(clean_local(home, &cleaned, &BTreeSet::new()).is_empty());
        let state: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(state[LAYOUT_INDEX], serde_json::json!([FORK]).to_string());
    }

    #[test]
    fn retries_unrecognized_window_state_that_references_a_deleted_session() {
        use serde_json::json;

        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let app = home.join(APP_DATA);
        fs::create_dir_all(&app).unwrap();
        let path = app.join(APP_STORAGE);
        let pane = json!({"conversationPanes": [TARGET]}).to_string();
        let mut state = json!({
            PANES[0]: pane,
            PANES[1]: {"conversationPanes": {TARGET: {}}},
            LAYOUT_INDEX: json!([TARGET, {"id": TARGET}, FORK]).to_string(),
        });
        fs::write(&path, state.to_string()).unwrap();
        let receipt = Cleaned {
            root: home.join(".gemini/antigravity"),
            ids: ids(&[TARGET]),
        };
        let retry = || clean_local(home, &receipt, &BTreeSet::new());

        let warnings = retry();
        assert_eq!(warnings.len(), 1);
        for key in PANES.into_iter().chain([LAYOUT_INDEX]) {
            assert!(warnings[0].contains(key));
        }
        state[LAYOUT_INDEX] = json!([{"id": TARGET}, FORK]).to_string().into();
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            state
        );

        fs::write(&path, app_storage()).unwrap();
        assert!(retry().is_empty());
        let after = fs::read(&path).unwrap();
        assert!(!mentions_any(&after, &receipt.ids));
        assert!(retry().is_empty());
        assert_eq!(fs::read(path).unwrap(), after);
    }

    #[test]
    fn removes_only_the_app_cache_folders() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let app = home.join(APP_DATA);
        for name in APP_CACHES {
            fs::create_dir_all(app.join(name).join("js")).unwrap();
            fs::write(app.join(name).join("js").join("entry"), TARGET).unwrap();
        }
        fs::write(app.join("Preferences"), "{}").unwrap();
        assert!(clean_caches(home).is_empty());
        assert!(APP_CACHES.iter().all(|name| !app.join(name).exists()));
        assert!(app.join("Preferences").is_file());
        // Missing folders are not an error
        assert!(clean_caches(home).is_empty());
    }
}
