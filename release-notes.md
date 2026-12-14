# Release Notes / 发布说明 (v5.7.0-rc.1)

## 会话管理

- 加快大量会话的筛选和勾选, 减少批量删除时扫描插件日志的开销
- Token Monitor 缓存目录名与会话 ID 仅大小写不同时, 仍保留关联索引
- 统一清理选项的名称和顺序, 移除 RPC 用量缓存清理

## 界面

- 精简 **关于**, 集中显示版本号和更新进度
- 加宽会话正文, 避免长标题遮挡消息
- 侧边栏, 来源筛选和会话操作同步切换精简模式, 保留删除和导出进度
- 图标主体改为单色, 隐藏窗口时暂停背景动画

---

## Session management

- Speed up filtering and selection in large lists, and scan plugin logs once per batch deletion
- Preserve matching indexes when the Token Monitor cache directory name and session ID differ only in case
- Align cleanup labels and order, and remove the RPC usage cache option

## Interface

- Simplify **About** and show update progress alongside the version
- Widen the transcript and keep messages visible below long titles
- Sync compact mode across the sidebar, source filters, and session actions, keeping deletion and export progress visible
- Use a single color for the app symbol and pause the animated background when the window is hidden

---

## 安装 / Installation

此候选版需手动安装. 应用内仅推送正式版更新.

Install this release candidate manually. In-app updates only deliver stable releases.

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
