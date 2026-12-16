# AGENTS_ZH.md

[English](AGENTS.md) | 中文

## 项目定位

Anti-Power 是一个桌面工具 (Tauri + Vue), 用来查看, 导出和清理 Antigravity App, VS Code 扩展和 Antigravity CLI (`agy`) 的本地会话, 也可清理 Magpie agy 存储中的空模型探测会话. 早期的 IDE 补丁 (Markdown 复制, LaTeX, Mermaid) 在 v4.0.0 之后已移除.

Anti-Power 管理 Usage Monitor 和任务日志防护. 检测到 Antigravity App 2.40.1+ 时隐藏任务日志防护, 沿用卸载流程移除未修改的内置防护插件; 旧版或版本未知时保留页面和文件. 日志检测保持只读; 温和模式只安装规则, 严格模式额外安装命令钩子.

## 目录

- `patcher/src-tauri/src/commands/`: Rust 后端
  - `antigravity_store.rs`: 存储根目录, ID 校验, 不跟随符号链接的路径解析
  - `antigravity_scan.rs`: 会话列表和消息读取
  - `empty_sessions.rs`: 各来源共用的空会话校验, 不依赖工作目录名
  - `subagents.rs`: 子代理身份与分支导航元数据
  - `session_export.rs`, `session_archive.rs`: 导出 Markdown 正文和可迁移的单会话 ZIP 备份
  - `deletion_preview.rs`: 删除前子代理与索引预览
  - `antigravity_clean.rs`: 会话删除, 存储事务和恢复
  - `orphan_hubs.rs`: macOS 下 VS Code 扩展残留进程识别与安全退出
  - `index_only.rs`: 同 ID 与历史残留索引的筛选和复核
  - `magpie_probes.rs`: Magpie agy 存储定位与空探测会话校验
  - `cockpit_cache.rs`: 按来源清理 Cockpit Tools v6 缓存并校验元数据
  - `cc_switch.rs`: CC Switch 同步记录清理
  - `usage_monitor.rs`: Usage Monitor 迁移附件保护与会话记录清理
  - `cleanup_extras.rs`: Antigravity App 窗口状态, 网页缓存和用量账本清理
  - `usage_ledger.rs`: 将已删除会话折入 Anti-Power Usage 的匿名合计
  - `client_versions.rs`: 读取 App, CLI 和 VS Code 扩展版本, 检测 T3 Code 和 Magpie 是否已安装
  - `plugin_install.rs`: 下载, 安装和卸载 Usage Monitor, 以及 macOS 挂载启动器
  - `log_guard.rs`, `task_logs.rs`: 管理内置的 `anti-power-log-guard` 插件, 比较任务日志元数据
  - `plugin_links.rs`: 为 Usage Monitor 注入 Anti-Power 跳转按钮
  - `vscode_quota_patch.rs`: 为已验证的 VS Code 扩展状态栏注入会话指标与额度补丁
  - `sessions.rs`: 会话 Tauri 命令及请求/响应类型
- `patcher/src-tauri/src/macos.rs`: macOS 隐藏主窗口前先退出全屏
- `patcher/src-tauri/src/updates.rs`: 下载已签名的正式版更新, 退出时或按需安装
- `patcher/src/`: 共用 `AppPage.vue` 的 Vue 页面; `SessionViewer.vue` (`sessionTree.ts`, `SessionActions.vue` 和 `SessionMessages.vue`, 含 `markdown.ts` 与 `fileLink.ts`), 以及共用 `PluginRow.vue` 的 `UsageMonitorPage.vue` 和 `TaskLogGuard.vue`
- `patcher/src/locales/`: `zh-CN` 和 `en-US` 文案
- `.github/workflows/release.yml`: 构建并签名安装包, 通过 `.github/scripts/prepare-release.py` 生成 `latest.json`

## 会话存储

| 来源 | 根目录 | 摘要索引 |
|------|--------|----------|
| Antigravity App / VS Code 扩展 (`antigravity`) | `~/.gemini/antigravity` | `agyhub_summaries_proto.pb` |
| Antigravity CLI (`agy`) | `~/.gemini/antigravity-cli`, `~/.cc-switch/agy/<profile>/antigravity-cli` | `jetbox_summaries_proto.pb` |

Magpie 使用 README 所述共享和分账号的 `antigravity-cli/` 存储, 每个目录有独立的 CLI 摘要索引. 按目录确认探测会话 ID.

清理目标由存储根目录和 UUID 共同确定. 列表按 `trajectory_meta.source` 区分创建客户端, 跨库的仅索引记录按 UUID 匹配来源. 在每个根目录下, 一个会话可能出现在 `conversations/`, `brain/`, `annotations/`, `presence/`, `conversation_summaries.db` (摘要, 全文索引, 父子关系), 摘要索引, `cache/last_conversations.json`, `cache/conversation_metadata.json`, `history.jsonl` (Antigravity CLI 的输入历史) 和插件的 `sidecar_data/`. 存储目录之外, Antigravity App 在 `app_storage.json` 中保存窗口状态, CC Switch 在 `~/.cc-switch/cc-switch.db` 及其备份中保存同步进度. 清理和保留的范围见 README.

最近在 macOS 上核对的版本是 Antigravity App 2.41.1, Antigravity CLI 1.5.32, VS Code 扩展 1.14.0 和 Usage Monitor 1.6.4. Antigravity IDE (`~/.gemini/antigravity-ide`) 不在范围内.

## 清理规则

- Antigravity App, CLI, VS Code 扩展或 IDE 运行时拒绝清理. CC Switch 可保持运行; 独立运行的 Usage Monitor 和 UsageMonitorBar (macOS) 退出后, 下次扫描时重试 Usage Monitor 清理.
- 在 Usage Monitor 标准数据目录中发现迁移归档或保护标记且源 `.db` 缺失或为空时拒绝清理, 提交前出现新归档或保护标记则回滚, 以保留源端附件.
- 不跟随存储目录内的符号链接.
- 先把待删文件移入 `.anti-power-clean-*`, 并在索引事务中记录提交. 清理中断后, 还原尚未提交的文件, 完成已提交的清理. 扫描时恢复失败只给出警告, 仍然列出会话.
- 每轮按存储目录单遍清理 (一次事务, 一次全文索引重建, 一次 `VACUUM`); 清理 App 和 CLI 会话时, 整批失败则逐条重试 (存储级错误除外).
- 可读取和导出 T3 Code (`~/.t3/userdata/providers/antigravity/<profile>/antigravity-acp`) 和 Magpie 会话. 仅在 T3 Code 退出且事务内确认无会话数据后, 清理所选或同 ID 关联的 T3 Code 索引.
- Cockpit Tools 退出后按收据重试缓存清理, 保留已恢复的会话.
- Magpie 清理还须退出 Magpie, 并在事务内复核待删会话, 任一不符即中止整批清理.
- 所选会话删除成功后, 清理其他来源的同 ID 仅索引记录及确认框列出的历史残留索引 (提交前跨已知本地来源复核会话文件, 迁移归档, 保护标记, 以及历史残留索引的提示词历史).
- 摘要索引格式无法识别时直接失败, 不做任何修改.
- 存储目录外的数据在存储提交后通过持久化收据 (`.anti-power-extras-*`, `.anti-power-sync-pending`) 清理, 未完成项在后续扫描时重试, 失败作为警告返回.
- 存储事务结清后, 即使临时目录无法移除也继续重放收据, 残留目录作为警告返回.
- 在同一事务中脱敏 Usage Monitor 账本和可选搜索索引, 保留用量和费用; 将记录归档并把标题设为 `[Deleted Session]`, 防止搜索索引回填时恢复内容.
- Usage Monitor 中 `appSource: "ide"` 的记录仅在无本地副本且 ID 列入收据 `selected_ids` (所选会话及其随删子代理, 不含历史残留索引清理和刷新补扫) 时脱敏.
- 子代理会话 (`nesting_depth > 0`) 随所属会话删除, fork 保留.
- 列出 App 和 CLI 存储中的所有会话, 包括仅剩索引的记录.

## 构建和测试

在 `patcher/` 下执行:

```bash
npm install
npm test               # 前端单元测试
npm run build          # 类型检查和前端构建
npm run tauri:dev      # 运行应用
cd src-tauri && cargo test && cargo clippy --all-targets
```

测试在临时目录里构造存储. 测试中不要对真实存储执行清理.

## 约定

- 代码和文档保持精简.
- 代码注释用英文, 注释符号后一个空格, 末尾不加句号.
- 成对的中英文文档 (`AGENTS*`, `README*`, `CHANGELOG*`) 内容保持同步, 统一使用英文标点.
- 界面改动导致 README 配图过时时, 用示例数据更新对应视图的中英文和深浅色版本, 流程见 [README 截图](docs/guides/release-guide.md#readme-截图).
- `release-notes.md` 复用 `CHANGELOG.md` 和 `CHANGELOG_ZH.md` 的当期条目 (正文逐字一致); 已发布版本的条目保持原样.
- 前端和 Tauri 从 `patcher/package.json` 读取版本号, `patcher/src-tauri/Cargo.toml` 中的 crate 版本需同步.
