use super::antigravity_clean::{
    index_name, indexed_entries, indexed_ids, read_store, HISTORY, RECENTS, STAGE_PREFIX,
};
use super::antigravity_store::{
    checked_file, checked_path, conversation_path, locate, valid_id, DESKTOP, INDEX_DB, MAGPIE,
    METADATA, T3, TOKEN_MONITOR_CACHE,
};
use super::sessions::{SessionMessage, SessionMeta, SessionOrigin};
use super::subagents::AgentMetadata;
use super::Result as ScanResult;
use rusqlite::{types::ValueRef, Connection, OpenFlags, Row};
use serde::de::{Deserializer, IgnoredAny, MapAccess, Visitor};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TRANSCRIPT: &str = ".system_generated/logs/transcript_full.jsonl";
const PREVIEW_BYTES: u64 = 128 * 1024;
const T3_TEXT_PROMPT: &str = concat!(
    "Use only the input below. Do not use tools, read or write files, run commands, or ask questions.\n",
    "Return only the requested JSON object."
);

#[derive(Default)]
struct Candidate {
    agent: AgentMetadata,
    title: Option<String>,
    summary: Option<String>,
    project_dir: Option<String>,
    indexed_at: Option<u64>,
    file_at: Option<SystemTime>,
    has_content_file: bool,
    step_count: Option<i64>,
    probe_workspace: bool,
}

#[derive(Default)]
struct Candidates {
    rows: BTreeMap<String, Candidate>,
    // None marks ambiguous casings of the same UUID in a case-sensitive store
    spellings: HashMap<String, Option<String>>,
}

fn record_spelling(spellings: &mut HashMap<String, Option<String>>, id: &str) {
    spellings
        .entry(id.to_ascii_lowercase())
        .and_modify(|known| {
            if known.as_deref() != Some(id) {
                *known = None;
            }
        })
        .or_insert_with(|| Some(id.to_owned()));
}

impl Candidates {
    fn record_file(&mut self, id: &str, modified: SystemTime) -> &mut Candidate {
        record_spelling(&mut self.spellings, id);
        let row = self.rows.entry(id.to_owned()).or_default();
        row.file_at = row.file_at.max(Some(modified));
        row
    }

    fn indexed(&mut self, id: &str) -> &mut Candidate {
        let spelling = self
            .spellings
            .entry(id.to_ascii_lowercase())
            .or_insert_with(|| Some(id.to_owned()));
        self.rows
            .entry(spelling.as_deref().unwrap_or(id).to_owned())
            .or_default()
    }
}

#[cfg(test)]
pub(super) fn scan(home: &Path, provider_id: &str) -> Result<Vec<SessionMeta>, String> {
    let roots =
        super::antigravity_store::roots(home, provider_id).map_err(|error| error.to_string())?;
    Ok(scan_roots(home, provider_id, roots, &mut Vec::new()))
}

pub(super) fn scan_roots(
    home: &Path,
    provider_id: &str,
    roots: Vec<PathBuf>,
    warnings: &mut Vec<String>,
) -> Vec<SessionMeta> {
    let mut sessions = Vec::new();
    for root in roots {
        if checked_source(home, &root, provider_id).is_err() {
            continue;
        }
        match read_store(&root, || Ok(scan_root(&root, provider_id))) {
            Ok((rows, notices)) => {
                sessions.extend(rows);
                warnings.extend(notices);
            }
            Err(error) => warnings.push(format!("{}: {error}", root.display())),
        }
    }
    sessions
}

fn scan_root(root: &Path, provider_id: &str) -> (Vec<SessionMeta>, Vec<String>) {
    let mut sessions = Vec::new();
    let mut warnings = Vec::new();
    let mut candidates = Candidates::default();
    collect_files(root, &mut candidates, &mut warnings);
    let mut empty_ids = BTreeSet::new();
    read_source(root, INDEX_DB, &mut warnings, |path| {
        let db = open_db(path)?;
        read_index(&db, &mut candidates)?;
        // A missing transcript alone says nothing about the original session data
        if candidates
            .rows
            .values()
            .any(|row| row.step_count == Some(0) && row.title.is_none() && row.summary.is_none())
        {
            empty_ids =
                super::empty_sessions::verified_ids(root, &db, |_, _| true).unwrap_or_default();
        }
        Ok(())
    });
    let errors = read_fallbacks(root, provider_id, &mut candidates);
    if !errors.is_empty() {
        empty_ids.clear();
        warnings.extend(errors);
    }
    for (id, mut candidate) in candidates.rows {
        if candidate.title.is_none() && candidate.has_content_file {
            if let Ok(preview) = transcript_messages(root, &id, PREVIEW_BYTES) {
                if let Some(message) = preview.iter().find(|message| message.role == "user") {
                    candidate.title = Some(shorten(&message.content, 80));
                    candidate
                        .summary
                        .get_or_insert_with(|| shorten(&message.content, 160));
                }
            }
        }
        let index_only = candidate.file_at.is_none();
        let title_only_path = if provider_id == T3
            && !index_only
            && !candidate.has_content_file
            && candidate.step_count.unwrap_or(0) == 0
            && candidate.summary.is_none()
        {
            title_annotation(root, &id).map(|(path, title)| {
                candidate.title.get_or_insert(title);
                path
            })
        } else {
            None
        };
        let origin = if index_only {
            SessionOrigin::Unknown
        } else {
            trajectory_origin(root, &id, provider_id, &mut candidate.agent)
        };
        let fork_parent_id = candidate.agent.fork_parent_id().map(str::to_owned);
        let is_fork = candidate.agent.is_fork() || fork_parent_id.is_some();
        let subagent = candidate.agent.subagent();
        let check_prompt = match (provider_id, candidate.step_count) {
            (T3, Some(1 | 2)) => candidate
                .project_dir
                .as_deref()
                .and_then(|dir| Path::new(dir).file_name()?.to_str())
                .is_some_and(|name| name.starts_with("t3-antigravity-text-")),
            (MAGPIE, Some(2)) => candidate
                .title
                .as_deref()
                .is_some_and(|s| s.starts_with('{')),
            _ => false,
        };
        let standalone = !is_fork && subagent.is_none();
        let empty_session = standalone
            && candidate.title.is_none()
            && candidate.summary.is_none()
            && empty_ids.contains(&id);
        let background_request =
            (empty_session && provider_id == MAGPIE && candidate.probe_workspace)
                || (standalone
                    && !index_only
                    && check_prompt
                    && is_generated_request(root, &id, provider_id));
        let source_path = conversation_path(root, &id).to_string_lossy().into_owned();
        sessions.push(SessionMeta {
            provider_id: provider_id.to_owned(),
            origin,
            fork_parent_id,
            subagent,
            session_id: id,
            title: candidate.title,
            summary: candidate.summary,
            project_dir: candidate.project_dir,
            last_active_at: candidate
                .indexed_at
                .or_else(|| candidate.file_at.and_then(epoch_millis)),
            source_path,
            index_only,
            title_only_path,
            empty_session,
            background_request,
        });
    }
    (sessions, warnings)
}

// Only recognize a single title field; keep unknown or richer annotations visible
fn title_annotation(root: &Path, id: &str) -> Option<(String, String)> {
    let path = checked_file(root, &format!("annotations/{id}.pbtxt")).ok()??;
    let mut text = String::new();
    File::open(&path)
        .ok()?
        .take(4097)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() > 4096 {
        return None;
    }
    let value = text.trim().strip_prefix("title:")?.trim();
    let title: String = serde_json::from_str(value).ok()?;
    Some((path.to_str()?.to_owned(), shorten(title.trim(), 120)))
}

fn trajectory_origin(
    root: &Path,
    id: &str,
    provider_id: &str,
    agent: &mut AgentMetadata,
) -> SessionOrigin {
    let source = checked_file(root, &format!("conversations/{id}.db"))
        .ok()
        .flatten()
        .and_then(|path| open_db(&path).ok())
        .and_then(|db| agent.read_database(&db, id));
    match source {
        Some(22) => SessionOrigin::Vscode,
        Some(17) => SessionOrigin::Cli,
        Some(1) if provider_id == DESKTOP => SessionOrigin::App, // CASCADE_CLIENT in the shared store
        _ => SessionOrigin::Unknown,
    }
}

pub(super) fn resolve_index_origins(sessions: &mut [SessionMeta]) {
    let mut origins = HashMap::new();
    for session in sessions.iter().filter(|row| {
        !row.index_only
            && row.origin != SessionOrigin::Unknown
            && !matches!(row.provider_id.as_str(), T3 | MAGPIE)
    }) {
        origins
            .entry(session.session_id.to_ascii_lowercase())
            .and_modify(|origin| {
                if *origin != session.origin {
                    *origin = SessionOrigin::Unknown;
                }
            })
            .or_insert(session.origin);
    }
    for session in sessions
        .iter_mut()
        .filter(|row| row.index_only && row.provider_id != MAGPIE)
    {
        if let Some(origin) = origins.get(&session.session_id.to_ascii_lowercase()) {
            session.origin = *origin;
        }
    }
}

pub(super) fn load_messages(
    home: &Path,
    provider_id: &str,
    source_path: &Path,
) -> Result<Vec<SessionMessage>, String> {
    let (root, id) = locate(home, provider_id, source_path)?;
    checked_source(home, &root, provider_id).map_err(|error| error.to_string())?;
    read_store(&root, || Ok(transcript_messages(&root, &id, u64::MAX)?))
        .map_err(|error| format!("{}: {error}", root.display()))
}

// UUIDs may be adjacent, mixed case or embedded in damaged binary data
pub(super) fn embedded_ids(bytes: &[u8]) -> impl Iterator<Item = String> + '_ {
    bytes.windows(36).filter_map(|part| {
        if part[8] != b'-' || part[13] != b'-' || part[18] != b'-' || part[23] != b'-' {
            return None;
        }
        let id = std::str::from_utf8(part).ok()?;
        valid_id(id).then(|| id.to_ascii_lowercase())
    })
}

pub(super) fn mentions_any(bytes: &[u8], ids: &BTreeSet<String>) -> bool {
    embedded_ids(bytes).any(|id| contains_id(ids, &id))
}

pub(super) fn contains_id(ids: &BTreeSet<String>, target: &str) -> bool {
    ids.iter().any(|id| id.eq_ignore_ascii_case(target))
}

// Keep all top-level owner fields decoded before corruption, including ambiguous duplicates
fn history_owners(mut line: &[u8]) -> Vec<Option<String>> {
    struct Owner<'a>(&'a mut Vec<Option<String>>);
    impl<'de> Visitor<'de> for Owner<'_> {
        type Value = ();

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a history record")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut fields: A) -> Result<(), A::Error> {
            while let Some(key) = fields.next_key::<String>()? {
                if key == "conversationId" {
                    self.0.push(None);
                    let value = fields.next_value::<Value>()?;
                    if let Value::String(id) = value {
                        if valid_id(&id) {
                            *self.0.last_mut().unwrap() = Some(id);
                        }
                    }
                } else {
                    fields.next_value::<IgnoredAny>()?;
                }
            }
            Ok(())
        }
    }
    let mut owners = Vec::new();
    let mut records = 0;
    line = line.trim_ascii_start();
    while !line.is_empty() {
        let mut parser = serde_json::Deserializer::from_slice(line);
        records += 1;
        if parser.deserialize_map(Owner(&mut owners)).is_err() {
            break;
        }
        // A torn history line can contain more than one top-level object
        line = line[parser.into_iter::<IgnoredAny>().byte_offset()..].trim_ascii_start();
    }
    if records > 1 && owners.len() <= 1 {
        owners.push(None);
    }
    owners
}

pub(super) fn history_owner(line: &[u8]) -> Option<String> {
    let mut owners = history_owners(line);
    if owners.len() == 1 {
        owners.pop().flatten()
    } else {
        None
    }
}

// Match prompt history against lowercase candidate UUIDs
pub(super) fn history_matches(root: &Path, ids: &HashSet<String>) -> ScanResult<HashSet<String>> {
    let mut matches = HashSet::new();
    if ids.is_empty() {
        return Ok(matches);
    }
    let Some(path) = checked_file(root, HISTORY)? else {
        return Ok(matches);
    };
    let mut reader = BufReader::new(File::open(path)?);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        let owners = history_owners(&line);
        if !matches!(owners.as_slice(), [Some(_)]) && !line.iter().all(u8::is_ascii_whitespace) {
            // Preserve candidates named in rows with ambiguous ownership
            matches.extend(embedded_ids(&line).filter(|id| ids.contains(id)));
        }
        for owner in owners.into_iter().flatten() {
            if let Some(id) = ids.get(&owner.to_ascii_lowercase()) {
                matches.insert(id.clone());
            }
        }
        if matches.len() == ids.len() {
            break;
        }
        line.clear();
    }
    Ok(matches)
}

/// Session evidence used when rechecking a deletion or looking for surviving copies
pub(super) fn live_ids(
    home: &Path,
    root: &Path,
    provider_id: &str,
    selected: Option<&BTreeSet<String>>,
) -> ScanResult<HashSet<String>> {
    checked_source(home, root, provider_id)?;
    require_idle_store(root)?;
    let mut ids = store_index_ids(root, provider_id, selected)?;
    if let Some(path) = checked_file(root, RECENTS)? {
        let bytes = fs::read(path)?;
        match serde_json::from_slice::<BTreeMap<String, String>>(&bytes) {
            Ok(recent) => ids.extend(recent.into_values()),
            Err(error) => {
                if selected.is_none_or(|ids| mentions_any(&bytes, ids)) {
                    return Err(error.into());
                }
            }
        }
    }
    if let Some(path) = checked_file(root, HISTORY)? {
        for line in BufReader::new(File::open(path)?).split(b'\n') {
            let line = line?;
            ids.extend(read_history_owners(&line, selected)?.into_iter().flatten());
        }
    }
    ids.extend(session_artifact_ids(root, provider_id == T3)?);
    Ok(ids.into_iter().map(|id| id.to_ascii_lowercase()).collect())
}

fn read_history_owners(
    line: &[u8],
    selected: Option<&BTreeSet<String>>,
) -> ScanResult<Vec<Option<String>>> {
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let owners = history_owners(line);
    if let (Some(ids), [Some(owner)]) = (selected, owners.as_slice()) {
        if !contains_id(ids, owner) {
            return Ok(owners);
        }
    }
    if let Err(error) = serde_json::from_slice::<Value>(line) {
        if selected.is_none_or(|ids| history_may_reference(line, &owners, ids)) {
            return Err(format!("Invalid {HISTORY} row: {error}").into());
        }
    }
    Ok(owners)
}

fn history_may_reference(line: &[u8], owners: &[Option<String>], ids: &BTreeSet<String>) -> bool {
    owners.iter().flatten().any(|owner| contains_id(ids, owner)) || mentions_any(line, ids)
}

pub(super) fn history_row_id(
    line: &[u8],
    selected: Option<&BTreeSet<String>>,
) -> ScanResult<Option<String>> {
    let mut owners = read_history_owners(line, selected)?;
    if owners.len() > 1 {
        if selected.is_none_or(|ids| history_may_reference(line, &owners, ids)) {
            return Err(format!("Ambiguous conversationId in {HISTORY} row").into());
        }
        return Ok(None);
    }
    Ok(owners.pop().flatten())
}

pub(super) fn require_idle_store(root: &Path) -> ScanResult<()> {
    // An active or interrupted transaction may still put its saved databases back
    for entry in fs::read_dir(root)? {
        if entry?
            .file_name()
            .to_string_lossy()
            .starts_with(STAGE_PREFIX)
        {
            return Err(format!("Session cleanup is in progress at {}", root.display()).into());
        }
    }
    Ok(())
}

pub(super) fn store_index_ids(
    root: &Path,
    provider_id: &str,
    selected: Option<&BTreeSet<String>>,
) -> ScanResult<HashSet<String>> {
    let mut ids = catalog_ids(root, provider_id)?;
    match cached_index(root)? {
        CachedIndex::Ids(keys) => ids.extend(keys),
        CachedIndex::Damaged(bytes, error) => {
            if selected.is_none_or(|ids| mentions_any(&bytes, ids)) {
                return Err(error);
            }
        }
    }
    Ok(ids)
}

pub(super) fn catalog_ids(root: &Path, provider_id: &str) -> ScanResult<HashSet<String>> {
    let mut ids = HashSet::new();
    if let Some(path) = checked_file(root, INDEX_DB)? {
        let db = open_db(&path)?;
        for table in [
            "conversation_summaries",
            "conversations_fts",
            "conversation_parents",
        ] {
            if !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name=?1)",
                [table],
                |row| row.get::<_, bool>(0),
            )? {
                continue;
            }
            let mut stmt = db.prepare(&format!("SELECT DISTINCT conversation_id FROM {table}"))?;
            for id in stmt.query_map([], |row| row.get::<_, String>(0))? {
                ids.insert(id?);
            }
        }
    }
    if let Some(path) = checked_file(root, index_name(provider_id))? {
        let bytes = fs::read(path)?;
        // Do not skip corrupt binary indexes via UUID scan; partial data may omit target IDs
        ids.extend(indexed_ids(&bytes, provider_id == DESKTOP, true)?);
    }
    Ok(ids)
}

pub(super) enum CachedIndex {
    Ids(Vec<String>),
    Damaged(Vec<u8>, Box<dyn std::error::Error>),
}

pub(super) fn cached_index(root: &Path) -> ScanResult<CachedIndex> {
    let Some(path) = checked_file(root, METADATA)? else {
        return Ok(CachedIndex::Ids(Vec::new()));
    };
    let bytes = fs::read(path)?;
    let parsed: ScanResult<Vec<String>> = (|| {
        let metadata: Value = serde_json::from_slice(&bytes)?;
        Ok(metadata["conversations"]
            .as_object()
            .ok_or("Unknown session metadata format")?
            .keys()
            .cloned()
            .collect())
    })();
    Ok(match parsed {
        Ok(ids) => CachedIndex::Ids(ids),
        Err(error) => CachedIndex::Damaged(bytes, error),
    })
}

// Match UUIDs case-insensitively but open each cache by its actual directory name
pub(super) fn token_cache_ids(
    root: &Path,
    selected: Option<&HashSet<String>>,
) -> io::Result<HashSet<String>> {
    let mut ids = HashSet::new();
    let Some(dir) = checked_path(root, Path::new(TOKEN_MONITOR_CACHE))? else {
        return Ok(ids);
    };
    for entry in fs::read_dir(dir)? {
        let name = entry?.file_name();
        let id = name.to_string_lossy();
        let key = id.to_ascii_lowercase();
        if !valid_id(&id) || selected.is_some_and(|keys| !keys.contains(&key)) {
            continue;
        }
        for file in ["manifest.json", "usage.jsonl"] {
            if checked_file(root, &format!("{TOKEN_MONITOR_CACHE}/{id}/{file}"))?.is_some() {
                ids.insert(key);
                break;
            }
        }
    }
    Ok(ids)
}

// Token Monitor files protect indexes but do not count as restored sessions
pub(super) fn index_artifact_ids(root: &Path) -> ScanResult<HashSet<String>> {
    let mut ids = session_artifact_ids(root, false)?;
    ids.extend(token_cache_ids(root, None)?);
    Ok(ids)
}

fn session_artifact_ids(root: &Path, skip_placeholders: bool) -> ScanResult<HashSet<String>> {
    let mut ids = HashSet::new();
    for dir in ["brain", "conversations", "annotations", "presence"] {
        if let Some(path) = checked_path(root, Path::new(dir))? {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let name = entry.file_name();
                let text = name.to_string_lossy();
                let (id, _) = artifact_name(&text);
                if !valid_id(id) {
                    continue;
                }
                // T3 keeps empty placeholders when its indexes are removed
                if skip_placeholders && super::index_only::nonempty_path(&entry.path())?.is_none() {
                    continue;
                }
                ids.insert(id.to_ascii_lowercase());
            }
        }
    }
    Ok(ids)
}

pub(super) fn checked_source(home: &Path, root: &Path, provider: &str) -> io::Result<()> {
    // An explicit bridge directory can be outside the home directory
    if provider == MAGPIE && !root.starts_with(home) {
        if super::antigravity_store::roots(home, MAGPIE)?
            .iter()
            .any(|store| store == root)
        {
            return Ok(());
        }
        return Err(io::Error::other("Magpie store changed"));
    }
    let relative = root
        .strip_prefix(home)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    if checked_path(home, relative)?.is_some_and(|path| path.is_dir()) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "Antigravity store not found",
        ))
    }
}

fn transcript_messages(root: &Path, id: &str, limit: u64) -> io::Result<Vec<SessionMessage>> {
    for log in [TRANSCRIPT, ".system_generated/logs/transcript.jsonl"] {
        let relative = format!("brain/{id}/{log}");
        let Some(path) = checked_file(root, &relative)
            .map_err(|error| transcript_error(&root.join(relative), error))?
        else {
            continue;
        };
        let messages = (|| {
            let file = File::open(&path)?;
            let len = file.metadata()?.len();
            read_messages(BufReader::new(file.take(limit.min(len))))
        })()
        .map_err(|error| transcript_error(&path, error))?;
        if !messages.is_empty() {
            return Ok(messages);
        }
    }
    Ok(Vec::new())
}

fn transcript_error(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("Cannot read {}: {error}", path.display()),
    )
}

fn is_generated_request(root: &Path, id: &str, provider_id: &str) -> bool {
    let Ok(Some(path)) = checked_file(root, &format!("brain/{id}/{TRANSCRIPT}")) else {
        return false;
    };
    let Ok(file) = File::open(path) else {
        return false;
    };
    // Stream the transcript because Magpie requests can include conversation history
    let mut steps =
        serde_json::Deserializer::from_reader(BufReader::new(file)).into_iter::<Value>();
    let Some(Ok(input)) = steps.next() else {
        return false;
    };
    if input["type"] != "USER_INPUT" {
        return false;
    }
    let Some(request) = input["content"].as_str().and_then(user_text) else {
        return false;
    };
    let reply = match steps.next() {
        None => None,
        Some(Ok(step)) if step["type"] == "PLANNER_RESPONSE" && steps.next().is_none() => {
            Some(step)
        }
        _ => return false,
    };
    // T3's workspace and prompt identify the request even before the reply arrives
    if provider_id == T3 {
        return request.starts_with(T3_TEXT_PROMPT);
    }
    let (Some(prompt), Some(output)) = (magpie_prompt(request), reply) else {
        return false;
    };
    let Some(Value::Object(fields)) = output["content"]
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
    else {
        return false;
    };
    if prompt.starts_with("This is an app-generated request for a suggested next user message.") {
        return fields.len() == 1
            && fields
                .get("suggestion")
                .is_some_and(|v| v.is_string() || v.is_null());
    }
    prompt.starts_with("You are a helpful assistant. You will be presented with a user prompt, ")
        && prompt.contains("your job is to provide a short title for a task")
        && fields.len() == 2
        && fields.get("title").is_some_and(Value::is_string)
        && fields.get("description").is_some_and(Value::is_string)
}

fn magpie_prompt(request: &str) -> Option<&str> {
    let envelope = request.strip_prefix("<external_system_instructions>")?;
    let (_, body) = envelope.split_once("</external_system_instructions>")?;
    // Both history and the prompt itself can quote a complete turn
    let (prefix, mut current) = body.split_once("<current_turn>")?;
    if prefix.contains("<conversation_history>") {
        let (_, after_history) = body.split_once("</conversation_history>")?;
        current = after_history.trim_start().strip_prefix("<current_turn>")?;
    }
    let (turn, _) = current.rsplit_once("</current_turn>")?;
    let mut prompt = turn.trim();
    // Project instructions can precede the environment block without a separator
    while let Some(header) = prompt.strip_prefix("# AGENTS.md instructions for ") {
        let (_, rest) = header.split_once('\n')?;
        let rules = rest.trim_start().strip_prefix("<INSTRUCTIONS>")?;
        prompt = rules.split_once("</INSTRUCTIONS>")?.1.trim_start();
    }
    if let Some(context) = prompt.strip_prefix("<environment_context>") {
        prompt = context.split_once("</environment_context>")?.1.trim_start();
    }
    Some(prompt)
}

pub(super) fn open_db(path: &Path) -> Result<Connection, rusqlite::Error> {
    for entry in [
        path.to_path_buf(),
        path.with_extension("db-wal"),
        path.with_extension("db-shm"),
        path.with_extension("db-journal"),
    ] {
        match fs::symlink_metadata(entry) {
            Ok(metadata) if metadata.is_file() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => return Err(rusqlite::Error::InvalidPath(path.to_path_buf())),
        }
    }
    // Canonicalize the parent for macOS temp paths, keeping NOFOLLOW on the actual filename
    let invalid_path = || rusqlite::Error::InvalidPath(path.to_path_buf());
    let parent = path
        .parent()
        .ok_or_else(invalid_path)?
        .canonicalize()
        .map_err(|_| invalid_path())?;
    let db = Connection::open_with_flags(
        parent.join(path.file_name().ok_or_else(invalid_path)?),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(Duration::from_millis(100))?;
    Ok(db)
}

fn read_source(
    root: &Path,
    name: &str,
    warnings: &mut Vec<String>,
    read: impl FnOnce(&Path) -> ScanResult<()>,
) {
    let result: ScanResult<()> = (|| {
        if let Some(path) = checked_file(root, name)? {
            read(&path)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        warnings.push(format!("{}: {error}", root.join(name).display()));
    }
}

fn read_index(db: &Connection, candidates: &mut Candidates) -> ScanResult<()> {
    let mut tables = db.prepare(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name IN
         ('conversation_summaries', 'conversation_parents', 'conversations_fts')",
    )?;
    let names = tables.query_map([], |row| row.get::<_, String>(0))?;
    let mut errors = Vec::new();
    for name in names {
        let name = name?;
        if let Err(error) = read_index_table(db, &name, candidates) {
            errors.push(format!("{name}: {error}"));
        }
    }
    if !errors.is_empty() {
        return Err(errors.join(", ").into());
    }
    Ok(())
}

fn read_index_table(
    db: &Connection,
    table: &str,
    candidates: &mut Candidates,
) -> rusqlite::Result<()> {
    let query = match table {
        "conversation_summaries" => "SELECT * FROM conversation_summaries",
        "conversations_fts" => "SELECT DISTINCT conversation_id FROM conversations_fts",
        "conversation_parents" => "SELECT DISTINCT conversation_id FROM conversation_parents",
        _ => return Ok(()),
    };
    let mut statement = db.prepare(query)?;
    let column = statement.column_index("conversation_id")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let Ok(id) = row.get::<_, String>(column) else {
            continue;
        };
        if !valid_id(&id) {
            continue;
        }
        let candidate = candidates.indexed(&id);
        if table == "conversation_summaries" {
            let (agent, _) = AgentMetadata::from_summary(row, &id);
            candidate.agent = agent;
            candidate.step_count = row.get("step_count").ok();
            candidate.title = summary_text(index_text(row, "title"), 120);
            candidate.summary = summary_text(index_text(row, "preview"), 160);
            let uris = workspace_uris(row);
            candidate.project_dir = uris.iter().find_map(|uri| file_uri_path(uri));
            candidate.probe_workspace =
                candidate.step_count == Some(0) && super::magpie_probes::probe_workspace(&uris);
            candidate.indexed_at = index_time(row, "last_modified_time").filter(|time| *time != 0);
        }
    }
    Ok(())
}

fn read_fallbacks(root: &Path, provider_id: &str, candidates: &mut Candidates) -> Vec<String> {
    let mut warnings = Vec::new();
    read_source(root, METADATA, &mut warnings, |path| {
        read_metadata(path, candidates)
    });
    read_source(root, index_name(provider_id), &mut warnings, |path| {
        for (id, summary) in indexed_entries(&fs::read(path)?, provider_id == DESKTOP, false)? {
            candidates.indexed(id).agent.read_indexed_fork(summary, id);
        }
        Ok(())
    });
    warnings
}

// Probe cleanup must respect the same cached text and fork links as the viewer
pub(super) fn protect_fallbacks(root: &Path, ids: &mut BTreeSet<String>) -> ScanResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut cached = Candidates::default();
    let warnings = read_fallbacks(root, MAGPIE, &mut cached);
    if !warnings.is_empty() {
        return Err(warnings.join(", ").into());
    }
    let protected: HashSet<_> = cached
        .rows
        .into_iter()
        .filter(|(_, row)| {
            row.title.is_some() || row.summary.is_some() || row.agent.fork_parent_id().is_some()
        })
        .map(|(id, _)| id.to_ascii_lowercase())
        .collect();
    ids.retain(|id| !protected.contains(&id.to_ascii_lowercase()));
    Ok(())
}

// The CLI caches summaries for conversations that its index may not list
fn read_metadata(path: &Path, candidates: &mut Candidates) -> ScanResult<()> {
    let value: Value = serde_json::from_reader(BufReader::new(File::open(path)?))?;
    let entries = value["conversations"]
        .as_object()
        .ok_or("Unknown session metadata format")?;
    for (id, entry) in entries.iter().filter(|(id, _)| valid_id(id)) {
        let summary = &entry["summary"];
        let candidate = candidates.indexed(id);
        candidate.title = candidate
            .title
            .take()
            .or_else(|| summary_text(summary["Title"].as_str(), 120));
        candidate.summary = candidate
            .summary
            .take()
            .or_else(|| summary_text(summary["Preview"].as_str(), 160));
        candidate.project_dir = candidate.project_dir.take().or_else(|| {
            let uris = summary["WorkspaceURIs"].as_array()?;
            uris.iter()
                .filter_map(Value::as_str)
                .find_map(file_uri_path)
        });
        candidate.indexed_at = candidate.indexed_at.or_else(|| {
            // A zero or unreadable time must not hide the next field
            ["last_modified_time", "UpdatedAt"]
                .into_iter()
                .flat_map(|name| [&entry[name], &summary[name]])
                .filter_map(json_time)
                .find(|time| *time != 0)
        });
    }
    Ok(())
}

fn index_text<'a>(row: &'a Row<'_>, name: &str) -> Option<&'a str> {
    row.get_ref(name).ok()?.as_str().ok()
}

fn summary_text(value: Option<&str>, max_chars: usize) -> Option<String> {
    value
        .and_then(user_text)
        .map(|text| shorten(text, max_chars))
}

fn index_time(row: &Row<'_>, name: &str) -> Option<u64> {
    match row.get_ref(name).ok()? {
        ValueRef::Integer(value) => numeric_time(value as f64),
        ValueRef::Real(value) => numeric_time(value),
        ValueRef::Text(value) => parse_time(std::str::from_utf8(value).ok()?),
        _ => None,
    }
}

pub(super) fn workspace_uris(row: &Row<'_>) -> Vec<String> {
    index_text(row, "workspace_uris")
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default()
}

fn file_uri_path(uri: &str) -> Option<String> {
    let path = tauri::Url::parse(uri).ok()?.to_file_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn collect_files(root: &Path, candidates: &mut Candidates, warnings: &mut Vec<String>) {
    let mut placeholders = HashMap::new();
    for dir in ["conversations", "annotations", "brain", "presence"] {
        let entries =
            checked_path(root, Path::new(dir)).and_then(|path| path.map(fs::read_dir).transpose());
        let entries = match entries {
            Ok(Some(entries)) => entries,
            Ok(None) => continue,
            Err(error) => {
                warnings.push(format!("{}: {error}", root.join(dir).display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    warnings.push(format!("{}: {error}", root.join(dir).display()));
                    continue;
                }
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let path = entry.path();
            let (id, suffix) = artifact_name(name);
            if !valid_id(id) {
                continue;
            }
            let modified = match (dir, suffix) {
                ("brain", "") => artifact_tree_time(&path, warnings),
                ("annotations", ".pbtxt") | ("conversations", ".pb" | ".db" | ".db-wal") => {
                    nonempty_file_time(&path, warnings)
                }
                ("conversations", ".db-shm" | ".db-journal") => {
                    if nonempty_file_time(&path.with_extension("db"), warnings).is_some() {
                        None
                    } else {
                        nonempty_file_time(&path, warnings)
                    }
                }
                ("presence", ".lock") => None,
                _ => continue,
            };
            if let Some(modified) = modified {
                let row = candidates.record_file(id, modified);
                row.has_content_file |= dir != "annotations";
            } else {
                record_spelling(&mut placeholders, id);
            }
        }
    }
    for (id, spelling) in placeholders {
        candidates.spellings.entry(id).or_insert(spelling);
    }
}

// Split at the first dot and keep it so "<id>" and "<id>." stay distinct
fn artifact_name(name: &str) -> (&str, &str) {
    name.split_at(name.find('.').unwrap_or(name.len()))
}

fn scan_entry<T>(path: &Path, result: io::Result<T>, warnings: &mut Vec<String>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                warnings.push(format!("{}: {error}", path.display()));
            }
            None
        }
    }
}

fn nonempty_file_time(path: &Path, warnings: &mut Vec<String>) -> Option<SystemTime> {
    let metadata = scan_entry(path, fs::symlink_metadata(path), warnings)?;
    (metadata.is_file() && metadata.len() > 0).then(|| modified_time(&metadata))
}

fn artifact_tree_time(path: &Path, warnings: &mut Vec<String>) -> Option<SystemTime> {
    let mut dirs = vec![path.to_path_buf()];
    let mut latest = None;
    while let Some(path) = dirs.pop() {
        if !scan_entry(&path, fs::symlink_metadata(&path), warnings)
            .is_some_and(|metadata| metadata.is_dir())
        {
            continue;
        }
        let Some(entries) = scan_entry(&path, fs::read_dir(&path), warnings) else {
            continue;
        };
        for entry in entries {
            let Some(entry) = scan_entry(&path, entry, warnings) else {
                continue;
            };
            let child = entry.path();
            if let Some(kind) = scan_entry(&child, entry.file_type(), warnings) {
                if kind.is_dir() {
                    dirs.push(child);
                } else if kind.is_file() {
                    latest = latest.max(nonempty_file_time(&child, warnings));
                }
            }
        }
    }
    latest
}

fn modified_time(metadata: &Metadata) -> SystemTime {
    metadata.modified().unwrap_or(UNIX_EPOCH)
}

fn epoch_millis(time: SystemTime) -> Option<u64> {
    let elapsed = time.duration_since(UNIX_EPOCH).ok()?;
    u64::try_from(elapsed.as_millis()).ok()
}

fn read_messages(mut reader: impl BufRead) -> io::Result<Vec<SessionMessage>> {
    let mut indexed_steps = BTreeMap::new();
    let mut slots = Vec::new();
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        let row = serde_json::from_slice::<Value>(&line);
        line.clear();
        let Ok(row) = row else {
            continue;
        };
        let message = visible_message(&row);
        if let Some(index) = row["step_index"].as_u64() {
            if indexed_steps.insert(index, message).is_none() {
                slots.push(None);
            }
        } else if message.is_some() {
            slots.push(message);
        }
    }
    // Rewrite indexed steps in order while retaining messages without indices
    let mut steps = indexed_steps.into_values();
    Ok(slots
        .into_iter()
        .filter_map(|slot| slot.or_else(|| steps.next().flatten()))
        .collect())
}

fn visible_message(row: &Value) -> Option<SessionMessage> {
    let nested = row
        .get("message")
        .filter(|message| message.is_object())
        .unwrap_or(row);
    let role = match row["type"].as_str() {
        Some("USER_INPUT" | "user") => "user",
        Some("PLANNER_RESPONSE" | "assistant") => "assistant",
        None | Some("message" | "MESSAGE") => {
            match nested["role"].as_str().or(row["role"].as_str())? {
                "user" => "user",
                "assistant" | "model" => "assistant",
                _ => return None,
            }
        }
        _ => return None,
    };
    let mut content = nested
        .get("content")
        .or_else(|| nested.get("parts"))
        .or_else(|| nested.get("text"))
        .or_else(|| row.get("content"))
        .or_else(|| row.get("message").filter(|value| value.is_string()))
        .map(visible_text)
        .unwrap_or_default();
    if row["type"] == "PLANNER_RESPONSE" {
        for call in row["tool_calls"].as_array().into_iter().flatten() {
            if !matches!(call["name"].as_str(), Some("finish" | "default_api:finish")) {
                continue;
            }
            if let Some(result) = call["args"]["result"].as_str() {
                if !result.trim().is_empty() && result.trim() != content.trim() {
                    if !content.trim().is_empty() {
                        content.push_str("\n\n");
                    }
                    content.push_str(result);
                }
            }
        }
    }
    let content = if role == "user" {
        user_text(&content)?
    } else {
        &content
    };
    if content.trim().is_empty() {
        return None;
    }
    Some(SessionMessage {
        role: role.to_owned(),
        content: content.to_owned(),
        ts: [row, nested].into_iter().find_map(|value| {
            ["created_at", "timestamp"]
                .into_iter()
                .find_map(|key| json_time(&value[key]))
        }),
    })
}

fn visible_text(content: &Value) -> String {
    fn text_part(part: &Value) -> Option<&str> {
        if part["thought"].as_bool() == Some(true) {
            return None;
        }
        match part["type"].as_str() {
            None | Some("text" | "input_text" | "output_text") => part
                .as_str()
                .or_else(|| part["text"].as_str())
                .or_else(|| part["input_text"].as_str())
                .or_else(|| part["output_text"].as_str()),
            _ => None,
        }
    }
    match content.as_array().or_else(|| content["parts"].as_array()) {
        Some(parts) => parts
            .iter()
            .filter_map(text_part)
            .collect::<Vec<_>>()
            .join("\n"),
        None => text_part(content).unwrap_or_default().to_owned(),
    }
}

fn user_text(content: &str) -> Option<&str> {
    if let Some((_, rest)) = content.split_once("<USER_REQUEST>") {
        return rest
            .split_once("</USER_REQUEST>")
            .map(|(request, _)| request.trim())
            .filter(|request| !request.is_empty());
    }
    let end = [
        "<ADDITIONAL_METADATA>",
        "<USER_SETTINGS_CHANGE>",
        "<SYSTEM_CONTEXT>",
        "<SYSTEM_REMINDER>",
    ]
    .into_iter()
    .filter_map(|tag| content.find(tag))
    .min()
    .unwrap_or(content.len());
    let text = content[..end].trim();
    (!text.is_empty()).then_some(text)
}

fn shorten(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn json_time(value: &Value) -> Option<u64> {
    value
        .as_str()
        .and_then(parse_time)
        .or_else(|| value.as_f64().and_then(numeric_time))
}

fn numeric_time(value: f64) -> Option<u64> {
    let millis = if value < 100_000_000_000.0 {
        value * 1000.0
    } else {
        value
    };
    // Cap at JavaScript Date's maximum millisecond value
    (0.0..=8_640_000_000_000_000.0)
        .contains(&millis)
        .then_some(millis as u64)
}

pub(super) fn parse_time(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Ok(value) = text.parse::<f64>() {
        return numeric_time(value);
    }
    let (date, clock) = text.split_once(['T', ' '])?;
    let (year, rest) = date.split_once('-')?;
    let (month, day) = rest.split_once('-')?;
    let year = year.parse().ok()?;
    if !(1..=9999).contains(&year) {
        return None;
    }
    let month = time::Month::try_from(month.parse::<u8>().ok()?).ok()?;
    let date = time::Date::from_calendar_date(year, month, day.parse().ok()?).ok()?;
    let (clock, offset) = if let Some((clock, sign)) = clock.split_once(['+', '-']) {
        let (hours, minutes) = sign.split_once(':')?;
        let offset = clock_seconds(hours.parse().ok()?, minutes.parse().ok()?, 0)?;
        let sign = text.as_bytes()[text.len() - sign.len() - 1];
        (clock, if sign == b'-' { -offset } else { offset })
    } else {
        (clock.strip_suffix('Z').unwrap_or(clock), 0)
    };
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let mut parts = clock.split(':').map(str::parse::<i64>);
    let seconds = clock_seconds(
        parts.next()?.ok()?,
        parts.next()?.ok()?,
        parts.next()?.ok()?,
    )?;
    if parts.next().is_some() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let millis = fraction
        .bytes()
        .chain([b'0'; 3])
        .take(3)
        .fold(0, |sum, digit| sum * 10 + i64::from(digit - b'0'));
    let midnight = date.midnight().assume_utc().unix_timestamp();
    u64::try_from((midnight + seconds - offset) * 1000 + millis).ok()
}

fn clock_seconds(hour: i64, minute: i64, second: i64) -> Option<i64> {
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0..60).contains(&second) {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::super::antigravity_clean::locate_store;
    use super::super::antigravity_store::CLI;
    use super::super::sessions::SessionRef;
    use super::*;
    use rusqlite::params;

    const PARENT: &str = "856cc87c-870e-4263-a285-d76de34c9910";
    const AGENT: &str = "856cc87c-870e-4263-a285-d76de34c9911";
    const FORK: &str = "856cc87c-870e-4263-a285-d76de34c9912";
    const ORPHAN: &str = "856cc87c-870e-4263-a285-d76de34c9913";
    const MISSING: &str = "856cc87c-870e-4263-a285-d76de34c9914";

    fn session_ref(row: SessionMeta) -> SessionRef {
        SessionRef {
            provider_id: row.provider_id,
            session_id: row.session_id,
            source_path: row.source_path.into(),
            index_only: row.index_only,
        }
    }

    fn transcript_path(root: &Path, id: &str) -> PathBuf {
        let file = root.join("brain").join(id).join(TRANSCRIPT);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        file
    }

    #[test]
    fn damaged_records_can_name_multiple_sessions_even_outside_utf8() {
        let bytes = [
            b"\xff".as_slice(),
            PARENT.to_ascii_uppercase().as_bytes(),
            AGENT.as_bytes(),
            b"\xfe",
        ]
        .concat();
        assert_eq!(embedded_ids(&bytes).collect::<Vec<_>>(), [PARENT, AGENT]);
        assert!(mentions_any(
            &bytes,
            &BTreeSet::from([AGENT.to_ascii_uppercase()])
        ));
        assert!(!mentions_any(&bytes, &BTreeSet::from([FORK.to_owned()])));
    }

    #[test]
    fn timestamps_respect_leap_days_offsets_and_millisecond_precision() {
        assert_eq!(
            parse_time("2000-02-29 01:00:00.1234+01:00"),
            Some(951782400123)
        );
        assert_eq!(parse_time("1969-12-31T23:00:00-01:00"), Some(0));
        assert_eq!(parse_time("2100-02-29T00:00:00Z"), None);
    }

    #[test]
    fn t3_title_only_annotations_stay_read_only_and_do_not_mask_session_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join(".t3/userdata/providers/antigravity/demo/antigravity-acp");
        let annotation = root.join(format!("annotations/{PARENT}.pbtxt"));
        fs::create_dir_all(annotation.parent().unwrap()).unwrap();
        fs::write(&annotation, "title: \"Example title\"\n").unwrap();
        let read = || scan(&home, T3).unwrap().pop().unwrap();
        let row = read();
        assert!(!row.index_only);
        assert_eq!(row.title_only_path.as_deref(), annotation.to_str());
        assert_eq!(row.title.as_deref(), Some("Example title"));
        assert!(locate_store(&home, &session_ref(row)).is_err());
        fs::write(&annotation, "title: \"Other\"\nextra: true").unwrap();
        assert!(read().title_only_path.is_none());
        fs::write(&annotation, "title: \"Example title\"").unwrap();
        let log = transcript_path(&root, PARENT);
        fs::write(&log, r#"{"type":"USER_INPUT","content":"hello"}"#).unwrap();
        assert!(read().title_only_path.is_none());
        fs::write(&log, "").unwrap();
        fs::create_dir_all(root.join("conversations")).unwrap();
        fs::write(conversation_path(&root, PARENT), b"unreadable").unwrap();
        assert!(read().title_only_path.is_none());
    }

    #[test]
    fn magpie_keeps_index_only_and_full_copies_separate_across_accounts() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let accounts = home.join(".local/state/agy-bridge/accounts");
        let one = accounts.join("one/.gemini/antigravity-cli");
        let two = accounts.join("two/.gemini/antigravity-cli");
        let index = create_index(&one);
        insert_summary(&index, PARENT, "Index", 0, None);
        let log = transcript_path(&two, PARENT);
        fs::write(
            log,
            r#"{"type":"USER_INPUT","step_index":0,"content":"hello"}
{"type":"PLANNER_RESPONSE","step_index":1,"content":"world"}"#,
        )
        .unwrap();
        let rows = scan(&home, MAGPIE).unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows[0].index_only && !rows[1].index_only);
        assert!(rows.iter().all(|row| !row.background_request));
        assert_eq!(rows[0].session_id, rows[1].session_id);
        assert!(
            load_messages(&home, MAGPIE, Path::new(&rows[0].source_path))
                .unwrap()
                .is_empty()
        );
        let messages = load_messages(&home, MAGPIE, Path::new(&rows[1].source_path)).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].content, "world");
    }

    #[test]
    fn t3_text_generation_requires_the_helper_workspace_and_prompt() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let db = create_index(root);
        insert_summary(&db, PARENT, "Thread title", 0, None);
        db.execute("UPDATE conversation_summaries SET step_count = 1", [])
            .unwrap();
        let log = transcript_path(root, PARENT);
        let hidden = |prompt: &str, reply: &str| {
            let content = format!("<USER_REQUEST>\n{prompt}\n</USER_REQUEST>");
            let input = serde_json::json!({"type":"USER_INPUT","content":content});
            fs::write(&log, format!("{input}\n{reply}")).unwrap();
            scan_root(root, T3).0[0].background_request
        };
        let prompt = format!("{T3_TEXT_PROMPT}\n\nGenerate a title");
        assert!(!hidden(&prompt, ""));
        let uri = tauri::Url::from_file_path(root.join("t3-antigravity-text-Ab12Cd")).unwrap();
        db.execute(
            "UPDATE conversation_summaries SET workspace_uris = ?1",
            [serde_json::json!([uri.as_str()]).to_string()],
        )
        .unwrap();
        assert!(hidden(&prompt, ""));
        assert!(!hidden("Generate a title", ""));

        db.execute("UPDATE conversation_summaries SET step_count = 2", [])
            .unwrap();
        let reply = r#"{"type":"PLANNER_RESPONSE","content":"{\"title\":\"Test\"}"}"#;
        assert!(hidden(&prompt, reply));
        assert!(!hidden(
            &prompt,
            r#"{"type":"USER_INPUT","content":"continue"}"#
        ));
        assert!(!hidden(&prompt, "{"));
    }

    #[test]
    fn magpie_prompt_preserves_quoted_turns_and_skips_history() {
        let system = "<external_system_instructions>test</external_system_instructions>";
        let quote = "<current_turn>example</current_turn>";
        let history = format!("<conversation_history>{quote}</conversation_history>");
        let turn = format!("Explain {quote}");
        for prefix in ["", &history] {
            let request = format!("{system}{prefix}<current_turn>{turn}</current_turn>");
            assert_eq!(magpie_prompt(&request), Some(turn.as_str()));
        }
    }

    #[test]
    fn only_hide_verified_standalone_magpie_requests() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join(".local/state/agy-bridge/agy-home/antigravity-cli");
        let db = create_index(&root);
        let suggestion = r#"{"suggestion":null}"#;
        let title = r#"{"title":"Example","description":"Example task"}"#;
        insert_summary(&db, PARENT, suggestion, 0, None);
        db.execute("UPDATE conversation_summaries SET step_count = 2", [])
            .unwrap();
        let log = transcript_path(&root, PARENT);
        let check = |history: &str, turn: &str, reply: &str, suffix: &str| {
            let request = format!("<USER_REQUEST><external_system_instructions>test</external_system_instructions>{history}<current_turn>{turn}</current_turn></USER_REQUEST>");
            let input = serde_json::json!({"type":"USER_INPUT","content":request});
            let output = serde_json::json!({"type":"PLANNER_RESPONSE","content":reply});
            fs::write(&log, format!("{input}\n{output}\n{suffix}")).unwrap();
            scan(&home, MAGPIE).unwrap()[0].background_request
        };
        let hidden = |turn: &str, reply: &str| check("", turn, reply, "");
        let suggest = "This is an app-generated request for a suggested next user message. The user did not write this message.";
        let name = "You are a helpful assistant. You will be presented with a user prompt, and your job is to provide a short title for a task.";
        let env = "<environment_context>test</environment_context>";
        let project =
            format!("# AGENTS.md instructions for /project\n\n<INSTRUCTIONS>{name}</INSTRUCTIONS>");
        for (prompt, reply) in [(suggest, suggestion), (name, title)] {
            assert!(hidden(&format!("{env}{prompt}"), reply));
            assert!(hidden(&format!("{project}{env}{prompt}"), reply));
        }
        assert!(!scan_root(&root, T3).0[0].background_request);

        let history = format!(
            "<conversation_history>{}</conversation_history>\n",
            "x".repeat(PREVIEW_BYTES as usize)
        );
        assert!(check(&history, suggest, suggestion, ""));
        let example = format!("Explain this example: {project}{env}{name}");
        assert!(!hidden(&example, title));
        assert!(!hidden(&format!("{project}{env}Return JSON"), title));
        assert!(!hidden("Return JSON", suggestion));
        assert!(!hidden(name, suggestion));
        let follow_up = r#"{"type":"USER_INPUT","content":"continue"}"#;
        assert!(!check("", suggest, suggestion, follow_up));
        assert!(!check("", suggest, suggestion, "{"));
    }

    #[test]
    fn reads_external_transcripts_by_store_and_rejects_other_providers() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let t3 = home.join(".t3/userdata/providers/antigravity");
        let magpie = home.join(".local/state/magpie-agy-bridge/agy-home/antigravity-cli");
        for (root, text) in [
            (magpie.clone(), "Magpie"),
            (t3.join("one/antigravity-acp"), "First"),
            (t3.join("two/antigravity-acp"), "Second"),
        ] {
            let log = transcript_path(&root, PARENT);
            fs::write(
                log,
                format!(r#"{{"type":"USER_INPUT","content":"{text}"}}"#),
            )
            .unwrap();
        }
        let stores = scan(&home, T3).unwrap();
        assert_eq!(stores.len(), 2);
        for (row, text) in stores.iter().zip(["First", "Second"]) {
            let path = Path::new(&row.source_path);
            assert!(!row.index_only);
            assert_eq!(load_messages(&home, T3, path).unwrap()[0].content, text);
            assert!(load_messages(&home, "agy", path).is_err());
        }
        let rows = scan(&home, MAGPIE).unwrap();
        assert_eq!(rows[0].title.as_deref(), Some("Magpie"));
        let mut index = session_ref(rows.into_iter().next().unwrap());
        index.index_only = true;
        assert!(locate_store(&home, &index).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn t3_skips_linked_profiles_and_rejects_them_for_cross_store_cleanup() {
        let temp = tempfile::tempdir().unwrap();
        let profiles = temp.path().join(".t3/userdata/providers/antigravity");
        fs::create_dir_all(&profiles).unwrap();
        std::os::unix::fs::symlink(temp.path(), profiles.join("linked")).unwrap();
        assert!(scan(temp.path(), T3).unwrap().is_empty());
        assert!(super::super::antigravity_store::strict_roots(temp.path(), T3).is_err());
    }

    fn create_index(root: &Path) -> Connection {
        fs::create_dir_all(root).unwrap();
        let db = Connection::open(root.join(INDEX_DB)).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE conversation_summaries (
                 conversation_id TEXT PRIMARY KEY, title TEXT, preview TEXT,
                 workspace_uris TEXT, last_modified_time TEXT, step_count INTEGER,
                 nesting_depth INTEGER, parent_conversation_id TEXT
             );
             CREATE TABLE conversation_parents (conversation_id TEXT, parent_id TEXT);",
        )
        .unwrap();
        db
    }

    fn insert_summary(db: &Connection, id: &str, title: &str, depth: i64, parent: Option<&str>) {
        db.execute(
            "INSERT INTO conversation_summaries VALUES (
                 ?1, ?2, NULL, '[\"file:///tmp/sample%20project\"]', '2026-10-13T17:26:12.345+01:00',
                 0, ?3, ?4
             )",
            params![id, title, depth, parent],
        ).unwrap();
    }

    #[test]
    fn readers_retry_after_the_first_cleanup_and_skip_an_active_writer() {
        use super::super::antigravity_clean::{store_read_lock, with_store_lock};
        use std::cell::Cell;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join(".gemini/antigravity");
        let db = create_index(&root);
        insert_summary(&db, PARENT, "Session", 0, None);
        let reads = Cell::new(0);
        let observed = read_store(&root, || {
            reads.set(reads.get() + 1);
            if reads.get() == 1 {
                with_store_lock(&root, |_| Ok(()))?;
                return Ok("first read");
            }
            assert!(store_read_lock(&root).is_ok());
            assert!(with_store_lock(&root, |_| Ok(())).is_err());
            Ok("second read")
        })
        .unwrap();
        assert_eq!(observed, "second read");

        with_store_lock(&root, |_| {
            let mut warnings = Vec::new();
            assert!(scan_roots(home, DESKTOP, vec![root.clone()], &mut warnings).is_empty());
            assert_eq!(warnings.len(), 1);
            assert!(load_messages(home, DESKTOP, &conversation_path(&root, PARENT)).is_err());
            Ok(())
        })
        .unwrap();
        assert_eq!(scan(home, DESKTOP).unwrap().len(), 1);
    }

    #[test]
    fn a_mixed_case_index_uses_the_actual_conversation_path() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let db = create_index(&root);
        let upper = PARENT.to_ascii_uppercase();
        insert_summary(&db, &upper, "Indexed title", 0, None);
        fs::create_dir(root.join("conversations")).unwrap();
        fs::write(root.join(format!("conversations/{PARENT}.pb")), b"session").unwrap();

        fs::create_dir(root.join("presence")).unwrap();
        fs::write(root.join(format!("presence/{upper}.lock")), []).unwrap();
        fs::create_dir(root.join("annotations")).unwrap();
        fs::write(root.join(format!("annotations/{upper}.pbtxt")), []).unwrap();
        let rows = scan(home.path(), DESKTOP).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, PARENT);
        assert_eq!(rows[0].title.as_deref(), Some("Indexed title"));
        assert!(!rows[0].index_only);

        let mut distinct = Candidates::default();
        distinct.record_file(PARENT, UNIX_EPOCH);
        distinct.record_file(&upper, UNIX_EPOCH);
        distinct.indexed(&upper).title = Some("Upper".to_owned());
        assert_eq!(distinct.rows.len(), 2);
        assert!(distinct.rows[PARENT].title.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn scanning_reports_unreadable_attachment_directories_and_keeps_readable_siblings() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let brain = root.join("brain").join(PARENT);
        let blocked = brain.join("blocked");
        fs::create_dir_all(&blocked).unwrap();
        fs::write(brain.join("visible"), "data").unwrap();
        let permissions = fs::metadata(&blocked).unwrap().permissions();
        fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000)).unwrap();
        let can_read = fs::read_dir(&blocked).is_ok();
        let (rows, warnings) = scan_root(&root, DESKTOP);
        fs::set_permissions(&blocked, permissions).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].index_only);
        if !can_read {
            assert!(warnings
                .iter()
                .any(|warning| warning.contains(blocked.to_str().unwrap())));
        }
    }

    #[test]
    fn a_partial_scan_names_damaged_sources_and_keeps_readable_sessions() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let root = home.join(".gemini/antigravity");
        fs::create_dir_all(root.join("cache")).unwrap();
        let catalog = Connection::open(root.join(INDEX_DB)).unwrap();
        catalog
            .execute_batch(
                "CREATE TABLE conversation_summaries (unknown TEXT);
            CREATE TABLE conversation_parents (conversation_id TEXT)",
            )
            .unwrap();
        catalog
            .execute("INSERT INTO conversation_parents VALUES (?1)", [PARENT])
            .unwrap();
        fs::write(root.join(METADATA), b"truncated").unwrap();
        fs::write(root.join(index_name(DESKTOP)), [10, 255]).unwrap();
        let mut warnings = Vec::new();
        let rows = scan_roots(home, DESKTOP, vec![root], &mut warnings);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, PARENT);
        for path in [INDEX_DB, METADATA, index_name(DESKTOP)] {
            assert!(
                warnings.iter().any(|message| message.contains(path)),
                "{warnings:?}"
            );
        }
    }

    #[test]
    fn identifies_clients_and_matches_indexes_without_changing_their_store() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let shared = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        let profile = home.join(".cc-switch/agy/test/antigravity-cli");
        let profile_index = create_index(&profile);
        for root in [&shared, &cli] {
            let index = create_index(root);
            for id in [PARENT, FORK, AGENT, ORPHAN, MISSING] {
                insert_summary(&index, id, "Session", 0, None);
            }
        }
        let write_trajectory = |root: &Path, id: &str, source: i64| {
            fs::create_dir_all(root.join("conversations")).unwrap();
            let db = Connection::open(conversation_path(root, id)).unwrap();
            db.execute_batch("CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER)").unwrap();
            db.execute(
                "INSERT INTO trajectory_meta VALUES (?1, 4, ?2), (?1, 20, 16)",
                params![id, source],
            )
            .unwrap();
        };
        write_trajectory(&shared, PARENT, 22);
        write_trajectory(&shared, FORK, 1);
        write_trajectory(&cli, AGENT, 17);
        write_trajectory(&shared, MISSING, 999);
        insert_summary(
            &profile_index,
            &PARENT.to_uppercase(),
            "Profile index",
            0,
            None,
        );

        let scan_all = || {
            let mut rows = scan(home, DESKTOP).unwrap();
            rows.extend(scan(home, "agy").unwrap());
            resolve_index_origins(&mut rows);
            rows
        };
        let rows = scan_all();
        assert_eq!(rows.len(), 11);
        for row in &rows {
            let id = row.session_id.to_ascii_lowercase();
            let (origin, store) = match id.as_str() {
                PARENT => (SessionOrigin::Vscode, &shared),
                FORK => (SessionOrigin::App, &shared),
                AGENT => (SessionOrigin::Cli, &cli),
                _ => (SessionOrigin::Unknown, &shared),
            };
            assert_eq!(row.origin, origin);
            assert_eq!(
                row.index_only,
                id == ORPHAN || !Path::new(&row.source_path).starts_with(store)
            );
            let (root, _) = locate(home, &row.provider_id, Path::new(&row.source_path)).unwrap();
            assert_eq!(root == shared, row.provider_id == DESKTOP);
        }
        // A complete CLI copy with a different origin makes the profile index ambiguous
        write_trajectory(&cli, PARENT, 17);
        let rows = scan_all();
        let profile_row = rows
            .iter()
            .find(|row| Path::new(&row.source_path).starts_with(&profile))
            .unwrap();
        assert!(profile_row.index_only);
        assert_eq!(profile_row.origin, SessionOrigin::Unknown);
        assert!(rows.iter().any(|row| row.session_id == PARENT
            && row.origin == SessionOrigin::Vscode
            && !row.index_only));
    }

    #[test]
    fn lists_rows_found_only_in_the_parent_index() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let db = create_index(&root);
        db.execute(
            "INSERT INTO conversation_parents VALUES (?1, ?2)",
            [FORK, MISSING],
        )
        .unwrap();
        let rows = scan(home.path(), CLI).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id, FORK);
        assert!(rows[0].index_only);
    }

    #[test]
    fn keeps_zero_step_wal_index_rows_in_each_source() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let desktop = home.join(".gemini/antigravity");
        let cli = home.join(".gemini/antigravity-cli");
        let profile = home.join(".cc-switch/agy/alternate/antigravity-cli");
        let nested = home.join(".cc-switch/agy/wrong/nested/antigravity-cli");
        let stores = [
            (&desktop, "Desktop"),
            (&cli, "CLI"),
            (&profile, "Profile"),
            (&nested, "Wrong Path"),
        ];
        let _writers: Vec<_> = stores
            .into_iter()
            .map(|(root, title)| {
                let db = create_index(root);
                insert_summary(&db, PARENT, title, 0, None);
                insert_summary(&db, "invalid-id", "Invalid", 0, None);
                db
            })
            .collect();

        let desktop_rows = scan(home, "antigravity").unwrap();
        let cli_rows = scan(home, "agy").unwrap();
        assert_eq!(desktop_rows.len(), 1);
        assert_eq!(cli_rows.len(), 2);
        for (row, root, title) in [
            (&desktop_rows[0], &desktop, "Desktop"),
            (&cli_rows[0], &cli, "CLI"),
            (&cli_rows[1], &profile, "Profile"),
        ] {
            assert_eq!(row.session_id, PARENT);
            assert_eq!(row.title.as_deref(), Some(title));
            assert_eq!(row.last_active_at, Some(1_791_908_772_345));
            assert!(row.index_only);
            let source = Path::new(&row.source_path);
            assert_eq!(source, conversation_path(root, PARENT));
            assert!(!source.exists());
            assert!(load_messages(home, &row.provider_id, source)
                .unwrap()
                .is_empty());
        }
        assert!(load_messages(home, "agy", Path::new(&desktop_rows[0].source_path)).is_err());

        let transcript = transcript_path(&profile, PARENT);
        fs::write(&transcript, r#"{"role":"user","content":"Profile prompt"}"#).unwrap();
        let profile_messages =
            load_messages(home, "agy", Path::new(&cli_rows[1].source_path)).unwrap();
        assert_eq!(profile_messages[0].content, "Profile prompt");
        assert!(
            load_messages(home, "agy", Path::new(&cli_rows[0].source_path))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn ignores_a_cc_switch_profile_path_that_is_not_a_directory() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let cli = home.join(".gemini/antigravity-cli");
        let index = create_index(&cli);
        insert_summary(&index, PARENT, "Default CLI", 0, None);
        let cc_switch = home.join(".cc-switch");
        for path in [&cc_switch, &cc_switch.join("agy")] {
            fs::write(path, []).unwrap();
            let rows = scan(home, "agy").unwrap();
            assert_eq!(rows.len(), 1);
            let (root, id) = locate(home, "agy", Path::new(&rows[0].source_path)).unwrap();
            assert_eq!(root, cli);
            assert_eq!(id, PARENT);
            assert!(super::super::antigravity_store::strict_roots(home, "agy").is_err());
            fs::remove_file(path).unwrap();
            fs::create_dir(path).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn lists_default_cli_without_following_linked_cc_switch_profiles() {
        use std::os::unix::fs::symlink;

        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let cli = home.join(".gemini/antigravity-cli");
        let index = create_index(&cli);
        insert_summary(&index, PARENT, "Default CLI", 0, None);
        let linked = home.join("linked");
        let profile = linked.join("agy/work/antigravity-cli");
        let profile_index = create_index(&profile);
        insert_summary(&profile_index, FORK, "Linked profile", 0, None);
        let cc_switch = home.join(".cc-switch");
        symlink(&linked, &cc_switch).unwrap();
        let assert_default_only = || {
            let rows = scan(home, "agy").unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].session_id, PARENT);
            assert!(super::super::antigravity_store::strict_roots(home, "agy").is_err());
        };
        assert_default_only();
        fs::remove_file(&cc_switch).unwrap();
        fs::create_dir(&cc_switch).unwrap();
        symlink(linked.join("agy"), cc_switch.join("agy")).unwrap();
        assert_default_only();
    }

    #[test]
    fn lists_nested_agents_with_their_parent_and_keeps_forks_independent() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let db = create_index(&root);
        for (id, depth, parent) in [
            (PARENT, 0, None),
            (AGENT, 1, Some(PARENT)),
            (FORK, 0, Some(PARENT)),
            (ORPHAN, 2, Some(MISSING)),
        ] {
            insert_summary(&db, id, "Synthetic", depth, parent);
            if let Some(parent) = parent {
                db.execute(
                    "INSERT INTO conversation_parents VALUES (?1, ?2)",
                    [id, parent],
                )
                .unwrap();
            }
        }
        let desktop = create_index(&home.path().join(".gemini/antigravity"));
        insert_summary(&desktop, MISSING, "Parent in a different store", 0, None);

        let rows = scan(home.path(), "agy").unwrap();
        let ids: Vec<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        assert_eq!(ids, [PARENT, AGENT, FORK, ORPHAN]);
        assert!(rows[0].subagent.is_none());
        assert_eq!(
            rows[1].subagent.as_ref().unwrap().parent_id.as_deref(),
            Some(PARENT)
        );
        assert!(rows[1].subagent.as_ref().unwrap().with_parent);
        assert!(rows[2].subagent.is_none());
        // A parent column alone is not an explicit fork link
        assert!(rows.iter().all(|row| row.fork_parent_id.is_none()));
        assert_eq!(
            rows[3].subagent.as_ref().unwrap().parent_id.as_deref(),
            Some(MISSING)
        );
        assert!(rows[3].subagent.as_ref().unwrap().with_parent);
    }

    #[test]
    fn fork_links_survive_missing_sources_and_summary_index_fallbacks() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let db = create_index(&root);
        db.execute_batch("ALTER TABLE conversation_summaries ADD COLUMN raw_summary BLOB")
            .unwrap();
        let marker = |id: &str| [&[194, 1, 36], id.as_bytes()].concat();
        for (id, summary) in [
            (FORK, marker(PARENT)),
            (AGENT, [marker(PARENT), vec![176, 1, 22]].concat()),
            (MISSING, marker(MISSING)),
        ] {
            db.execute(
                "INSERT INTO conversation_summaries (conversation_id,raw_summary) VALUES (?1,?2)",
                params![id, summary],
            )
            .unwrap();
        }
        // The protobuf index is the only record for ORPHAN and has a stale entry for FORK
        let mut index = Vec::new();
        for id in [ORPHAN, FORK] {
            index.extend([10, 79, 10, 36]);
            index.extend(id.as_bytes());
            index.extend([18, 39]);
            index.extend(marker(MISSING));
        }
        fs::write(root.join(index_name(DESKTOP)), index).unwrap();
        let rows = scan(home.path(), DESKTOP).unwrap();
        let row = |id| rows.iter().find(|row| row.session_id == id).unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(
            serde_json::to_value(row(FORK)).unwrap()["forkParentId"],
            PARENT
        );
        assert_eq!(row(ORPHAN).fork_parent_id.as_deref(), Some(MISSING));
        assert!(row(ORPHAN).index_only && row(ORPHAN).subagent.is_none());
        assert!(row(AGENT).fork_parent_id.is_none());
        assert!(row(MISSING).fork_parent_id.is_none());
    }

    #[test]
    fn lists_zero_depth_vscode_workers_and_loads_their_finish_result() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let index = create_index(&root);
        index
            .execute_batch(
                "ALTER TABLE conversation_summaries ADD COLUMN agent_name TEXT;
                             ALTER TABLE conversation_summaries ADD COLUMN raw_summary BLOB",
            )
            .unwrap();
        // Trajectory metadata with named agent config (4) and a distinct root (6)
        let mut meta = vec![34, 10, 10, 8];
        meta.extend_from_slice(b"research");
        meta.extend([50, 36]);
        meta.extend_from_slice(PARENT.as_bytes());
        let mut summary = vec![138, 1, meta.len() as u8];
        summary.extend_from_slice(&meta);
        for (id, raw) in [(AGENT, Some(&summary)), (PARENT, None)] {
            index.execute("INSERT INTO conversation_summaries (conversation_id, nesting_depth, agent_name, raw_summary)
                           VALUES (?1, 0, 'research', ?2)", params![id, raw]).unwrap();
        }
        fs::create_dir(root.join("conversations")).unwrap();
        let path = conversation_path(&root, AGENT);
        let db = Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE trajectory_meta (cascade_id TEXT, trajectory_type INTEGER, source INTEGER);
                          CREATE TABLE trajectory_metadata_blob (id TEXT, data BLOB);").unwrap();
        db.execute("INSERT INTO trajectory_meta VALUES (?1, 4, 22)", [AGENT])
            .unwrap();
        db.execute(
            "INSERT INTO trajectory_metadata_blob VALUES ('main', ?1)",
            [&meta],
        )
        .unwrap();
        let log = transcript_path(&root, AGENT);
        fs::write(log, r#"{"step_index":0,"type":"USER_INPUT","content":"Review"}
{"step_index":1,"type":"PLANNER_RESPONSE","thinking":"internal","tool_calls":[{"name":"read_file","args":{"result":"tool output"}}]}
{"step_index":2,"type":"PLANNER_RESPONSE","tool_calls":[{"name":"finish","args":{"result":"Final report"}}]}"#).unwrap();
        for db_only in [false, true] {
            if db_only {
                index
                    .execute(
                        "DELETE FROM conversation_summaries WHERE conversation_id=?1",
                        [AGENT],
                    )
                    .unwrap();
            }
            let rows = scan(home.path(), DESKTOP).unwrap();
            assert!(rows
                .iter()
                .find(|r| r.session_id == PARENT)
                .unwrap()
                .subagent
                .is_none());
            let worker = rows.iter().find(|r| r.session_id == AGENT).unwrap();
            assert_eq!(worker.origin, SessionOrigin::Vscode);
            let agent = worker.subagent.as_ref().unwrap();
            assert!(!agent.with_parent);
            assert_eq!(agent.name.as_deref(), Some("research"));
            assert_eq!(agent.root_id.as_deref(), Some(PARENT));
            assert_eq!(agent.parent_id, None);
        }
        let messages = load_messages(home.path(), DESKTOP, &path).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[1].role, "assistant");
        assert_eq!(messages[1].content, "Final report");
    }

    #[test]
    fn falls_back_to_compact_messages_for_both_the_preview_and_the_export() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let full = transcript_path(&root, PARENT);
        fs::write(
            full.with_file_name("transcript.jsonl"),
            r#"{"role":"user","content":"From compact log"}"#,
        )
        .unwrap();
        for unusable in [
            "",
            "{incomplete",
            r#"{"type":"TOOL_RESULT","content":"internal"}"#,
        ] {
            fs::write(&full, unusable).unwrap();
            let rows = scan(home.path(), DESKTOP).unwrap();
            assert_eq!(rows[0].title.as_deref(), Some("From compact log"));
            assert_eq!(
                load_messages(home.path(), DESKTOP, Path::new(&rows[0].source_path)).unwrap()[0]
                    .content,
                "From compact log"
            );
        }
        fs::write(&full, r#"{"role":"user","content":"From full log"}"#).unwrap();
        let messages =
            load_messages(home.path(), DESKTOP, &conversation_path(&root, PARENT)).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].content, "From full log");
    }

    #[test]
    fn reports_a_non_file_transcript_with_its_path() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let full = root.join("brain").join(PARENT).join(TRANSCRIPT);
        fs::create_dir_all(&full).unwrap();
        fs::write(
            full.with_file_name("transcript.jsonl"),
            r#"{"role":"user","content":"Compact log"}"#,
        )
        .unwrap();
        let error =
            load_messages(home.path(), DESKTOP, &conversation_path(&root, PARENT)).unwrap_err();
        assert!(error.contains(TRANSCRIPT), "{error}");
        assert!(error.contains("Expected a file"), "{error}");
    }

    #[test]
    fn skips_invalid_utf8_records_but_propagates_invalid_data_read_errors() {
        let bytes = b"\xff\n{\"role\":\"user\",\"content\":\"visible\"}\n";
        assert_eq!(
            read_messages(bytes.as_slice()).unwrap()[0].content,
            "visible"
        );

        struct FailingRead;
        impl Read for FailingRead {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::InvalidData, "Read failed"))
            }
        }
        let reader = BufReader::new(bytes.as_slice().chain(FailingRead));
        assert_eq!(
            read_messages(reader).unwrap_err().to_string(),
            "Read failed"
        );
    }

    #[test]
    fn lists_records_that_only_the_cli_metadata_cache_holds() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let db = create_index(&root);
        insert_summary(&db, PARENT, "Indexed title", 0, None);
        fs::create_dir_all(root.join("cache")).unwrap();
        let entry = |title: &str| {
            serde_json::json!({
                "summary": {"Title": title, "WorkspaceURIs": ["file:///tmp/cached"]},
                "last_modified_time": "1970-01-01T00:00:02Z",
            })
        };
        fs::write(
            root.join(METADATA),
            serde_json::json!({"conversations": {
                PARENT: entry("Cached title"),
                ORPHAN: entry("Cached only"),
                "invalid-id": entry("Invalid"),
            }})
            .to_string(),
        )
        .unwrap();

        let rows = scan(home.path(), "agy").unwrap();
        let found: Vec<_> = rows
            .iter()
            .map(|row| (row.session_id.as_str(), row.title.as_deref().unwrap()))
            .collect();
        assert_eq!(found, [(PARENT, "Indexed title"), (ORPHAN, "Cached only")]);
        assert_eq!(rows[1].last_active_at, Some(2_000));
        assert_eq!(rows[1].project_dir.is_some(), cfg!(unix));
    }

    #[test]
    fn keeps_nonempty_database_wal_and_legacy_payloads() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity");
        let conversations = root.join("conversations");
        fs::create_dir_all(&conversations).unwrap();
        fs::create_dir_all(root.join("brain").join(ORPHAN).join("empty")).unwrap();

        let active = Connection::open(conversation_path(&root, PARENT)).unwrap();
        active
            .execute_batch(
                "PRAGMA journal_mode = WAL;
             PRAGMA wal_autocheckpoint = 0;
             CREATE TABLE steps (idx INTEGER, data BLOB);
             INSERT INTO steps VALUES (0, x'1234');",
            )
            .unwrap();
        let shell = Connection::open(conversation_path(&root, AGENT)).unwrap();
        shell
            .execute_batch("CREATE TABLE steps (idx INTEGER, data BLOB);")
            .unwrap();
        fs::write(conversations.join(format!("{FORK}.pb")), [2, 1, 0]).unwrap();
        fs::write(conversation_path(&root, ORPHAN), []).unwrap();

        let rows = scan(home.path(), "antigravity").unwrap();
        let ids: HashSet<_> = rows.iter().map(|row| row.session_id.as_str()).collect();
        assert_eq!(ids, HashSet::from([PARENT, AGENT, FORK]));
        assert!(rows.iter().all(|row| !row.index_only));
        assert!(load_messages(
            home.path(),
            "antigravity",
            &conversation_path(&root, PARENT)
        )
        .unwrap()
        .is_empty());
    }

    #[test]
    fn selected_deletion_uses_the_scan_classification_for_empty_sqlite_databases() {
        use super::super::{antigravity_clean::delete_with_indexes, deletion_preview::preview};

        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let root = home.join(".gemini/antigravity");
        let index = create_index(&root);
        let upper_orphan = ORPHAN.to_ascii_uppercase();
        insert_summary(&index, AGENT, "Indexed database", 0, None);
        insert_summary(&index, ORPHAN, "Zero-byte placeholder", 0, None);
        drop(index);
        fs::create_dir(root.join("conversations")).unwrap();
        fs::create_dir(root.join("presence")).unwrap();
        for id in [PARENT, AGENT] {
            let path = conversation_path(&root, id);
            let db = Connection::open(&path).unwrap();
            db.execute_batch(
                "CREATE TABLE steps (idx INTEGER);
                 CREATE TABLE gen_metadata (data BLOB);",
            )
            .unwrap();
            assert!(super::super::empty_sessions::empty_database(&db, id).unwrap());
            assert!(path.metadata().unwrap().len() > 0);
        }
        fs::write(conversation_path(&root, &upper_orphan), []).unwrap();
        fs::write(
            root.join("presence").join(format!("{upper_orphan}.lock")),
            [],
        )
        .unwrap();

        let selected: Vec<_> = scan(home, DESKTOP)
            .unwrap()
            .into_iter()
            .map(session_ref)
            .collect();
        assert_eq!(
            selected
                .iter()
                .map(|r| (r.session_id.as_str(), r.index_only))
                .collect::<Vec<_>>(),
            [
                (upper_orphan.as_str(), true),
                (PARENT, false),
                (AGENT, false),
            ]
        );
        let delete = |rows: &[SessionRef]| {
            delete_with_indexes(
                home,
                rows,
                &preview(home, rows),
                Default::default(),
                |_| Ok(()),
                &|_, _, _| panic!("Unexpected confirmation"),
            )
            .0
        };

        let mut stale = selected[1].clone();
        stale.index_only = true;
        let report = delete(std::slice::from_ref(&stale));
        assert!(report.errors[0]
            .as_deref()
            .unwrap()
            .contains("Session data is present"));
        assert!(stale.source_path.is_file());

        let report = delete(&selected);
        assert_eq!(report.errors, vec![None; selected.len()]);
        assert!(scan(home, DESKTOP).unwrap().is_empty());
        assert!(selected.iter().all(|row| !row.source_path.exists()));
    }

    #[test]
    fn loads_only_visible_turns_and_uses_latest_indexed_step() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let transcript = transcript_path(&root, PARENT);
        fs::write(&transcript, r#"{"type":"PLANNER_RESPONSE","step_index":1,"content":"draft"}
{"type":"USER_INPUT","step_index":0,"content":"<USER_REQUEST>\nSynthetic prompt\n</USER_REQUEST>\n<ADDITIONAL_METADATA>Hidden context</ADDITIONAL_METADATA>","created_at":"1970-01-01T02:00:01.234+02:00"}
{"type":"TOOL_RESULT","step_index":2,"source":"MODEL","content":"Hidden event"}
{"type":"PLANNER_RESPONSE","step_index":1,"content":"Finished reply"}
{"type":"message","message":{"role":"user","content":[{"type":"input_text","text":"Follow up"},{"type":"tool_result","text":"Hidden block"}]}}
{"role":"assistant","parts":[{"text":"Hidden reasoning","thought":true},{"text":"Follow-up reply"}]}
{"role":"system","content":"Hidden system prompt"}
{"type":"USER_INPUT","content":"<ADDITIONAL_METADATA>Hidden notice"}
{"type":"PLANNER_RESPONSE","step_index":3,"content":"Redacted draft"}
{"type":"TOOL_CALL","step_index":3}
{"type":"USER_INPUT","content":"<USER_REQUEST>Unclosed wrapper"}
{"type":"PLANNER_RESPONSE","step_index":4,
"#).unwrap();

        let rows = scan(home.path(), "agy").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title.as_deref(), Some("Synthetic prompt"));
        let messages = load_messages(home.path(), "agy", Path::new(&rows[0].source_path)).unwrap();
        let turns: Vec<_> = messages
            .iter()
            .map(|message| (message.role.as_str(), message.content.as_str()))
            .collect();
        assert_eq!(
            turns,
            [
                ("user", "Synthetic prompt"),
                ("assistant", "Finished reply"),
                ("user", "Follow up"),
                ("assistant", "Follow-up reply"),
            ]
        );
        assert_eq!(messages[0].ts, Some(1_234));
    }

    #[test]
    fn cache_timestamps_fall_back_to_the_next_nonzero_value() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let catalog = create_index(&root);
        insert_summary(&catalog, PARENT, "missing time", 0, None);
        insert_summary(&catalog, AGENT, "invalid time", 0, None);
        catalog.execute("UPDATE conversation_summaries SET last_modified_time = '0' WHERE conversation_id = ?1", [PARENT]).unwrap();
        catalog.execute("UPDATE conversation_summaries SET last_modified_time = '1e18' WHERE conversation_id = ?1", [AGENT]).unwrap();
        fs::create_dir_all(root.join("cache")).unwrap();
        fs::write(
            root.join(METADATA),
            serde_json::json!({"conversations": {
                PARENT: {"last_modified_time": "0", "summary": {"UpdatedAt": 2.5}},
                AGENT: {"last_modified_time": 1794124805123_u64}
            }})
            .to_string(),
        )
        .unwrap();
        let rows = scan(home.path(), CLI).unwrap();
        assert_eq!(rows[0].last_active_at, Some(2500));
        assert_eq!(rows[1].last_active_at, Some(1794124805123));
    }

    #[test]
    fn ambiguous_history_protects_candidate_ids_and_rejects_selected_exports() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        fs::create_dir_all(&root).unwrap();
        let escaped = PARENT.replacen('8', r"\u0038", 1);
        let row = format!(
            r#"{{"conversationId":"{escaped}","conversationId":"{FORK}","display":"private"}}"#
        );
        fs::write(root.join(HISTORY), &row).unwrap();
        let candidates = [PARENT.to_owned(), FORK.to_owned(), AGENT.to_owned()].into();
        assert_eq!(
            live_ids(home.path(), &root, CLI, None).unwrap(),
            [PARENT.to_owned(), FORK.to_owned()].into()
        );
        for row in [
            row,
            format!(
                r#"{{"conversationId":"{FORK}","display":"a"}}{{"conversationId":"{escaped}","display":"b"}}"#
            ),
            format!(r#"{{"conversationId":"{FORK}"}}{{"display":"Review {PARENT}"}}"#),
        ] {
            fs::write(root.join(HISTORY), &row).unwrap();
            assert!(history_owner(row.as_bytes()).is_none());
            assert_eq!(
                history_matches(&root, &candidates).unwrap(),
                [PARENT.to_owned(), FORK.to_owned()].into()
            );
            for id in [PARENT, FORK] {
                assert!(history_row_id(row.as_bytes(), Some(&[id.to_owned()].into())).is_err());
            }
            assert!(history_row_id(row.as_bytes(), None).is_err());
            assert!(
                history_row_id(row.as_bytes(), Some(&[AGENT.to_owned()].into()))
                    .unwrap()
                    .is_none()
            );
        }
    }

    #[test]
    fn live_ids_tolerates_unmentioned_corrupt_metadata_only_for_selected_recheck() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join(".gemini/antigravity-cli");
        let metadata = root.join(METADATA);
        fs::create_dir_all(metadata.parent().unwrap()).unwrap();
        fs::write(&metadata, b"").unwrap();
        let selected = BTreeSet::from([PARENT.to_owned()]);

        assert!(live_ids(home.path(), &root, CLI, Some(&selected)).is_ok());
        assert!(live_ids(home.path(), &root, CLI, None).is_err());

        fs::write(&metadata, format!("{{\"broken\":\"{PARENT}\"")).unwrap();
        assert!(live_ids(home.path(), &root, CLI, Some(&selected)).is_err());
    }
}
