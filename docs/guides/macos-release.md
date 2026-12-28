# macOS 发布与打包手册（v0.2）

本文档说明 `huanyu-lumen` 在 macOS 15+ Apple Silicon 上的 DMG 安装包构建、可选 Apple Developer ID 签名公证与 Tauri Updater 签名、第三方许可刷新、严格 LGPL FFmpeg 合规以及 16:9 / 9:16 出口量化门禁复测流程。

## 1. 前置工具

- macOS 15+ Apple Silicon（如 M5）
- Xcode Command Line Tools（`xcode-select --install`）
- Rust stable（`aarch64-apple-darwin`）
- Node.js 22+ 与 `npm ci`
- `cargo-deny` 与 `cargo-about`（`cargo install cargo-deny cargo-about`）
- 可选（仅调色板优化 GIF 导出 / 外置 remux）：严格 LGPL 动态构建 FFmpeg（设置 `LUMEN_FFMPEG_BIN` 或置于 `third_party/ffmpeg/bin/ffmpeg`）

## 2. 许可与 NOTICE 刷新

每次变更依赖或发布前执行：

```bash
cargo deny check
cargo about generate about.hbs -o THIRD_PARTY_NOTICES
cargo run -p xtask -- check-guardrails
```

若随包分发严格 LGPL 动态 FFmpeg，必须将 `<ffmpeg> -buildconf` 输出保存至 `third_party/ffmpeg/buildconf.txt` 并确认 `check-guardrails` 报告 `0 error(s), 0 warning(s)`（见 [`third_party/ffmpeg/LGPL_NOTICE.md`](../../third_party/ffmpeg/LGPL_NOTICE.md)）。

## 3. 严格 LGPL FFmpeg 合规

- macOS 默认视频编码与 MP4 封装使用原生 **VideoToolbox（H.264）** 与 **AVAssetWriter / AudioToolbox（AAC-LC）**，无需捆绑 FFmpeg。
- 外置 FFmpeg 仅供可选 GIF 调色板导出或显式无损 remux 使用，绝不静态链接；严禁 `--enable-gpl`、`--enable-nonfree`、`libx264`、`libx265`。
- `LgplFfmpegRemuxer` 与 `LgplFfmpegGifExporter` 在运行前会执行 `<ffmpeg> -buildconf` 校验，任何 GPL / nonfree 构建将被立即拒绝。

## 4. 构建 DMG 安装包

```bash
npm ci
npm run build
npx tauri build --bundles dmg
```

说明：
- `src-tauri/tauri.conf.json` 默认 `bundle.targets = ["nsis"]`；在 macOS 上通过 `--bundles dmg` 显式覆盖产出 DMG。
- `bundle.licenseFile = "../LICENSE"` 与 `bundle.resources`（`notices/THIRD_PARTY_NOTICES`、`notices/FFMPEG_LGPL_NOTICE.md`）会自动随包附带。
- `bundle.createUpdaterArtifacts = true` 会在配置 Updater 私钥时同步生成 `*.app.tar.gz` 与 `*.sig`。
- 当前 `src-tauri/icons/` 仅包含 `icon.ico` 与 `icon.png`；正式公开发布前按需补充 `icon.icns`。

### Apple Developer ID 签名、公证与 Updater Secrets（可选）

不配置签名 Secrets 时，`npx tauri build --bundles dmg` 仍会产出可本机安装测试的 DMG。正式分发前请在 GitHub Actions Secrets 或本机环境变量中配置：

- `APPLE_SIGNING_IDENTITY`（Developer ID Application 证书名）
- `APPLE_ID` / `APPLE_PASSWORD`（App 专用密码）/ `APPLE_TEAM_ID`（公证用）
- `TAURI_SIGNING_PRIVATE_KEY` 与 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（Tauri Updater 签名）

通过 GitHub Actions 触发（已与 PR CI 拆分为独立工作流 `.github/workflows/release.yml`，不会连带重跑双端全量检查）：在 Actions 页面运行 `Release` 的 `workflow_dispatch` 并勾选 `build_dmg`、推送 `v*` tag，或给 PR 添加 `build-dmg` 标签（对应 `macos-release` 作业；必需产物 `huanyu-lumen-macos-dmg`，可选 updater 产物 `huanyu-lumen-macos-updater`）。未配置 `TAURI_SIGNING_PRIVATE_KEY` 时会自动通过临时 `--config` 关闭 `createUpdaterArtifacts`，避免构建失败。

## 5. macOS 出口量化门禁复测（16:9 + 9:16）

先生成标准 30s 1080p60 样例包并构建 release 二进制：

```bash
cargo run --release -p xtask -- sample gen
cargo build --release -p xtask -p huanyu-lumen
```

依次复测 16:9 / 9:16 金图、30s 9:16 硬编导出与冷启动：

```bash
# 2s 金图（16:9 与 9:16），用于与 Windows 金图双向 cross-ssim compare
cargo run --release -p xtask -- cross-ssim render \
  --project .scratch/samples/lumen-sample.lumenproj \
  --out .scratch/diag/mac-golden-16x9 --seconds 2 --aspect 16:9
cargo run --release -p xtask -- cross-ssim render \
  --project .scratch/samples/lumen-sample.lumenproj \
  --out .scratch/diag/mac-golden-9x16 --seconds 2 --aspect 9:16

# 双向跨端 SSIM >= 0.99（分别对 16:9 与 9:16 执行）
cargo run --release -p xtask -- cross-ssim compare \
  --a .scratch/diag/win-golden-9x16 --b .scratch/diag/mac-golden-9x16 --min-ssim 0.99

# 30s 9:16 (1080x1920@60fps) 硬编导出 < 10s + SSIM >= 0.995
./target/release/xtask cross-ssim render \
  --project .scratch/samples/lumen-sample.lumenproj \
  --out .scratch/diag/v02-9x16-30s --seconds 30 --aspect 9:16

# 30s 16:9 (1080p60) 导出门禁 < 10s + SSIM >= 0.995
LUMEN_DIAG_EXPORT=1 ./target/release/huanyu-lumen
cat .scratch/diag/export-report.json

# 冷启动 < 2s
LUMEN_DIAG_COLDSTART=1 ./target/release/huanyu-lumen
cat .scratch/diag/coldstart-report.json

# 30s 静音播放 >= 55fps + 音画 p95 < 16ms
LUMEN_DIAG_PLAYBACK=1 ./target/release/huanyu-lumen
cat .scratch/diag/playback-report.json
```

> 双平台公开发布红线（D9 / D10）：须等待 Windows 11 x64 与 macOS 15+ Apple Silicon（M5）在同一天通过全部 v0.1 + v0.2 量化门禁（含 9:16 30s `< 10s`、`SSIM >= 0.995` 与双向跨端 `SSIM >= 0.99`）后，方可执行首次公开发布。
