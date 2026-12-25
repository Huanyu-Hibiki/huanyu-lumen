# Windows 发布与打包手册（M4）

本文档说明 `huanyu-lumen` 在 Windows 11 x64 上的安装包构建、Tauri Updater 签名、第三方许可刷新、严格 LGPL FFmpeg 集成与出口量化门禁复测流程。

## 1. 前置工具

- Rust stable（`x86_64-pc-windows-msvc`）+ Visual Studio Build Tools
- Node.js 22+ 与 `npm ci`
- `cargo-deny` 与 `cargo-about`（`cargo install cargo-deny cargo-about`）
- NSIS 3.x（`makensis` 在 `PATH` 中，或由 `tauri build` 联网下载缓存）
- 可选（仅 GIF 导出 / 外置 remux）：严格 LGPL 动态构建 FFmpeg（设置 `LUMEN_FFMPEG_BIN` 或置于 `third_party/ffmpeg/bin/ffmpeg.exe`）

## 2. 许可与 NOTICE 刷新

每次变更依赖或发布前执行：

```powershell
cargo deny check
cargo about generate about.hbs -o THIRD_PARTY_NOTICES
cargo run -p xtask -- check-guardrails
```

若同时随包分发严格 LGPL 动态 FFmpeg，必须将 `<ffmpeg> -buildconf` 输出保存至 `third_party/ffmpeg/buildconf.txt` 并确认 `check-guardrails` 报告 `0 error(s), 0 warning(s)`（见 [`third_party/ffmpeg/LGPL_NOTICE.md`](../../third_party/ffmpeg/LGPL_NOTICE.md)）。

## 3. 构建 NSIS 安装包

```powershell
npm run build
npx tauri build --bundles nsis
```

`src-tauri/tauri.conf.json` 已配置：
- `bundle.targets = ["nsis"]`
- `bundle.installMode = "currentUser"`
- `bundle.languages = ["SimpChinese", "English"]`（含 `displayLanguageSelector: true`）
- `bundle.licenseFile = "../LICENSE"`
- `bundle.resources` 自动附带 `notices/THIRD_PARTY_NOTICES` 与 `notices/FFMPEG_LGPL_NOTICE.md`
- `bundle.createUpdaterArtifacts = true`

### Updater 签名密钥配置（可选但推荐）

1. 一次性生成密钥对（私钥严禁入库）：
   ```powershell
   npx tauri signer generate -w ~/.tauri/huanyu-lumen.key
   ```
2. CI 或本机发布前注入环境变量：
   - `TAURI_SIGNING_PRIVATE_KEY`
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
3. 若接入远端自动更新端点，在 `src-tauri/tauri.conf.json` 的 `plugins.updater` 填入公钥与 `latest.json` 地址（并随 M3-2 macOS 构建合并双端签名清单）。

通过 GitHub Actions 触发（独立工作流 `.github/workflows/release.yml`，与 PR CI 解耦）：在 Actions 页面运行 `Release` 的 `workflow_dispatch` 并勾选 `build_nsis`、推送 `v*` tag，或给 PR 添加 `build-nsis` 标签（对应 `windows-release` 作业；必需产物 `huanyu-lumen-windows-nsis`，可选 updater 产物 `huanyu-lumen-windows-updater`）。未配置 `TAURI_SIGNING_PRIVATE_KEY` 时会自动通过临时 `--config` 关闭 `createUpdaterArtifacts`，避免空私钥导致构建失败。

## 4. Windows 出口量化门禁复测

先生成 30s 标准 1080p60 样例包（如尚未生成）：

```powershell
cargo run --release -p xtask -- sample gen
cargo build --release -p huanyu-lumen
```

在安静/静音模式下依次执行：

```powershell
# 30s 1080p60 导出 < 10s + SSIM >= 0.995
$env:LUMEN_DIAG_EXPORT = "1"
.\target\release\huanyu-lumen.exe
Remove-Item Env:LUMEN_DIAG_EXPORT
Get-Content .scratch\diag\export-report.json

# 冷启动 < 2s
$env:LUMEN_DIAG_COLDSTART = "1"
.\target\release\huanyu-lumen.exe
Remove-Item Env:LUMEN_DIAG_COLDSTART
Get-Content .scratch\diag\coldstart-report.json

# 30s 静音播放 >= 55fps + 音画 p95 < 16ms
$env:LUMEN_DIAG_PLAYBACK = "1"
.\target\release\huanyu-lumen.exe
Remove-Item Env:LUMEN_DIAG_PLAYBACK
Get-Content .scratch\diag\playback-report.json
```

> 双平台公开发布红线（ADR / 实现计划 M4）：须等待 macOS 15+ Apple Silicon（M5）完成 M3-2 并在同一天通过全部 7 项量化红线后，方可执行首次公开发布。
