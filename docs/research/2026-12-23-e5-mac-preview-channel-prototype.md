# E5'-Mac 预览通道原型实测 — macOS 26.7.1 / Apple M5（M3-2 前置 Spike）

> **日期**：2026-12-23 · **状态**：已完成（macOS 侧与 Windows E5' 对称闭环）
> **回答的问题**（ADR-0002 决策 T4）：在 Apple M5（macOS 26.7.1, 2x Retina）上，`Tauri 2 (WKWebView transparent: true + macos-private-api) + 置底原生子 NSView (CAMetalLayer) 挂载 wgpu 24 Metal Surface` 方案，能否同时满足 ≥ 1080p 持续吞吐 ≥ 55 fps、拖拽延迟 < 35 ms、Retina 2x 多尺寸对齐 ≤ 1 px、透明穿透渲染可见，以及确认 WebGPU-in-WKWebView 备选通道的可用性？
> **标注约定**：本文区分【观察】（测量数据）/【推导】（由观察得出的判断）/【未知】。
> **原型代码**：[`experiments/e5-mac-preview/`](../../experiments/e5-mac-preview/)（独立 crate，已由根 `Cargo.toml` `exclude` 隔离，不进生产构建）。
> **原始数据**：`.scratch/e5-mac-smoke/`（5s 前台聚焦）、`.scratch/e5-mac-geo/`（3s 聚焦校准）、`.scratch/e5-mac-full/`（60s 全量 + 真实窗口截图 `window.png`，gitignore 未入库），关键数字已全部摘录于本文。

## 方法

- **基座**：与产品仓一致的依赖版本（`tauri 2.13.1 / wry 0.58.2 / tao 0.38.0 / wgpu 24.0.5 / objc2 0.6.5 / objc2-app-kit 0.3.2 / objc2-quartz-core 0.3.2`），配置 `macOSPrivateApi: true` + `transparent: true` + `default = ["custom-protocol"]`。
- **宿主挂载方式**：在主线程向 `NSWindow.contentView`（`WryWebViewParent`）以 `NSWindowOrderingMode::Below` 插入位于 `WryWebView` 之下的子 `NSView`，遵循 Apple layer-hosting 顺序（先 `setLayer(CAMetalLayer)` 后 `setWantsLayer(true)`），渲染线程通过 `wgpu::SurfaceTargetUnsafe::CoreAnimationLayer` 驱动 `Bgra8UnormSrgb` + `PresentMode::Fifo`。
- **测量协议（全自动，结束后自行退出）**：2s 预热 → `screencapture -x -o -l <windowNumber>` 截取真实合成窗口 → 60s 持续渲染吞吐（surface `2012×1132`，严格 ≥ 1080p）→ 拖拽延迟对照（**持续 60Hz 渲染循环** vs **事件驱动唤醒重绘**，JS `performance.now()` 往返 + Rust IPC→CPU submit / GPU `WaitForSubmissionIndex` 完成）→ 4 种窗口尺寸（`1160×740 / 960×600 / 1240×780 / 820×540` pt）回读校验 `NSView.frame` 与 `CAMetalLayer.frame` 物理像素偏差 → `navigator.gpu` WebGPU 探针 → 焦点与 `CompositionEvent` 探针。
- **环境**：Apple M5（10 核 GPU，Metal 4）· macOS 26.7.1（Build 25G241）· 内置 Liquid Retina 显示屏（逻辑 `1470×956` @ 2x DPR）· rustc 1.100.1 arm64 · release 构建。

## 观察

### 1. 宿主层级与视觉透显验证

- 【观察】`contentView` 为 `WryWebViewParent`（`isFlipped = false`），插入后 `subviews = ["NSView", "..NSKVONotifying_...WryWebView"]`，`preview_is_below_webview = true`，`hosted_layer_class = "CAMetalLayer"`，`window_opaque = false`。
- 【观察】`screencapture -l` 实拍窗口截图（`.scratch/e5-mac-full/window.png`，892 KB）肉眼核验确认：Metal 渐变动画、扫描线、白色准星与四角黄色标定块**完整透过透明 `WKWebView` 槽位呈现**，且四角标定块与 DOM `#preview-slot` 1px 白框严丝合缝，顶栏不透明深色 UI、底部时间轴与槽内 `backdrop-filter: blur(8px)` 半透明 HUD 浮层均正常叠加在 Metal 画面之上。

### 2. 吞吐与拖拽延迟（≥ 1080p：`2012×1132`）

| 指标 | 60s 正式全量（`e5-mac-full`） | 5s / 3s 前台聚焦基线（`smoke` / `geo`） | 门禁 |
| --- | --- | --- | --- |
| Surface 物理分辨率 | **2012 × 1132**（≥ 1080p） | 1870×1052 / 2012×1132 | ≥ 1080p ✓ |
| 持续吞吐 | **96.99 fps**（5820 帧 / 60.01s）* | **59.74 / 59.60 fps** | ≥ 55 ✓ |
| 帧间隔 p50 / p95 / p99 / max | 8.32 / 16.81 / 17.17 / 28.45 ms | 16.66 / 17.28 / 19.70 / 24.60 ms | — |
| 帧间隔 > 20ms / > 33ms | 6 帧（0.10%）/ **0 帧** | 1–3 帧 / **0 帧** | 0 帧 > 33ms ✓ |
| 拖拽（持续 60Hz 模式）JS 往返 p50 / p95 / max | 18.0 / **21.0** / 22.0 ms | 33.0–34.0 / **35.0–37.0** / 42.0–44.0 ms | 贴线（拍频效应） |
| 拖拽（持续 60Hz 模式）Rust GPU 完成 p50 / p95 | 15.65 / 18.59 ms | 31.45–32.04 / 33.25–34.23 ms | — |
| 拖拽（**事件驱动重绘**）JS 往返 p50 / p95 / max | **4.0 / 7.0 / 9.0 ms** | **3.0–4.0 / 5.0–9.0 / 10.0–12.0 ms** | **< 35 ✓（余量 5×）** |
| 拖拽（**事件驱动重绘**）Rust CPU 提交 / GPU 完成 p95 | **0.73 ms / 4.49 ms** | **0.71–0.74 ms / 3.11–7.21 ms** | — |
| 进程 CPU / 峰值 RSS | 11.72%（97fps）/ 107.7 MB | 5.62%–7.39%（60fps）/ 106.1 MB | — |

\* 注：60s 压测中窗口后半程被切到后台/遮挡，macOS 合成器不再按 60Hz VSync 严格节流 Metal `nextDrawable`，帧间隔 p50 落到 8.32 ms（推高平均 fps 至 96.99），而窗口前台聚焦时严格锁定 60Hz VSync（`59.60–59.74 fps`，p50 `16.66 ms`）。同时，窗口被遮挡时 `WKWebView` 会将 JS `requestAnimationFrame` 降频至 ~8 Hz（见下方 WebGPU 探针与工程坑 3）。

### 3. Retina 2x 多尺寸几何对齐（`NSView.frame` 与 `CAMetalLayer.frame` 双重回读）

| 窗口逻辑尺寸 (pt) | `contentLayoutRect` (pt) | Metal Drawable (px) | `NSView` 偏差 Δmax | `CAMetalLayer` 偏差 Δmax | 门禁 ≤ 1px |
| --- | --- | --- | --- | --- | --- |
| 1160 × 740 | 1160 × 708 | 1870 × 1052 | **0.22 px** | **0.22 px** | ✓ |
| 960 × 600 | 960 × 568 | 1372 × 772 | **0.44 px** | **0.44 px** | ✓ |
| 1240 × 780 | 1240 × 748 | 2012 × 1132 | **0.44 px** | **0.44 px** | ✓ |
| 820 × 540 | 820 × 508 | 1159 × 652 | **0.44 px** | **0.44 px** | ✓ |

注：0.22–0.44 px 残差来自 CSS `aspect-ratio: 16/9` 产生的非整物理像素宽度（如 `1006.21875 pt × 2 = 2012.4375 px`）与整数 Metal drawable 尺寸之间的半像素四舍五入；`NSView` 与 `CAMetalLayer` 自身完全一致（0 px 偏差）。

### 4. WebGPU 备选通道与焦点/IME 探针

- 【观察】**WebGPU-in-WKWebView 后备成立**：macOS 26.7.1 `WKWebView` 内 `navigator.gpu = true`，`requestAdapter()`（`vendor/device = "apple"`）、`requestDevice()` 与 `<canvas>.getContext('webgpu')` 全部通过；前台聚焦时 `rAF` 达 **60.58–61.02 fps**（后台遮挡时被 WebKit 节流至 8.02 fps）。
- 【观察】焦点与合成事件探针：`#ime-input` 成功获取 DOM 焦点（`input_focused = true`）并接收 `CompositionEvent`（`text_value = "流光测试"`），置底子 `NSView` 未拦截键鼠事件。

### 5. 实拍抓出的三个关键 macOS 工程坑（M3-2 必避）

1. 【观察】**Layer-hosting 根层 `setFrame(0,0,w,h)` 陷阱**：在 `preview_view.setFrame(target_frame)` 之后若对托管根层 `CAMetalLayer` 调用 `layer.setFrame((0,0,w,h))`，会把根层在 `contentView` 图层树中的原点重置回 `(0, 0)`（窗口左下角），而 `preview_view.frame()` 读回仍显示“对齐”造成假阳性。**正确做法**：仅调用 `preview_view.setFrame(target_frame)`（包裹在 `CATransaction::setDisableActions(true)` 中消除 250ms 隐式动画），再仅设置 `metal_layer.setContentsScale(scale)` 与 `metal_layer.setDrawableSize(phys_size)`，**严禁覆写根层 `frame.origin`**。
2. 【观察】**标题栏 `contentLayoutRect` 32 pt 偏移陷阱**：在 Tauri 2 透明窗口（macOS 26）下，`contentView.bounds` 与 `WKWebView.frame` 高度均包含顶部 **32 pt 标题栏**（如 `780 pt`），而 CSS 视口 `0..100vh` 实际锚定在 **`window.contentLayoutRect()`**（`748 pt = 780 - 32`）。若以 `contentView.bounds` 或 `WKWebView.frame` 反算 AppKit `y`，画面会整体上移 32 pt（64 物理像素）被顶栏裁切。**正确做法**：通过 `content_view.convertRect_fromView(window.contentLayoutRect(), None)` 获取 DOM 视口基准框，兼容 macOS 15（28pt）/ macOS 26（32pt）/ 全屏无标题栏（0pt）。
3. 【观察】**后台遮挡窗口 `rAF` 节流**：窗口被遮挡时 `WKWebView` 会暂停/降频 `requestAnimationFrame`，而独立 Metal 渲染线程与 `lumen` 播放时钟不受影响；前端播放头同步与自动化探针不应依赖 `rAF` 推进关键状态机。

## 结论

1. 【推导】**macOS 预览通道锁定为对称方案 `WKWebView` 透明 + 置底子 `NSView (CAMetalLayer)` + `wgpu` Metal**：与 Windows E5' 的 `(a1)` 完全对称，60s 持续压测、多尺寸 Retina 2x 对齐（≤ 0.44 px）与真实窗口截屏透显全部通过。
2. 【推导】**拖拽事件驱动重绘效果显著**：持续 60Hz 渲染循环下 macOS 同样存在双 60Hz 拍频（聚焦 p95 35–37 ms，与 Windows 34.0 ms 同构）；切到**事件驱动唤醒重绘**后，JS 往返 p95 直接压至 **5–9 ms**（GPU 完成 p95 **3.1–7.2 ms**），证明 M3-2 与 Windows 共享同一套“拖拽态事件驱动重绘”即可彻底击穿 `< 35 ms` 门禁。
3. 【推导】**(b) WebGPU-in-WKWebView 作为兜底后备成立**，但无需启用，避免引入 WASM 合成器带来的预览≡导出漂移风险。

## 未知与遗留

1. **真实中文输入法（候选框定位与退格）手工实操**：本次验证了程序化焦点与 `CompositionEvent` 链路，真实 macOS 拼音 IME 候选框跟随需在 M3-2 接入主壳后人工手测一次。
2. **外接非 2x 显示器（1x 1080p / 跨屏拖拽 `NSWindowDidChangeScreenNotification`）**：本机为单内置 Retina 屏（scale = 2.0），跨屏切换 `backingScaleFactor` 重配 `contentsScale` 需在 M3-2 接入监听并在外接屏复测。
3. **120Hz ProMotion 机型**：MacBook Air M5 内置屏为 60Hz；120Hz ProMotion MacBook Pro 上 `PresentMode::Fifo` 的帧率节奏与功耗留待真机复核。
