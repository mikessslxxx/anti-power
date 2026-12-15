# Release Notes / 发布说明 (v5.7.0-rc.2)

## 会话管理

- 修复分账号 Magpie 会话未显示的问题; 不同账号的同 ID 会话分开显示和导出, 清理空模型探测会话前按目录列出待清理数量
- 默认隐藏仅索引记录, T3 Code 仅标题记录和 Magpie 后台请求 (同步影响侧栏计数), 可在 **选项** 中取消勾选 **隐藏仅索引、仅标题和后台记录** 查看, 或输入完整会话 ID 查找
- 移除会话详情中的 **只读** 和 **仅索引** 标签 (左侧列表保留 **仅索引**); 所选记录全部只读时, 列表底部显示 **只读**, 完整会话仍可导出
- 加快批量删除前的跨库同 ID 索引检查, 减少浏览大型会话列表和长对话时的重复渲染
- 修复并发读取后偶发的会话清理锁冲突

## macOS

- 修复关闭全屏窗口时偶发的黑屏, 窗口会先退出全屏再隐藏

---

## Session management

- Fix missing Magpie sessions in per-account stores; keep matching IDs across accounts separate when browsing and exporting, and list per-store probe counts in the cleanup confirmation
- Hide index-only records, title-only T3 Code entries, and Magpie background requests by default (updating sidebar counts); clear **Hide empty and background records** in **Options** to show them, or search by full session ID
- Remove the **Read-only** and **Index only** badges from session details (keeping **Index only** in the list); when all selected records are read-only, the batch bar shows **Read-only** while full sessions remain exportable
- Speed up batch deletion previews for sessions with matching indexes in other stores, and reduce redraws when browsing large session lists and long conversations
- Fix intermittent cleanup lock conflicts after concurrent reads

## macOS

- Fix an intermittent black screen when closing a full-screen window by leaving full screen before hiding

---

## 安装 / Installation

此候选版需手动安装. 应用内仅推送正式版更新.

Install this release candidate manually. In-app updates only deliver stable releases.

- **Windows**: 下载 `anti-power-windows.exe` 安装运行 / Download and run `anti-power-windows.exe`
- **macOS (Universal)**: 下载 `anti-power-macos-universal.dmg` 安装 (ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`) / Download `anti-power-macos-universal.dmg` (ad hoc signed; if macOS reports it is damaged, run `xattr -cr /Applications/Anti-Power.app`)
- **Linux**: 下载 `anti-power-linux.AppImage` 运行 / Download and run `anti-power-linux.AppImage`
