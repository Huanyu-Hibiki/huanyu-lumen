# ADR-0002: 统一 `wgpu` 渲染管线（预览 ≡ 导出），预览通道由 M0 Spike E5' 实证锁定

**日期**：2026-12-21 · **状态**：已接受 ·【Win E5' & Mac E5'-Mac 均已回填，见文末】

- **背景与约束**：红线要求预览与导出同帧 `SSIM >= 0.995`、Win/Mac 跨机同帧 `SSIM >= 0.99`、1080p60 预览 `>= 55fps`。若预览走 WebView `<video>`/Canvas 而导出走另一条路径，色彩空间、圆角、缓动与字幕排版必然漂移。Windows 上 `wry` DirectComposition 托管 PR #1762 截至 2026-12 仍未合并，原生 Surface 如何与透明 WebView2 像素对齐存在风险。
- **最终决定**：单一 WGSL `FrameComposer` 同时服务实时预览与离屏导出（`SurfaceHost` 接缝：Windows 预览宿主【已由 E5' 锁定为原生子 HWND，见文末】/ `MacMetalSurfaceHost` / `OffscreenHeadlessHost`）。M1 采用硬解 NV12 双平面 `queue.write_texture` 直传并在 WGSL 内完成 BT.709→sRGB，M4 再升级为硬件外部纹理零拷贝（零着色器改动）。预览通道候选优先级：(a1) 原生子 HWND（无 `WS_CLIPSIBLINGS`，置底）+ 仅 WebView2 透明 + `no_redirection_bitmap` → (a2) DirectComposition（登记携带未合并 `wry` 补丁的维护成本）→ (b) WebView 内 WebGPU；(c) 二进制 IPC 推帧**仅**留给离屏金图测试。macOS 对称通道为 `WKWebView` 透明 + `CAMetalLayer` 置底。
- **放弃的备选与理由**：WebView 内 `<video>` 精确 Seek 行为在 WebView2 与 WKWebView 不一致，无法满足 Scrubbing `< 33ms` 与金图一致性；为预览和导出维护两套着色器必然漂移。
- **后果**：`OffscreenHeadlessHost` 让 CI 可做确定性金图回归；预览通道的选择不改变着色器，仅替换 `SurfaceHost` 适配器。**回填项**：M0-5 实测 60s 压测帧时间 p50/p95、拖拽 `< 35ms`、DPI/Resize 对齐 `<= 1px`、焦点与中文 IME 后，在本文末尾追加「E5' 结论」小节。

---

## E5' 结论（2026-12-21 回填，实测数据见 `docs/research/2026-12-21-e5-preview-channel-prototype.md`）

**预览通道锁定为 (a1) 原生子 HWND + WebView2 透明覆盖**，且不需要运行时 Win32 样式补丁：

- 60s 压测（surface 1992×1121，1920×1080 以上）：**59.95fps**，帧间隔 p50 16.67 / p95 16.96 / p99 17.15 / max 17.6ms，**0 帧超 20ms**；
- Win32↔DOM 对齐：4 种窗口尺寸下 **0px**；
- 拖拽延迟（JS 事件→GPU 完成）：p50 26.86 / p95 34.00 / max 35.2ms；其中事件→CPU 提交 p50 11.0 / p95 17.6ms；
- 视频透过透明 WebView 可见（所有者肉眼确认，V1 与 V3 两种配置均确认）；
- (b) WebGPU-in-WebView 后备成立（WebView2 内 WebGPU 可用，rAF 60fps）；(a2) DirectComposition 不触发。

关键发现：
1. tao 的 `transparent: true` 用 `DwmEnableBlurBehindWindow` 空区域实现窗口透明——该技巧不排除子 HWND 的
   翻转链合成，(a1) 在此配置下直接成立（无补丁需求）；
2. 拖拽 p95 ≈ 34ms 的构成是「JS 60Hz 与渲染 60Hz 拍频 + present 的 vsync 等待」，M1-2 改为拖拽期间
   事件驱动重绘可压到 ~18ms；
3. 运行时对主窗口 `SetWindowLongPtrW(GWL_STYLE/GWL_EXSTYLE)` 改写被回滚/拒绝（87），原因未知；
   `WS_CLIPSIBLINGS` 未清除、NRB 未添加的情况下通道仍然成立，故两者均无需设置。

---

## E5'-Mac 结论（2026-12-23 回填，实测数据见 `docs/research/2026-12-23-e5-mac-preview-channel-prototype.md`）

**macOS 预览通道锁定为对称方案：`WKWebView` 透明（`macOSPrivateApi: true` + `transparent: true`）+ 置底子 `NSView`（layer-hosting `CAMetalLayer`）+ `wgpu` Metal**（Apple M5 / macOS 26.7.1 Retina 2x 实测）：

- 60s 持续压测（surface `2012×1132`，≥ 1080p）：前台聚焦锁定 **59.60–59.74 fps**（p50 16.66 / p95 17.28 ms），60s 全量 5820 帧（**96.99 fps**，p95 16.81 / p99 17.17 ms），**0 帧超 33ms**；
- Retina 2x 4 种窗口尺寸对齐（`NSView.frame` 与 `CAMetalLayer.frame` 双重回读）：最大物理像素偏差 **0.22–0.44 px**（≤ 1px 门禁 ✓）；
- 拖拽延迟（JS 往返 / Rust GPU 完成）：持续 60Hz 模式聚焦 p95 35–37 ms（同构拍频）；切至**事件驱动唤醒重绘**后压至 JS 往返 **p50 4.0 / p95 7.0 / max 9.0 ms**（Rust GPU 完成 **p95 4.49 ms**，余量 5×）；
- 透明穿透与 DOM 叠层：`screencapture -l` 实拍窗口截图确认 Metal 画面完整透显、四角标定块与 DOM 槽框对齐，焦点与 `CompositionEvent` 正常；
- (b) WebGPU-in-WKWebView 后备同样成立（`navigator.gpu` + `apple` 适配器 + 前台 rAF 60.6–61.0 fps），但无需启用。

关键实现约束（M3-2 `MacMetalSurfaceHost` 必守）：
1. **Layer-hosting 顺序与根层帧禁覆写**：必须先 `preview_view.setLayer(metal_layer)` 再 `setWantsLayer(true)`；槽位更新仅调用 `preview_view.setFrame(target)`（包裹在 `CATransaction::setDisableActions(true)` 消除 250ms 隐式动画）并只设置 `contentsScale` / `drawableSize`，**严禁调用 `metal_layer.setFrame((0,0,w,h))`**（否则根层原点被重置到窗口左下角）；
2. **标题栏 `contentLayoutRect` 基准**：Tauri 2 透明窗口下 `contentView.bounds` 与 `WKWebView.frame` 均包含标题栏（macOS 26 为 32pt），DOM 坐标必须换算自 `content_view.convertRect_fromView(window.contentLayoutRect(), None)`，否则垂直偏移 32pt（64 物理像素）。
