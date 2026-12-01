# Release Notes / 发布说明 (v5.6.0)

## 会话清理

- 删除确认框预览随删子代理及其他来源的关联索引, 确认后如发现新增目标会再次请求确认
- 修复 `history.jsonl` 含损坏行时删除不彻底或后续清理挂起的问题, 同时保留其他会话的可识别记录
- 无关的异常缓存或索引 (窗口状态, CC Switch, Usage Monitor) 与单条损坏的收尾记录不再阻塞其余清理
- 中断清理恢复时先还原会话文件, 再提示缓存冲突; 残留临时目录不再阻止后续删除
- 单个存储或 CC Switch 配置档读取失败改为警告提示, 不影响其余会话; 补充清理恢复与 Magpie 定位错误提示
- 识别 CC Switch 配置档内的 Usage Monitor 迁移保护标记, 防止误删仍被引用的源会话附件
- 仅存于父子关系索引的会话也按仅索引记录列出

## 用量记录

- 旧版 Antigravity IDE 仍索引的会话, 刷新时保留其在 Usage Monitor 中的标题和提问

## 会话导出

- 其他会话的损坏历史 (含非 UTF-8 字节) 不再中断 ZIP 导出, 所选会话损坏时明确报错; 导出与删除均不区分大小写匹配会话 ID

## Usage Monitor 插件

- 跳转补丁不匹配上游代码时, 安装和内置更新提示并跳过 Anti-Power 按钮, 不影响插件本身; 按钮脚本异常不再影响面板
- 下载改为连接与读取分别超时, 改善慢速网络下的安装稳定性
- 卸载时临时目录移除失败不再报错, 残留目录在下次安装或卸载时自动清理
- 卸载确认框按钮跟随界面语言

## 界面

- 子代理按父会话折叠嵌套显示, 支持筛选并查看或导出最终答复, 详情页新增父/根会话导航与子代理入口; 来源筛选改为分段切换
- 消息中指向网络共享的 `file://` 链接按普通文本显示, 打开本地文件前再次校验路径, 防止 Windows 凭据泄露
- 仅索引会话隐藏无效的 **在文件管理器中显示** 按钮
- 刷新失败时清除过期的警告和待办提示
- **关于** 中的 **前往下载** 改为打开最新发行页

## 构建

- 固定 Vite 开发端口避免误连其他服务; 发布流程默认只读权限并校验版本号, 统一源码为 LF 换行并新增 `npm test`

---

## Session cleanup

- Preview nested subagents and related index-only records in other sources before deletion, asking again if more appear after confirmation
- Fix incomplete deletions or stalled follow-up cleanup when `history.jsonl` has damaged rows, while keeping identifiable rows from other sessions
- Unrelated malformed caches or indexes (window state, CC Switch, Usage Monitor) and single damaged cleanup records no longer block remaining cleanup
- Interrupted cleanup recovery restores session files before reporting cache conflicts; a leftover temporary folder no longer blocks new deletions
- Warn when a store or CC Switch profile cannot be read while still listing other sessions; also report cleanup recovery and Magpie lookup errors
- Honor Usage Monitor migration protection markers inside CC Switch profiles so referenced source attachments are not deleted
- List sessions remaining only in the parent-child index as index-only records

## Usage records

- Keep Usage Monitor titles and prompts on refresh for sessions still indexed by the legacy Antigravity IDE

## Session export

- Damaged history rows from other sessions (including non-UTF-8 bytes) no longer break ZIP exports, while damage in the selected session is reported; exports and deletions now match session IDs case-insensitively

## Usage Monitor

- Skip the Anti-Power buttons with a notice if the navigation patch no longer matches upstream code, without blocking installs or built-in updates; button script errors no longer affect the panel
- Use separate connect and read timeouts for downloads to improve installation on slow networks
- Uninstalling no longer fails if a temporary folder cannot be removed; leftovers are cleaned up on the next install or uninstall
- Localize the uninstall confirmation buttons

## Interface

- Nest collapsible subagents under their parent session with filtering, final report viewing and export, parent/root navigation, and subagent shortcuts; source tabs become a segmented control
- Render `file://` links to network shares as plain text and recheck local paths before opening, preventing credential leaks on Windows
- Hide the unusable **Show in file manager** button for index-only sessions
- Clear stale warnings and pending notices when a refresh fails
- **Download** in **About** now opens the latest release page

## Build

- Lock the Vite dev port to avoid loading another service; verify release tag versions, default workflow permissions to read-only, standardize LF endings, and add `npm test`

---

## 安装 / Installation

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
