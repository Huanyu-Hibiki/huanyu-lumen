# huanyu-lumen — AGENTS.md

> 精简入口（硬上限 4 KB，`cargo xtask check-guardrails` 强制）。细则一律落 `docs/`，此处只留指针。

## 身份
跨平台智能录屏与剪辑器（Windows 11 x64 + macOS 15+ Apple Silicon），面向开发者 / 技术教程创作者。两大独门壁垒：① 语义采集 → 不裁字智能缩放；② 屏幕上下文反向校准本地字幕。栈：Tauri 2 + 纯 Rust Core Workspace + `wgpu` 统一合成器 + React 19。工程包 `.lumenproj` 双端字节级互通。

## 真相源（改前必读）
- 决策：`docs/designs/2026-12-21-decision-alignment-final.md`（P/L/T/I 四表）
- 架构：`docs/designs/2026-12-21-architecture-design-final.md`（§3 七条接缝 · §5 IR v2 · §6 渲染 · §7 语义/字幕/CLI）
- 计划：`docs/plans/2026-12-21-implementation-plan-final.md`（L3 切片 DAG；每片全新上下文按 `tdd`）
- 术语：`GLOSSARY.md` · 决策记录：`docs/adr/0001–0008`

## 硬约束
- **许可**：产品 `AGPL-3.0-only` + CLA/DCO；第三方依赖仅限 MIT/Apache/BSD/Zlib/ISC/OFL 白名单 + MPL-2.0 定向例外（仅 tauri 硬依赖 5 crate，ADR-0009）（`cargo deny check` 门禁）；FFmpeg 仅限严格 LGPL 动态库（`xtask` 校验零 `--enable-gpl|--enable-nonfree|libx264|libx265`）。
- **洁净室**：不抄 OBS / Recordly / Cap / 闭源产品的源码、着色器与资源。
- **时间铁律**：全链路时间字段一律 `i64` 微秒；衍生轨（zoom/subtitle/step/annotation/markers）持久化 `SourceAnchor`，绝不存成片 `target` 坐标。
- **依赖方向**：一切依赖只指向 `lumen-ir`；`lumen-ir` 零 OS/GPU/异步运行时依赖。
- **零 LLM BYOK**：应用内不设 LLM API Key；深度校对/翻译经 `lumen` CLI + `SKILL.md` 走外部 Agent。
- **i18n**：UI 文案首日走 `zh-CN`/`en`，不硬编码。
- 实验原型只进 `experiments/` 或 `.scratch/worktrees/`（独立 target，不进产品构建）。

## 命令
- 快测：`cargo test --workspace`
- 重测：快测 + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo deny check` + `cargo about generate about.hbs -o THIRD_PARTY_NOTICES` + `cargo xtask check-guardrails`（M1-1 起加 `npm run build`）
- 纪律：公开接缝 → 1 红 → 最小绿；重构留给 `code-review`；双模型交叉审查（一方实现、另一方双轴 `code-review`）；同前提连修 2 轮失败转 `bug-fix`。
- 标准样例包（M0-3）：`cargo run --release -p xtask -- sample gen`（Media Foundation 真编码，debug 渲染过慢须 release；`--null-encoder` 便携干跑）

## 跨项目复利指针（`agent-kit/runtime/compound.py list --stack rust|tauri`）
- `cargo-windows-tun-proxy-stall`：cargo 不读系统代理，本机已在 `~/.cargo/config.toml` 配 `[http] proxy`
- `vscode-build-tools-for-rust-windows`：新机 MSVC 链接器需单独装 VS Build Tools
- `rust-panic-abort-safe-slicing-and-resilient-json-config`：release panic=abort 下禁字节下标切外部文本；JSON 配置单字段损坏按字段合并
- `windows-tauri-background-e2e-verification-pattern`：无打扰真机 GUI 验证 = 后台启动 + UIA 语义动作 + 磁盘字节断言
- `tauri-webview2-vs-electron-memory-benchmark`：WebView2 内存对比方法与参考数量级

## 阶段
Windows M0–M4 交付完成（剪辑核 · 本地 ASR · 字幕校准 · `lumen` CLI · 语义采集 · 打码/抠图/零拷贝/提词器/AAC导出/NSIS配置）→ **下一步：macOS M3-2（M5）与双端同日发布门禁**。
