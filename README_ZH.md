<p align="center">
  <img src="docs/assets/images/LOGO.png" alt="Anti-Power" width="120">
</p>

<h1 align="center">Anti-Power</h1>

<p align="center">
  <a href="https://github.com/mikessslxxx/anti-power/releases/latest"><img src="https://img.shields.io/github/v/release/mikessslxxx/anti-power?label=%E7%89%88%E6%9C%AC&amp;color=blue" alt="最新正式版"></a>
  <img src="https://img.shields.io/badge/Antigravity_App-2.41.1-green.svg" alt="Antigravity App">
  <img src="https://img.shields.io/badge/Antigravity_CLI-1.5.32-green.svg" alt="Antigravity CLI">
  <a href="https://marketplace.visualstudio.com/items?itemName=google.google-antigravity"><img src="https://img.shields.io/badge/Antigravity_VS_Code-1.14.0-green.svg" alt="Google Antigravity VS Code 扩展 1.14.0"></a>
  <a href="https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest"><img src="https://img.shields.io/badge/Usage_Monitor-1.6.4-green.svg" alt="Usage Monitor 1.6.4"></a>
</p>

<p align="center">
  <a href="README.md">English</a> | 中文
</p>

汇集查看 **Antigravity App**, **CLI** (`agy`) 和 **VS Code 扩展** 的本地会话. 展开查看子代理结果, 导出 Markdown 或 ZIP 备份, 清理已删会话的残留索引, 也可在侧边栏管理用量监控.

[下载最新正式版](https://github.com/mikessslxxx/anti-power/releases/latest) · [安装和运行](#安装和运行) · [清理范围](#清理范围)

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/sessions-zh-dark.png">
  <img src="docs/assets/screenshots/sessions-zh.png" alt="侧边栏中的 T3 Code 和 Magpie 入口, 以及 pulse-rss 请求调度子代理对 HTTP 429 的排查结论">
</picture>

*Anti-Power v5.7.1 · macOS · pulse-rss 示例会话*

## 功能

- 列出 Antigravity App 和 VS Code 扩展 (共用 `~/.gemini/antigravity`) 以及 Antigravity CLI (`~/.gemini/antigravity-cli`) 的会话, 也识别 CC Switch 的 `~/.cc-switch/agy/<profile>/antigravity-cli`
- 按标题, 项目或会话 ID 搜索, 按来源 (显示检测到的客户端版本) 筛选并查看消息
- 筛选子代理会话, 打开同存储中的父会话或根会话, 查看或导出最终答复
- 标出 **分支** 会话, 可跳转到同存储中的原会话 (缺失时显示来源 ID), 也可在原会话查看直接分支
- 单条或批量导出 Markdown 正文或 ZIP 备份 (默认存至下载目录, 可自选并记住导出目录)
- 单条或批量删除, 逐条显示结果
- 在会话列表中标出 **仅索引** 记录; 同 ID 的完整会话只有一条时, 可在详情中点击 **打开完整会话** 查看
- 从侧边栏查看和导出 T3 Code 和 Magpie 的 Antigravity 会话; 完整会话只读
- 按存储目录预览并批量清理 Magpie 空模型探测会话
- 旧版或版本未知的 App 可通过[任务日志防护](#任务日志防护)查找大日志和对应会话

会话存储已在 macOS 上用 Antigravity App 2.41.1, Antigravity CLI 1.5.32 和 Google Antigravity VS Code 扩展 (`google.google-antigravity`) 1.14.0 核对. Windows 和 Linux 安装包尚未实测. 不支持 Antigravity IDE (`~/.gemini/antigravity-ide`).

## 安装和运行

在 [Releases](https://github.com/mikessslxxx/anti-power/releases) 下载对应平台的安装包:

- **Windows**: `anti-power-windows.exe`
- **macOS (Universal)**: `anti-power-macos-universal.dmg` (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: `anti-power-linux.AppImage`

预发布版及从 v5.6.6 或更早版本升级均需手动安装. 从 v5.7.0 起, Anti-Power 在启动时及之后每 24 小时检查一次正式版更新, 后台下载并验证签名和版本, 退出时安装 (隐藏或最小化窗口会让应用继续运行). 可在 **关于** 中手动检查更新, 查看下载进度, 或选择 **更新并退出** / **立即更新并重启**.

从源码运行需要 Node.js 22.12+ 和 Rust 1.95+:

```bash
cd patcher
npm install
npm run tauri:dev
```

## 导出与迁移

批量导出时勾选会话, 在列表底部点击 **导出** 并选择格式. 每条会话单独保存 (同名自动编号), 跳过仅索引和仅标题的记录, Markdown 还会跳过无消息会话. 单条失败不影响其余导出, 可在结果中查看原因, 点击 **取消** 会在当前条完成后停止.

Markdown 保留用户与助手消息全文及时间戳. ZIP 保留原会话 ID, 包含所选会话及子会话的数据库快照, 注解, 摘要索引, 相关缓存和 `brain/<id>/` 附件; 分支会话需单独导出, `manifest.json` 会列出跳过的符号链接.

在新机器上恢复时先退出相关客户端, 将包内的 `antigravity/` 或 `antigravity-cli/` 放入 `~/.gemini/` 下的空目标目录 (CLI 配置档亦可放入 `~/.cc-switch/agy/<profile>/`); 覆盖已有存储会替换其摘要库. 工作区文件和原机绝对路径需另行处理.

## 清理范围

按来源和会话 ID 清理以下数据:

| 位置 | 内容 |
|------|------|
| `conversations/<id>.db` 及 `-wal`, `-shm`, `-journal`, `<id>.pb` | 会话正文 |
| `brain/<id>/` | 日志和产物 |
| `annotations/<id>.pbtxt`, `presence/<id>.lock` | 注解和占用锁 |
| `conversation_summaries.db` | 摘要, 全文索引, 父子关系 |
| `agyhub_summaries_proto.pb`, `jetbox_summaries_proto.pb` | 摘要索引 |
| `cache/last_conversations.json`, `cache/conversation_metadata.json` | 最近会话和摘要缓存 |
| `history.jsonl` | Antigravity CLI 输入历史中属于该会话的条目 |
| `sidecar_data/<插件>/<面板>/events/*.json` | 插件 sidecar 事件 |
| `sidecar_data/<插件>/<面板>/logs/sidecar.log` | 已删会话的日志行 |
| Antigravity App 数据目录的 `app_storage.json` | 窗口布局和侧栏状态 |
| `sidecar_data/anti-power-usage/` 下的 `ledger.json` | 旧版 Anti-Power Usage 中该会话的合计, 并入匿名的 "已删除会话" |

- 含父会话和嵌套层级的子代理随父会话一起删除或备份; 仅记录根会话的需单独选择. `/fork` 出的会话独立保留.
- 确认后若发现新增子代理或索引, 列出 ID 并再次确认.
- 删除完整会话 (含随删子代理) 时, 一并清理其他来源中同 ID 的仅索引记录 (仍含会话数据的保留); 多来源均有完整副本时需分别勾选.
- 删除前扫描各本地来源, 将无会话文件, 附件, 提示词历史和已知迁移归档的历史残留索引计入确认框, 并在删除成功后一并清理 (无法完成核对时跳过).
- 源会话的 `.db` 缺失或为空且 Usage Monitor 标准数据目录仍有迁移归档或保护标记时, 拒绝删除源端残留, 以保留迁入会话可能引用的附件 (不检查自定义 `--data-dir`, 删除前请确认附件未被引用).
- Antigravity App 数据目录在 macOS 上是 `~/Library/Application Support/Antigravity`, Windows 上是 `%APPDATA%\Antigravity`, Linux 上是 `~/.config/Antigravity`.
- 不清理运行日志 (`log/`), 也不清理写到 `/tmp` 或项目目录里的文件.
- 清理后会压缩 `conversation_summaries.db` 以清除已删记录碎片 (若正被其他工具读取则延至下次清理); 已删文件不做磁盘级擦除.

App 和 CLI 的 **仅索引** 记录会在旁边标出所在存储, 并按同 ID 的完整副本推断来源 (缺失或冲突时显示 **来源未知**).

在 **选项** 中, **隐藏仅索引、仅标题和后台记录** 默认勾选, 仅影响列表显示和侧栏计数, 涵盖仅索引记录, 已核实的空会话, T3 Code 仅标题记录和临时文本生成请求, 以及 Magpie 模型探测, 自动标题和输入建议请求. 取消勾选或搜索完整会话 ID 即可查看. 下方随删除一并清理的选项默认关闭, 各项选择会单独保存.

所有来源均按内容判空, 不依赖工作目录名: 仅当独立会话的摘要, 数据库, 历史和附件均为空时才隐藏; 仅缺少对话正文仍会显示.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/options-zh-dark.png">
  <img src="docs/assets/screenshots/options-zh.png" width="232" alt="显示筛选, 会话清理选项和 Magpie 空模型探测清理入口">
</picture>

- **Antigravity App 网页缓存**: 清空 Antigravity App 数据目录下的 `Cache/` 和 `Code Cache/`. 这两个共用目录可能留有会话 ID; 应用会自动重建缓存, 下次启动稍慢.
- **Usage Monitor 会话记录**: 无本地副本留存时 (包括 T3 Code 和 Magpie 中的副本), 清除 SQLite 账本, JSON 迁移备份和旧版缓存中已删 App/CLI 会话及所选 VS Code 扩展会话 (含随删子代理) 的标题与提问, 以及 CLI 历史缓存标题和 Usage Monitor 1.6.4 的对应搜索条目 (含工作区路径和产物名), 保留用量和费用历史. 退出 Antigravity 客户端, 独立运行的 Usage Monitor 及 macOS 上的 UsageMonitorBar 后点击 **刷新**, 可继续清理. 勾选此项时, 刷新也会清理此前已删的 App 和 CLI 会话记录.
- **CC Switch 会话记录**: 从 `~/.cc-switch/` 的 `cc-switch.db` 及 `backups/*.db` 中删除所选会话及对应来源已无残留会话的同步进度 (`session_log_sync`), 并压缩数据库 (CC Switch 运行时跳过主库压缩, 退出后刷新即可复查). 不含对话正文的用量与费用历史会保留.
- **Cockpit Tools 会话记录**: 按来源清除 `~/.cockpit_tools/antigravity_token_usage` 或旧目录 `~/.antigravity_cockpit` 下 v6 SQLite 缓存中的会话 ID, 用量和标题 (支持默认 App/CLI 存储及 T3 Code 配置档), 保留账号配额历史和设置. 退出 Cockpit Tools 后点击 **刷新** 可重试.

Cockpit Tools 会根据本地会话重新统计用量; 即使未勾选此项, 删除会话后重新扫描也可能使历史 Token 总量减少.

会话删除提交后, 即使临时目录仍有残留, 也会继续清理应用数据, Usage Monitor, CC Switch 和 Cockpit Tools; 未完成项会列入结果并在后续扫描时重试 (macOS 和 Linux 上含当前用户拥有的只读临时目录及旧版本残留).

删除前须退出 Antigravity App, CLI 及运行该扩展的 VS Code 窗口; Antigravity IDE 运行时同样会拒绝清理. 清理被拦截时会显示阻塞进程的名称和 PID. 删除无法撤销.

点击 **刷新** 会清除上次操作的结果提示, 仅保留新扫描中仍需处理的事项.

macOS 上打开会话管理或点击 **刷新** 时, 会检测 VS Code 扩展留下的 `agy` 后台进程; 关闭窗口后若 VS Code 仍在运行, 仅列出已脱离扩展宿主且无客户端连接的进程. 在支持的 macOS 版本上, 点击 **停止后台进程** 并确认后, Anti-Power 会复核进程身份并确认仍无客户端连接再请求退出 (仍在运行的任务可能中断).

如果清理中途退出, 关闭上述客户端后重新打开 Anti-Power 或刷新列表: 已提交的清理会继续收尾, 尚未提交的清理会还原; 无法恢复时列表上方会给出提示.

### T3 Code 和 Magpie 会话

启动或点击 **刷新** 时检测本机已安装的 **T3 Code** 和 **Magpie**, 即使尚无会话也会显示在侧边栏. **全部** 同样包含这两个来源. 不同配置档下的同 ID 会话分开显示.

混选时, 只读的完整会话可以一同导出. Markdown 需要可读取的对话日志, ZIP 备份需要原始 `.db` 或 `.pb`. 批量删除会跳过只读记录, 确认框显示跳过的数量. 所选记录全部只读时, 列表底部显示 **只读** 并隐藏删除按钮.

T3 Code 默认读取 `~/.t3/userdata/providers/antigravity/<profile>/antigravity-acp` (可用用户主目录内的绝对路径 `T3CODE_HOME` 替换 `~/.t3`). 仅标题记录保持只读, 可定位标注文件. 清理所选仅索引记录或删除预览中的同 ID 关联索引前, 请先退出 T3 Code; 清理会保留无关的 T3 Code 索引, 完整会话, 仍含本地数据的子代理树以及插件事件和日志.

### Magpie 模型探测会话

Magpie 列表中的记录均只读. 退出 Magpie 和 Antigravity 客户端后, 在 **选项** 中选择 **清理 Magpie 模型探测会话**, 确认各目录和数量后按目录复核. 仅永久删除工作目录名为 `agy-models-*` 或 `magpie-agy-models-*` (`*` 为 6 位字母或数字) 的空探测会话及其索引. 其他空会话, 普通会话, 自动标题和输入建议请求及其索引均保留.

在 `XDG_STATE_HOME` (默认 `~/.local/state`) 下查找 `agy-bridge/accounts/<账号>/.gemini/`, `agy-bridge/agy-home/` 和旧版 `magpie-agy-bridge/agy-home/` 中的 `antigravity-cli/`. 若 `AGY_BRIDGE_GEMINI_DIR` 指向自定义绝对路径, 只使用该路径下的 `antigravity-cli/`.

## 任务日志防护

[Antigravity App 2.40.1](https://antigravity.google/docs/changelog/#rel-hub-2.40.1) 减少了活跃会话和长耗时命令的后台磁盘写入. 启动或刷新时检测到 App 2.40.1 及以上版本, 会隐藏此页面并自动卸载未修改的防护插件 (重启运行中的客户端后生效); 若目录有改动, 未知文件或符号链接, 则保留原样并提示. 旧版或版本未知时保留原有设置和入口.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/guard-zh-dark.png">
  <img src="docs/assets/screenshots/guard-zh.png" alt="任务日志防护页面的只读检测和两种可选防护模式">
</picture>

在旧版 App 中, 即使用了 `head -n`, 一行超长输出也可能让后台任务日志膨胀, 后续输出又会触发[全量重写](https://discuss.ai.google.dev/t/antigravity-is-about-to-kill-my-ssd/208954). 在侧边栏打开 **任务日志防护** 即可检查.

- **只读检测** (默认): 打开页面或点击 **刷新** 时, 间隔 2 秒比较 App, CLI 和 CC Switch 配置档中任务日志的大小和修改时间. 列出达到 5 MiB 的日志, 有变化的排在前面; 点击 **查找会话** 定位, 若任务仍在大量输出请在原客户端取消. 无需安装插件, 不测量 SSD 写入量.
- **温和防护** (推荐): 安装[规则](patcher/src-tauri/anti-power-log-guard/rules/AGENTS.md), 提醒 AI 缩小搜索范围并限制预览输出. 不拦截命令, 无需 Node.js.
- **严格防护**: 确认后添加 [PreToolUse 钩子](https://antigravity.google/docs/hooks/), 每次调用 `run_command` 前用 Node.js 检查并拦截可能大量输出的递归搜索或 `tail -f` 等命令. 可能误拦或漏检, 无法中止已有任务或限制数据库写入.

切换到温和防护会移除钩子, 卸载后恢复只读检测. Anti-Power 会保留 `~/.gemini/config/plugins/anti-power-log-guard` 中未知或改过的文件. 变更后重启客户端, 在 **Customizations → Installed** 检查插件状态, 或在 CLI 用 `/hooks` 查看钩子.

## 用量监控

在侧边栏的 **用量监控** 页面可将 [Usage Monitor 最新正式版](https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest) 安装到 `~/.gemini/config/plugins/usage-monitor` 或卸载. 在 Antigravity 的 **Customizations → Installed** 中启用后即可查看缓存命中率和账号额度. 如果启用了 CLI 状态栏或 `#usage` 钩子, 卸载前请先在 Usage Monitor 中关闭.

macOS 上如另装了 UsageMonitorBar, 卸载插件前请先运行 `node ~/.gemini/config/plugins/usage-monitor/sidecars/panel/macos-menubar.mjs uninstall` (安装时指定过目录则传入相同的 `--app-dir`), 以移除菜单栏应用和登录启动项.

安装时会为官方插件添加两个 Anti-Power 按钮, 可从面板顶栏打开当前本地会话, 或从 **控制中心 → 常规** 打开 **用量监控** 页面. 插件通过内置 ZIP 更新时会重新应用按钮补丁. 若插件代码不再匹配, 安装或更新会跳过按钮, 不影响插件本身. 若 ZIP 更新后按钮消失, 点击 **更新跳转补丁** 并重启插件即可恢复.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/screenshots/monitor-zh-dark.png">
  <img src="docs/assets/screenshots/monitor-zh.png" alt="用量监控页中 Usage Monitor 1.6.4 的更新跳转补丁按钮和已启用的 VS Code 状态栏监控">
</picture>

macOS 用户可先退出 Antigravity, 再点击 **启动 Antigravity 并启用挂载**, 使用顶栏或输入框中的用量胶囊.

VS Code 支持两种独立方式:

- 用量胶囊需要 Usage Monitor v1.5.7 及以上. 首次启用调试端口后, 需完全退出并重开 VS Code. Usage Monitor 检测到活动端口后, 默认将胶囊挂载在 Antigravity 聊天输入框旁, 面板顶栏可打开当前会话.
- **启用状态栏监控** 适用于已验证的 Google Antigravity VS Code 扩展 1.13.0 和 1.14.0 构建. 底栏显示当前会话最近一次已完成调用的输出速度, 首字延迟和上下文占用 (无会话指标时显示最低剩余额度). 悬停可查看各池额度与重置时间. 启用, 更新或还原后重载对应窗口.

如果之前用 v5.1–5.2 安装过 Anti-Power Usage, 可先在旧版中卸载它并还原 CLI 状态栏. 原账本保留在本机, Usage Monitor 不会导入.

## 旧版补丁

Google Antigravity 已内置 LaTeX 和 Mermaid 渲染, 补丁功能已移除. [v4.0.0](https://github.com/mikessslxxx/anti-power/releases/tag/v4.0.0) 是最后一个包含补丁的版本, 支持到 Antigravity IDE v2.0.6.

## 文档

- 更新日志: [CHANGELOG_ZH.md](CHANGELOG_ZH.md)
- 发布指南: [release-guide.md](docs/guides/release-guide.md)

## 贡献

欢迎提交 Issue 和 Pull Request.

## 致谢

- [@daoif](https://github.com/daoif) (原作者)
- [@syanle](https://github.com/syanle)
- [@Sophomoresty](https://github.com/Sophomoresty)
- [@Wusir7355608](https://github.com/Wusir7355608)
- [@aiaiads](https://github.com/aiaiads)
- 社区友链: [LINUX DO](https://linux.do/)

## 许可证

[GPL-3.0](LICENSE). v5.0.1 及更早版本以 MIT 许可发布, 相应声明保留在 [LICENSE-MIT](LICENSE-MIT).
