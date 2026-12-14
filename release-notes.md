# Release Notes / 发布说明 (v5.7.0-beta.2)

## 会话管理

- 查看与导出 T3 Code 和 Magpie 的 Antigravity 会话, 可清理所选或同 ID 关联的 T3 Code 索引, 保留完整会话
- 删除会话时可选清理对应来源的 Cockpit Tools 会话缓存和本地 RPC 用量文件
- T3 Code 或 Magpie 仍有会话副本时, 保留用量监控中的标题和提问
- 清理用量监控会话记录时一并清除 Usage Monitor 1.6.4 中的对应搜索条目, 保留用量和费用. 在 macOS 上退出 UsageMonitorBar 后点击 **刷新** 可继续清理
- 在 macOS 上核对 Antigravity CLI 1.5.30 的会话存储

---

## Session management

- Browse and export Antigravity sessions from T3 Code and Magpie. Clear selected or matching T3 Code indexes while keeping full sessions
- Optionally remove source-specific Cockpit Tools session cache entries and local RPC usage files when deleting sessions
- Keep Usage Monitor titles and prompts while a copy of the session remains in T3 Code or Magpie
- Clear matching search entries in Usage Monitor 1.6.4 while keeping usage and costs. On macOS, quit UsageMonitorBar and click **Refresh** to resume cleanup
- Check session storage on macOS with Antigravity CLI 1.5.30

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
