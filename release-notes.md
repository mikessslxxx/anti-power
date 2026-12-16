# Release Notes / 发布说明 (v5.7.1)

## 会话管理

- 默认隐藏所有来源中已核实的空会话, 不依赖工作目录名. 仅缺少对话正文时仍会显示. 可在 **选项** 中关闭筛选或搜索完整会话 ID 查看
- 修复 Magpie 新版模型探测会话出现在列表和侧栏计数中的问题. 清理前复核新旧探测目录及会话内容, 保留其他空会话

## 任务日志防护

- 检测到 Antigravity App 2.40.1 及以上版本时, 隐藏 **任务日志防护** 并自动卸载未修改的内置防护插件. 旧版或版本未知时保留原有设置和入口

## 兼容性

- 在 macOS 上核对 Antigravity App 2.41.1, CLI 1.5.32 和 VS Code 扩展 1.14.0 的会话存储, 验证 Usage Monitor 1.6.4 的安装和跳转补丁

---

## Session management

- Hide verified empty sessions from all sources by default, regardless of workspace name. A missing transcript alone leaves a session visible. Clear the filter in **Options** or search by full session ID to see hidden records
- Fix newer Magpie model probes appearing in the list and sidebar counts. Cleanup rechecks both workspace naming formats and session contents, preserving other empty sessions

## Task log guard

- Hide **Task log guard** on Antigravity App 2.40.1+ and automatically uninstall the unmodified bundled plugin. Keep the page and settings on earlier or unknown App versions

## Compatibility

- Check session storage on macOS with Antigravity App 2.41.1, CLI 1.5.32, and the VS Code extension 1.14.0. Verify installation and navigation patching with Usage Monitor 1.6.4

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
