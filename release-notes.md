# Release Notes / 发布说明 (v5.5.0)

## 会话导出

- 会话详情新增 **导出会话**, 支持导出 Markdown 对话正文, 或将会话及子会话的数据, 索引和附件备份为可迁移的 ZIP (`manifest.json` 列出跳过的符号链接)
- 默认保存到系统下载目录, 支持自选并记住导出目录

## 会话与界面

- 识别 Google Antigravity VS Code 扩展会话并在筛选器显示本机版本, 支持从 Usage Monitor 跳转到该会话 (macOS 已验证 1.13.0)
- 仅索引记录标出所在存储并按同 ID 完整副本推断来源 (缺失或冲突时显示 "来源未知"), 支持一键 **打开完整会话**
- 完整消息日志不可用时回退读取精简日志 `transcript.jsonl`
- 新安装默认使用浅色主题; 优化顶栏换行, 最小窗口尺寸调整为 720 × 460
- 新增侧边栏导航, Usage Monitor 由弹窗改为独立页面, 清理选项和 Magpie 清理移入工具栏 **选项** 菜单
- 来源筛选显示会话数, 会话列表按今天, 昨天, 近 7 天和更早分组并显示摘要

## VS Code 用量监控

- 在 Usage Monitor v1.5.7 面板中点击 **Anti-Power** 可打开当前的本机 VS Code 会话, 已有安装可更新跳转补丁
- 支持为已验证的 Google Antigravity VS Code 扩展 1.13.0 构建启用状态栏监控, 显示当前会话的输出速度, 首字延迟和上下文占用, 悬停查看各池额度与重置时间
- macOS 支持从 Anti-Power 启动 VS Code 并挂载聊天区用量胶囊 (需要 Usage Monitor v1.5.7 及以上)

---

## Session export

- Add **Export session** in session details to save a Markdown transcript or a portable ZIP backup of the session, nested agents, indexes, and attachments (`manifest.json` lists skipped symlinks)
- Save exports to the system Downloads folder by default, with a remembered custom folder option

## Sessions and interface

- Identify Google Antigravity for VS Code sessions, show the installed extension version in the source filter, and open extension sessions from Usage Monitor links (verified with 1.13.0 on macOS)
- Show each index-only record's store, infer its origin from matching complete copies ("Unknown origin" when missing or conflicting), and add **Open full session**
- Fall back to the compact `transcript.jsonl` log when the full transcript is missing or empty
- Default new installs to the light theme; refine toolbar wrapping, with a minimum window size of 720 × 460
- Add sidebar navigation, move Usage Monitor to its own page, and move cleanup options and Magpie cleanup into the toolbar **Options** menu
- Show session counts on source filters, and group the session list into Today, Yesterday, Last 7 days, and Earlier with summaries

## VS Code usage monitoring

- Open the current local VS Code session using the **Anti-Power** button in Usage Monitor v1.5.7. Existing installations can update the navigation patch
- Add status bar monitoring for the verified Google Antigravity for VS Code 1.13.0 build, showing output speed, time to first token, and context usage for the current chat, with pool quotas and reset times on hover
- Launch VS Code on macOS from Anti-Power with the chat quota capsule (requires Usage Monitor v1.5.7 or later)

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
