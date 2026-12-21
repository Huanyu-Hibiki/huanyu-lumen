# huanyu-lumen — 垂直切片实现计划（GLM 5.4 版 v1.0）

> 日期：2026-12-21 · 档位：**L3**（跨模块、高图形/媒体风险、双平台）。
> 输入：[决策对齐 GLM v2](../designs/2026-12-21-decision-alignment-glm.md)（含 12 项冲突裁决）· [架构设计 GLM v1.1](../designs/2026-12-21-architecture-design-glm.md) · Gemini 的[设计](../designs/2026-12-21-architecture-design-gemini.md)与[计划](2026-12-21-implementation-plan-gemini.md)（对照见 §6）。
> 纪律：每个切片在**全新上下文窗口**按 `tdd`（Pre-agreed Seam 红绿循环）实现；并发改同仓必用独立 `git worktree`；编码途中只跑快测，里程碑合流后跑唯一一次完整门禁；同一前提连续修 2 轮失败立刻停手转 `bug-fix`。
> 细化状态：**M0 已细化到切片**；标注【待 E5'】【待 E1/E2】的切片待原型数据回填后再细化，在此之前不开工。本计划与 Gemini 计划并列，供汇总。

---

## 1. 切片依赖图（DAG）

```mermaid
flowchart LR
    M01["M0-1 治理与许可装配"] --> M02["M0-2 IR v2 纯核"]
    M02 --> M03["M0-3 工程包 v2 + 样例包生成器"]
    M04["M0-4 Spike E1/E2 语义点查询"] -. 回填字段 .-> M31
    M05["M0-5 Spike E5' 预览通道"] -. 定路线 .-> M11
    M03 --> M11["M1-1 预览槽 Tracer Bullet<br/>【待 E5'】"]
    M05 --> M11
    M11 --> M12["M1-2 媒体引擎<br/>解码·音频主时钟·DAG"]
    M12 --> M13["M1-3 多轨时间轴<br/>+ 文字稿联动 + i18n"]
    M13 --> M14["M1-4 导出 + 一致性门禁"]
    M14 --> M21["M2-1 ASR 引擎"] --> M22["M2-2 词表校准 + 字幕轨"] --> M23["M2-3 Steps→章节<br/>改字联动收尾"] --> M24["M2-4 lumen CLI + SKILL<br/>(+MCP 薄壳)"]
    M14 --> M31["M3-1 Windows 采集闭环<br/>【待 E1】"]
    M31 --> M32["M3-2 macOS 双端打通<br/>【待 E2 / mac 预览槽 spike】"]
    M24 --> M4["M4 发布准备<br/>Tier 2 打码/标注·抠图·打包·同日发布门禁"]
    M32 --> M4
```

**初始 Frontier（计划定稿后可同时开工）**：`M0-1`、`M0-2`（许可落定后）、`M0-4`、`M0-5`——四者互不依赖，各占一个 worktree。

---

## 2. 切片详情

### M0-1 — 治理与许可装配（手工，不跑 project-init）
- **Blocked by**：本计划与 Gemini 计划汇总定稿。
- **范围**：`LICENSE`（AGPL-3.0）；DCO + 个人 CLA 文本；`deny.toml`（依赖白名单 MIT / Apache-2.0 / BSD / Zlib / ISC / OFL，**依赖一律排除 GPL/AGPL**——产品自身 AGPL 不等于依赖可 AGPL，这样日后才保留再许可的可能）；`about.toml` → `THIRD_PARTY_NOTICES`；`AGENTS.md`（≤ 4 KB）+ 单行 `CLAUDE.md`；`GLOSSARY.md`（合并两份词表，新增 Step / Transaction / ApplyPolicy / Context Fingerprint / Semantic Probe / Input Tracker / Manifest）；`docs/adr/0001–0010`（从架构设计抽取）；复利匹配：`compound.py list --stack rust|tauri` 的条目转为 `AGENTS.md` 指针（不整段复制）。
- **Pre-agreed Test Seam**：`cargo deny check` 与 NOTICE 生成脚本作为 CI 步骤；`AGENTS.md` 字节数 ≤ 4096 的自检（沿用 huanyu-editor 的文件膨胀护栏思路）。
  - *能抓什么*：依赖许可越界、NOTICE 缺失、入口文档超限。
  - *会漏什么*：CLA 文本的法律妥当性（需你亲自审）。
- **门禁**：CI 两个步骤存在且通过；`cargo about generate` 输出入库。

### M0-2 — IR v2 纯核（`lumen-ir`）
- **Blocked by**：M0-1。
- **范围**：`TimeUs`；通用 `Track{kind, segments}` / `Segment{target, source, speed, payload}` / `materials`；`telemetry` / `transcript` / `markers` 引用；`steps`；`Transaction{commands, apply_policy, project_fingerprint, context_fingerprint, expected_text?}`；`EditorSession::{validate, commit, undo, redo, query_context}`；`ProjectStore::{DirProjectStore, MemProjectStore}`（manifest 读写、原子写）；缩放规划器（三层降级，L3 的像素变化率作为**输入参数**而非内部解码）；步骤推导。参考实现：`prototype/spike-0-wgpu` 上的 `lumen-ir` v1（自有代码，可改造）。
- **Pre-agreed Test Seam**：`EditorSession` 公开接口 + 纯函数 `project_source_to_timeline` / `project_timeline_to_source` / `compute_semantic_zoom` / `solve_webcam_corner`；golden JSON（schema v2 夹具，字面量独立真相源，禁同义反复公式）；proptest 投影往返（任意剪辑操作序列后 `to(from(t)) == t`）；指纹确定性（BTreeMap 规范化）；IR v1 → v2 迁移函数（以 spike 分支的 `project.json` 造型为输入）。
  - *能抓什么*：剪切/变速后缩放与字幕漂移；过期指纹 / 过期 `expected_text` 静默覆盖；手改缩放被重算抹掉；摄像头抖动；毫秒字段回流（序列化快照测试抓）。
  - *会漏什么*：真实控件树噪声（M3-1 实机验证）。
- **门禁**：`cargo test -p lumen-ir` + `cargo clippy -D warnings`；v1 夹具迁移前后指纹一致。

### M0-3 — 工程包 v2 与样例包生成器
- **Blocked by**：M0-2。
- **范围**：`ProjectPackage::open_and_verify`（manifest sha256、路径分隔符归一、只读媒体存在性、每轨 `origin_us`）；`xtask sample gen`：生成 30 s 1080p60 合成主屏（动画 + 文本）、1080p30 人像占位、48 kHz 中英混排口播（预录或 TTS）、`cursor.jsonl`（含点击簇与页面切换）、`semantic.jsonl`（有名控件 / 无名 / 缺失三档）。编码用 Media Foundation（Windows）/ VideoToolbox（mac）——**不能用 libx264**（GPL）。
- **Pre-agreed Test Seam**：`open_and_verify` 对故意损坏的包（缺文件 / 错哈希 / 非法时间 / 反斜杠路径）全部报错；样例包生成后 sha256 固定。
  - *能抓什么*：包损坏、跨平台路径问题、生成器漂移。
  - *会漏什么*：编码器版本差异导致的哈希漂移（记录为已知，生成器锁定编码器型号到 manifest）。
- **门禁**：Windows 上生成成功并通过 `open_and_verify`；M1 全部切片以它为夹具。

### M0-4 — Spike E1/E2：语义点查询【原型，不进产品】
- **Blocked by**：无。
- **范围**：`experiments/uia-probe`——Windows `WH_MOUSE_LL` + `ElementFromPointBuildCache`（Name / ControlType / BoundingRectangle / IsPassword / ProcessId / ClassName / AutomationId，无名时向上 ≤2 层；密码元素不记名称）；macOS `AXUIElementCopyElementAtPosition` + `NSEvent`；JSONL 记录、按进程汇总（有名控件率、边界合理率、延迟分位）、Chrome/Electron 内存与 CPU 副作用采样、`selftest` / `matrix` 模式。
- **产出**：`docs/research/2026-12-21-e1-e2-semantic-probe-prototype.md`（观察 / 推导 / 未知），回填决策 T2 / A6 / F3。
- **门禁**：9 类应用矩阵点击完成；五类应用有名控件率 ≥80% 且 p95 <20 ms 且副作用 <300 MB；否则触发 F3 并修订 M3-1。
- **测试**：分类与汇总纯函数用合成记录做单测；不测真实点击。

### M0-5 — Spike E5'：预览通道【原型】
- **Blocked by**：无。
- **范围**：基于 `prototype/spike-0-wgpu`：(a1) 原生子 HWND（无 `WS_CLIPSIBLINGS`，`HWND_BOTTOM`）+ 仅 WebView 透明 + `no_redirection_bitmap`；(b) WebGPU-in-WebView 可用性探针；60 s 测量（帧时间 p50/p95、CPU、GPU）；拖拽延迟（减去 IPC 往返）；对齐检查（resize / 跨屏 DPI）；焦点与 IME runbook。macOS：WKWebView 透明 + CAMetalLayer 置底，同判据。
- **产出**：`docs/research/2026-12-21-e5-preview-channel-prototype.md`，回填 T4 与 ADR-0002。
- **门禁**：1080p60 ≥55 fps、拖拽 <35 ms、对齐 ≤1 px、焦点/IME 正常 → 定 (a1)；否则评估 (a2) DirectComposition（记录携带 wry PR #1762 未合并补丁的代价）或 (b)。

### M0-6 — 里程碑收口
- Gemini 审阅 `-glm` 系列文档 → 你定稿 → 决策文档升 v2.1 → 细化 M1-1 与 M3-1。

**M0 出口**：M0-1 … M0-5 完成 + 两份原型报告 + 决策回填 + 定稿。

---

### M1-1 — 预览槽 Tracer Bullet【待 E5'】
- **Blocked by**：M0-3、M0-5。
- **范围**：`SurfaceHost` 的 `OffscreenHeadlessHost` + Windows 预览宿主（按 E5' 结论）；`FrameComposer` 首三 pass（背景 / 主屏弹簧缩放 / 光标）；`<PreviewSlot />` 几何与 DPR 同步；React 缩放手柄浮层；IPC 只传 `EditorSession` 摘要。
- **Test Seam**：离屏金图确定性测试（同输入同像素）；Windows 实测脚本（1080p60 ≥55 fps；resize / DPI 对齐 ≤1 px）。
  - *能抓什么*：着色器回归、预览/导出像素差、坐标错位、透明槽黑屏。*会漏什么*：解码纹理上传压力（M1-2）。

### M1-2 — 媒体引擎
- **Blocked by**：M0-3、M1-1。
- **范围**：`FrameDecoder`（MF / VideoToolbox）→ CPU 回读上传（T5）；`cpal` 音频主时钟；`PlaybackEngine::seek_and_render`；DAG P0 / P1（P2 在 M2 接入转写）。
- **Test Seam**：`seek_and_render` 基准（样例包随机 100 次 seek，p95 <33 ms）；长时播放音画偏移 <16 ms。
  - *能抓什么*：掉帧、Seek 卡顿、时钟漂移、拖拽死锁。*会漏什么*：手势体验（M1-3）。

### M1-3 — 多轨时间轴、文字稿联动与 i18n
- **Blocked by**：M1-2。
- **范围**：5 轨时间轴（磁吸 8 px、拆分、波纹删除、变速、拉边、撤销/重做）；画布框选新增缩放 + `user_manual` 锁；右侧「属性 ↔ 文字稿改字联动」（删字 / 删停顿 → `Transaction`）；摄像头 4 布局；zh-CN / en 全量文案；时间轴控件选型（A4：先用 UI 原型 A/B 对比 Canvas vs DOM 再定）。
- **Test Seam**：UI 逻辑层用 `FakePlayback` + `MemProjectStore` 做契约测试（每个手势对应一个 `Transaction`，断言 IR 结果）；`EditorSession` 接口即测试面。
  - *能抓什么*：手势→事务映射错误、波纹删除后多轨重投影错误。*会漏什么*：真实渲染下的手感（自用验收）。

### M1-4 — 导出与一致性门禁
- **Blocked by**：M1-3。
- **范围**：离屏逐帧 → 硬编（MF / VideoToolbox）→ LGPL FFmpeg 动态库封装 MP4 / GIF / 混音 / SRT 占位；CI 校验 FFmpeg 零 GPL / nonfree 标志。
- **Test Seam**：端到端——拆分 + 删除 + 手工缩放 + 布局切换 + 导出，抽帧对比预览帧 SSIM ≥0.995；30 s 导出 <10 s；冷启动 <2 s。
- **门禁**：决策 I7 的全部红线在样例包上通过；自用剪辑闭环可用。

---

### M2-1 — ASR 引擎
- **Blocked by**：M1-4。`WhisperVulkanEngine` / `WhisperMetalEngine` / `MockAsrEngine`；模型管理（下载、sha256、离线导入）。
- **Test Seam**：`MockAsrEngine` 契约 + 固定音频夹具的词级时间戳单调性。

### M2-2 — 屏幕词表校准与字幕轨
- **Blocked by**：M2-1。`SubtitlePipeline::transcribe_and_calibrate`（±3 s 窗口词表 → 拼音 / 编辑距离 → `corrected_from` 纠错项）；字幕轨编辑与纠错审阅 UI；`cosmic-text` 字幕 pass + 逐词高亮；烧录 + SRT。
- **Test Seam**：术语口播夹具 + 模拟词表的纠错命中率与误替换率基准；`.srt` 格式合法性。

### M2-3 — Steps → 章节；改字联动收尾
- **Blocked by**：M2-2。

### M2-4 — `lumen` CLI + SKILL + 审阅 UI（+ MCP 薄壳）
- **Blocked by**：M2-3。`status / context / subtitles / plan validate / plan submit / frame / export`；两级 apply 审阅条；一步撤销；MCP 为低优先级薄壳，不阻塞里程碑。
- **Test Seam**：黑盒集成——`context → plan validate → plan submit → frame → export` 全链路；过期指纹 / 过期 `expected_text` 被拒；一步撤销还原。

---

### M3-1 — Windows 采集闭环【待 E1】
- **Blocked by**：M1-4、M0-4。
- **范围**：`WinWgcCapture`（`IsCursorCaptureEnabled=false`，排除自身浮窗）+ MF 硬编分片 MP4 + WASAPI 双音轨 + MF 摄像头 + `WinMouseLlTracker` + `UiaPointProbe`（按 E1 决定的字段）+ QPC 时钟对齐 + finalize（manifest）→ 自动进入编辑器并跑缩放规划器。
- **Test Seam**：真实录制回放——音画 / 遥测同步 <16 ms；录制条在采集帧中 0 像素可见；对记事本 / 浏览器控件精准取景；全屏切换抑制缩放；崩溃后分片可读。

### M3-2 — macOS 双端打通【待 E2 / mac 预览槽 spike】
- **Blocked by**：M3-1。
- **范围**：`MacSckCapture` + VideoToolbox + AVFoundation + `MacNseventTracker` + `AxPointProbe` + `MacMetalSurfaceHost`。
- **Test Seam**：跨机 `.lumenproj` 互开——同一工程包在 Win 与 Mac 导出同帧 SSIM ≥0.99；路径大小写 / 字体回退 / 着色器坐标翻转差异被抓。

### M4 — 发布准备
- **范围**：Tier 2 打码 / 标注；人像抠图；零拷贝帧；NSIS / DMG；updater；NOTICE；冷启动 <2 s；**双平台同日发布门禁**。

---

## 3. 控频与上下文契约
- 切片实现者一律 fresh context window，只喂切片契约与一手文件路径；并发改同仓各开 worktree。
- **双模型交叉审查**：GLM 实现的切片由 Gemini 跑双轴 `code-review`，反之亦然；Must Fix 闭环后才合流。
- 编码途中只跑类型检查与切片快测；每个里程碑合流后跑唯一一次完整门禁（`cargo test --workspace` + `cargo clippy --workspace --all-targets -- -D warnings` + 前端 build + `cargo deny` + NOTICE + 该里程碑的量化实测）。

## 4. 收尾合并检查单（每个里程碑）
1. 核对 `git diff` 无越界、无遗留调试代码、新文件 ≤ 400 行；
2. 独立双轴 `code-review` 闭环 Must Fix；
3. 跑通唯一一次完整门禁与真实产物核验；
4. 询问是否进入 `retro`，把重复教训沉淀进 `agent-kit` 复利池。

## 5. 风险与应对（计划层）

| 风险 | 触发 | 应对 |
| --- | --- | --- |
| E5' 判据不过 | M0-5 门禁 | 评估 (a2) DComp（带补丁）或 (b)；M1-1 推迟，M1-2 先用离屏宿主推进 |
| E1/E2 覆盖率不足 | M0-4 门禁 | 启用 F3；M3-1 改为"启发式 + 尽力而为语义" |
| 样例包生成依赖编码器 | M0-3 | 生成器锁定编码器型号进 manifest；CI 用预生成样例 |
| 范围蔓延（剪映式功能） | 任何 Tier 2 需求进 M1 | Tier 门禁；M4 之前不接 |
| 许可污染 | `cargo deny` 红线 | 白名单 + NOTICE + 不抄 AGPL/GPL 代码 |

## 6. 与 Gemini 计划的对照（供汇总）

| Gemini 切片 | GLM 对应 | 差异原因 |
| --- | --- | --- |
| S0 project-init + 样例包 | M0-1（不跑 project-init）+ M0-3 | 裁决 C8 |
| S1 IR v1 | M0-2 IR v2 | 裁决 C6 |
| S2 直接做 DirectComposition 预览槽 | M0-5 spike → M1-1 | 裁决 C4；wry PR #1762 仍 open |
| S3 / S4 | M1-2 / M1-3 / M1-4 | 对齐；红线沿用 Gemini 的 5 项 |
| S5 | M2-1 / M2-2 | 对齐 |
| S6 打码 + 改字联动 + CLI | M2-3 / M2-4（CLI + SKILL + MCP 薄壳）；打码移到 M4 | 裁决 C5 / C10 |
| S7 Windows 采集（语义层首次验证） | M0-4 提前验证 → M3-1 | 裁决 C7 |
| S8 macOS 次发 | M3-2 + 同日发布门禁 | 裁决 C1 |
| S9 | M4 | 对齐 |
| （无） | 许可 / i18n / manifest / cargo-deny | 裁决 C11 / C12 |
