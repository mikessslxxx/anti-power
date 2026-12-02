# Release Notes / 发布说明 (v5.6.1)

## 会话清理

- 任一已知存储仍有该会话提示词时保留历史残留索引 (含预览后写入的提示词)
- 提交删除前复核摘要数据库和暂存文件; Unix 上校验数据库身份时保留 SQLite 写锁
- 删除中断后继续恢复无冲突文件, 无法识别替换件时保留双份副本; 支持在无硬链接的卷上清理
- Magpie 仅清理确认目录中的探测会话, 识别提示词历史中 JSON 转义的 ID 并在提交前复核会话仍为空
- macOS 上连接信息不完整时保留 VS Code 后台进程

## 会话浏览与导出

- 索引与会话文件按 ID 不区分大小写匹配; 空占位文件或会话锁不再造成重复行, 无步骤记录的非空 SQLite 文件也可选中删除
- 摘要索引, 缓存或 CC Switch 配置档读取失败时继续列出可读会话并提示路径; 扫描和读取消息时遵守清理锁
- ZIP 导出保留会话文件名大小写与提示词历史原始字节; 数据库快照失败, 附件类型不受支持或复制期间文件变化时明确报错

## 用量记录

- 会话仍有本地副本时保留窗口状态; 清理 Usage Monitor 时仅清除从所选存储删除的 VS Code 会话及随删子代理的标题和提问
- Usage Monitor 记录损坏, 账本繁忙或 CC Switch 备份不可读时先清理可读数据并留待重试; 重试旧版用量账本时保留小数合计且不重复累加

## Usage Monitor 与 VS Code

- 并发安装仅写入一份完整插件, 卸载中断时保留本地插件数据; 下载增加总超时并限制 ZIP 条目数
- 跳转补丁刷新中断后可继续, 插件内置更新写入失败时回滚改动; VS Code 状态栏补丁校验插入位置, 取消过期请求, 并在停用时清理定时器和回调

## 界面

- 扫描期间收到会话链接时打开最新目标, 切换会话后忽略过期消息响应; 删除后刷新失败时清除旧列表并保留待办提示
- 来源记录缺失时仍加载子代理信息, 并修复深层嵌套子代理导致的列表渲染失败
- 切换页面后保留插件操作结果; 关闭 **关于** 时取消更新检查, 调整窗口尺寸和复制消息仅显示最新状态

---

## Session cleanup

- Keep leftover indexes when any known store still holds prompts for the session, including prompts written after preview
- Recheck the summary database and staged files before commit; on Unix, database identity checks keep SQLite's write lock intact
- Recover unaffected files after an interrupted deletion, keeping both copies when a replacement cannot be identified; support cleanup on volumes without hard links
- Limit Magpie cleanup to the confirmed store, recognizing JSON-escaped IDs in prompt history and rechecking that probes stay empty before commit
- On macOS, leave a VS Code background process running when its connection info is incomplete

## Session browsing and export

- Match indexes to session files case-insensitively; empty placeholders or presence locks no longer create duplicate rows, and non-empty SQLite files with zero steps can be selected for deletion
- List readable sessions and show the failing path when a catalog, cache, or CC Switch profile cannot be read; scans and transcript reads respect cleanup locks
- Preserve session filename casing and raw prompt-history bytes in ZIP exports; report failed database snapshots, unsupported attachment types, and files modified during copy

## Usage records

- Preserve window state for sessions with another local copy; when cleaning Usage Monitor, clear VS Code titles and prompts only for sessions removed from selected stores and their nested agents
- Clean readable data while retrying damaged Usage Monitor records, busy ledger checkpoints, and unreadable CC Switch backups; retrying a legacy usage ledger preserves fractional totals without double-counting

## Usage Monitor and VS Code

- Concurrent installs publish one complete plugin, and interrupted uninstalls preserve local plugin data; add a total download timeout and a ZIP entry limit
- Resume interrupted navigation-patch refreshes and roll back failed edits during built-in updates; the VS Code status bar patch checks its insertion point, cancels stale requests, and cleans up timers and callbacks when disabled

## Interface

- Open the latest session link received during a scan and ignore stale transcript responses after switching sessions; a failed post-delete refresh clears stale rows while keeping pending notices
- Show subagent details when the origin record is missing, and render deeply nested session trees without overflowing the call stack
- Keep plugin action results across page switches; closing **About** cancels its update check, and window resize and copy feedback reflect the latest action

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
