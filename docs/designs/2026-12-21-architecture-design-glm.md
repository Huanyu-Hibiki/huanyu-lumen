# huanyu-lumen — 架构设计（GLM 5.4 版 v1.1）

> **v1.1 修订记录（2026-12-21，依据 [决策对齐 v2](2026-12-21-decision-alignment-glm.md) 的 12 项裁决）**：① 命令核接口改为 Gemini 提出的 `EditorSession` 四入口（`validate / commit / undo·redo / query_context`），两级 apply 作为 `commit` 的策略参数，取代 §7 的 `EditCommand + apply` 表述；② 采纳 Gemini 的 5 项量化红线、标准 1080p60 样例工程包、`cpal` 音频主时钟与 P0/P1/P2 三级 DAG、语义缩放三层降级、画布框选加缩放与 `user_manual` 锁；③ 字幕排版由 DirectWrite/CoreText 改为 `cosmic-text`（§8）；④ v0.1 画幅仅 16:9（§1）；⑤ 预览通道若 (a1) 不过，(a2) DirectComposition 为后备，需携带未合并的 wry PR #1762（§8）；⑥ 新增硬约束：应用内无 LLM BYOK，深度校对经外部 Agent；⑦ CLI 契约对齐 oil-studio 并随仓 SKILL，MCP 为薄壳。下文未逐句改写，以修订记录为准。
>
> 与 Gemini 设计并列的独立设计稿，供汇总；Gemini 的设计位于分支 `prototype/spike-0-wgpu`（v1.1）与 `docs/designs/2026-12-21-architecture-design-gemini.md`。差异对照见 [冲突裁决清单](2026-12-21-merge-review-glm.md)，证据见 `docs/research/`。标注【待原型 E1 / E2 / E5'】的结论待回填。

## 0. 一页总览
- **一句话**：以**语义事件流**为统一变量的录屏剪辑器——采集层产出它，剪辑层按它编辑，导出层从它渲染，Agent 层基于它提案。
- **与 Gemini 的共识**：Tauri 2 + 纯 Rust 核 + wgpu 同源渲染 + whisper.cpp（Vulkan/Metal）+ LGPL 动态 FFmpeg + Material/Track/Segment + 源时间锚定 + 事务命令。
- **本稿的 6 处不同**：许可改 AGPL-3.0-only；语义采集改为点击瞬间点查询并独立成接缝；IR 改通用轨道并增加 `steps`；工程包补完整性与双指纹；预览通道先量化再定（附 Windows 先验证据）；语义层提前到 M0 验证。

## 1. 目标与非目标
- **目标（首发）**：Windows 11 x64 与 macOS 15+ Apple Silicon 同一天发布；录屏 + 摄像头独立轨 + 麦克风/系统声 + 点击自动缩放（语义优先）+ Tier 1 剪辑 + 字幕（ASR、词级编辑、屏幕词表校准）+ MP4/SRT/GIF 导出 + `lumen-cli`/MCP 两级 apply。
- **非目标**：直播/推流、多场景、独占全屏、HDR、Linux、Win10/ARM64、Intel Mac；首发的关键帧/转场/BGM/花字/故事板视图/SOP 导出/剪映草稿导出；常驻 UIA/AX 树监听；云 ASR。

## 2. 核心设计洞察
1. **引擎是商品，语义是变量**：采集/编码/渲染/ASR 全部用平台原生或 MIT 成熟件（Oil Studio、Cap、Recordly 三家验证）；竞争维度放在"录制时就知道点了什么控件"。
2. **一切都记录为数据，渲染时才合成**：光标不烧录、摄像头独立轨、音频独立文件——后期可平滑、可重排、可重渲染。
3. **剪辑即投影**：所有编辑只改主轨片段，缩放/字幕/步骤/遥测按纯函数在 Source Time ↔ Timeline Time 间重投影，永不漂移。
4. **预览 = 导出**：同一合成器、同一 WGSL，离屏金图在 CI 做确定性回归。
5. **人与 Agent 共用同一事务核**：GUI、CLI、MCP 走同一条 `EditCommand → validate → apply → undo` 路径。

## 3. 接缝（Seam）总表
每个接缝至少两个真实 Adapter；测试穿过与调用方相同的接缝。

| Seam | Crate | Adapters | 隐藏的复杂度 | 测试接缝 |
| --- | --- | --- | --- | --- |
| `CaptureBackend` | `lumen-capture` | `WinWgcCapture` / `MacSckCapture` / `FakeCapture` | 采集会话、区域裁剪、DPI、中断恢复、分片写盘 | `FakeCapture` 回放固定帧序列 |
| `FrameDecoder` · `HardwareCodec` | `lumen-media` | `MfDecoder`+`MfEncoder` / `VtDecoder`+`VtEncoder` / `LgplFfmpeg`（封装、GIF、软件回退） | 硬件会话、色彩空间、BGRA→NV12 | 固定样本编码→解码→PSNR/哈希阈值 |
| `InputTracker` | `lumen-input` | `WinMouseLlTracker` / `MacNseventTracker` / `FakeTracker` | 钩子线程、归一化坐标、时钟对齐 | `FakeTracker` 回放事件序列 |
| `SemanticProbe` | `lumen-semantics` | `UiaPointProbe` / `AxPointProbe` / `OcrRegionProbe` / `FakeProbe` | 点查询节流、祖先提升、Chromium 懒激活、隐私过滤 | `FakeProbe` 注入语义事件 |
| `SurfaceHost` | `lumen-render` | `WinChildSurfaceHost` / `MacMetalSurfaceHost` / `OffscreenHeadlessHost` | 平台 surface、DPI 同步、帧读回 | `OffscreenHeadlessHost` 金图 |
| `AsrEngine` | `lumen-asr` | `WhisperVulkanEngine` / `WhisperMetalEngine` / `MockAsrEngine` | 模型加载、重采样、VAD、词级时间戳 | `MockAsrEngine` 固定转写 |
| `ProjectStore` | `lumen-ir` | `DirProjectStore` / `MemProjectStore` | 原子写、manifest、指纹 | `MemProjectStore` 跑全部 IR 测试 |

与 Gemini 的差别：`InputTracker` 与 `SemanticProbe` 从 `CaptureBackend` 拆出——它们有各自的多个 Adapter、不同的发布时点（M0 spike vs M3 采集），且语义采集是点查询而非采集会话的一部分。

## 4. Workspace 与依赖方向

```text
                    lumen-ir   纯核：TimeUs / Project IR / 投影 / 事务 / 缩放规划 / 步骤推导（零 OS、零 GPU）
        ▲               ▲                    ▲                        ▲
  lumen-render     lumen-media     lumen-capture · lumen-input · lumen-semantics     lumen-asr
        ▲
  src-tauri（宿主：预览槽几何同步、IPC、窗口）   lumen-cli / lumen-mcp（M2，复用 lumen-ir 事务核）
  experiments/（E1 / E5' spike，独立 target 目录，不进产品构建）   src/（React 19 UI，经 IPC 只调命令核）
```

- 依赖只能指向 `lumen-ir`；平台 crate 不得被纯核引用；UI 不直接持有 IR 副本，经 `ProjectSummary` / 事件流同步。
- `cargo deny`（许可白名单 MIT / Apache-2.0 / BSD / Zlib / ISC / OFL）与 `cargo about`（生成第三方 NOTICE）进 CI。

## 5. Project IR v2

### 5.1 Design It Twice（轻量横评）
- **方案 A — 泛型轨道 + 按类型载荷**：`Track { kind, segments: Vec<Segment> }`，`Segment { id, material_id, target: RangeUs, source: RangeUs, speed, payload: SegmentPayload }`，`SegmentPayload` 为按轨道类型区分的 enum（`Zoom{rect, scale, easing_in_us, easing_out_us, origin}` / `Subtitle{text, words}` / `Step{title, click_ids}` / `Plain`）。
- **方案 B — Gemini 现状**：`main_segments: Vec<VideoSegment>` + `zoom_cues` + `subtitles` 平铺，单主轨。

| 维度 | A 泛型轨道 | B 平铺向量 |
| --- | --- | --- |
| Depth：接口杠杆 | 高：时间轴 UI / 导出 / CLI 只认 Track+Segment 一种形状 | 低：每加一种轨就加一个字段与一套命令 |
| Locality：变更集中度 | 高：新轨类型 = 新 enum 变体 | 低：模型、命令、渲染、UI 各改一处 |
| Seam 与可测性 | 单一投影函数覆盖全部轨道 | 每种轨单独测试投影 |
| 演进代价（下一需求：摄像头轨 / 音量 / 标注） | 小 | 大（音频轨、摄像头轨当前放不进去） |

推荐 A（已由决策 I1 选定方向）。

### 5.2 Schema 草案（`project.json`，节选）

```json
{
  "schema_version": 2,
  "project_id": "…",
  "canvas": { "width": 1920, "height": 1080, "fps": 60, "padding_ratio": 0.06, "corner_radius_px": 16 },
  "materials": { "m_screen": { "kind": "screen_video", "rel_path": "media/screen-000.mp4", "width": 2560, "height": 1440, "duration_us": 912345678, "origin_us": 0 },
                 "m_camera": { "kind": "camera_video",  "rel_path": "media/camera.mp4",  "origin_us": 12000 } },
  "telemetry": { "input": "telemetry/input.jsonl", "semantic": "telemetry/semantic.jsonl", "cursor": "telemetry/cursor.jsonl" },
  "transcript": { "rel_path": "transcript/zh.json", "model": "ggml-small", "engine": "whisper-vulkan" },
  "tracks": [
    { "id": "t_main",   "kind": "main_video", "segments": [ { "id": "s1", "material_id": "m_screen", "target": [0, 912345678], "source": [0, 912345678], "speed": 1.0 } ] },
    { "id": "t_camera", "kind": "camera",     "segments": [ { "id": "c1", "material_id": "m_camera", "target": [0, 912345678], "source": [0, 912345678], "speed": 1.0 } ] },
    { "id": "t_zoom",   "kind": "zoom",       "segments": [ { "id": "z1", "target": [2000000, 6000000], "payload": { "rect": [0.52, 0.14, 0.32, 0.30], "scale": 1.8, "easing_in_us": 320000, "easing_out_us": 380000, "origin": "semantic_auto" } } ] },
    { "id": "t_sub",    "kind": "subtitle",   "segments": [ { "id": "u1", "target": [1000000, 4200000], "payload": { "text": "…", "words": [ { "word": "…", "source": [1000000, 1300000], "confidence": 0.97 } ] } } ] },
    { "id": "t_step",   "kind": "step",       "segments": [ { "id": "p1", "target": [2000000, 6000000], "payload": { "title": "点击「导出」", "click_ids": ["clk_17"] } } ] }
  ],
  "camera_layout": { "mode": "pip_auto_avoid", "size": 0.2, "margin": 0.03 },
  "cursor": { "visible": true, "smoothing": 0.35, "size_scale": 1.15, "click_ripple": true },
  "markers": [ { "id": "mk1", "timeline_us": 120000000, "label": "重拍" } ]
}
```

### 5.3 不变量（由类型与测试执守）
1. 所有时间字段为 `i64` 微秒（`TimeUs`），禁止浮点与毫秒字段（Gemini 的 `easing_*_ms` 改掉）。
2. `main_video` / `camera` / `audio` 轨的片段按 Timeline 顺序不重叠；`zoom` / `subtitle` / `step` / `annotation` 片段以 Source Time 锚定，经投影得到 Timeline 区间。
3. 一切修改经 `EditCommand`，`apply` 在克隆上执行后原子替换。
4. `fingerprint()` 对规范 JSON 可复现；`context_fingerprint()` 只覆盖只读输入（转写、遥测文件哈希）。
5. `materials` 指向的媒体只读；派生数据（缩略图、波形、词表缓存）只落 `.cache/`。

### 5.4 与 Gemini IR 的迁移点
`main_segments → tracks[kind=main_video]`；`zoom_cues → tracks[kind=zoom]`（补 `easing_*_us`）；`subtitles → tracks[kind=subtitle]`；`camera_layout` 增加尺寸/边距；新增 `telemetry` / `transcript` / `markers` / `step` 轨；`Proposal` 改为双指纹。

## 6. 录制管线
- **时钟**：单调时钟；`t0` = 首帧；每个 material 记录 `origin_us`（该轨第一个样本相对 `t0` 的偏移），混流与投影都以此为据。
- **屏幕（Windows）**：WGC（窗口 / 显示器 / 区域），`IsCursorCaptureEnabled=false`；帧 → `ID3D11VideoProcessor`（BGRA→NV12）→ Media Foundation Sink Writer 硬编 H.264/HEVC → 分片 MP4；采集与编码分离线程 + 有界队列（240 帧，5 s 内丢帧 >5% 告警）；硬编失败回退 MF 软件 H.264 MFT 并记忆。
- **屏幕（macOS）**：ScreenCaptureKit（`showsCursor=false`），`SCRecordingOutput` 直写或 `SCStream → AVAssetWriter`，VideoToolbox 硬编。
- **摄像头 / 音频**：各自独立文件——Windows：Media Foundation 采集、WASAPI 麦克风 + loopback；macOS：AVCaptureSession、AVAudioEngine + SCK 音频。导出时才混流。
- **输入**：Windows `WH_MOUSE_LL`；macOS `NSEvent` 全局监听鼠标按键 + 轮询指针位置（不用 rdev）。60–120 Hz 归一化坐标 + 点击事件写 `telemetry/*.jsonl`，每 250 ms 批量刷盘。
- **语义**：`InputTracker` 发出 `click` / `dwell`（≥600 ms）/ `hotkey` → `SemanticProbe` 点查询（每个事件至多 1 次，事件间节流 ≥100 ms）→ `telemetry/semantic.jsonl`。记录字段：`t_us, kind, pointer, app{pid, exe/bundle, window_title}, element{name, control_type, rect, is_password, depth}, container_rect?, source(uia|ax|ocr|none), latency_us`。隐私：`is_password` 元素不记录 name 与值；语义采集可全局关闭、可按进程关闭。【待原型 E1 / E2：字段可用率决定取舍】
- **崩溃安全**：录制期写分片 MP4；正常停止时用 LGPL FFmpeg 流拷贝整理为普通 MP4；崩溃后分片文件仍可读；`manifest.json` 在 finalize 时写入全部文件 sha256。

## 7. 剪辑核
- **投影**：`source_to_timeline` / `timeline_to_source` 纯函数覆盖所有轨道（Gemini 已有，扩展到通用轨道）。
- **首发命令集**：`SplitMainAt` / `DeleteSegment` / `RippleDelete` / `MoveSegment` / `SetSpeed` / `UpsertZoom` / `RemoveZoom` / `UpsertSubtitle` / `SetSubtitleText{expected_text}` / `SetSubtitleTiming` / `UpsertStep` / `SetStepTitle` / `SetCameraLayout` / `SetCanvas` / `AddMarker`。
- **两级 apply**：命令携带 `ApplyPolicy::Immediate | Proposal`；字幕文本、步骤标题、章节、标记 = Immediate；动时间线或画面的 = Proposal；全局"AI 修改直接生效"开关；一个提案 = 一步撤销。
- **并发**：`Proposal{project_fingerprint, context_fingerprint, commands[]}` 任一不匹配即拒绝并返回实际值；字幕文本编辑用 `expected_text` 比较并交换。
- **缩放规划器**：输入 = 点击分组（<0.9 s 合并）+ 语义矩形（控件过小时提升到容器）+ 手动缩放轨；参数 = 提前 300 ms、保持 ≥1.5 s、窗口切换抑制、与手动缩放冲突让位；有语义时按控件框取景，无语义时回退点击启发式（光标点 + 固定倍率）。输出写回 `zoom` 轨并标注 `origin`。
- **步骤推导**：点击分组 → `step` 片段，标题取控件 name，缺则"点击 (u, v)"；可编辑；首发用于章节与缩放分组。

## 8. 渲染与导出
- **同源合成器**：`FrameComposer`（WGSL passes：背景 / 圆角阴影 / 弹簧缩放 / 光标与涟漪 / 摄像头画中画 / 字幕叠加）。文字用 DirectWrite（Windows）/ CoreText（macOS）栅格化进图集；随包 Noto Sans CJK（OFL）。
- **预览通道【待原型 E5'】**：
  - (a) 原生子表面 + 透明 WebView。先验证据：同栈 PoC（tao 0.37 / wry 0.57）实测 D3D12 子窗口置于透明 WebView2 之下可行，DOM 叠加与锚点跟随通过；子窗口须不带 `WS_CLIPSIBLINGS`；**DPI 切换、resize、输入焦点、IME、设备重置未测**。wry 官方有 `wgpu.rs` 示例；wry 已合入 DirectComposition 托管（可选模式）。
  - (b) WebView 内 WebGPU（wasm 运行同一合成器）+ 原生离屏导出；风险是两个 wgpu 实例的像素一致性，需金图对照。
  - (c) 现状 IPC 字节（Gemini Spike 0）：仅保留给金图测试。
  - 判据：1080p60 预览稳定 ≥55 fps、拖拽缩放手柄延迟 <35 ms、DPI/resize 对齐误差 ≤1 px、输入焦点与 IME 正常。macOS（WKWebView 透明 + CAMetalLayer 置底）在 Mac 上同判据测。
- **帧上屏**：M1 为 CPU 回读 → `queue.write_texture`（简单可用，Phase 0 量能否到 1080p30）；M4 改零拷贝（MF/VideoToolbox → D3D11/Metal 外部纹理）。
- **导出**：合成器逐帧离屏 → 硬编（MF / VideoToolbox）→ 封装 MP4；GIF 走 LGPL FFmpeg（动态库）；软编回退用 OS 自带编码器；导出预设 1080p60 / 1080p30 / 720p，码率按分辨率档位。

## 9. 与 Gemini v1.1 的差异对照

| 项 | Gemini v1.1 | GLM 版 | 依据 | 裁决 |
| --- | --- | --- | --- | --- |
| 许可 | `MIT OR Apache-2.0` | `AGPL-3.0-only` + CLA | 保留后期商业化/双重许可权利 | L1 |
| 语义采集 | 控件树抓拍 / 屏幕文本快照 | 点击瞬间点查询，独立 `SemanticProbe` 接缝 | Chromium 懒激活副作用；Oil Studio 亦无 UIA | T2 |
| 语义验证时点 | M3 | M0 独立 spike | 核心假设最后才证伪风险最大 | T3 |
| 摄像头避让 | 列为差异化 | baseline | Oil Studio 已有 `CameraClickAvoidancePolicy` | P6 |
| IR | 单主轨 + 平铺向量 | 通用 `tracks` + `steps`，全 i64 微秒 | 音频/摄像头/标注轨放不进去；违反自家时间铁律 | I1/I2 |
| 指纹 | 文档双指纹、代码单指纹 | project + context 双指纹 + `expected_text` | Oil Studio 并发模型 | I4 |
| 工程包 | `project.json` + `media/` + `telemetry/` + `.cache/` | 加 `manifest.json`、分片 MP4、sidecar 刷盘、每轨 `origin_us` | 三家共识的崩溃安全 | I3 |
| 预览 | 原生 wgpu 预览槽（Spike 0 实为 IPC 字节） | 先用 E5' 量化 a/b 再定，附 Windows 先验证据 | 1080p60 ≈ 500 MB/s 拷贝撑不住 | T4 |
| 输入追踪 | 未指定 | macOS 不用 rdev | rdev 在 macOS 需辅助功能权限且静默丢事件 | A3 |
| 故事板 | 差异化 3，M2 | 首发只做文本轨 + 按词剪切 | 控制首发范围 | P5 |
| 里程碑 | M0 建仓+Spike0 → M3 采集 | M0 风险量化 → M1 剪辑核 → M2 ASR+Agent → M3 采集 → M4 发布 | 见 §10 | F5 |

## 10. 里程碑（重排）
- **M0 风险量化**：基线提交；许可改 AGPL-3.0-only + CLA/DCO 文件；IR v2（通用轨道、全微秒、双指纹、`steps`）测试绿；E1（Windows UIA）与 E5'（预览通道）出量化结论；macOS 两项 spike（AX、预览槽）完成或排期；`cargo deny/about` 进 CI；i18n 骨架。
- **M1 剪辑核（样例视频驱动）**：`lumen-media` 解码 + Tier 1 合成 pass；多轨时间轴 UI；文本轨 + 按词剪切；MP4/SRT/GIF 导出；CPU 帧上屏路径。
- **M2 ASR + Agent**：whisper.cpp（Vulkan/Metal）、屏幕词表校准、`lumen-cli` + MCP（两级 apply）、`steps` → 章节。
- **M3 采集闭环**：Windows（WGC + WASAPI + MF + 输入 + 语义点查询）→ macOS（SCK + NSEvent + AX + AVFoundation + VideoToolbox）。
- **M4 发布准备**：人像抠像、零拷贝帧、打包（NSIS/DMG）、updater、许可声明；双平台同日发布门禁。

## 11. 风险登记（Top 6）

| # | 风险 | 触发/观测 | 缓解 |
| --- | --- | --- | --- |
| 1 | 预览通道 DPI/resize/输入集成失败 | E5' 任一判据不过 | 退到 (b) WebGPU-in-WebView；再退独立预览窗口 |
| 2 | 语义覆盖率不足 | E1/E2 <80% / <50% | OCR 兜底；<50% 启用预案 F3 |
| 3 | Chrome/Electron 被 UIA 激活后性能副作用 | E1 副作用指标超线 | 仅点查询 + 按进程关闭语义采集 |
| 4 | macOS AX 权限阻力与覆盖不足 | E2-mac | 文案说明价值；无权限时自动退到启发式 |
| 5 | 范围蔓延（剪映式功能） | 任何 Tier 2 需求进首发 | Tier 门禁；故事板后置 |
| 6 | 许可污染 | cargo-deny 红线 | 白名单 + NOTICE 自动生成 + 不抄 AGPL/GPL 代码 |

## 12. 遗留假设
见 [决策对齐摘要 §3](2026-12-21-decision-alignment-glm.md)（崩溃报告、CLA 形式、输入追踪实现、Windows 窗口透明策略、时间轴控件选型、软件编码回退）。
