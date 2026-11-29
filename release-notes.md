# Release Notes / 发布说明 (v5.5.1)

## 会话清理

- 删除结果显示一并清理的历史残留索引数. 删除已提交但临时目录无法移除时, 会话计为已删除, 界面提示残留目录, 后续清理继续执行
- 修复 Anti-Power 检查 `agy --version` 时误报 CLI 正在运行, 导致会话恢复或缓存清理受阻的问题
- 预览, 确认或执行删除期间收到的 `antipower://` 会话链接延后至操作结束打开 (多次收到时打开最后一个)

## 用量记录

- 勾选 **Usage Monitor 会话记录** 后, 删除 VS Code 扩展会话 (含随删子代理) 且无本地副本留存时, 清除其标题和提问并保留用量与费用
- 修复标题或提问含截断 emoji 时, Usage Monitor 缓存与账本及旧版 Anti-Power Usage 账本清理中断的问题
- 无旧版 Anti-Power Usage 账本需处理时, 符号链接的 CC Switch 配置档不再导致清理挂起告警; 配置档暂时不可读时仍会在后续扫描重试
- Linux 上即使 Node.js 进程名显示为 `MainThread`, 也能识别正在运行的 Usage Monitor, 待其退出后再清理缓存

## macOS 导出与启动

- 修复向 exFAT 目录导出 Markdown 或 ZIP 失败的问题, 保留已有同名文件且失败时不留空文件
- 从 VS Code 或 Antigravity 集成终端启动 Anti-Power 时, 挂载启动器能识别已运行的客户端

---

## Session cleanup

- Show the number of leftover index entries cleared alongside a deletion. If a temporary folder cannot be removed after commit, count the sessions as deleted, report the remaining folder, and continue follow-up cleanup
- Fix false CLI-running warnings that could block recovery or cache cleanup while Anti-Power checked `agy --version`
- Defer incoming `antipower://` session links while previewing, confirming, or deleting sessions, opening the latest one afterward

## Usage records

- With **Usage Monitor session history** enabled, deleting a VS Code extension session also clears titles and prompts for it and its deleted nested agents once no local copy remains, keeping usage and costs
- Handle truncated emoji in titles or prompts when cleaning the Usage Monitor cache or ledger and the legacy Anti-Power Usage ledger
- Ignore symlinked CC Switch profiles when no legacy Anti-Power Usage ledger exists, while still retrying on later scans if a profile is temporarily unreadable
- On Linux, recognize Usage Monitor running under Node.js when its process name is `MainThread`, so cache cleanup waits for it to exit

## macOS exports and launchers

- Fix saving Markdown and ZIP exports to exFAT folders without overwriting existing files or leaving empty files on failure
- Detect already-running VS Code or Antigravity instances in the overlay launcher when Anti-Power is started from their integrated terminal

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
