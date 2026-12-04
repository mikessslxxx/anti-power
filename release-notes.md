# Release Notes / 发布说明 (v5.6.3)

## Usage Monitor 与 VS Code

- **启用状态栏监控** 新增支持 Google Antigravity VS Code 扩展 1.14.0, 继续兼容 1.13.0 (已在 macOS 上核对会话管理)
- 移除 **启动 VS Code 并挂载胶囊** (Usage Monitor 可通过 VS Code 调试端口自动挂载). 分别显示 VS Code 和 VS Code Insiders 的扩展版本与状态栏控件

## 界面

- macOS 关闭主窗口时隐藏窗口并支持从 Dock 重新打开; Windows 和 Linux 点击标题栏关闭按钮时最小化窗口

---

## Usage Monitor and VS Code

- Support Google Antigravity for VS Code 1.14.0 alongside 1.13.0 in **Enable status bar monitoring** (session management verified on macOS)
- Remove **Launch VS Code with quota capsule** now that Usage Monitor attaches automatically via VS Code's debugging port. Show the extension version and status bar controls separately for VS Code and VS Code Insiders

## Interface

- On macOS, hide the main window on close and reopen it from the Dock; on Windows and Linux, minimize it from the title bar close button

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
