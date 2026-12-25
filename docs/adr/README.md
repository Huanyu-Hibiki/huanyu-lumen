# 架构决策记录（ADR）索引

> 每条 ADR 记录一个**极简单向门**决策：背景与约束 → 最终决定 → 放弃的备选与理由 → 后果。
> 真相源：[`docs/designs/2026-12-21-architecture-design-final.md`](../designs/2026-12-21-architecture-design-final.md) §9。日期均为 2026-12-21。

| 编号 | 文件 | 一句话 | 状态 |
| --- | --- | --- | --- |
| ADR-0001 | [0001-tauri-rust-core.md](0001-tauri-rust-core.md) | Tauri 2 + 纯 Rust Core Workspace，放弃 Electron 与 Swift Sidecar | 已接受 |
| ADR-0002 | [0002-wgpu-unified-render-e5-preview-channel.md](0002-wgpu-unified-render-e5-preview-channel.md) | 统一 `wgpu` 渲染；预览通道由 M0 Spike E5' / E5'-Mac 实证锁定 | 已接受 · Win(a1) & Mac(CAMetalLayer) 均已回填 |
| ADR-0003 | [0003-ir-v2-tracks-steps-microsecond-source-anchor.md](0003-ir-v2-tracks-steps-microsecond-source-anchor.md) | IR v2 通用轨道 + `steps` + 全 `i64` 微秒源时间锚定 + `EditorSession` 四入口 | 已接受 |
| ADR-0004 | [0004-local-whisper-zero-llm-byok.md](0004-local-whisper-zero-llm-byok.md) | 本地 Whisper Vulkan/Metal + 可选云端 ASR 适配器（火山/阿里云）+ 应用内零 LLM BYOK | 已修订（2026-12-24） |
| ADR-0005 | [0005-agpl-cla-permissive-deps-lgpl-ffmpeg.md](0005-agpl-cla-permissive-deps-lgpl-ffmpeg.md) | 产品 `AGPL-3.0-only` + CLA；依赖宽松白名单 + LGPL 动态 FFmpeg | 已接受 |
| ADR-0006 | [0006-lightweight-semantic-probe-e1-e2-f3.md](0006-lightweight-semantic-probe-e1-e2-f3.md) | 轻量点查询 `SemanticProbe` + M0 前置证伪 E1/E2 + 预案 F3 | 已接受 · E1 & E2 均已回填（不触发 F3） |
| ADR-0007 | [0007-cosmic-text-noto-sans-cjk.md](0007-cosmic-text-noto-sans-cjk.md) | 跨平台字幕排版统一 `cosmic-text` + Noto Sans CJK | 已接受 |
| ADR-0008 | [0008-macos-nsevent-polling.md](0008-macos-nsevent-polling.md) | macOS 输入采用 `NSEvent` + 轮询，不用 `CGEventTap` / `rdev` | 已接受 · 60Hz/0.63% CPU 已回填 |
| ADR-0009 | [0009-tauri-mpl2-exceptions.md](0009-tauri-mpl2-exceptions.md) | Tauri 2 传递依赖的 5 个 MPL-2.0 crate 定向许可例外 | 已接受 |

## 修改规则
- ADR 一旦接受**不修改正文**；新决策新建编号并在旧 ADR 末尾追加「被 ADR-00XX 修订」。
- 【待回填】标记仅允许在对应 M0 原型数据落盘后由原型负责人解除，并引用 `docs/research/` 实测文件。
