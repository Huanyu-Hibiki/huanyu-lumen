# ADR-0003: Project IR v2 通用 `tracks` + 可编辑 `steps` + 全 `i64` 微秒源时间锚定 + `EditorSession` 四入口

**日期**：2026-12-21 · **状态**：已接受

- **背景与约束**：剪映式多轨精剪（拆分 / 波纹删除 / 恒定变速）与录屏专属特性（自动缩放 / 词级字幕 / 步骤章节 / Agent 提案）必须共存；任何剪辑操作不得引起下游坐标漂移；外部 Agent 的提案必须在并发编辑下安全拒绝。
- **最终决定**（裁决 C6 / C12）：
  - `project.json` v2 采用通用 `tracks`（`main_video / camera / audio / zoom / subtitle / annotation / step`）+ `materials` 解耦模型；媒体轨按顺序紧密排列并存 `source: [TimeUs, TimeUs]` + `speed`，衍生轨与 `markers` 一律持久化 `anchor: { kind: "source", material_id, source }`，**绝不**持久化成片 `target` 坐标，由纯函数 `project_source_to_timeline` 实时投影。
  - 全链路所有时间字段（时长、起止、`easing_in_us` / `easing_out_us`）强制 `TimeUs(i64)`；序列化快照测试拦截任何毫秒 / 浮点时间字段回流。
  - 点击分组与语义事件自动推导可编辑 `steps` 轨，用于章节划分与缩放分组。
  - `EditorSession` 四入口 `validate(tx)` / `commit(tx)` / `undo·redo` / `query_context(opts)` 统一 GUI ≡ CLI ≡ 可选 MCP；`Transaction` 携带 `ApplyPolicy::Immediate | Proposal`，单次提交 = 一步撤销；`Immediate` 仅限字幕文案 / 步骤标题 / 标记，动时间线或画面默认走 `Proposal` 审阅。
  - 双指纹：`project_fingerprint` 哈希规范 `project.json`，`context_fingerprint` 哈希只读输入（`telemetry` + `transcript`）；字幕改字额外校验 `expected_text`（CAS），任一失配即拒绝并回报最新状态。
- **放弃的备选与理由**：按成片时间平铺存储会在每次剪切 / 变速时重写全部衍生片段坐标，撤销与 Agent 提案难以防漂移；GLM 初稿中 `zoom / subtitle / step` 误存 `target` 的写法已在本版彻底修正。
- **后果**：`.lumenproj` v2 含 `manifest.json`（SHA-256 / `schema_version` / 生成器与编码器元数据）+ 录制期分片 MP4 + `origin_us` 每轨基准，崩溃安全且 Win/Mac 互通；`lumen-ir` 可在零 OS/GPU 依赖下用 Golden JSON + `proptest` 往返一致性锁死全部不变量。
