# Release Notes / 发布说明 (v5.5.2)

## 会话清理

- macOS 上打开会话管理或点击 **刷新** 时, 显示 VS Code 退出后残留的 Antigravity 后台进程和 PID. 在支持的 macOS 版本上, 可点击 **停止后台进程** 并确认, 通过进程身份和连接检查后请求退出, 随后自动刷新列表
- 会话删除被拦截时, 显示阻塞清理的进程名称和 PID

---

## Session cleanup

- On macOS, opening session management or clicking **Refresh** shows the PIDs of Antigravity background processes left after VS Code quits. On supported macOS versions, select **Stop background process** and confirm. Anti-Power checks process identity and client connections before requesting shutdown, then refreshes the list
- Show the names and PIDs of processes that block session deletion

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
