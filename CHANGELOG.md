# Changelog

English | [中文](CHANGELOG_ZH.md)

---

## v5.7.2 (2026-12-19)

### VS Code and Usage Monitor
- Fix the VS Code status bar showing metrics from an earlier call when a long conversation returns partial steps. If status bar monitoring is enabled, choose **Update status bar patch** in **Usage Monitor** and reload the VS Code window
- Verify installation, navigation patching, and session record cleanup with Usage Monitor 1.6.5, including a ZIP upgrade from 1.6.4

### Antigravity compatibility
- Check session storage on macOS with Antigravity App 2.42.0, CLI 1.6.1, and the VS Code extension 1.14.0
- Remove the **Task log guard** page and log scans. On startup, Anti-Power deletes the `anti-power-log-guard` plugin directory, including edited files; back up custom rules before upgrading

---

## v5.7.1 (2026-12-17)

### Session management
- Hide verified empty sessions from all sources by default, regardless of workspace name. A missing transcript alone leaves a session visible. Clear the filter in **Options** or search by full session ID to see hidden records
- Fix newer Magpie model probes appearing in the list and sidebar counts. Cleanup rechecks both workspace naming formats and session contents, preserving other empty sessions

### Task log guard
- Hide **Task log guard** on Antigravity App 2.40.1+ and automatically uninstall the unmodified bundled plugin. Keep the page and settings on earlier or unknown App versions

### Compatibility
- Check session storage on macOS with Antigravity App 2.41.1, CLI 1.5.32, and the VS Code extension 1.14.0. Verify installation and navigation patching with Usage Monitor 1.6.4

---

## v5.7.0 (2026-12-15)

### App updates
- When upgrading from v5.6.6 or earlier, install v5.7.0 manually. Anti-Power downloads future stable releases in the background, verifies the signature and version, and installs them on quit
- Open **About** to track the download and choose **Update and quit** or **Update and restart**. Hiding or minimizing the window keeps the app running and postpones installation

### Session management
- Browse and export Antigravity sessions from T3 Code and Magpie in the sidebar. Matching IDs across profiles or accounts appear separately. Full sessions are read-only
- Hide index-only records, title-only T3 Code entries, and both apps' background requests (such as automatic titles and input suggestions) from the list and sidebar counts by default. Clear **Hide empty and background records** in **Options** or search by full session ID to see them
- Clear selected or matching T3 Code indexes. Review the number of empty Magpie model probes in each store before cleanup
- Speed up filtering and selection in large lists, reduce redraws in long conversations, and check indexes across stores faster before batch deletion
- Fix intermittent cleanup lock conflicts after concurrent reads. Preserve matching indexes when a Token Monitor cache directory and session ID differ only in case

### Plugins and cleanup
- Add **Task log guard** to find task logs of 5 MiB or more and open their sessions. Checks are read-only by default, with optional gentle rules or a strict command hook
- Rename Usage Monitor to **用量监控** in the Chinese interface. Optional session cleanup removes matching search entries in Usage Monitor 1.6.4 once no local copy remains, preserving usage and cost history. Titles and prompts stay intact while T3 Code or Magpie still holds a copy
- Optionally clear cached session records in Cockpit Tools v6 by source when deleting sessions, preserving account quota history and settings

### Interface and compatibility
- Widen the transcript and keep messages visible below long titles. Compact the sidebar and session actions in narrow windows while keeping deletion and export progress visible
- Fix an intermittent black screen when closing a full-screen window on macOS
- Check session storage on macOS with Antigravity App 2.40.1, CLI 1.5.30, and the VS Code extension 1.14.0

---

## v5.7.0-rc.2 (2026-12-15)

### Session management
- Fix missing Magpie sessions in per-account stores; keep matching IDs across accounts separate when browsing and exporting, and list per-store probe counts in the cleanup confirmation
- Hide index-only records, title-only T3 Code entries, and Magpie background requests by default (updating sidebar counts); clear **Hide empty and background records** in **Options** to show them, or search by full session ID
- Remove the **Read-only** and **Index only** badges from session details (keeping **Index only** in the list); when all selected records are read-only, the batch bar shows **Read-only** while full sessions remain exportable
- Speed up batch deletion previews for sessions with matching indexes in other stores, and reduce redraws when browsing large session lists and long conversations
- Fix intermittent cleanup lock conflicts after concurrent reads

### macOS
- Fix an intermittent black screen when closing a full-screen window by leaving full screen before hiding

---

## v5.7.0-rc.1 (2026-12-14)

### Session management
- Speed up filtering and selection in large lists, and scan plugin logs once per batch deletion
- Preserve matching indexes when the Token Monitor cache directory name and session ID differ only in case
- Align cleanup labels and order, and remove the RPC usage cache option

### Interface
- Simplify **About** and show update progress alongside the version
- Widen the transcript and keep messages visible below long titles
- Sync compact mode across the sidebar, source filters, and session actions, keeping deletion and export progress visible
- Use a single color for the app symbol and pause the animated background when the window is hidden

---

## v5.7.0-beta.3 (2026-12-14)

### App updates
- Install this beta manually. Anti-Power will download future stable releases in the background, verify the signature and version, and install them on quit
- Open **About** to track the download and choose **Update and quit** or **Update and restart**

### Interface
- Move T3 Code and Magpie to the sidebar and show only installed apps
- Keep session filters on one line in narrow windows and clear searches with one click

---

## v5.7.0-beta.2 (2026-12-14)

### Session management
- Browse and export Antigravity sessions from T3 Code and Magpie. Clear selected or matching T3 Code indexes while keeping full sessions
- Optionally remove source-specific Cockpit Tools session cache entries and local RPC usage files when deleting sessions
- Keep Usage Monitor titles and prompts while a copy of the session remains in T3 Code or Magpie
- Clear matching search entries in Usage Monitor 1.6.4 while keeping usage and costs. On macOS, quit UsageMonitorBar and click **Refresh** to resume cleanup
- Check session storage on macOS with Antigravity CLI 1.5.30

---

## v5.7.0-beta.1 (2026-12-13)

### Plugins
- Use **用量监控** for Usage Monitor in the Chinese interface
- Add **Task log guard** to find large logs and their sessions, read-only by default, with optional gentle rules or a strict command hook

---

## v5.6.6 (2026-12-12)

### Session management
- Export selected sessions as Markdown transcripts or ZIP backups, one file per session (duplicate names are numbered). Cancel mid-batch or review why individual sessions were skipped or failed
- Label **Fork** sessions and navigate between a source session and its direct forks. If the source is missing, the fork still shows its source ID
- Clear previous action results on **Refresh** while keeping notices that still need attention. Hover over the sidebar session count to see what it includes

### Clients and plugin
- Detect leftover `agy` processes on macOS when a window closes while VS Code stays open (listing only processes without an extension host or connected clients)
- Show the VS Code extension version even when the extension ID uses different capitalization
- Check session storage on macOS with Antigravity App 2.40.0, CLI 1.5.29, and the VS Code extension 1.14.0; verify compatibility with Usage Monitor 1.6.2

---

## v5.6.5 (2026-12-07)

### Usage Monitor
- Support 1.6.1 and retain compatibility with 1.5.9. Panel navigation buttons survive built-in ZIP updates and can be restored with **Update navigation patch**
- Clear cached titles used by CLI history when cleaning deleted sessions, preserving usage and cost history
- Remind to turn off any enabled CLI status line or `#usage` hook before uninstalling

---

## v5.6.4 (2026-12-05)

### Session cleanup
- Fix leftover staging directories on macOS and Linux when a session contains read-only subdirectories. Refresh the session list after upgrading to clear earlier leftovers

### Clients and plugin
- Verify compatibility on macOS with Antigravity App 2.38.0, CLI 1.5.24, and the VS Code extension 1.14.0
- Support Usage Monitor 1.5.9. Clearing session records also removes cached remote incremental-scan metadata while keeping usage and cost history

---

## v5.6.3 (2026-12-04)

### Usage Monitor and VS Code
- Support Google Antigravity for VS Code 1.14.0 alongside 1.13.0 in **Enable status bar monitoring** (session management verified on macOS)
- Remove **Launch VS Code with quota capsule** now that Usage Monitor attaches automatically via VS Code's debugging port. Show the extension version and status bar controls separately for VS Code and VS Code Insiders

### Interface
- On macOS, hide the main window on close and reopen it from the Dock; on Windows and Linux, minimize it from the title bar close button

---

## v5.6.2 (2026-12-03)

### Session cleanup and recovery
- Recover committed messages still in SQLite's WAL after an interrupted deletion; keep any newer database or WAL alongside the recovery backup
- Recognize forks recorded only in a session database during parent deletion or Magpie probe cleanup; if a child's fork status cannot be verified, skip that branch and continue
- Keep index-only sessions attached to a skipped branch after preview; reject conflicting UUID spellings before moving files, including on individual retries
- Keep prompts when a history line names multiple sessions; protect migrated attachments when a Usage Monitor archive or marker exists and the source database is missing, empty, or truncated during cleanup

### Session browsing and ZIP export
- Preserve summary row IDs and search triggers in ZIP backups so restored edits update full-text search; fail export on external trigger dependencies or case-colliding filenames
- Open CLI session links in the requested CC Switch profile; reset message expansion and copy feedback when switching transcripts, and open external links in the system browser

### Usage Monitor and VS Code
- Redact titles and prompts from readable Usage Monitor records despite damaged cache entries; retry ledger cleanup once an invalid revision is repaired
- Restore the previous Usage Monitor navigation patch on update failure; clear stale quota and session status when switching VS Code chats or accounts, and support updating or uninstalling the previous status bar patch

---

## v5.6.1 (2026-12-02)

### Session cleanup
- Keep leftover indexes when any known store still holds prompts for the session, including prompts written after preview
- Recheck the summary database and staged files before commit; on Unix, database identity checks keep SQLite's write lock intact
- Recover unaffected files after an interrupted deletion, keeping both copies when a replacement cannot be identified; support cleanup on volumes without hard links
- Limit Magpie cleanup to the confirmed store, recognizing JSON-escaped IDs in prompt history and rechecking that probes stay empty before commit
- On macOS, leave a VS Code background process running when its connection info is incomplete

### Session browsing and export
- Match indexes to session files case-insensitively; empty placeholders or presence locks no longer create duplicate rows, and non-empty SQLite files with zero steps can be selected for deletion
- List readable sessions and show the failing path when a catalog, cache, or CC Switch profile cannot be read; scans and transcript reads respect cleanup locks
- Preserve session filename casing and raw prompt-history bytes in ZIP exports; report failed database snapshots, unsupported attachment types, and files modified during copy

### Usage records
- Preserve window state for sessions with another local copy; when cleaning Usage Monitor, clear VS Code titles and prompts only for sessions removed from selected stores and their nested agents
- Clean readable data while retrying damaged Usage Monitor records, busy ledger checkpoints, and unreadable CC Switch backups; retrying a legacy usage ledger preserves fractional totals without double-counting

### Usage Monitor and VS Code
- Concurrent installs publish one complete plugin, and interrupted uninstalls preserve local plugin data; add a total download timeout and a ZIP entry limit
- Resume interrupted navigation-patch refreshes and roll back failed edits during built-in updates; the VS Code status bar patch checks its insertion point, cancels stale requests, and cleans up timers and callbacks when disabled

### Interface
- Open the latest session link received during a scan and ignore stale transcript responses after switching sessions; a failed post-delete refresh clears stale rows while keeping pending notices
- Show subagent details when the origin record is missing, and render deeply nested session trees without overflowing the call stack
- Keep plugin action results across page switches; closing **About** cancels its update check, and window resize and copy feedback reflect the latest action

---

## v5.6.0 (2026-12-01)

### Session cleanup
- Preview nested subagents and related index-only records in other sources before deletion, asking again if more appear after confirmation
- Fix incomplete deletions or stalled follow-up cleanup when `history.jsonl` has damaged rows, while keeping identifiable rows from other sessions
- Unrelated malformed caches or indexes (window state, CC Switch, Usage Monitor) and single damaged cleanup records no longer block remaining cleanup
- Interrupted cleanup recovery restores session files before reporting cache conflicts; a leftover temporary folder no longer blocks new deletions
- Warn when a store or CC Switch profile cannot be read while still listing other sessions; also report cleanup recovery and Magpie lookup errors
- Honor Usage Monitor migration protection markers inside CC Switch profiles so referenced source attachments are not deleted
- List sessions remaining only in the parent-child index as index-only records

### Usage records
- Keep Usage Monitor titles and prompts on refresh for sessions still indexed by the legacy Antigravity IDE

### Session export
- Damaged history rows from other sessions (including non-UTF-8 bytes) no longer break ZIP exports, while damage in the selected session is reported; exports and deletions now match session IDs case-insensitively

### Usage Monitor
- Skip the Anti-Power buttons with a notice if the navigation patch no longer matches upstream code, without blocking installs or built-in updates; button script errors no longer affect the panel
- Use separate connect and read timeouts for downloads to improve installation on slow networks
- Uninstalling no longer fails if a temporary folder cannot be removed; leftovers are cleaned up on the next install or uninstall
- Localize the uninstall confirmation buttons

### Interface
- Nest collapsible subagents under their parent session with filtering, final report viewing and export, parent/root navigation, and subagent shortcuts; source tabs become a segmented control
- Render `file://` links to network shares as plain text and recheck local paths before opening, preventing credential leaks on Windows
- Hide the unusable **Show in file manager** button for index-only sessions
- Clear stale warnings and pending notices when a refresh fails
- **Download** in **About** now opens the latest release page

### Build
- Lock the Vite dev port to avoid loading another service; verify release tag versions, default workflow permissions to read-only, standardize LF endings, and add `npm test`

---

## v5.5.2 (2026-11-30)

### Session cleanup
- On macOS, opening session management or clicking **Refresh** shows the PIDs of Antigravity background processes left after VS Code quits. On supported macOS versions, select **Stop background process** and confirm. Anti-Power checks process identity and client connections before requesting shutdown, then refreshes the list
- Show the names and PIDs of processes that block session deletion

---

## v5.5.1 (2026-11-29)

### Session cleanup
- Show the number of leftover index entries cleared alongside a deletion. If a temporary folder cannot be removed after commit, count the sessions as deleted, report the remaining folder, and continue follow-up cleanup
- Fix false CLI-running warnings that could block recovery or cache cleanup while Anti-Power checked `agy --version`
- Defer incoming `antipower://` session links while previewing, confirming, or deleting sessions, opening the latest one afterward

### Usage records
- With **Usage Monitor session history** enabled, deleting a VS Code extension session also clears titles and prompts for it and its deleted nested agents once no local copy remains, keeping usage and costs
- Handle truncated emoji in titles or prompts when cleaning the Usage Monitor cache or ledger and the legacy Anti-Power Usage ledger
- Ignore symlinked CC Switch profiles when no legacy Anti-Power Usage ledger exists, while still retrying on later scans if a profile is temporarily unreadable
- On Linux, recognize Usage Monitor running under Node.js when its process name is `MainThread`, so cache cleanup waits for it to exit

### macOS exports and launchers
- Fix saving Markdown and ZIP exports to exFAT folders without overwriting existing files or leaving empty files on failure
- Detect already-running VS Code or Antigravity instances in the overlay launcher when Anti-Power is started from their integrated terminal

---

## v5.5.0 (2026-11-29)

### Session export
- Add **Export session** in session details to save a Markdown transcript or a portable ZIP backup of the session, nested agents, indexes, and attachments (`manifest.json` lists skipped symlinks)
- Save exports to the system Downloads folder by default, with a remembered custom folder option

### Sessions and interface
- Identify Google Antigravity for VS Code sessions, show the installed extension version in the source filter, and open extension sessions from Usage Monitor links (verified with 1.13.0 on macOS)
- Show each index-only record's store, infer its origin from matching complete copies ("Unknown origin" when missing or conflicting), and add **Open full session**
- Fall back to the compact `transcript.jsonl` log when the full transcript is missing or empty
- Default new installs to the light theme; refine toolbar wrapping, with a minimum window size of 720 × 460
- Add sidebar navigation, move Usage Monitor to its own page, and move cleanup options and Magpie cleanup into the toolbar **Options** menu
- Show session counts on source filters, and group the session list into Today, Yesterday, Last 7 days, and Earlier with summaries

### VS Code usage monitoring
- Open the current local VS Code session using the **Anti-Power** button in Usage Monitor v1.5.7. Existing installations can update the navigation patch
- Add status bar monitoring for the verified Google Antigravity for VS Code 1.13.0 build, showing output speed, time to first token, and context usage for the current chat, with pool quotas and reset times on hover
- Launch VS Code on macOS from Anti-Power with the chat quota capsule (requires Usage Monitor v1.5.7 or later)

---

## v5.4.3 (2026-11-27)

### Session cleanup
- Recognize `.protected.json` markers left by Usage Monitor 1.5.6 after pruning migration archives, refusing to delete source leftovers and skipping their leftover indexes so migrated sessions keep their attachments

---

## v5.4.2 (2026-11-25)

### Session cleanup
- Support Usage Monitor 1.5.5's SQLite ledger and JSON migration backup, clearing titles and prompts for deleted sessions while keeping usage and costs
- Select **Usage Monitor session history** and click **Refresh** to clean up previously deleted sessions

---

## v5.4.1 (2026-11-24)

### Session cleanup
- Add **Clean Magpie model probes** to preview and batch-delete empty probe sessions and their indexes from Magpie's separate agy store, keeping regular sessions
- Use the separate store configured in `AGY_BRIDGE_GEMINI_DIR` when set, or Magpie's default location otherwise

### Interface
- Align the Magpie cleanup and Refresh buttons on the right; wrap cleanup options in narrow windows, with a minimum window size of 640 × 460

---

## v5.4.0 (2026-11-24)

### Interface
- Redesign the window with a toolbar above two cards and a navy, rust, and bronze palette across dark and light themes
- Switch session sources with a segmented control showing installed App and CLI versions, and list each session's source, time, and project under its title; add a toggle to hide index-only sessions (full-ID search still shows matches)
- Reveal the project directory and session file in the file manager from session details

### Conversation view
- Render assistant replies as Markdown (headings, lists, task lists, tables, code blocks); show raw HTML as text and never load remote images
- Render local file links as chips that reveal in the file manager, and open web links in the system browser
- Show user messages as right-aligned bubbles and group consecutive replies; collapse long messages by default and offer a jump to the latest message when scrolled away

### Session cleanup
- Clear matching index-only records in other sources after deleting a complete session, and clear confirmed leftover indexes that have no session files, attachments, or migration archive in any local source
- Refuse to delete source leftovers after a full Usage Monitor migration so migrated sessions keep their attachments; archives from failed moves do not block deletion, and custom `--data-dir` paths are not checked

---

## v5.3.0 (2026-11-22)

### Usage Monitor
- Install or uninstall the latest official [Usage Monitor](https://github.com/yuhuan-dev/antigravity-usage-monitor) release from GitHub via the title bar dialog; enable it under **Customizations → Installed** in Antigravity to view cache hit rates and 5-hour/weekly quotas
- Add two Anti-Power buttons to the official plugin on install: the panel header opens the current local session, and Settings opens the **Usage Monitor** dialog; the built-in ZIP updater reapplies them
- Keep settings and usage history in Antigravity's data directory on uninstall; back up the plugin folder and report its path when it contains a Git checkout or local plugin data
- When switching from v5.1–5.2, uninstall Anti-Power Usage with the older Anti-Power first to restore its CLI status line; the existing ledger stays on disk and is not imported

### Session cleanup
- Add an optional **Usage Monitor session history** cleanup that clears cached titles and prompts for sessions with no local copy left while preserving token counts and costs, removing the entry when the installed plugin has a matching independent usage record

---

## v5.2.1 (2026-11-22)

### Anti-Power Usage
- Fix the missing title-bar usage strip in the Antigravity App: each window's upper-right corner shows the current conversation's output speed, time to first token, and context usage, following conversation switches and staying visible with the side panel closed
- Keep the current conversation's latest measured speed and first-token latency in the CLI status line, showing the activity state until speed is available; skip uninitialized SQLite files to avoid lock contention

---

## v5.2.0 (2026-11-22)

### Anti-Power Usage
- Fix a blank side panel in the Antigravity App; narrow panels show session and request details as labeled fields, and charts resize with the panel
- Show the latest request's speed, time to first token, and context utilization in the session strip; expand for used tokens, window limit, and category breakdown (accounting for retained content and summary after compaction)
- Center the same three metrics in the Antigravity CLI footer between the shortcut hint and the active mode, model, and effort; on macOS and Linux, installing configures an existing CLI profile unless another or disabled status line is set (opt in to replace, restored on uninstall)

### Client versions and launch options
- Show detected Antigravity App and Antigravity CLI versions in the session source selector
- Add **Launch Antigravity with debugging** on macOS: quit the app and launch with a random loopback debugging port for desktop overlays (the side panel and CLI status line work without it)

---

## v5.1.0 (2026-11-22)

### Usage Plugin
- Bundle **Anti-Power Usage**: install, upgrade, uninstall, or update prices from the title bar dialog, then enable under **Customizations → Installed** in the Antigravity App; uninstalling preserves recorded usage
- Collect local requests in the background and view token usage, cache hit rate, and estimated cost by date, model, source, or session; open a session to inspect each turn's prompt, reply, thinking, tool calls, time to first token, and output speed (content is read on demand from local stores)
- Count multiple local copies of a session once, and fold recorded usage and cost into anonymous "Deleted sessions" totals after the last copy is deleted (or confirmed missing for 60 seconds)

### Session Cleanup
- **CC Switch sync records** also clears leftover sync cursors for sessions already gone from local stores across the main database and backups (preserving usage and cost history), and works while CC Switch is open (refresh after it exits to finish verification)
- Reopening Anti-Power or refreshing the session list retries any unfinished window state, usage ledger, cache, or sync cleanup

### License
- Switch to GPL-3.0-only starting with v5.1.0; the MIT notice for v5.0.1 and earlier stays in `LICENSE-MIT`, and upstream plugin credits are in `plugin/NOTICE.md`

---

## v5.0.1 (2026-11-20)

### New Features
- Deleting a session also removes its plugin `sidecar_data/` events, Usage Monitor cache entry, and matching log lines as part of the same recoverable cleanup
- Also removes the session's window layout and side panel state from the Antigravity App's `app_storage.json`
- Two new options, off by default and remembered:
  - **CC Switch sync records**: removes session file sync progress from `cc-switch.db` and `backups/*.db` under `~/.cc-switch/`, keeping usage and cost history (quit CC Switch first)
  - **Antigravity App browser cache**: empties `Cache/` and `Code Cache/`, which can hold session IDs and are rebuilt automatically
- If app data or CC Switch cleanup fails, the session stays deleted and the result lists what was not cleaned

---

## v5.0.0 (2026-11-19)

### New Features
- Anti-Power is now a local session manager for the Antigravity App and the Antigravity CLI (`agy`): browse, search, and delete single or multiple sessions
- Scoped cleanup removes conversation data, logs, annotations, presence lock, summary database rows, full-text index (with FTS5 rebuild, database compaction, and WAL checkpoint), protobuf summary index entries, recent-session/summary caches, and Antigravity CLI prompt history entries for one source and session ID, so CC Switch no longer lists the session
- Automatic recovery for interrupted cleanups: reopening the app or refreshing the list finalizes committed deletions and restores uncommitted ones
- Lists and cleans index-only leftovers, including records present only in the protobuf summary index
- Batch deletion cleans each store in one pass, and one failed session does not block the rest of the batch
- Detects CC Switch profile directories for the Antigravity CLI

### Removed
- Sidebar and Manager patches (Markdown copy, LaTeX, Mermaid, table colors), the patch installer, and the scripts. Google Antigravity now handles these natively; use v4.0.0 if you need the patches
- Session browsing and cache cleanup for Claude Code, Codex, Gemini CLI, OpenCode, and OpenClaw

### Dependencies
- Upgraded to Tauri 2.12, Vite 8, TypeScript 6, vue-i18n 11, rusqlite 0.43, and sysinfo 0.40
- Removed Tailwind CSS in favor of a minimal base style reset
- Requires Node.js 22.12+ and Rust 1.95+

### Documentation
- Synced README / Changelog / Release Notes to v5.0.0; verified against Antigravity App 2.33.0 and Antigravity CLI 1.5.12 on macOS

---

## v4.0.0 (2026-05-23)

### New Features
- Detects new `Antigravity IDE` install paths and data directory names on Windows, macOS, and Linux, including in install and cleanup scripts
- Updated the supported version to `Antigravity IDE v2.0.6`

### Improvements
- Improved Sidebar/Manager message content discovery for newer DOM structures and reduced accidental binding inside inputs, buttons, and control areas
- Copying a selection that contains KaTeX/MathJax formulas now restores their LaTeX source in both Sidebar variants and the Manager
- Cleanup now also covers `.gemini/antigravity-ide` conversation cache directories

### Fixes
- Fixed overly strict install validation for newer IDE builds without the legacy `extensions/antigravity` directory

### Documentation
- Synced README/Changelog/Release Notes to v4.0.0
- Updated the supported Antigravity IDE version in README to v2.0.6

---

## v3.3.2 (2026-03-13)

### Fixes
- Fixed abnormal Manager UI rendering on the latest Antigravity (icons showing raw ligature names and layout issues) by syncing the patched `workbench-jetski-agent.html` CSP/Trusted Types allowlists to upstream
- Synced modern Sidebar `workbench.html` CSP allowlists to upstream to prevent similar font/icon resource regressions

### Documentation
- Synced README/Changelog/Release Notes to v3.3.2

---

## v3.3.1 (2026-03-10)

### Fixes
- Fixed the code-block font-size regression in the modern Sidebar, Manager, and legacy Sidebar. When the panel custom font size is smaller than the editor font size, code blocks now respect the panel font size instead of being locked to the larger editor size

### Documentation
- Synced README/Changelog/Release Notes to v3.3.1
- Updated supported Antigravity version in README to v1.20.5

---

## v3.3.0 (2026-03-09)

### New Features
- Added a Session Viewer to the installer for viewing and deleting local conversations from Claude Code, Codex, Gemini CLI, OpenCode, and OpenClaw
- Added batch deletion for selected sessions

### Improvements
- Added OpenCode and OpenClaw support to the cleanup tool
- Code block font size in the Sidebar and Manager now follows the panel font size and editor font size for better readability under custom size settings
- Expanded highlighted-code style coverage so legacy Sidebar, modern Sidebar, and Manager keep consistent code rendering

### Documentation
- Synced README/Changelog/Release Notes to v3.3.0
- Updated supported Antigravity version in README to v1.20.4

---

## v3.2.3 (2026-03-02)

### Improvements
- Windows cleaning now auto-resolves the `sqlite3` executable, with support for common install locations beyond PATH (Chocolatey/Git for Windows/Scoop/WinGet)
- On startup, the installer now normalizes the saved Antigravity path and refreshes install state first, reducing path-state mismatch issues

### Fixes
- Preserved the user-saved path when auto-detection fails, preventing the path field from being cleared on launch

### Documentation
- Synced README/Changelog/Release Notes to v3.2.3

---

## v3.2.2 (2026-02-27)

### Improvements
- Added inline Markdown semantic preservation in copy extraction, including bold/italic/strikethrough/links/inline code
- Added conversion rules for paragraphs/blockquotes/horizontal rules/explicit line breaks to improve readability for complex copied content
- Disabled raw-text fast path when inline formatting exists to avoid losing formatting
- Updated blank-line handling to collapse consecutive empty lines to at most one while preserving paragraph and heading structure

### Documentation
- Synced README/Changelog/Release Notes to v3.2.2
- Updated supported Antigravity version in README to v1.19.6

---

## v3.2.1 (2026-02-26)

### Improvements
- LaTeX rendering now supports re-render on streaming incremental updates, avoiding stale output after content changes
- Restored `_`/`__` inside `$...$` formulas when Markdown emphasis tags split underscore tokens
- Mermaid/KaTeX load failures are no longer cached, so later scans can retry automatically
- Deduplicated copy-success timers to reduce button flicker on rapid clicks
- Removed Sidebar/Manager Mermaid debug logs to reduce console noise

### Fixes
- Fixed Sidebar Mermaid Trusted Types policy name to match the `sidebarPanel` CSP allowlist
- Fixed Unix temp script/temp directory naming collision risks for better repeated install stability
- Auto-clean `.bak` backup files after uninstall restore
- Added `~/.config` fallback when resolving config path for better Linux compatibility

### Documentation
- Synced README/Changelog/Release Notes to v3.2.1

---

## v3.2.0 (2026-02-24)

### New Features
- Adapted to the new Antigravity sidebar entry, with automatic legacy/modern patch path switching based on `ideVersion` in `product.json`

### Improvements
- Added Antigravity version display in the installer UI
- Confirmation modal now shows file changes dynamically based on sidebar entry mode
- Aligned modern sidebar styles with Manager styles and fixed copy-button display details
- Fixed patch status state sync to avoid incorrectly enabling the other module in single-module installs

### Documentation
- Synced README/Changelog/Release Notes to v3.2.0
- Updated supported Antigravity version in README to v1.18.4

---

## v3.1.0 (2026-02-06)

### New Features
- Cleaning tool now supports Windows, including conversation cache cleanup for Antigravity, Gemini CLI, Codex and Claude Code.

### Improvements
- Backend command error handling is now localized to match the current UI language.
- Frontend now passes locale to backend commands for consistent cross-platform error messages.

### Documentation
- Synced README/Changelog/Release Notes to v3.1.0

---

## v3.0.1 (2026-02-05)

### New Features
- Cleaning tool now supports Gemini CLI, Codex and Claude Code, with only Antigravity selected by default.
- Cleaning tool now adds an enable switch to prevent accidental triggering.
- Added English scripts `anti-power.en.sh`/`anti-clean.en.sh`

### Fixes
- Fixed Chinese output when running scripts in English mode

### Documentation
- Manual install guide updated to include English scripts
- Synced README/Changelog/Release Notes to v3.0.1

---

## v3.0.0 (2026-02-04)

### New Features
- UI language switch (Chinese/English)
- Light/dark theme toggle
- Collapsible feature cards for sidebar/Manager options

### Improvements
- Installer layout redesigned with a responsive two-column view; clean tool placement adapts to screen size
- Visual refresh across typography, color tokens, buttons, cards, modals, and animations

### Fixes
- Fixed the execution logic of cleaning tools (macOS/Linux) to ensure secondary confirmation

### Documentation
- Synced README/Changelog/Release Notes to v3.0.0
- README: update supported Antigravity version to v1.16.5 and standardize macOS app name to `Anti-Power.app`

---

## v2.4.0 (2026-02-02)

### New Features
- Added support for macOS universal builds
- Added `icon-gen` icon generation script
- Added `npm run clean` command
- Dependency updates

### Documentation
- Synced cross-platform installation instructions
- Fixed legacy documentation issues

---

## v2.3.4 (2026-02-01)

> Community contribution: Thanks to [@mikessslxxx](https://github.com/mikessslxxx) for PR #18

### New Features
- macOS/Linux cross-platform support
- Cross-platform path normalization and detection
- Unix privileged installation flow (sudo/pkexec)
- GitHub Actions automated build and release

### Improvements
- Added Linux support to path detection
- Frontend adapts to macOS Resources path
- Adjusted window decorations to fit the macOS system title bar

---

## v2.3.3 (2026-01-31)

### Fixes
- Fix critical bug where math formula rendering fails
- Temporarily restored the stable v2.0.1 formula rendering logic
- Add formula rendering mode switch (Classic/Deferred)

---

## v2.3.2 (2026-01-31)

> Community contribution: Thanks to [@mikessslxxx](https://github.com/mikessslxxx)

### Improvements
- Math formula rendering optimization
- Copy button style optimization

### New Features
- Copy button offers more customization options (style, position, etc.)

### Fixes
- Fix "Installation appears corrupted" prompt caused by Manager patch

---

## v2.3.1 (2026-01-31)

> Community contribution: Thanks to [@Sophomoresty](https://github.com/Sophomoresty) for the PR

### New Features
- Added an always-visible copy button in the bottom-right corner
- Developer documentation (bilingual: English and Chinese)

### Improvements
- KaTeX CSS and JS parallel loading for faster initial formula rendering
- Top-right hover button moved up to avoid text obstruction
- Code blocks use monospace font stack (Cascadia Code, Fira Code, etc.)
- Remove excess empty lines in copied content

### Fixes
- Correctly identify code blocks and language identifiers in nested lists
- Inline code (`pre.inline`) correctly extracted as backtick format
- Filter SVG tags to avoid copying icon code

### Changes
- Removed copy button from good/bad feedback area (reduce UI clutter)
- Manager features (mermaid, math) enabled by default

---

## v2.3.0 (2026-01-30)

### New Features
- Copying preserves Markdown formatting, including headings, lists, bold, italics, and links

---

## v2.2.0 (2026-01-21)

> Community contribution: Thanks to [@mikessslxxx](https://github.com/mikessslxxx)

### New Features
- Manager window Mermaid rendering
- Manager window math formula rendering
- Manager window conversation width adjustment
- Manager window font size adjustment

---

## v2.1.0 (2026-01-19)

### New Features
- Sidebar font size adjustment
- Manager window one-click copy

### Improvements
- Mermaid rendering error hint optimization

---

## v2.0.1 (2026-01-14)

### Improvements
- Performance optimization

---

## v2.0.0 (2026-01-14)

### New Features
- New Tauri installation tool
- Support for toggling individual features

---

## v1.2.1 (2026-01-13)

### Fixes
- Bug fixes

---

## v1.2.0 (2026-01-13)

### New Features
- Mermaid flowchart rendering

---

## v1.1.0 (2026-01-13)

> Community contribution: Thanks to [@mikessslxxx](https://github.com/mikessslxxx)

### New Features
- Math formula rendering (KaTeX)

---

## v1.0.0 (2026-01-13)

### Initial Release
- One-click copy button
- Table color fix (dark theme)
