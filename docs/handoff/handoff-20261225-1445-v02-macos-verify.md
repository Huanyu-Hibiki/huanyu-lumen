# Handoff: macOS M5 Verification & Release Gate for `feat/v0.2`

- **生成时间**：`2026-12-25 14:45 +08:00`
- **仓库与分支**：`Huanyu-Hibiki/huanyu-lumen` · `feat/v0.2`
- **代码基准 Commit SHA**：`e41b631`（`e41b631b32890533921d38a89d15cffebaf2cc90`；本交接文档紧随该提交落盘，提交后工作区干净；未合并 `main` / `origin/main`）
- **决策与计划真相源**：`docs/designs/2026-12-25-v02-decision-alignment.md` · `docs/plans/2026-12-25-v02-implementation-plan.md` · `docs/research/2026-12-25-v02-exit-gates.md`

## 1. 当前目标与可判定完成标准

在 macOS 15+ Apple Silicon（M5）实机补齐 `huanyu-lumen` v0.2 的 macOS 端实测与自用打磨验收，确认 GitHub Actions 双端 CI（含 9:16 双向 `cross-ssim` 与 `macos-release` DMG）全绿后，将 `feat/v0.2` 合入 `main`：

- macOS 30s 9:16（`1080×1920@60fps`）硬编导出 `< 10.0 s` 且 `ssim_frame0 >= 0.995`；
- macOS 30s 16:9（`LUMEN_DIAG_EXPORT=1`）硬编导出 `< 10.0 s` 且 `SSIM >= 0.995`；
- macOS 冷启动（含 `.scratch/samples/lumen-sample.lumenproj`）`internal_ready_ms < 2000 ms`；
- macOS 30s 静音播放 `>= 55 fps` 且音画误差 `p95 < 16 ms`；
- 实录 1 条真实技术教程并导出一横（16:9）一竖（9:16）确认观感与字幕安全区（D10 / V2-8 自用打磨槽位）；
- GitHub Actions PR CI（`windows-checks`、`macos-checks`、`cross-interop-win-opens-mac`、`cross-interop-mac-opens-win`，16:9 与 9:16 双向 `SSIM >= 0.99`）及独立发布工作流 `.github/workflows/release.yml`（`build_dmg` / `build-dmg` 与 `build_nsis` / `build-nsis`）全绿；
- 将实测数据回填至 `docs/research/2026-12-25-v02-exit-gates.md`，并把本交接文件归档至 `docs/handoff/archive/`。

## 2. 已确认决策与明确不做（Out of Scope）

- **核心范围（D1–D10）**：见 `docs/designs/2026-12-25-v02-decision-alignment.md`（9:16/1:1 `smart_crop` & `fit_card` 双模式、中央 ~50% 死区跟随 + L3 切窗守卫、竖屏专属 `split_top` 35/65、字幕底部 15% 安全区、`SCHEMA_VERSION = 2` 向后兼容、统一双音轨变速混音、`Timeline.tsx` 拆分 + 字幕/步骤拖边、`lumen context` 遥测摘要与两遍密码脱敏、`macos-release` DMG 流水线）。
- **明确不做**：不接回 `zero_copy_dx12` 实时解码；不接 `tauri-plugin-updater` 远端托管与 `latest.json`；不做薄 stdio MCP / `lumen subtitles generate` / WSOLA / 可拖拽分屏分隔线 / `split_bottom` / 按画幅多套轨道副本；维持零 LLM BYOK、洁净室、许可白名单与 LGPL FFmpeg。
- **工程铁律**：全链路 `TimeUs(i64)` 微秒（衍生轨仅存 `SourceAnchor`）；`lumen-ir` 零 OS/GPU/异步/I/O；产品源码文件 `<= 400` 行；`src/i18n.ts` `zh-CN`/`en` 键完全对称；`AGENTS.md <= 4096 B`；绝不写入密钥或 token。

## 3. 已完成进展与客观证据

### 3.1 提交链（`a21d069..e41b631`，均在 `feat/v0.2`）
- `27adac6` — V2-1：`FramingMode`、`VALID_CANVAS_ASPECTS`、`Command::SetCanvasLayout`、单一 `resolve_stage_layout` 纯核与 v0.1 指纹保留
- `f76d3c3` — V2-5：`lumen-media/src/audio_mix.rs` 共享双音轨变速混音器，导出与预览 `AudioClock` 共用
- `748b959` — V2-6：拆分 `src/Timeline.tsx`（841 → 352 行）至 `src/timeline/*`（全部 `<= 400` 行）并接入字幕/步骤拖边
- `656dc77` — V2-7：`lumen context` 补齐 `screen_terms` / `clicks` / `--timeline-range` 与 `SKILL.md`
- `fc75f7d` — 集成修复：`V2-5` 测试 `Canvas` 字面量补 `framing_mode: None`
- `35f7ac6` — V2-2：`ViewportCrop`、`eval_reframe_viewport`（中央 50% 死区零位移、L3 300ms 切窗抑制、兼容 `"kind": "window"` 与 `"window_change"`）
- `d41a152` — V2-3：删除重复 `geometry.rs`，`FrameComposer` 6 Pass 统一走 `resolve_stage_layout` + `ViewportCrop`；修复 `WinMfDecoder` `CURRENTMEDIATYPECHANGED` 行填充/UV 偏移 Bug；新增自包含 `1080×1920` & `1080×1080` 导出 `SSIM >= 0.995` 测试
- `d52c690` — V2-4：删除重复 `card_uv_bounds`，统一 `preview_layout.rs` 双向逆变换；新增 `CanvasAspectBar.tsx`、`timeline_set_canvas_layout`、动态 `preview_slot_size`（`split_top` 仅 9:16 显示）
- `09877f9` — V2-8：`ci.yml` 新增 `macos-release` DMG 流水线与 9:16 双向 `cross-ssim`；落盘 `docs/guides/macos-release.md`、`v02_v01_compat.rs` 与 `2026-12-25-v02-exit-gates.md`
- `de76a77` — 双轴 Review 修复（Core）：`split_top` 无真实摄像头退化为全主屏、`WinMfDecoder` 空样本有界重试 + `parse_mf_media_type_meta`、`ReframeSampler`（`O(N)` 预计算 / `O(log N)` 查询）、`context.rs` 两遍密码脱敏 + `from_utf8_lossy`、`context_telemetry.rs` 64 MiB 限额 + `.CACHE` 校验、马赛克方形比例修复、`audio_mix.rs` 4 小时分配上限
- `2f4c2d9` — 双轴 Review 修复（App）：`review_cmds.rs::timeline_accept_proposal` 补调 `sync_playback_audio`、`CursorTrackCache` 锁外读盘与 `LiveCameraState` 缓存 `ReframeSampler`、`audio_projection_signature` 跳过非音频重载、消除 `playback_audio.rs` 1.88 let-chain、`PreviewSlot.tsx` 异步取消守卫、`useTimelineEdgeDrag.ts` 随 `state` 变更取消拖边、`ci.yml` 拆分 DMG（`error`）与 updater（`warn`）上传
- `e41b631` — `retro` 固化 `docs/CODING_STANDARDS.md` 并补录 Windows 含样例包冷启动实测
- `563d3be` — 修复非 Windows 平台 `crates/lumen-media/src/decoder_meta.rs` `dead_code` clippy 报错
- `5e62877` — 修复 macOS `AVAssetWriter` interleave 死锁、`CLOCK_MONOTONIC` 超时与 `playback_audio_tests.rs` 抖动（PR #1 `CI` run `51748810673` 含 16:9 + 9:16 双向 `cross-ssim` 全绿）

### 3.2 Windows 全量验证与实机门禁（`2f4c2d9` / `e41b631`）
- 最终 8 项联合门禁：`cargo fmt --all --check`、`npx tsc --noEmit`、`npm test`（14/14）、`npm run build`、`cargo clippy --workspace --all-targets --offline -- -D warnings`、`cargo run --offline -p xtask -- check-guardrails`（`0 error(s), 0 warning(s)`）、`cargo deny check`（`advisories ok, bans ok, licenses ok, sources ok`）、`cargo test --workspace --offline --no-fail-fast`（**111 suites / 444 passed / 0 failed / 1 ignored**）。
- Windows 30s 9:16（`1080×1920@60fps`，8 Mbps）硬件导出：**`wall_secs = 8.68 s`**（`207.47 fps`, `< 10.0 s`），**`ssim_frame0 = 0.99975`**（`>= 0.995`），`decode_active_secs = 7.96 s`。
- Windows 含样例包冷启动（`LUMEN_DIAG_COLDSTART=1`，3 轮）：**`912.9 / 712.5 / 727.4 ms`**（全部 `< 2000 ms`，无残留进程）。

## 4. 阻塞点、未决假设与已知风险

- **待 macOS 实机验证**：`#[cfg(target_os = "macos")]` 的 VideoToolbox 9:16/1:1 硬编、Metal `FrameComposer`、`MacMetalSurfaceHost` 动态画幅重排（几何与显隐解耦）、`split_top` 分屏与实时双音轨变速混音尚未在 M5 实机手测。
- **待 CI 验证**：拆分后的 `.github/workflows/ci.yml`（CI `opt-level=2`、复用预编译 `xtask`、Node 24 Actions、`concurrency` + `timeout-minutes`）与 `.github/workflows/release.yml`（`windows-release` NSIS + `macos-release` DMG）待本轮 PR #1 实跑验证。
- **已知非阻塞项（Axis A 审查留存）**：
  - `crates/lumen-ir/src/reframe.rs` 空闲段当前为恒速线性夹紧（`1.2 UV/s`）且仅跟随 `moves`，非阻尼弹簧 / 不含独立点击事件跳转；
  - 尚无交互式修改 `Payload::Audio { gain_db, muted }` 的前端/CLI 命令；
  - `set_canvas_layout` 对 `aspect: "16:9"` + `framing_mode: Some(SmartCrop)` 未在 IR 侧归一化（渲染期仍强制 `FitCard`）；
  - `src-tauri/src/playback.rs` 保留 2 处既有 Rust 1.88 let-chain；`src/App.tsx` 为 887 行、`src/PreviewSlot.tsx` 为 447 行。

## 5. 推荐下一棒动作（macOS M5）

1. **拉取分支并核验锚点**：
   ```bash
   git fetch origin
   git checkout -B feat/v0.2 origin/feat/v0.2
   git log -n 5 --oneline
   ```
   确认 `e41b631` 在 `HEAD` 祖先中。
2. **先读上下文文件**：
   - `AGENTS.md`、`docs/guides/macos-release.md`、`docs/research/2026-12-25-v02-exit-gates.md`
3. **运行基线构建与样例生成**：
   ```bash
   npm ci && npm run build && npm test
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo run -p xtask -- check-guardrails
   cargo deny check
   cargo run --release -p xtask -- sample gen
   cargo build --release -p xtask -p huanyu-lumen
   cargo test --workspace --no-fail-fast
   ```
4. **运行 macOS 实机量化门禁**（按 `docs/guides/macos-release.md`）：
   - 30s 9:16 导出：`./target/release/xtask cross-ssim render --project .scratch/samples/lumen-sample.lumenproj --out .scratch/diag/v02-9x16-30s --seconds 30 --aspect 9:16`
   - 30s 16:9 导出（`LUMEN_DIAG_EXPORT=1`）、冷启动（`LUMEN_DIAG_COLDSTART=1`）、静音播放（`LUMEN_DIAG_PLAYBACK=1`）
   - 实录 1 条教程并导出 16:9 + 9:16，点检画幅切换、`split_top`、字幕 15% 安全区、拖边与双音轨变速混音。
5. **收口**：将 macOS 实测结果写入 `docs/research/2026-12-25-v02-exit-gates.md`，把本文件移至 `docs/handoff/archive/`，确认 CI 与 PR 全绿后合入 `main`。
