# E5' 预览通道原型实测 — Windows 11（M0-5 产出）

> **日期**：2026-12-21（运行）– 2026-12-22（成文） · **状态**：已完成（Windows 侧；macOS 对称测量未做，见未知项）
> **回答的问题**：Tauri 2 + wgpu 子 HWND 置底、WebView2 透明覆盖的预览通道（候选 a1），能否满足
> 1080p60 ≥ 55fps、拖拽 < 35ms、DPI/Resize 对齐 ≤ 1px、焦点与 IME 正常？不满足时的回退是什么？
> **标注约定**：本文区分【观察】（测量数据）/【推导】（由观察得出的判断）/【未知】。
> **原型代码**：分支 `prototype/e5-preview-channel`（commit `34a2fe1`），工作树 `.scratch/worktrees/e5-preview-channel/`；
> 原始 JSON 报告在该工作树 `.scratch/e5/`（gitignore，未入库），关键数字已全部摘录于本文。

## 方法

- 基座：spike-0 原型（`tauri 2.13.1 / wry 0.58.2 / tao 0.38.0 / wgpu 24.0.5 / windows 0.62.2 / webview2-com 0.39.1`）。
- 变体（运行时切换，`E5_VARIANT`）：
  - **V1**：Tauri 原样（`transparent: true`，tao 以 `DwmEnableBlurBehindWindow` 空区域实现窗口透明）+ 子 HWND 置底；
  - **V3**：运行时撤销 blur-behind（`fEnable=FALSE`）+ 去主/子窗口 `WS_CLIPSIBLINGS`/`WS_CLIPCHILDREN`；
  - **V2**：V3 + 运行时追加 `WS_EX_NOREDIRECTIONBITMAP`（实测追加被拒，见未知项 2，OS 层面等效 V3）。
- 测量协议（全自动，结束后自行退出）：预热 → 60s 吞吐（逐帧间隔记录）→ 10s 合成拖拽（JS `Date.now()` → GPU 完成）→ 4 种窗口尺寸对齐（Win32 矩形 vs DOM 矩形）→ WebGPU 探针 → JSON 报告。
- 环境：Windows 11 · 2560×1440 @100%（DPI 96，单显示器）· WebView2 Runtime 159.0.4402.72 · 适配器输出格式 Rgba8UnormSrgb · 渲染分辨率 1992×1121（≥ 1080p）。

## 观察（60s 全量，V3 / V2 / V1 三组）

| 指标 | V3 | V2 | V1 | 门禁 |
| --- | --- | --- | --- | --- |
| 吞吐（1992×1121 surface） | **59.95 fps** | 59.95 fps | 59.95 fps | ≥ 55 ✓ |
| 帧间隔 p50 / p95 / p99 | 16.67 / 16.96 / 17.15 ms | 16.67 / 16.95 / 17.08 | 16.67 / —（同协议） | — |
| 帧间隔 max / 超 20ms / 超 33ms | 17.6 / 0 / 0 | 17.4 / 0 / 0 | — | — |
| 拖拽事件→GPU 完成 p50 / p95 / max | 26.86 / 34.00 / 35.2 ms | 26.82 / 33.88 / 35.2 | 26.86 / 34.00（597 样本） | < 35 ✓（p95 贴线，见结论 5） |
| 拖拽事件→CPU 提交 p50 / p95 / max | 11.04 / 17.59 / 18.7 ms | 11.15 / 17.53 | 11.04 / 17.59 | — |
| Win32↔DOM 对齐（4 窗口尺寸） | 0px ×4 | 0px ×4 | 0px ×4 | ≤ 1px ✓ |
| 进程 CPU / GPU(3D, Get-Counter 外部采样) | 6.22% / 6.94–7.51% | 6.6% / 7.07–7.41 | 6.26% / 5.78–7.06 | — |
| 视频透过透明 WebView 可见（所有者肉眼） | **是** | 未单独目验（OS 等效 V3） | **是** | 必须 ✓ |

原始报告：`.scratch/e5/v3-report.json`（60s 全量）、`v2-report.json`、`v1-report.json`（各含逐帧数据与日志，未入库）。

## 结论

1. 【推导】**预览通道锁定为 (a1)**：Tauri `transparent: true` + wgpu 子 HWND（`HWND_BOTTOM`，无 `WS_CLIPSIBLINGS`）+ 槽位同步。
   60s 持续压测全部通过，**且所有者肉眼确认视频透过透明 WebView 正常显示（V1 与 V3 均确认）**。ADR-0002 已按此回填。
2. 【推导】**运行时补丁并非必需**：V1（Tauri 原样）与 V3（撤销 blur-behind + 去样式）数值与视觉一致 → 产品直接用 Tauri 原生配置，
   不需要 Win32 样式补丁；V3 的样式操作保留为**驱动差异下的回退手段**（若某些机器出现子窗口不被合成，优先尝试撤销 blur-behind）。
3. 【推导】**(a2) DirectComposition 无需评估**：(a1) 达标，回退路径不触发。
4. 【观察】**(b) WebGPU-in-WebView 作为后备成立**：WebView2 内 WebGPU 可用（adapter/device/canvas 全通过，rAF 60fps），
   但需 WASM 化合成器，预览≡导出一致性风险更高——仅当 (a1) 在某台机器失效时作为降级。
5. 【观察】**拖拽延迟的构成**：事件→CPU 提交 ≤ 一个 vsync（p95 17.6ms，JS 60Hz 与渲染 60Hz 互相拍频）；
   GPU 完成再 + 一个 vsync 等待 → p95 34.0ms。M1-2 播放调度若改为**拖拽期间事件驱动重绘**（收新事件立即提交而非等 vsync 队列），
   可把 p95 压到 ~18ms 以内。
6. 【观察】**tao 透明窗口的实现是 DWM blur-behind 空区域**（`window_state.rs:1219`），它把主窗口重定向表面排除出 DWM 合成——
   这不影响 WebView2（自带 DComp 视觉树，独立合成），也不影响子 HWND 的 DXGI 翻转链（V1 实测照常 present/合成）。
7. 【观察】**WebView2 IPC / 自定义命令正常**（`http://tauri.localhost/` 生产资源模式）——spike-0 的
   `src-tauri/Cargo.toml` 缺少 `custom-protocol` feature，导致裸 `cargo build --release` 产物加载 `devUrl`（空页面）；
   产品仓库的 `src-tauri` 必须带 `default = ["custom-protocol"]`。

## 未知与遗留（按影响排序）

1. **IME / 焦点 runbook 未执行**：UI 已内置中文输入位，但所有者尚未实操验证（键盘焦点切换、中文输入法在透明窗口 +
   子 HWND 环境下的行为）。**M1-1 开工前必须执行一次**。
2. **跨屏 DPI 对齐未测**：单显示器环境（DPI 96，缩放 100%）。`GetDpiForWindow`/缩放同步机制已在槽位同步中实现，
   但 150%/125% 缩放与跨屏迁移需在多屏机器上复测。
3. **主窗口样式改写被回滚**：`SetWindowLongPtrW(main, GWL_STYLE, …)` 返回成功但读回原值；`GWL_EXSTYLE` 返回
   ERROR_INVALID_PARAMETER(87)。tao/tauri/wry 均未处理 `WM_STYLECHANGING`，原因未知（不影响结论：V3 的
   blur-behind 撤销生效即可满足全部需求）。
4. **抓屏环境异常**：本进程树创建的窗口不出现在 `BitBlt`/`CopyFromScreen` 抓屏结果中（所有者肉眼可见、
   display affinity=0、WinSta0\Default、cloaked=0），原因未知。研究截图改用 DXGI Desktop Duplication（可靠）。
5. **GPU 计数器**：PDH 通配符 rate 计数器 `PdhGetFormattedCounterArrayW` 返回 PDH_INVALID_DATA（实例可能尚未注册），
   改用外部 `Get-Counter` 采样成功（3 次：6.94/7.36/7.51%）。
6. **编码器型号登记**：样例生成器与预览通道尚未把实际 MFT 名称写入 manifest（计划 M1-4 落地）。
7. WebGPU 探针的 `adapter.info` 为空对象（WebView2 版本未暴露 adapter 信息），仅可用性可证。

## 对后续切片的输入

- **M1-1**：`SurfaceHost` 适配器按 **a1 / V1 配方**实现（子 HWND + `HWND_BOTTOM` + 槽位同步）；
  `OffscreenHeadlessHost` 与 4-Pass WGSL 与通道无关可并行；预览槽尺寸适配逻辑参照 spike 的 fit-to-stage 实现。
- **M1-2**：拖拽期间的事件驱动重绘（见结论 5）；录制/预览的 GPU 占用基线 ≈ 7%（3D 引擎）。
- **M3-1**：录制时长/帧率对齐沿用本样例包的时间模型（`frame_time_us = index * 1e6 / fps`）。
- **E1（M0-4）**：`experiments/uia-probe` 已有 ~1,180 行进行时代码（另一会话），E5' 的结论不影响其推进；
  E2 的 macOS AX 部分需在 MacBook 上执行。
