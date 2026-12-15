# Release Notes / 发布说明 (v5.7.0)

## 应用更新

- 从 v5.6.6 或更早版本升级时, 请手动安装 v5.7.0. 此后的正式版更新会在后台下载, 验证签名和版本, 退出时安装
- 在 **关于** 中查看下载进度, 选择 **更新并退出** 或 **立即更新并重启**. 隐藏或最小化窗口不会触发安装

## 会话管理

- 从侧边栏查看和导出 T3 Code 和 Magpie 的 Antigravity 会话. 不同配置档或账号下的同 ID 会话分开显示, 完整会话只读
- 列表和侧栏计数默认排除仅索引记录, T3 Code 仅标题记录和两款应用的后台请求 (如自动标题和输入建议). 可在 **选项** 中取消勾选 **隐藏仅索引、仅标题和后台记录** 或搜索完整会话 ID 查看
- 可清理所选或同 ID 关联的 T3 Code 索引. 清理 Magpie 空模型探测会话前, 按存储目录列出待清理数量
- 加快大量会话的筛选, 勾选及批量删除前的跨库索引检查, 减少长对话的重复渲染
- 修复并发读取后偶发的清理锁冲突. Token Monitor 缓存目录名与会话 ID 仅大小写不同时, 仍保留关联索引

## 插件与清理

- 新增 **任务日志防护**, 默认以只读方式查找达到 5 MiB 的任务日志和对应会话. 可选温和规则或严格命令钩子
- 中文界面将 Usage Monitor 更名为 **用量监控**. 勾选会话记录清理后, 无本地副本时一并清除 Usage Monitor 1.6.4 的对应搜索条目, 保留用量和费用历史. T3 Code 或 Magpie 仍有副本时保留标题和提问
- 删除会话时可选清理 Cockpit Tools v6 中对应来源的会话缓存, 保留账号配额历史和设置

## 界面与兼容性

- 加宽会话正文, 避免长标题遮挡消息. 窄窗口下精简侧边栏和会话操作, 保留删除和导出进度
- 修复 macOS 上关闭全屏窗口时偶发的黑屏
- 在 macOS 上核对 Antigravity App 2.40.1, CLI 1.5.30 和 VS Code 扩展 1.14.0 的会话存储

---

## App updates

- When upgrading from v5.6.6 or earlier, install v5.7.0 manually. Anti-Power downloads future stable releases in the background, verifies the signature and version, and installs them on quit
- Open **About** to track the download and choose **Update and quit** or **Update and restart**. Hiding or minimizing the window keeps the app running and postpones installation

## Session management

- Browse and export Antigravity sessions from T3 Code and Magpie in the sidebar. Matching IDs across profiles or accounts appear separately. Full sessions are read-only
- Hide index-only records, title-only T3 Code entries, and both apps' background requests (such as automatic titles and input suggestions) from the list and sidebar counts by default. Clear **Hide empty and background records** in **Options** or search by full session ID to see them
- Clear selected or matching T3 Code indexes. Review the number of empty Magpie model probes in each store before cleanup
- Speed up filtering and selection in large lists, reduce redraws in long conversations, and check indexes across stores faster before batch deletion
- Fix intermittent cleanup lock conflicts after concurrent reads. Preserve matching indexes when a Token Monitor cache directory and session ID differ only in case

## Plugins and cleanup

- Add **Task log guard** to find task logs of 5 MiB or more and open their sessions. Checks are read-only by default, with optional gentle rules or a strict command hook
- Rename Usage Monitor to **用量监控** in the Chinese interface. Optional session cleanup removes matching search entries in Usage Monitor 1.6.4 once no local copy remains, preserving usage and cost history. Titles and prompts stay intact while T3 Code or Magpie still holds a copy
- Optionally clear cached session records in Cockpit Tools v6 by source when deleting sessions, preserving account quota history and settings

## Interface and compatibility

- Widen the transcript and keep messages visible below long titles. Compact the sidebar and session actions in narrow windows while keeping deletion and export progress visible
- Fix an intermittent black screen when closing a full-screen window on macOS
- Check session storage on macOS with Antigravity App 2.40.1, CLI 1.5.30, and the VS Code extension 1.14.0

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
