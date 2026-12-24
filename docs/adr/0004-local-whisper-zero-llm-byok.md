# ADR-0004: 本地 `whisper.cpp` + 可选云端 ASR 与应用内零 LLM BYOK

**日期**：2026-12-21 · **状态**：已修订（2026-12-24，补充可选云端 ASR 引擎）

- **背景与约束**：面向开发者的录屏工具必须在离线环境可用且不泄露屏幕内容；但在实际狗粮验证中，用户希望除本地 `whisper.cpp` 外，可按需选择云端高精度语音识别（火山引擎豆包 ASR、阿里云百炼 Paraformer）以提升中英混排字幕准确率与转写速度。与此同时，LLM 深度校对、断句与翻译仍不应被锁进桌面端发布节奏。
- **最终决定**（决策 P9 / T6 / T7，2026-12-24 修订）：
  - **可插拔 `AsrEngine` 双轨策略**：
    - 默认仍为本地 `whisper.cpp`（MIT），Windows 走 Vulkan GPU 后端、macOS 走 Metal/CoreML；模型按需下载 + SHA-256 固定校验 + 离线导入（默认 `small`，可选 `large-v3-turbo`）。
    - **可选云端 ASR（用户显式配置后启用）**：支持 **火山引擎豆包大模型录音文件极速版**（`openspeech.bytedance.com/api/v3/auc/bigmodel/recognize/flash`）与 **阿里云百炼 DashScope `paraformer-v2`**（临时 OSS 上传 + 异步任务轮询）。凭据仅保存在用户本机配置目录 `settings.json`（Unix 权限 `0o600`），绝不入库、绝不写入命令行参数或日志；传输层复用系统 `curl` / `curl.exe`（`-K <0600 临时配置>`），**不引入额外第三方 HTTP Crate 依赖**。
  - **应用内仍绝不设 LLM API Key 配置（零 LLM BYOK 硬约束保持不变）**；仅提供语音识别模型与可选云端 ASR 凭据管理。字幕校准保持确定性 L1 屏幕词表纠错（拼音同音距离 + 英文音近 / 编辑距离），产出带 `corrected_from` 溯源的词级建议。
  - 一切 LLM 深度校对 / 翻译继续经 `lumen` 结构化 JSON CLI（`status / context / subtitles / plan validate / plan submit / frame / export`）+ 随仓 `skills/huanyu-lumen/SKILL.md` 交给外部 Agent / Harness。
- **放弃的备选与理由**：应用内 LLM BYOK 会把提示词、模型路由与供应商 SDK 锁进桌面端并削弱外部 Agent 协作；引入 `reqwest`/`tokio` 会膨胀依赖与许可审计面，而系统 `curl` + `CloudHttpTransport` seam 即可兼顾安全与离线契约测试。
- **后果**：桌面端默认仍可 100% 离线运行并通过 `MockAsrEngine` 及云端 mock transport 契约测试；用户在设置中填写本机密钥后即可无感切换云端高精度词级转写，外部 LLM 能力升级仍无需发版。
