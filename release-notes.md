# Release Notes / 发布说明 (v5.6.4)

## 会话清理

- 修复 macOS 和 Linux 上会话含只读子目录时留下暂存目录的问题. 升级后刷新会话列表即可清理旧版本残留

## 客户端与插件

- 在 macOS 上核对 Antigravity App 2.38.0, CLI 1.5.24 和 VS Code 扩展 1.14.0
- 适配 Usage Monitor 1.5.9. 清理会话记录时一并移除缓存的远端增量扫描元数据, 保留用量和费用历史

---

## Session cleanup

- Fix leftover staging directories on macOS and Linux when a session contains read-only subdirectories. Refresh the session list after upgrading to clear earlier leftovers

## Clients and plugin

- Verify compatibility on macOS with Antigravity App 2.38.0, CLI 1.5.24, and the VS Code extension 1.14.0
- Support Usage Monitor 1.5.9. Clearing session records also removes cached remote incremental-scan metadata while keeping usage and cost history

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
