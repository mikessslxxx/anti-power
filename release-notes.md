# Release Notes / 发布说明 (v5.6.5)

## Usage Monitor

- 适配 1.6.1, 继续支持 1.5.9. 面板跳转按钮可随内置 ZIP 更新保留, 也可点击 **更新跳转补丁** 补装
- 清理已删会话时同步清除 CLI 历史查询使用的缓存标题, 保留用量和费用历史
- 卸载前提示关闭已启用的 CLI 状态栏和 `#usage` 钩子

---

## Usage Monitor

- Support 1.6.1 and retain compatibility with 1.5.9. Panel navigation buttons survive built-in ZIP updates and can be restored with **Update navigation patch**
- Clear cached titles used by CLI history when cleaning deleted sessions, preserving usage and cost history
- Remind to turn off any enabled CLI status line or `#usage` hook before uninstalling

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
