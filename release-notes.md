# Release Notes / 发布说明 (v5.7.2)

## VS Code 与用量监控

- 修复长会话只返回部分步骤时, VS Code 状态栏误显示较早调用指标的问题. 若已启用状态栏监控, 请在 **用量监控** 中点击 **更新状态栏补丁** 并重载 VS Code 窗口
- 验证 Usage Monitor 1.6.5 的安装, 跳转补丁和会话记录清理 (含从 1.6.4 经 ZIP 升级)

## Antigravity 兼容性

- 在 macOS 上核对 Antigravity App 2.42.0, CLI 1.6.1 和 VS Code 扩展 1.14.0 的会话存储
- 移除 **任务日志防护** 页面及日志扫描. 启动时自动删除 `anti-power-log-guard` 插件目录 (含改过的文件), 升级前请备份自定义规则

---

## VS Code and Usage Monitor

- Fix the VS Code status bar showing metrics from an earlier call when a long conversation returns partial steps. If status bar monitoring is enabled, choose **Update status bar patch** in **Usage Monitor** and reload the VS Code window
- Verify installation, navigation patching, and session record cleanup with Usage Monitor 1.6.5, including a ZIP upgrade from 1.6.4

## Antigravity compatibility

- Check session storage on macOS with Antigravity App 2.42.0, CLI 1.6.1, and the VS Code extension 1.14.0
- Remove the **Task log guard** page and log scans. On startup, Anti-Power deletes the `anti-power-log-guard` plugin directory, including edited files; back up custom rules before upgrading

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
