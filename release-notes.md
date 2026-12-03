# Release Notes / 发布说明 (v5.6.2)

## 会话清理与恢复

- 删除中断后恢复 SQLite WAL 中的已提交消息; 恢复期间若出现更新的数据库或 WAL, 同时保留新文件与恢复备份
- 删除父会话或清理 Magpie 空探测会话时识别仅记入会话数据库的 fork; 子会话 fork 状态无法确认时跳过该分支并继续其余清理
- 保留删除预览后挂入已跳过分支的仅索引会话; 移动文件前拒绝大小写冲突的 UUID (含逐条重试)
- 单行提示词历史含多个会话 ID 时保留提示词; Usage Monitor 已有迁移归档或保护标记且源数据库缺失, 为空或清理中被截空时保留迁移附件

## 会话浏览与 ZIP 导出

- ZIP 备份保留摘要行 ID 与搜索触发器, 恢复后编辑仍会更新全文索引; 触发器依赖备份外的表或文件名大小写冲突时报错
- CLI 会话链接打开指定的 CC Switch 配置档; 切换会话时重置消息展开状态与复制提示, 外部链接由系统浏览器打开

## Usage Monitor 与 VS Code

- Usage Monitor 部分缓存损坏时仍清除可读记录的标题和提问; 账本修订号异常时保留数据待修复后重试
- Usage Monitor 跳转补丁更新失败时恢复原补丁; VS Code 切换会话或账号时清除过期配额与会话状态, 支持更新和卸载上一版状态栏补丁

---

## Session cleanup and recovery

- Recover committed messages still in SQLite's WAL after an interrupted deletion; keep any newer database or WAL alongside the recovery backup
- Recognize forks recorded only in a session database during parent deletion or Magpie probe cleanup; if a child's fork status cannot be verified, skip that branch and continue
- Keep index-only sessions attached to a skipped branch after preview; reject conflicting UUID spellings before moving files, including on individual retries
- Keep prompts when a history line names multiple sessions; protect migrated attachments when a Usage Monitor archive or marker exists and the source database is missing, empty, or truncated during cleanup

## Session browsing and ZIP export

- Preserve summary row IDs and search triggers in ZIP backups so restored edits update full-text search; fail export on external trigger dependencies or case-colliding filenames
- Open CLI session links in the requested CC Switch profile; reset message expansion and copy feedback when switching transcripts, and open external links in the system browser

## Usage Monitor and VS Code

- Redact titles and prompts from readable Usage Monitor records despite damaged cache entries; retry ledger cleanup once an invalid revision is repaired
- Restore the previous Usage Monitor navigation patch on update failure; clear stale quota and session status when switching VS Code chats or accounts, and support updating or uninstalling the previous status bar patch

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
