# ADR-0001: 采用 Tauri 2 + 纯 Rust Core Workspace 统一双端领域 / 渲染 / 媒体 / CLI 核

**日期**：2026-12-21 · **状态**：已接受

- **背景与约束**：产品需在 Windows 11 x64 与 macOS 15+ Apple Silicon **同一天**发布，且剪辑核（源时间投影、事务、指纹）必须同时服务 GUI、`lumen` JSON CLI 与可选薄 MCP。若 UI 与核心分属两种语言，事务语义与撤销粒度会被迫实现两遍。
- **最终决定**：Tauri 2 宿主壳 + 纯 Rust Core Workspace（`lumen-ir` / `lumen-render` / `lumen-media` / `lumen-asr` / `lumen-capture` / `lumen-input` / `lumen-semantics` / `lumen-cli`）+ React 19 UI（`src/`）。人类与 Agent 共用同一事务核 `EditorSession`。
- **放弃的备选与理由**：Electron 会引入 Node 与 Chromium 多语言栈、包体与内存翻倍、硬解/合成器需跨进程桥接；Swift-on-Windows Sidecar 在 Windows 上无官方工具链与长期支持，无法保证同日发布。
- **后果**：一切领域逻辑可在零 OS/GPU 依赖下用 `cargo test` 确定性验证；CLI 与 GUI 天然共享双指纹与一步撤销；前端只做交互与展示，不自持 IR 副本。
