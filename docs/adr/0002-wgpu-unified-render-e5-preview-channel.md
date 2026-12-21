# ADR-0002: 统一 `wgpu` 渲染管线（预览 ≡ 导出），预览通道由 M0 Spike E5' 实证锁定

**日期**：2026-12-21 · **状态**：已接受 ·【待 E5' 回填最终通道】

- **背景与约束**：红线要求预览与导出同帧 `SSIM >= 0.995`、Win/Mac 跨机同帧 `SSIM >= 0.99`、1080p60 预览 `>= 55fps`。若预览走 WebView `<video>`/Canvas 而导出走另一条路径，色彩空间、圆角、缓动与字幕排版必然漂移。Windows 上 `wry` DirectComposition 托管 PR #1762 截至 2026-12 仍未合并，原生 Surface 如何与透明 WebView2 像素对齐存在风险。
- **最终决定**：单一 WGSL `FrameComposer` 同时服务实时预览与离屏导出（`SurfaceHost` 接缝：Windows 预览宿主【待 E5'】/ `MacMetalSurfaceHost` / `OffscreenHeadlessHost`）。M1 采用硬解 NV12 双平面 `queue.write_texture` 直传并在 WGSL 内完成 BT.709→sRGB，M4 再升级为硬件外部纹理零拷贝（零着色器改动）。预览通道候选优先级：(a1) 原生子 HWND（无 `WS_CLIPSIBLINGS`，置底）+ 仅 WebView2 透明 + `no_redirection_bitmap` → (a2) DirectComposition（登记携带未合并 `wry` 补丁的维护成本）→ (b) WebView 内 WebGPU；(c) 二进制 IPC 推帧**仅**留给离屏金图测试。macOS 对称通道为 `WKWebView` 透明 + `CAMetalLayer` 置底。
- **放弃的备选与理由**：WebView 内 `<video>` 精确 Seek 行为在 WebView2 与 WKWebView 不一致，无法满足 Scrubbing `< 33ms` 与金图一致性；为预览和导出维护两套着色器必然漂移。
- **后果**：`OffscreenHeadlessHost` 让 CI 可做确定性金图回归；预览通道的选择不改变着色器，仅替换 `SurfaceHost` 适配器。**回填项**：M0-5 实测 60s 压测帧时间 p50/p95、拖拽 `< 35ms`、DPI/Resize 对齐 `<= 1px`、焦点与中文 IME 后，在本文末尾追加「E5' 结论」小节。
