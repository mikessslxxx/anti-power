# AGENTS.md

English | [中文](AGENTS_ZH.md)

## What this project is

Anti-Power is a desktop tool (Tauri + Vue) that lists, exports, and cleans local sessions for the Antigravity App, VS Code extension, and CLI (`agy`). It also clears empty model probe sessions from Magpie's agy stores. The earlier IDE patches (Markdown copy, LaTeX, Mermaid) were removed after v4.0.0.

Anti-Power manages Usage Monitor and Task log guard. On Antigravity App 2.40.1+, hide Task log guard and uninstall only unmodified bundled guard files via the existing uninstall path; keep the page and files for older or unknown versions. Log checks stay read-only; gentle mode installs rules only, and strict mode adds a command hook.

## Layout

- `patcher/src-tauri/src/commands/`: Rust backend
  - `antigravity_store.rs`: store roots, ID validation, symlink-safe path resolution
  - `antigravity_scan.rs`: session listing and message loading
  - `empty_sessions.rs`: shared checks for empty sessions across stores, independent of workspace names
  - `subagents.rs`: subagent identity and fork navigation metadata
  - `session_export.rs`, `session_archive.rs`: Markdown exports and portable single-session ZIP backups
  - `deletion_preview.rs`: pre-deletion subagent and index preview
  - `antigravity_clean.rs`: session deletion, store transactions, and recovery
  - `orphan_hubs.rs`: macOS detection and verified shutdown of leftover VS Code extension hubs
  - `index_only.rs`: matching and leftover index-only target selection and validation
  - `magpie_probes.rs`: Magpie agy store resolution and empty probe validation
  - `cockpit_cache.rs`: per-source Cockpit Tools v6 cache cleanup and metadata checks
  - `cc_switch.rs`: CC Switch sync record cleanup
  - `usage_monitor.rs`: Usage Monitor attachment protection and session data cleanup
  - `cleanup_extras.rs`: Antigravity App window state, web caches, and usage ledger cleanup
  - `usage_ledger.rs`: folding removed sessions into Anti-Power Usage's deleted totals
  - `client_versions.rs`: App, CLI, and VS Code extension versions, plus T3 Code and Magpie installation checks
  - `plugin_install.rs`: download, install, and uninstall Usage Monitor, plus macOS overlay launchers
  - `log_guard.rs`, `task_logs.rs`: manage the bundled `anti-power-log-guard` plugin and compare task log metadata
  - `plugin_links.rs`: patch Anti-Power navigation links into Usage Monitor
  - `vscode_quota_patch.rs`: patch session metrics and quota onto the verified VS Code extension status bar item
  - `sessions.rs`: session Tauri commands and request/response types
- `patcher/src-tauri/src/macos.rs`: exit macOS full screen before hiding the main window
- `patcher/src-tauri/src/updates.rs`: download signed stable updates and install on quit or request
- `patcher/src/`: Vue pages sharing `AppPage.vue`; `SessionViewer.vue` (`sessionTree.ts`, `SessionActions.vue`, and `SessionMessages.vue` with `markdown.ts` and `fileLink.ts`), plus `UsageMonitorPage.vue` and `TaskLogGuard.vue` (shared `PluginRow.vue`)
- `patcher/src/locales/`: `zh-CN` and `en-US` strings
- `.github/workflows/release.yml`: build and sign installers, then generate `latest.json` with `.github/scripts/prepare-release.py`

## Session stores

| Source | Root | Summary index |
|--------|------|---------------|
| Antigravity App / VS Code extension (`antigravity`) | `~/.gemini/antigravity` | `agyhub_summaries_proto.pb` |
| Antigravity CLI (`agy`) | `~/.gemini/antigravity-cli`, `~/.cc-switch/agy/<profile>/antigravity-cli` | `jetbox_summaries_proto.pb` |

Magpie uses shared and per-account `antigravity-cli/` stores (see README), each with its own CLI summary index. Confirm probe IDs per store.

Cleanup targets are identified by store root and UUID. The viewer uses `trajectory_meta.source` for the originating client and matches index-only records across stores by UUID. Under each root, a session can appear in `conversations/`, `brain/`, `annotations/`, `presence/`, `conversation_summaries.db` (summaries, FTS, parents), the summary index, `cache/last_conversations.json`, `cache/conversation_metadata.json`, `history.jsonl` (the Antigravity CLI prompt history), and plugin `sidecar_data/`. Outside the stores, the Antigravity App keeps window state in `app_storage.json`, and CC Switch keeps sync progress in `~/.cc-switch/cc-switch.db` and its backups. The README lists what cleanup removes and what it leaves.

Last checked on macOS against Antigravity App 2.41.1, Antigravity CLI 1.5.32, the VS Code extension 1.14.0, and Usage Monitor 1.6.4. Antigravity IDE (`~/.gemini/antigravity-ide`) is out of scope.

## Cleanup rules

- Refuse session cleanup while the Antigravity App, CLI, VS Code extension, or IDE is running. CC Switch can stay open; retry Usage Monitor cleanup on the next scan after standalone Usage Monitor and UsageMonitorBar (macOS) exit.
- Refuse cleanup when a standard Usage Monitor data directory has a migration archive or protection marker and the source `.db` is missing or empty, and roll back if a new one appears before commit, to preserve source attachments.
- Never follow symlinks inside a store.
- Stage files in `.anti-power-clean-*` and record the commit in the index transaction. After an interruption, restore uncommitted files and finish committed deletions. A scan reports a failed recovery as a warning and still lists sessions.
- Clean each store in one pass per round (one transaction, one FTS rebuild, one `VACUUM`); for App and CLI sessions, retry individually on batch failure unless the error is store-wide.
- Read and export T3 Code (`~/.t3/userdata/providers/antigravity/<profile>/antigravity-acp`) and Magpie sessions. Clear only selected or matching T3 Code indexes after T3 Code exits and the transaction confirms no session data remains.
- Retry Cockpit Tools cleanup from receipts after Cockpit Tools exits, keeping restored sessions.
- Magpie cleanup also requires Magpie to be closed, rechecks confirmed probes in the store transaction, and aborts the batch if any no longer qualifies.
- After a selected deletion succeeds, clear matching index-only records in other sources and previewed leftover indexes, rechecking artifacts, migration archives, protection markers, and (for leftover indexes) prompt history across known local stores before commit.
- Fail without changes when a summary index has an unknown layout.
- Clean data outside the stores after the stores commit via persisted receipts (`.anti-power-extras-*`, `.anti-power-sync-pending`), retrying unfinished work on later scans and reporting failures as warnings.
- Replay receipts once store transactions settle, even if removing a temporary directory fails (reported as a warning).
- Redact the Usage Monitor ledger and optional search index in one transaction, keeping usage and costs, and archive entries as `[Deleted Session]` so search backfill skips their content.
- Redact Usage Monitor `appSource: "ide"` records only when no local copy remains and a deletion receipt lists the ID in `selected_ids` (selected sessions and their nested agents, never leftover-index cleanup or refresh sweeps).
- Nested agent runs (`nesting_depth > 0`) go with their parent. Forks stay.
- List all sessions from the App and CLI stores, including index-only records.

## Build and test

Run in `patcher/`:

```bash
npm install
npm test               # frontend unit tests
npm run build          # type check and frontend build
npm run tauri:dev      # run the app
cd src-tauri && cargo test && cargo clippy --all-targets
```

Tests build synthetic stores in temporary directories. Never run cleanup against a real store in tests.

## Conventions

- Keep code and docs short.
- Keep code comments in English, with one space after the comment marker and no trailing period.
- Keep paired Chinese and English docs (`AGENTS*`, `README*`, `CHANGELOG*`) in sync, using English punctuation in both.
- When a UI change outdates a README screenshot, refresh that view in both languages and themes with sample data; see the [screenshot workflow](docs/guides/release-guide.md#readme-截图).
- Reuse the current `CHANGELOG.md` and `CHANGELOG_ZH.md` entries verbatim in `release-notes.md`; leave published entries as they are.
- The frontend and Tauri read the app version from `patcher/package.json`; keep the crate version in `patcher/src-tauri/Cargo.toml` in sync.
