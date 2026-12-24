# Handoff: Windows Follow-Up for `fix/code-review-must-fix`

- **生成时间**：`2026-12-24 16:42 +08:00`
- **仓库与分支**：`Huanyu-Hibiki/huanyu-lumen` · `fix/code-review-must-fix`
- **代码基准 Commit SHA**：`7255bd8`（`7255bd8d57e928e93427dffd07a1644860d0c02e`；本交接文档紧随该提交落盘，提交后工作区干净；未改动 `main` / `origin/main`）
- **审查来源**：本地 `.scratch/reviews/2026-12-24-code-review-80c3eae..1f94dd7/REPORT.md`（注：`.scratch/` 被 `.gitignore` 排除，不入库；本交接文档已完整列出跨机所需定位信息）

## 1. 当前目标与可判定完成标准

在 Windows 实机上补齐 2026-12-24 双轴代码审查中明确延后到 Windows 的 5 项修复与实测，并验证 macOS 本轮修改的跨平台代码在 `#[cfg(windows)]` 下编译与行为正确：

- Windows 端全套门禁全绿：
  - `npm ci` / `npm run build` / `npm test`
  - `cargo fmt --all --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo xtask check-guardrails`（`0 error(s), 0 warning(s)`）
  - `cargo deny check`
  - `cargo test --workspace`（含 `export_audio_real` 与原生预览层显隐行为核验）
- 合并 `main` 前执行一次独立 fresh 双轴 `code-review`，并将本交接文件归档至 `docs/handoff/archive/`。

## 2. 已确认决策与明确不做（Out of Scope）

- **已闭环不回退**：非 Windows 的 Must-Fix 与 Should-Fix 均已在 macOS 闭环并通过全量门禁与真实双屏混合 DPI 实测（见 §3），Windows 侧仅补齐 Windows 专属路径与共享接口验证，不回退已验证路径。
- **分支策略**：继续在 `fix/code-review-must-fix` 推进，未经确认不直接推送或合并 `main`。
- **不触碰范围**：`experiments/`、`docs/brand/` 不在本次审查与修复范围内；未改动延后的 Windows 专属文件（`host_windows.rs`、`export_audio.rs`、`crates/lumen-capture/src/platform.rs`）。
- **工程铁律（不可违背）**：全链路 `TimeUs(i64)` 微秒（`SourceAnchor` 仅用于衍生轨）；`lumen-ir` 纯度；产品 `.rs`/`.m` 文件 `<= 400` 行；`src/i18n.ts` 的 `zh-CN`/`en` 键完全对称；零 App 内 LLM BYOK；`AGENTS.md <= 4096 B`；仅 clean-room 实现。

## 3. 已完成进展与客观证据

### 3.1 提交 `7255bd8` 已闭环的 Must-Fix 与非 Windows Should-Fix
- **凭据安全与云端 ASR**：
  - `crates/lumen-asr/src/private_file.rs`、`cloud_http.rs`、`cloud_url.rs`、`cloud_aliyun.rs`、`cloud_volc.rs`、`cloud_config.rs`：OSS multipart 字段与带签名 `transcription_url` 改走 `0600` `-K` 配置，消除 argv 泄露；修复 `run_curl_with_cancel` 管道未并发读取导致的 >64KB 死锁；`validate_aliyun_base_url` host allowlist 与安全 `task_id` 校验；密钥结构体手写 `Debug` 脱敏。
  - `src-tauri/src/settings.rs`、`settings_tests.rs`：Unix 下加载 `settings.json` 时把宽松权限（如 `0o644`）收紧到 `0o600`。
  - `src-tauri/src/asr_service.rs`、`asr_types.rs`、`asr_cloud.rs`、`tests/asr_switch_contract.rs`：项目切换前已完成的云端转写不再丢弃，直接持久化回原 `submitted_root`。
- **录制状态锁、包级完整性与 Tauri 主线程安全**：
  - `src-tauri/src/capture_state.rs`、`capture_cmds.rs`、`main_thread.rs`：分离占位状态与启动中竞态，`ensure_idle_for_close` 同时拒绝 `recording || finalizing`；单调 `elapsed_us` 快照；5s 超时 `run_on_main_with_timeout`。
  - `crates/lumen-ir/src/package_lock.rs`、`crates/lumen-capture/src/finalize_hash.rs`、`segment_integrity.rs`、`audio_optional.rs`、`frame_guard.rs`：包级 manifest 互斥写锁，移除 `lumen-ir` 内 `sha256_file` 文件 I/O 移入 `lumen-capture`；分片与帧尺寸 FFI 边界守卫；麦克风权限/流失败优雅降级。
  - `src-tauri/src/hud_cmds.rs`、`region_cmds.rs`、`teleprompter_cmds.rs`、`playback_cmds.rs`、`projects_guards.rs`、`projects_cmds.rs`、`annotation_cmds.rs`、`timeline_review.rs`：`capture_list_sources` 改 `async`；浮窗建窗/排除/展示放主线程；`resize_hud_anchored_bottom` 锚定 HUD 所在 `current_monitor()`；按显示器逐屏创建透明框选叠加层；`hud_open` 失败与 `hud_close` 返回已开编辑器时恢复预览层可见；`review_bar_contract.rs` 对持久化测试使用 `open_package_persisting`、只读样例会话不落盘。
- **macOS 多屏混合 DPI、媒体与渲染**：
  - `crates/lumen-capture/src/mac_display_bridge.{h,m}`、`mac_display_map.rs`、`mac_mouse.rs`、`mac_sck_sources.rs`、`mac_probe.rs`、`mac_ax_bridge.m`、`mac_sck_filter.h`、`mac_sck_bridge.m`：全局物理锚点升级为 `max(main, active displays)`，统一正逆向映射与 AX/窗口探测；`mac_sck_filter.h` 拒绝捕获自身窗口并在有可共享自有窗口时 fail-closed；`_cbLock` 锁内拷指针、锁外回调。
  - `crates/lumen-media/src/mac_vt_decode_bridge.m`、`mac_avf_remux_bridge.m`、`mac_vt_encoder_bridge.m`、`mac_vt_common.h`、`encoder.rs`、`mp4_inspect.rs`：偶数 `>=2` 几何与平面高度校验；修复 `mp4_inspect.rs` 的 `u32` 溢出；显式 BT.601 limited-range → BT.709 按 2×2 块同时修正 `Y`（clamp `[16, 235]`）与 `Cb/Cr`（clamp `[16, 240]`）；拆分 `mac_avf_remux_bridge.m` 满足 400 行守卫。
  - `crates/lumen-render/src/host_macos.rs`、`host_macos_slot.rs`、`host_macos_observer.rs`：原生指针入口标 `unsafe fn` 并补 `# Safety`；`place_mac_slot_on_main` 不再无条件 `setHidden(false)`，新增 `show_preview_slot` 与跨屏/backingProperties 观察器。
- **前端与新增测试**：
  - `src/settingsStore.ts`、`regionLogic.ts`、`timelineLogic.ts`、`useAppLanguage.ts`、`App.tsx`、`PreviewSlot.tsx`、`AnnotationOverlay.tsx`、`RecordingHud.tsx`、`RegionSelector.tsx`、`SettingsView.tsx`、`WebcamBubble.tsx`、`Timeline.tsx`、`HomeView.tsx`、`Teleprompter.tsx`、`i18n.ts`、`styles.css`：修复 `settings_get` 完成前主题切换覆盖凭据、`project_opened` 后补拉 `capture_status` 并同步 `show_preview_slot`、清理 `?preview=*` 假数据、i18n 去重补齐、10Hz playhead 解耦与自动跟随、window 级拖拽取消、CSS 变量调色板与浅色浮窗修复。
  - 新增契约与单测：`src-tauri/src/{settings_tests,annotation_cmds_tests,projects_guards}.rs`、`src-tauri/tests/asr_switch_contract.rs`、`crates/lumen-asr/src/{cloud_aliyun_tests,cloud_http_tests}.rs`、`crates/lumen-capture/src/mac_sck_tests.rs`、`crates/lumen-capture/tests/mac_dual_screen_real.rs`、`src/{settingsStore,regionLogic,timelineLogic}.test.ts`。

### 3.2 macOS 全量门禁实证（`7255bd8`）
- `cargo fmt --all --check`：exit 0
- `cargo clippy --workspace --all-targets -- -D warnings`：exit 0
- `cargo deny check`：`advisories ok, bans ok, licenses ok, sources ok`
- `cargo xtask check-guardrails`：`guardrails: 0 error(s), 0 warning(s)`
- `npx tsc --noEmit`：exit 0
- `npm test`：`9/9 pass`
- `npm run build`：`vite build` `dist/` `437ms`
- `cargo test --workspace -- --skip real_dual_screen_`：exit 0（含 `review_bar_contract` `4/4 passed`，全日志零失败；`asr_service_contract` 含 `1 ignored`）

### 3.3 macOS 真实双屏混合 DPI 实测证据（`mac_dual_screen_real`）
- 命令：`cargo test -p lumen-capture --test mac_dual_screen_real -- --test-threads=1 --nocapture`
- 结果：**`4 passed; 0 failed; 0 ignored`**（`4.59s`，无跳过）
- 双屏枚举与坐标往返：
  - 主屏 `id=1`（Built-in Retina）：`origin=(0,0) logical=1470x956 scale=2.00` → `ScreenMap { x: 0, y: 0, width: 2940, height: 1912 }`
  - 副屏 `id=3`（Mi Monitor）：`origin=(-532,-1440) logical=2560x1440 scale=1.00` → `ScreenMap { x: -1064, y: -2880, width: 2560, height: 1440 }`
- 副屏全屏录制：`2560x1440`（预期 `2560x1440`，主屏 `2940x1912`），`merged=3`，`within_gate=true`
- 副屏选区录制：`800x600`（按副屏 `1×` 缩放，非主屏 `2×`），`merged=2`，帧非空、`.lumenproj` 校验通过
- 副屏窗口与 AX 探测（浏览器拖入副屏后实测）：
  - 探测点 `(216, -2160)` → `Hit tier=named`
  - `win_rect = NormRect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }`
  - `elem_rect = NormRect { x: 0.49921876, y: 0.49166667, w: 0.008203089, h: 0.0138888955 }`

## 4. 阻塞点、未决假设与已知风险（Windows 待办清单）

1. **`crates/lumen-render/src/host_windows.rs`（预览层显隐）**
   - `place_child_slot` 目前仍会无条件 `ShowWindow(SW_SHOWNA)`，在 `project_close`/`hide_preview_slot` 后会重新露出原生预览层。
   - **修复方向**：对齐 macOS `host_macos_slot.rs` 与 `src-tauri/src/playback_cmds.rs::show_preview_slot`/`hide_preview_slot`，`place_child_slot` 只改几何，显隐严格走 `set_child_slot_visible`。
2. **`crates/lumen-export/src/export_audio.rs` & `export_service.rs`（导出音轨尾部）**
   - 先刷音频再写视频且不足 4800 帧不写半包的改动尚无 Windows 实机验证。
   - **修复方向**：Windows 实机运行 `cargo test -p lumen-export --test export_audio_real -- --nocapture`，核验音画同步与短音频尾部帧行为，必要时修复回归。
3. **`crates/lumen-capture/src/platform.rs`、`src-tauri/src/hud_cmds.rs`、`crates/lumen-capture/src/segmented.rs`（Windows WGC 源选择）**
   - `capture_start` 传递 `CaptureTarget`，但 Windows WGC 路径仍丢弃目标并采主屏；`hud_cmds.rs` 的 `capture_list_sources` 在 Windows 返回空窗口列表。另需顺带检查 `segmented.rs` 中 `mf_encoder_factory` 重复代码与 `commit_active` rename 失败路径。
   - **修复方向**：要么在 WGC 中真实支持显示器/窗口/区域采集，要么在 Windows HUD 明确禁用非主屏选项并提示。
4. **`src-tauri/src/settings.rs`、`crates/lumen-asr/src/private_file.rs`、`cloud_http.rs`（Windows DACL）**
   - Windows 上 `settings.json` 与 curl `-K` / body 临时文件目前使用默认 ACL，无 Unix `0o600` 对等保护。
   - **修复方向**：在 `#[cfg(windows)]` 下写入后将文件 DACL 限制为仅当前用户可读写。
5. **M3-2 双机 `.lumenproj` 互开回归与 `SSIM ≥ 0.99`（原 Axis A Must Fix S1）**
   - 仓库尚无 Mac 导出 vs Windows 金图（及反向）对比脚本或 CI 作业。
   - **修复方向**：补齐跨机金图对比脚本/CI 作业，或按决策显式修订里程碑验收标准。
6. **跨平台未验风险**：
   - `7255bd8` 修改了若干共享文件（`src-tauri/src/{hud_cmds,region_cmds,playback_cmds,settings,lib}.rs` 等），Windows 首跑需立刻通过 `clippy` 与 `cargo test` 验 `#[cfg(windows)]` 分支。
   - 实时火山/阿里云云端 API（`asr_service_contract` 含 `1 ignored`）与交互式桌面 GUI 拖拽/预览渲染未在无头模式下验证。

## 5. 推荐下一棒动作（Windows 机）

1. **拉取分支与核验锚点**（PowerShell）：
   ```powershell
   git fetch origin
   git checkout -B fix/code-review-must-fix origin/fix/code-review-must-fix
   git log -n 3 --oneline
   ```
   确认 `7255bd8` 在 `HEAD` 祖先中后，将本文件移至 `docs/handoff/archive/`（接手完成时归档）。
2. **先读上下文文件**：
   - `AGENTS.md`、`docs/CODING_STANDARDS.md`
   - `crates/lumen-render/src/host_windows.rs`
   - `crates/lumen-export/src/export_audio.rs`
   - `crates/lumen-capture/src/platform.rs`、`crates/lumen-capture/src/segmented.rs`
   - `src-tauri/src/settings.rs`、`crates/lumen-asr/src/private_file.rs`
3. **运行 Windows 基线门禁（先抓任何 `#[cfg(windows)]` 编译或测试问题）**：
   ```powershell
   npm ci
   npm run build
   npm test
   cargo fmt --all --check
   cargo clippy --workspace --all-targets -- -D warnings
   cargo run -p xtask -- check-guardrails
   cargo deny check
   cargo test --workspace --no-fail-fast
   ```
4. 按 §4 清单逐项闭环并补充 Windows 回归测试（含 `export_audio_real` 与预览层显隐手工点检）。
5. 全部通过后，在合入 `main` 前执行一次独立 fresh 双轴 `code-review`。
