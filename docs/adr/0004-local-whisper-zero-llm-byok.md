# ADR-0004: 本地 `whisper.cpp`（Vulkan / Metal）+ 应用内零 LLM BYOK

**日期**：2026-12-21 · **状态**：已接受

- **背景与约束**：面向开发者的录屏工具必须在离线环境可用且不泄露屏幕内容；同时 LLM 深度校对、断句与翻译能力迭代极快，不应被锁进桌面端发布节奏。
- **最终决定**（决策 P9 / T6 / T7）：
  - 本地 ASR 采用 `whisper.cpp`（MIT），Windows 走 Vulkan GPU 后端、macOS 走 Metal/CoreML；模型按需下载 + SHA-256 固定校验 + 离线导入（默认 `small`，可选 `large-v3-turbo`）。
  - **应用内绝不设 LLM API Key 配置**；仅提供语音识别模型管理。字幕校准为确定性 L1 屏幕词表纠错（拼音同音距离 + 英文音近 / 编辑距离），产出带 `corrected_from` 溯源的词级建议。
  - 一切 LLM 深度校对 / 翻译经 `lumen` 结构化 JSON CLI（`status / context / subtitles / plan validate / plan submit / frame / export`）+ 随仓 `skills/huanyu-lumen/SKILL.md` 交给外部 Agent / Harness；薄 stdio MCP Server 为 M2 末低优先级可选加壳。
- **放弃的备选与理由**：应用内 BYOK 会把密钥管理、供应商 SDK 与网络依赖引入桌面端，且违背"本体 100% 本地闭环"定位；云 ASR 无法满足离线与隐私要求，且列入 v0.1 明确不做。
- **后果**：桌面端可完全离线运行并通过 `MockAsrEngine` 契约测试；外部 Agent 以双指纹 + 两级 apply + 一步撤销安全协作，LLM 能力升级无需发版。
