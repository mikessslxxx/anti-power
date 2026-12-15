# Anti-Power 发布指南

## 从 Beta 到正式版

- **Beta → RC**: 可以继续改功能和修问题. 功能范围确定后发 RC, 说明写相对上一个预发布版的变化.
- **RC → 正式版**: 可以修问题和调整文案. 改动影响数据或主要操作时, 建议再发一个 RC 验证. 只有版本号和文档变动时可直接发正式版.
- **正式版说明**: 对比上一个正式版, 按功能汇总最终保留的变化和升级注意事项. 合并重复项, 省略测试期间撤回的功能和预发布安装提示. 保留已发布的标签和日志, 将本版中英文日志正文原样复用到 `release-notes.md`.

## 版本号同步

| 文件 | 位置 |
|------|------|
| `patcher/package.json` | `version` (前端和 Tauri 应用版本均取自这里) |
| `patcher/src-tauri/Cargo.toml` | `version` |
| `README.md`, `README_ZH.md` | 已核对的 Antigravity App, CLI, VS Code 扩展及 Usage Monitor 徽章与版本 |
| `CHANGELOG.md`, `CHANGELOG_ZH.md` | 新版本记录 |
| `release-notes.md` | 本次发布说明 (复用当期中英文更新日志) |

改完版本号后在 `patcher/` 运行 `npm install`, 在 `patcher/src-tauri/` 运行 `cargo check`, 让两个 lock 文件同步.

## README 截图

界面或操作入口变化时更新受影响的视图; 仅变更版本号时沿用旧图, 图注保留实际截图版本.

1. **准备示例**: 使用只读 Demo 或独立示例存储 (虚构项目和 `/Users/demo` 等路径), 拍摄前确保画面无真实对话, 路径或账号信息. 会话主图展开父会话并选中子代理, 同屏展示层级与排查结论.
2. **取景**: 主图优先用 macOS 原生窗口截图 (`⌘⇧4` 后按空格点窗口, 保留圆角与透明阴影), 菜单和插件页可截局部. 同一视图的中英文与深浅色保持相同选中项和取景范围.
3. **导出与脱敏**: 原图留在仓库外; 按源色域转 sRGB, 保留透明通道, 从像素重编码为 PNG 以去除 EXIF/XMP/文本等元数据.
4. **命名与接入**: 放入 `docs/assets/screenshots/`, 按 `<view>-{zh,en}[-dark].png` 命名 (`sessions`, `options`, `monitor`, `guard`), 沿用两份 README 的 `<picture>` 结构并更新对应语言 `alt`.
5. **暂存前核对**: 暂存后预览中英文 README 的明暗配色与可读性, 并用 `pngcheck` 检查暂存副本 (应仅含 `IHDR`, `sRGB`, `IDAT`, `IEND` 块, 若见 EXIF 或文本块则重新从像素导出):

```bash
git show :docs/assets/screenshots/sessions-zh.png | pngcheck -v
```

## 应用图标

更新图标时, 从 [icon.html](../../icon.html) 导出默认版和 macOS 版: 默认版用于前端, README 及 `tauri icon` 批量生成; macOS 版 (1024 px 画布含 824 px 底板) 需在批量生成后单独替换带留白的 `patcher/src-tauri/icons/icon.icns`.

## 发布流程

1. 按上表同步版本号, 在 `release-notes.md` 写好发布说明.
2. 在仓库根目录核对并提交本次发布的改动, 然后推送标签:

```bash
git add -A -- .
git diff --cached --stat
git commit -m "release: vX.Y.Z"
git tag vX.Y.Z
git push origin master vX.Y.Z
```

3. 标签会触发 GitHub Actions, 在 Windows, macOS, Linux 上构建并创建 Release, 说明取自 `release-notes.md`. 进度见仓库的 **Actions** 页面.

产物包含安装包 `anti-power-windows.exe`, `anti-power-macos-universal.dmg`, `anti-power-linux.AppImage`, 以及自动更新使用的 `anti-power-macos-universal.app.tar.gz` 和 `latest.json` (Windows 和 Linux 复用安装包).

macOS 构建使用 ad hoc 签名, 首次打开若提示 "已损坏", 运行 `xattr -cr /Applications/Anti-Power.app`.

## 更新签名

发布工作流通过 `tauri.release.conf.json` 启用 Tauri 更新签名, 从仓库 Secrets 读取 `TAURI_SIGNING_PRIVATE_KEY` 和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; 仓库内仅提交 `tauri.conf.json` 中的公钥. 妥善备份私钥和密码, 丢失后旧客户端无法验证新密钥签署的更新.

`.github/scripts/prepare-release.py` 将各平台下载地址和签名写入 `latest.json`. 正式版发布后核对 [更新清单](https://github.com/mikessslxxx/anti-power/releases/latest/download/latest.json) 的版本和四个目标 (两种 macOS 架构共用通用包); 预发布版不替换正式版清单.

## 本地构建

```bash
cd patcher
npm run tauri:build
```

产物在 `patcher/src-tauri/target/release/`. `tauri.conf.json` 的 `bundle.targets` 为 `[]` 时只生成可执行文件, 用 `--bundles dmg` 等参数生成安装包.

## 版本号规范

- **Major**: 不兼容的重大变更
- **Minor**: 新增功能
- **Patch**: 问题修复
- **预发布**: 用 `vX.Y.Z-beta.1` 或 `vX.Y.Z-rc.1` 等标签, 版本号保留后缀. 工作流自动标记为 Pre-release, 应用内仅检查正式版更新.
