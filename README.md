<p align="center">
  <img src="docs/assets/images/LOGO.png" alt="Anti-Power" width="120">
</p>

<h1 align="center">Anti-Power</h1>

<p align="center">
  <a href="https://github.com/mikessslxxx/anti-power/releases/latest"><img src="https://img.shields.io/github/v/release/mikessslxxx/anti-power?label=Version&amp;color=blue" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Antigravity_App-2.41.1-green.svg" alt="Antigravity App">
  <img src="https://img.shields.io/badge/Antigravity_CLI-1.5.32-green.svg" alt="Antigravity CLI">
  <a href="https://marketplace.visualstudio.com/items?itemName=google.google-antigravity"><img src="https://img.shields.io/badge/Antigravity_VS_Code-1.14.0-green.svg" alt="Google Antigravity for VS Code 1.14.0"></a>
  <a href="https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest"><img src="https://img.shields.io/badge/Usage_Monitor-1.6.4-green.svg" alt="Usage Monitor 1.6.4"></a>
</p>

<p align="center">
  English | <a href="README_ZH.md">中文</a>
</p>

Browse local sessions from the **Antigravity App**, **CLI** (`agy`), and **VS Code extension** in one place. Expand a session to read subagent findings, export Markdown transcripts or ZIP backups, clean up leftover index entries, or manage Usage Monitor in the sidebar.

[Download the latest release](https://github.com/mikessslxxx/anti-power/releases/latest) · [Installation](#installation) · [What gets cleaned](#what-gets-cleaned)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/sessions-en-dark.png">
  <img src="docs/assets/screenshots/sessions-en.png" alt="T3 Code and Magpie in the sidebar and the Queue subagent's HTTP 429 diagnosis in pulse-rss">
</picture>

*Anti-Power v5.7.1 · macOS · pulse-rss example sessions*

## Features

- Lists sessions from the Antigravity App and VS Code extension (both in `~/.gemini/antigravity`) and the Antigravity CLI (`~/.gemini/antigravity-cli`), plus CC Switch profiles under `~/.cc-switch/agy/<profile>/antigravity-cli`
- Searches by title, project, or session ID, filters by source (with detected client versions), and views messages
- Filters subagent sessions, opens their parent or root session in the same store, and views or exports their final report
- Labels **Fork** sessions, links them to their source in the same store (or shows the source ID if missing), and lists direct forks on the source
- Exports one or more sessions as Markdown transcripts or ZIP backups with attachments (saved to Downloads by default, or a remembered custom folder)
- Deletes single or multiple sessions and reports the outcome for each
- Marks **Index only** records in the session list; choose **Open full session** in details when only one full copy shares the same ID
- Reads and exports Antigravity sessions from T3 Code and Magpie in the sidebar; full sessions stay read-only
- Previews and clears empty Magpie model probes by storage directory
- Finds large logs and their sessions with [Task log guard](#task-log-guard) on earlier or unknown App versions

Session storage checked on macOS with Antigravity App 2.41.1, Antigravity CLI 1.5.32, and Google Antigravity for VS Code (`google.google-antigravity`) 1.14.0. The Windows and Linux builds are untested. Antigravity IDE (`~/.gemini/antigravity-ide`) is not supported.

## Installation

Download an installer from [Releases](https://github.com/mikessslxxx/anti-power/releases):

- **Windows**: `anti-power-windows.exe`
- **macOS (Universal)**: `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: `anti-power-linux.AppImage`

Install prereleases and upgrades from v5.6.6 or earlier manually. From v5.7.0 onward, Anti-Power checks for stable releases at startup and every 24 hours. It downloads updates in the background, verifies the signature and version, and installs on quit (hiding or minimizing the window keeps the app running). Open **About** to check manually, track the download, and choose **Update and quit** or **Update and restart**.

Running from source requires Node.js 22.12+ and Rust 1.95+:

```bash
cd patcher
npm install
npm run tauri:dev
```

## Export and migration

For batch export, check sessions and choose a format under **Export** at the bottom of the list. Each session saves to its own file (duplicate names are numbered); index-only and title-only records are skipped, and Markdown also skips empty sessions. Failures do not stop the rest; expand the result for reasons, or click **Cancel** to stop after the current session.

Markdown includes full user and assistant messages with timestamps. ZIP preserves session IDs and bundles database snapshots, annotations, summary indexes, session caches, and `brain/<id>/` attachments for the session and its nested agents; export forks separately, and check `manifest.json` for skipped symlinks.

To restore on another machine, quit Antigravity clients and place the archived `antigravity/` or `antigravity-cli/` directory into an empty target under `~/.gemini/` (or `~/.cc-switch/agy/<profile>/` for CLI profiles); overwriting an existing store replaces its summary catalog. Move workspace files separately and adjust absolute paths from the original machine.

## What gets cleaned

Cleanup removes the following data by source and session ID:

| Location | Content |
|----------|---------|
| `conversations/<id>.db` with `-wal`, `-shm`, `-journal`, and `<id>.pb` | Conversation data |
| `brain/<id>/` | Logs and artifacts |
| `annotations/<id>.pbtxt`, `presence/<id>.lock` | Annotations and presence lock |
| `conversation_summaries.db` | Summaries, full-text index, parent links |
| `agyhub_summaries_proto.pb`, `jetbox_summaries_proto.pb` | Summary index |
| `cache/last_conversations.json`, `cache/conversation_metadata.json` | Recent sessions and cached summaries |
| `history.jsonl` | Session entries in the Antigravity CLI prompt history |
| `sidecar_data/<plugin>/<panel>/events/*.json` | Plugin sidecar events |
| `sidecar_data/<plugin>/<panel>/logs/sidecar.log` | Log lines for the deleted session |
| `app_storage.json` in the Antigravity App data folder | Window layout and side panel state |
| `ledger.json` under `sidecar_data/anti-power-usage/` | Legacy Anti-Power Usage totals for the session, folded into "Deleted sessions" |

- Subagents indexed with a parent and nesting depth are deleted and backed up with the parent; those linked only to a root session must be selected separately. Sessions created by `/fork` are kept.
- Lists IDs and asks again if more subagents or indexes appear after confirmation.
- Deleting a complete session (including subagents deleted with it) also clears matching index-only records in other sources, except records that still hold session data. When several sources have complete copies, select each one.
- Scans known local stores before deletion for leftover indexes with no session files, attachments, prompt history, or migration archive, showing the count in the confirmation and clearing them once deletion succeeds (skipped if the check cannot finish).
- Refuses to delete source leftovers when the source `.db` is missing or empty and a standard Usage Monitor data directory still holds a migration archive or protection marker, keeping attachments for migrated sessions (for custom `--data-dir` paths, confirm attachments are unused before deleting).
- The Antigravity App data folder is `~/Library/Application Support/Antigravity` on macOS, `%APPDATA%\Antigravity` on Windows, and `~/.config/Antigravity` on Linux.
- Runtime logs (`log/`) and files written to `/tmp` or project folders are left untouched.
- Compacts `conversation_summaries.db` after cleanup to clear deleted-row fragments (deferred if another tool is reading it). Deleted files are not wiped at the disk level.

For App and CLI indexes, the list shows the store next to **Index only** and infers the originating client from matching full copies (or **Unknown origin** if missing or conflicting).

In **Options**, **Hide empty and background records** is on by default and affects only the list and sidebar counts. It hides index-only records, verified empty sessions, T3 Code title-only entries and temporary text generation requests, and Magpie model probes, automatic titles, and input suggestions. Clear the option or search by full session ID to see them. The cleanup options below it are off by default, and each choice is remembered separately.

Across all sources, a standalone session is hidden as empty only when its summary, database, history, and attachments are all empty, regardless of workspace name. A missing transcript alone leaves it visible.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/options-en-dark.png">
  <img src="docs/assets/screenshots/options-en.png" width="271" alt="Display filter, session cleanup options, and the separate action for Magpie model probes">
</picture>

- **Antigravity App web cache**: empties `Cache/` and `Code Cache/` in the Antigravity App data folder. These shared folders may hold session IDs; the app rebuilds them, so the next launch is a little slower.
- **Usage Monitor session records**: once no local copy remains (including in T3 Code or Magpie), clears titles, prompts, CLI history titles, and Usage Monitor 1.6.4 search entries (workspace paths and artifact names) from the SQLite ledger, JSON migration backup, and legacy cache for deleted App/CLI and selected VS Code extension sessions (with nested agents), keeping usage and cost history. Quit Antigravity clients, standalone Usage Monitor, and UsageMonitorBar on macOS, then click **Refresh** to finish cleanup. With this option selected, refreshing also clears records of previously deleted App and CLI sessions.
- **CC Switch session records**: removes sync progress (`session_log_sync`) from `cc-switch.db` and `backups/*.db` under `~/.cc-switch/` for selected sessions and sessions with no trace left in their source, then compacts each database (skipping the live database while CC Switch is open; refresh after it exits to recheck). Usage and cost history contains no conversation text and is kept.
- **Cockpit Tools session records**: clears IDs, usage, and titles by store from the v6 SQLite cache under `~/.cockpit_tools/antigravity_token_usage` or legacy `~/.antigravity_cockpit` (default App/CLI stores and T3 Code profiles), keeping account quota history and settings. Quit Cockpit Tools and click **Refresh** to retry.

Cockpit Tools recalculates usage from local sessions, so deleting a session can lower past token totals after a rescan even with this option off.

Once deletion commits, cleanup continues for app data, Usage Monitor, CC Switch, and Cockpit Tools even if a temporary folder remains; later scans retry reported failures (including user-owned read-only temporary folders from earlier releases on macOS and Linux).

Quit the Antigravity App, CLI, and any VS Code window running the extension before deleting; cleanup is also refused while Antigravity IDE is running. When blocked, Anti-Power reports the blocking process names and PIDs. Deletion cannot be undone.

Click **Refresh** to clear previous action banners and keep only issues from the new scan.

On macOS, opening session management or clicking **Refresh** checks for `agy` processes left by the VS Code extension; if VS Code stays open after a window closes, only processes that have lost their extension host and have no connected clients are listed. On supported macOS versions, selecting **Stop background process** and confirming rechecks the process identity and requests shutdown only if no clients are connected (tasks still running in that process may be interrupted).

If cleanup is interrupted, quit any running Antigravity clients and reopen Anti-Power or refresh the session list: Anti-Power finalizes committed deletions and restores uncommitted ones, or shows a notice above the list if recovery fails.

### T3 Code and Magpie sessions

Anti-Power detects installed **T3 Code** and **Magpie** apps at startup and on **Refresh**, listing them in the sidebar even before their first session. **All** includes both. Matching IDs in different profiles stay separate.

Batch exports include full read-only sessions. Markdown requires a readable transcript, and a ZIP backup needs the original `.db` or `.pb`. Batch deletion skips read-only records and shows the skipped count before you confirm. If every selected record is read-only, the batch bar shows **Read-only** and hides the delete button.

T3 Code reads `~/.t3/userdata/providers/antigravity/<profile>/antigravity-acp` (an absolute `T3CODE_HOME` inside your home directory can replace `~/.t3`). Title-only records stay read-only, and you can reveal the remaining annotation file. Quit T3 Code before clearing selected index-only rows or matching indexes shown in the deletion preview; cleanup preserves unrelated T3 Code indexes, full sessions, subagent trees with local data, and plugin events and logs.

### Magpie model probes

Records in the Magpie list are read-only. Quit Magpie and Antigravity clients, then select **Clean Magpie model probes** in **Options**. After you confirm the directories and counts, Anti-Power rechecks each store. It permanently removes an empty probe and its index only when the workspace name is `agy-models-*` or `magpie-agy-models-*` (6 ASCII letters or digits). Other empty sessions, regular sessions, automatic title and suggestion requests, and their indexes stay intact.

Under `XDG_STATE_HOME` (default `~/.local/state`), Anti-Power looks for `antigravity-cli/` in `agy-bridge/accounts/<account>/.gemini/`, `agy-bridge/agy-home/`, and the older `magpie-agy-bridge/agy-home/`. If `AGY_BRIDGE_GEMINI_DIR` points to a custom absolute path, only its `antigravity-cli/` is used.

## Task log guard

[Antigravity App 2.40.1](https://antigravity.google/docs/changelog/#rel-hub-2.40.1) reduced background disk writes during active sessions and long-running commands. On startup or refresh, Anti-Power hides this page on App 2.40.1+ and auto-uninstalls the unmodified bundled plugin (restart running clients to unload it), leaving the folder untouched with a warning if it contains edits, unknown files, or symlinks. Earlier or unknown App versions keep their settings and sidebar entry.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/guard-en-dark.png">
  <img src="docs/assets/screenshots/guard-en.png" alt="Task log guard with read-only checks and two optional protection modes">
</picture>

On earlier versions, even with `head -n`, one long line can inflate a background task log. Further output can trigger [repeated full rewrites](https://discuss.ai.google.dev/t/antigravity-is-about-to-kill-my-ssd/208954). Open **Task log guard** in the sidebar to check for large logs.

- **Read-only** (default): opening the page or clicking **Refresh** compares log sizes and modification times two seconds apart across App, CLI, and CC Switch profiles. Logs reaching 5 MiB are listed, changed logs first; use **Find session** and cancel excessive output in the original client. Requires no plugin and does not measure SSD writes.
- **Gentle protection** (recommended): installs [rules](patcher/src-tauri/anti-power-log-guard/rules/AGENTS.md) suggesting narrower searches and bounded previews. No command interception or Node.js required.
- **Strict protection**: after confirmation, adds a [PreToolUse hook](https://antigravity.google/docs/hooks/) that runs Node.js before each `run_command` call to block high-output searches and streams such as `tail -f`. May block valid commands or miss risky ones, and cannot stop running tasks or limit database writes.

Switching to gentle removes the hook, and uninstalling restores read-only mode. Anti-Power preserves unknown or modified files in `~/.gemini/config/plugins/anti-power-log-guard`. After changes, restart the client and check **Customizations → Installed** or `/hooks` in the CLI.

## Usage Monitor

Use the **Usage Monitor** page in the sidebar to install the latest official [Usage Monitor release](https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest) into `~/.gemini/config/plugins/usage-monitor`, or uninstall it. Enable the plugin in Antigravity under **Customizations → Installed** to view cache hit rates and account quotas. Before uninstalling, turn off the CLI status line and the `#usage` hook in Usage Monitor if you enabled them.

On macOS, if you installed UsageMonitorBar, run `node ~/.gemini/config/plugins/usage-monitor/sidecars/panel/macos-menubar.mjs uninstall` (pass the same `--app-dir` if customized) before uninstalling the plugin to remove the menu bar app and its login item.

Installation adds two Anti-Power buttons to the official plugin. The panel header opens the current local session, and **Control Center → General** opens the **Usage Monitor** page. The built-in ZIP updater reapplies the buttons. If the plugin code no longer matches the patch, installation and updates skip the buttons without affecting the plugin. If a ZIP update removed the buttons, click **Update navigation patch** and restart the plugin.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/monitor-en-dark.png">
  <img src="docs/assets/screenshots/monitor-en.png" alt="Usage Monitor 1.6.4 with the Update navigation patch button and VS Code status bar monitoring enabled">
</picture>

On macOS, quit Antigravity and choose **Launch Antigravity with debugging** to use the top bar or composer overlay.

VS Code supports two independent options:

- The quota capsule requires Usage Monitor v1.5.7 or later. Fully restart VS Code after first enabling its debugging port. When Usage Monitor detects the active port, it attaches the capsule beside the Antigravity composer by default, and the panel header button opens the current session.
- **Enable status bar monitoring** supports the verified Google Antigravity for VS Code 1.13.0 and 1.14.0 builds. The status bar shows output speed, time to first token, and context usage for the latest completed call in the active chat, or the lowest remaining quota when session metrics are unavailable. Hover to see quota and reset times for each pool. Reload affected VS Code windows after applying, updating, or restoring.

If you installed Anti-Power Usage with v5.1–5.2, uninstall it with the older version first to restore its CLI status line. Its ledger stays on disk and is not imported by Usage Monitor.

## Legacy patches

Google Antigravity now renders LaTeX and Mermaid natively, so the patches were removed. [v4.0.0](https://github.com/mikessslxxx/anti-power/releases/tag/v4.0.0) is the last release that includes them and supports up to Antigravity IDE v2.0.6.

## Documentation

- Changelog: [CHANGELOG.md](CHANGELOG.md)
- Release guide: [release-guide.md](docs/guides/release-guide.md)

## Contributing

Issues and pull requests are welcome.

## Acknowledgments

- [@daoif](https://github.com/daoif) (original author)
- [@syanle](https://github.com/syanle)
- [@Sophomoresty](https://github.com/Sophomoresty)
- [@Wusir7355608](https://github.com/Wusir7355608)
- [@aiaiads](https://github.com/aiaiads)
- Community link: [LINUX DO](https://linux.do/)

## License

[GPL-3.0](LICENSE). v5.0.1 and earlier were released under the MIT License; that notice is kept in [LICENSE-MIT](LICENSE-MIT).
