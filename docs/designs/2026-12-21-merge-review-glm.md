# huanyu-lumen — GLM × Gemini 方案对照与冲突裁决清单（GLM 5.4，2026-12-21）

> 目的：汇总前的差异盘点。两边都是用户分别经 `grilling` 拍板的，冲突项需用户再裁一次；裁完后由一方统一写 `*-final.md` 并补 ADR。
> **裁决结果（2026-12-21）**：用户对 C1–C12 全部采纳"推荐"列；已记入 [决策对齐 GLM v2](2026-12-21-decision-alignment-glm.md)。
> 输入：GLM [决策对齐摘要](2026-12-21-decision-alignment-glm.md) / [架构设计 GLM 版](2026-12-21-architecture-design-glm.md)；Gemini [决策对齐摘要](2026-12-21-decision-alignment-gemini.md) / [架构设计](2026-12-21-architecture-design-gemini.md) / [实现计划](../plans/2026-12-21-implementation-plan-gemini.md)。

## 1. 直接采纳（Gemini 更好、与 GLM 决策无冲突）

| 项 | 内容 | 取代/补充 GLM 的哪一条 |
| --- | --- | --- |
| 命令核接口形状 | `EditorSession` 四入口：`validate(tx) → ValidationReport` / `commit(tx) → CommitReceipt` / `undo·redo` / `query_context(opts) → ProjectContext` | GLM 的 `EditCommand + apply` 改为 `Transaction` 走四入口；两级 apply 作为 `commit` 的策略参数 |
| 量化红线 | 1080p60 预览 ≥55 fps；Scrubbing 呈现 <33 ms；预览/导出 SSIM ≥0.995；30 s 成片硬编导出 <10 s；冷启动 <2 s；跨机同帧 SSIM ≥0.99；音画/遥测同步误差 <16 ms | 新增，作为 M1/M3 的验收门禁 |
| 标准样例工程包 | 可重复生成的 30 s 1080p60 `.lumenproj`（主屏 + 1080p30 人像 + 48 kHz 中英混排口播 + `cursor.jsonl` + `semantic.jsonl`） | 作为 M1 的驱动夹具（Gemini S0） |
| 媒体调度 | `cpal` 音频主时钟驱动视频跟随；P0（Seek 抢占）/ P1（视口缩略图/波形）/ P2（后台预热/转写/OCR）三级 DAG；录制 GOP ≤1 s | 补充 GLM §6/§8 |
| 语义缩放三层降级 | L1 控件框（占屏 ≤55%；小控件上提一层 + 12% 边距；1.15–2.2×）→ L2 点击居中 1.45× + 录后 OCR 补词表 → L3 300 ms 内像素变化 >55% 或切窗则抑制 | 补充 GLM §7 缩放规划器 |
| 缩放编辑交互 | 画布框选新增缩放、拉边调时长；手工改动锁定 `origin: user_manual`，重算不覆盖 | 补充 GLM §7 |
| 字幕排版 | `cosmic-text`（MIT）统一中文排版 + 逐词高亮 Pass | 取代 GLM 的 DirectWrite/CoreText 栅格化（跨平台一致 shaping，利于预览=导出与跨机 SSIM） |
| 应用内无 LLM | ADR-04：本体只做本地 Whisper + 确定性词表校准；深度校对/翻译经外部 Agent | 新增硬约束 |
| CLI 契约 | `lumen status / context / subtitles / plan validate / plan submit / frame / export` + 随仓 `SKILL.md` | 补充 GLM T7 |
| 摄像头布局 | 4 种布局 + 圆形/圆角/镜像/尺寸；AI 抠图 M4 | 与 GLM 一致 |

## 2. 冲突项（需用户裁决）

| # | 议题 | GLM（本轮已裁） | Gemini | 事实与依据 | 推荐 |
| --- | --- | --- | --- | --- | --- |
| C1 | 发布节奏 | **同一天发布**；开发 Windows 先行；macOS 两个风险点提前 spike（D1） | Windows 首发验证 → macOS **M5 次发** | 用户两次表述不同 | 区分"验证"与"发布"：开发 Windows 先行不变，**公开发布同一天**；Gemini 文档中"次发"改词 |
| C2 | 画幅 | Tier 1 含 16:9 / 9:16 / 1:1（P4） | v0.1 仅 16:9，9:16 延至 v0.2 | 目标用户偏开发者/技术教程 | 采纳 Gemini：v0.1 仅 16:9，IR 预留画布参数 |
| C3 | 摄像头避让定位 | baseline（D8） | 列为差异化 #1 | Oil Studio 已有 `CameraClickAvoidancePolicy`（二进制证据） | baseline |
| C4 | 预览通道 | E5' 先量化：(a1) 原生子 HWND、(b) WebView 内 WebGPU（D9） | 直接定 **DirectComposition**（`IDCompositionVisual` 置于 WebView2 之下），作为 M1 首切片 | wry 的 DComp 托管 PR #1762 **仍 open**（2026-12-02 更新），走 DComp 需携带未合并补丁；子 HWND 路线有同栈实测（需补测 DPI/resize/输入/IME） | E5' 先测 (a1)；DComp (a2) 作为 (a1) 不过时的后备，并记录携带补丁的代价 |
| C5 | MCP 时点 | CLI 与 MCP 同核，M2 交付（T7） | CLI + Skill 优先，MCP 延至 M3+ | 同一命令核下 MCP 只是薄壳 | M2 做 CLI + Skill；MCP 作为 M2 末的低优先级薄壳，不阻塞里程碑 |
| C6 | IR 结构 | 通用 `tracks` + `steps`，全 i64 微秒（I1/I2） | `main_segments` 平铺向量（其 GLOSSARY 却定义 Track/Segment） | 音频/摄像头/标注轨放不进现 IR；`easing_*_ms` 违反时间铁律 | 通用 tracks + steps |
| C7 | 语义层验证时点 | M0 独立 spike（D6） | S7（最后） | 核心假设最后才被证伪 | M0 |
| C8 | project-init | 跳过（用户对 GLM 明示） | S0 执行 project-init | 用户两次表述不同 | 只取其复利匹配（`compound.py list`），不重写 AGENTS.md |
| C9 | macOS 输入 API | `NSEvent` 全局监听鼠标按键 + 轮询指针（A3，无需权限） | `CGEventTap`（需辅助功能/输入监控权限） | rdev 在 macOS 无权限时静默丢事件；NSEvent 鼠标按键实测无需权限 | NSEvent |
| C10 | 打码/标注时点 | Tier 2（采集闭环之后） | M2（采集之前） | 首发范围控制 | Tier 2，采集之后 |
| C11 | 许可 | `AGPL-3.0-only` + CLA（L1） | 未提及（spike 分支 Cargo 为 `MIT OR Apache-2.0`） | 后期商业化 | AGPL-3.0-only + CLA，写入 `-final` 与 Cargo |
| C12 | i18n、工程包 manifest/分片/每轨偏移 | 有（I3/I6） | 无 | 三家共识的崩溃安全 | 补入 `-final` |

## 3. 两边都有、表述不同但不算冲突
- 语义采集：Gemini §5.6 已写 `IUIAutomation::ElementFromPoint`（与 D5 点查询一致）；"录后闲时原生 OCR 补提词表"是离线后处理，可接受。
- 双指纹：两边一致；Gemini 代码里只有 project 指纹，需补 context 指纹。
- 文字稿改字联动：Gemini 的右侧"属性 ↔ 文字稿"面板即 GLM P5 的首发范围；独立故事板视图两边都后置。
- 语义缩放的"翻页抑制"：Gemini 用 300 ms 内像素变化 >55%，GLM 用 `window_changed`；可叠加。

## 4. 裁决后的里程碑骨架（供写 `-final` 时取用）
- **M0 风险量化**：基线与许可（AGPL-3.0-only + CLA/DCO）；IR v2（通用轨道、全微秒、双指纹、`steps`、四入口事务）；E1 / E5' / macOS 两项 spike 出量化结论；`cargo deny` + `cargo about`；i18n 骨架。
- **M1 剪辑核（样例包驱动）**：预览槽（按 E5' 结论）、`lumen-media` 解码 + 音频主时钟 + DAG、Tier 1 合成 pass、多轨时间轴、文本轨改字联动、MP4/SRT/GIF 导出；Gemini 的 5 项红线作为出口门禁。
- **M2 ASR + 字幕 + Agent**：whisper.cpp（Vulkan/Metal）、屏幕词表校准、字幕轨与烧录、`lumen-cli` + SKILL（MCP 薄壳低优先级）。
- **M3 采集闭环**：Windows（WGC + WASAPI + MF + 输入 + 语义点查询）→ macOS（SCK + NSEvent + AX + AVFoundation + VideoToolbox）。
- **M4 发布准备**：抠图、零拷贝帧、打码/标注（Tier 2）、打包、updater、许可声明；**双平台同日发布门禁**。
