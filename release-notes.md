# Release Notes / 发布说明 (v5.6.6)

## 会话管理

- 勾选多条会话后可批量导出 Markdown 正文或 ZIP 备份, 每条会话单独保存 (同名自动编号). 支持中途取消并查看跳过或失败原因
- 标出 **分支** 会话, 可在原会话与直接分支之间双向跳转. 原会话缺失时仍显示来源 ID
- 点击 **刷新** 清除上次操作的结果提示, 保留仍需处理的事项. 悬停侧栏会话数可查看统计范围

## 客户端与插件

- 修复 macOS 上关闭窗口但未退出 VS Code 时漏检残留 `agy` 进程的问题 (仅列出已脱离扩展宿主且无客户端连接的进程)
- 修复 VS Code 扩展标识大小写不一致时版本号未显示的问题
- 在 macOS 上核对 Antigravity App 2.40.0, CLI 1.5.29 和 VS Code 扩展 1.14.0 的会话存储, 验证 Usage Monitor 1.6.2 兼容性

---

## Session management

- Export selected sessions as Markdown transcripts or ZIP backups, one file per session (duplicate names are numbered). Cancel mid-batch or review why individual sessions were skipped or failed
- Label **Fork** sessions and navigate between a source session and its direct forks. If the source is missing, the fork still shows its source ID
- Clear previous action results on **Refresh** while keeping notices that still need attention. Hover over the sidebar session count to see what it includes

## Clients and plugin

- Detect leftover `agy` processes on macOS when a window closes while VS Code stays open (listing only processes without an extension host or connected clients)
- Show the VS Code extension version even when the extension ID uses different capitalization
- Check session storage on macOS with Antigravity App 2.40.0, CLI 1.5.29, and the VS Code extension 1.14.0; verify compatibility with Usage Monitor 1.6.2

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
