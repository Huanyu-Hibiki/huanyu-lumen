# huanyu-lumen 架构与深模块设计方案（Gemini）

> **日期**：2026-12-21  
> **依据**：[`2026-12-21-decision-alignment-gemini.md`](2026-12-21-decision-alignment-gemini.md)  
> **设计方法**：深模块（Deep Modules）+ 四类依赖接缝分层 + Design It Twice 关键接口权衡 + 极简单向门 ADR。

---

## 1. 领域通用语言（Ubiquitous Language）

| 标准词 | 定义（概念本身，不含实现类名） | 禁用别名（Avoid） |
| --- | --- | --- |
| **Project** | 一次录屏与剪辑任务的自包含目录（`.lumenproj`），封装只读原始媒体、遥测流与 **Project IR**，双端互通。 | workspace / file / draft |
| **Project IR** | `project.json` 中描述素材引用、轨道片段、缩放、字幕与画布参数的确定性文档，是唯一真相源。 | state / config / metadata |
| **Source Time** | 原始录制素材自身的单调微秒整型坐标（`i64`），所有遥测、原生字幕与剪辑入出点均锚定于此。 | raw time / media ms |
| **Timeline Time** | 经过裁剪、删除、拼接与变速后最终输出时间轴上的微秒呈现时刻，由 **Project IR** 实时投影得出。 | output time / playhead ms |
| **Material** | 与轨道解耦的原始媒体或样式预设资源记录，按稳定 ID 被多个 **Segment** 复用。 | asset / clip |
| **Track** | 时间轴上承载同类 **Segment** 的有序通道（主画面、人像、音频、缩放、字幕、标注）。 | layer / lane |
| **Segment** | **Track** 上的时间区间实例，记录 **Timeline Time** 区间、引用 **Material**、**Source Time** 范围与倍速。 | clip / block / region |
| **Zoom Cue** | 缩放轨上的 **Segment**，定义镜头构图框、倍率、缓动与来源（`semantic_auto` 或 `user_manual`）。 | zoom region / camera keyframe |
| **Semantic Event** | 录制期与交互同步捕获的轻量上下文（UI 控件框、控件角色、窗口变化、局部屏幕可见文本）。 | OCR frame / DOM dump |
| **Subtitle Cue / Word Span** | 句子级展示单元及其内部逐词时间戳单元（含 `corrected_from` 纠错溯源与置信度）。 | caption line / token |
| **Preview Surface** | 由 OS 原生合成层承载、对齐在前端透明占位槽之下的硬件渲染画布。 | video tag / canvas preview |
| **Proposal** | 外部 CLI / Agent 提交的带双指纹校验的声明式编辑命令集合，经校验后单步应用并可一步撤销。 | patch / diff |

---

## 2. 系统总体分层与四类依赖接缝

```mermaid
flowchart TB
    subgraph UI["UI 交互层 (React 19 + TypeScript in Tauri WebView)"]
        TopBar["顶栏 & 导出控制"]
        StageOverlay["透明预览槽交互浮层\n(框选缩放框 / 焦点拖拽 / 人像框 / 对齐辅助线)"]
        SidePanel["右侧可切面板\n(属性精调 <-> 文字稿审阅 & 改字联动)"]
        Timeline["剪映式多轨时间轴\n(主画面缩略图 / 人像 / 波形 / 缩放胶囊 / 字幕块 + 8px 磁吸)"]
    end

    subgraph Host["Tauri 2 桌面宿主 (src-tauri)"]
        IpcRouter["命令路由 & 状态事件推送"]
        SlotSync["Preview Surface 几何与 DPI 同步"]
    end

    subgraph PureCore["进程内纯逻辑深模块 (零 OS/GPU 依赖)"]
        IR["lumen-ir\nProject IR · 微秒投影 · 事务命令/Undo\n双指纹 Proposal · 语义构图 · 人像避让 · 词表 L1 校准"]
    end

    subgraph Engine["本地媒体与渲染深模块"]
        Render["lumen-render\n统一 WGSL FrameComposer\n(预览 == 导出 100% 同源)"]
        Media["lumen-media\n硬解缓存 · 音频主时钟 · DAG 异步调度\n(缩略图/波形/预渲染) · 硬编 + LGPL FFmpeg 导出"]
        ASR["lumen-asr\nWhisper 本地引擎 + 屏幕词表二阶段对齐"]
        CLI["lumen-cli\nOil-Studio 风格 JSON CLI + Skill 协议"]
    end

    subgraph Seams["四条真实跨平台接缝 (Adapters)"]
        S1["SurfaceHost\nWin DirectComposition | Mac CAMetalLayer | OffscreenHeadless"]
        S2["MediaCodec\nWin MediaFoundation | Mac VideoToolbox | LgplFfmpegMux"]
        S3["AsrEngine\nWhisperVulkan(Win) | WhisperMetal(Mac) | MockAsr"]
        S4["CaptureBackend (M3)\nWin WGC+WASAPI+UIA | Mac SCK+AVF+AX | FakeCapture"]
    end

    UI <--> IpcRouter
    StageOverlay -. 逻辑坐标/DPR .-> SlotSync
    IpcRouter --> IR
    IpcRouter --> Media
    IpcRouter --> ASR
    CLI --> IR
    CLI --> Media
    CLI --> ASR

    Media --> Render
    SlotSync --> S1
    Render --> S1
    Media --> S2
    ASR --> S3
    Media --> S4
```

### 按四类依赖策略决定接缝与测试面（遵循 `codebase-design`）
1. **进程内纯逻辑（`lumen-ir`）—— 零抽象端口、高内聚深模块**：
   - 将 `ProjectIr`、微秒时间双向投影、事务命令/Undo、`Proposal` 双指纹校验、语义缩放三层降级算法、摄像头滞回避让、屏幕词表 L1 确定性校准全部内聚在无外部 IO 的纯 Rust 模块中。
   - **收益**：毫秒级确定性单测 + 属性测试，彻底杜绝无意义的 trait 包装层。
2. **本地可替代依赖（文件系统 `.lumenproj`、SQLite/JSON 缓存、Whisper 模型）**：
   - 使用真实临时目录夹具与小型确定性样例包集成测试，不把测试替身泄漏进生产接口。
3. **四条真实多适配接缝（均存在 `>= 2` 个生产/实证适配器）**：
   - `SurfaceHost`：`WinDCompSurfaceHost`（Windows 11 `IDCompositionVisual` + DXGI SwapChain） / `MacMetalSurfaceHost`（`CAMetalLayer`） / `OffscreenHeadlessHost`（离屏导出 + 金图回归测试）。
   - `MediaCodec`：`WinMediaFoundationAdapter` / `MacVideoToolboxAdapter` / `LgplFfmpegAdapter`（动态库，构建期零 GPL 校验）。
   - `AsrEngine`：`WhisperVulkanAdapter`（Win） / `WhisperMetalAdapter`（Mac） / `MockAsrAdapter`（契约测试）。
   - `CaptureBackend`（M3 接入）：`WinCaptureAdapter`（WGC + WASAPI + UIA） / `MacCaptureAdapter`（ScreenCaptureKit + AVFoundation + AXUIElement） / `FakeCaptureAdapter`。

---

## 3. 关键接口的 Design It Twice 横评与定型

对风险最高、后续修改代价最大的两个接口做了正交方案对比：

### 3.1 `SurfaceHost`（预览槽与 WebView2 协同接口）
| 对比维度 | 备选 A：Tauri 二进制 IPC 推帧到 `<canvas>` | 备选 B：独立 Win32 子 `HWND` 盖在槽位上 | **选定方案 C：`DirectComposition` / `CAMetalLayer` 透贴在透明 WebView 下方** |
| --- | --- | --- | --- |
| 60fps 1080p/4K 性能 | 需 GPU→CPU 读回 + IPC 拷贝，4K60 必掉帧 | 零拷贝 | **零拷贝直出（满足 `>=55fps` 与 `<33ms` 红线）** |
| React 缩放框浮层交互 | 容易 | **致命缺陷**：原生子 HWND 强占 Z-Order 顶层，无法在视频上方画 React 缩放框与手柄 | **完美**：WebView 透明打洞槽直接在原生视频上方响应鼠标框选与拖拽 |
| 预览 == 导出一致性 | 同源 | 同源 | **100% 同源（均调用 `FrameComposer::render_to_view`）** |
| 风险与对策 | 无 | Z-Order 不可解 | Windows 需把 WebView2 背景设为全透明并禁用父窗 `WS_CLIPCHILDREN` 冲突；**作为 M1 第一片独立垂直切片优先攻克验证** |

### 3.2 `EditorSession`（GUI 与 `lumen` CLI 共享的编辑入口）
- **放弃**：暴露 30+ 细粒度 setter（`set_zoom_scale`、`move_subtitle`…）导致 GUI 与 CLI 行为分叉、撤销栈碎片化。
- **选定（极简深接口，仅 4 个核心入口）**：
  1. `validate(&self, tx: &Transaction) -> ValidationReport`（只读预检：指纹核对、时间越界、操作保护告警、重叠冲突）；
  2. `commit(&mut self, tx: Transaction) -> Result<CommitReceipt, IrError>`（原子应用并生成单步撤销快照）；
  3. `undo(&mut self)` / `redo(&mut self)`；
  4. `query_context(&self, opts: ContextQuery) -> ProjectContext`（向 GUI 和 `lumen context` 吐出统一只读投影视图）。

---

## 4. `.lumenproj` 工程契约与核心不变量

### 4.1 工程包目录（Windows ↔ macOS 字节级互通）
```text
<name>.lumenproj/
├── project.json                 # Project IR v1（BTreeMap 排序键，确定性 SHA-256 指纹）
├── media/                       # 只读原始素材（永不破坏）
│   ├── screen.mp4               # 1080p60/4K60，低 GOP (<=1s) 保障 <33ms Seek
│   ├── camera.mp4               # 独立摄像头轨（可选）
│   ├── mic.wav                  # 48kHz 独立人声轨
│   └── system.wav               # 48kHz 系统音轨（可选）
├── telemetry/
│   ├── cursor.jsonl             # 60–120Hz 归一化光标坐标、形态与按键 down/up 微秒时刻
│   └── semantic.jsonl           # 交互瞬间的 UI 控件框、角色、窗口变化与屏幕可见词表
└── .cache/                      # 本机可丢弃派生缓存（缩略图精灵、波形峰值、原始 ASR、预渲染帧）
```

### 4.2 三大不可破坏不变量（类型与单测强执守）
1. **微秒整型时间**：全链路时间均用 `i64` 微秒，禁止浮点毫秒累加漂移。
2. **源时间锚定重投影**：主轨拆分、波纹删除、变速仅修改 `main_segments`；所有 `ZoomCue`、`SubtitleCue`、`CursorTelemetry` 均锚定到 `Source Time`，经纯函数 `project_source_to_timeline` / `project_timeline_to_source` 实时计算呈现区间。
3. **双指纹防漂移 + `user_manual` 保护锁**：CLI 提案必须携带当前 `project_fingerprint` 与 `context_fingerprint`；手工改过的缩放自动标 `origin: user_manual`，重算自动缩放时绝不覆写。

---

## 5. 五大核心子系统详细设计

### 5.1 统一 `wgpu` 渲染管线与 Windows `DirectComposition` 预览槽（`lumen-render`）
- **Windows `DirectComposition` 挂载协议**：
  1. Tauri 主窗口启用透明 WebView2（外围顶栏/右侧栏/底部时间轴采用不透明深色背景，仅中央 `<PreviewSlot />` 为 `background: transparent`）；
  2. Rust `WinDCompSurfaceHost` 在主窗口创建 `IDCompositionDevice` → 根 `IDCompositionTarget` → `IDCompositionVisual`（位于 WebView2 Visual 下层），并由 `wgpu` DX12 后端绑定 `CreateSwapChainForComposition`；
  3. 前端 `ResizeObserver` 防抖上报 `<PreviewSlot />` 逻辑坐标 `(x, y, w, h, dpr)`，Rust 更新 `IDCompositionVisual::SetOffsetX/Y` 与 SwapChain 尺寸，零闪烁重绘。
- **6-Pass 统一 WGSL 合成图（预览与导出完全同源）**：
  1. **画布背景**：16:9 渐变/纯色画布与四周留白（`padding`）；
  2. **主屏层**：圆角矩形 + 软阴影 + 弹簧阻尼相机缩放矩阵（支持缩放中轻量运动模糊）；
  3. **合成光标层**：矢量光标图集 + 轨迹平滑 + 点击水波纹与微回弹；
  4. **摄像头人像层**：4 种布局（`PipAutoAvoid` / `PipFixed` / `CameraFull` / `ScreenOnly`），圆形/圆角矩形/镜像/尺寸调节（M4 再挂载可选抠图 Alpha 纹理）；
  5. **打码与标注层（M2）**：源坐标锚定的高斯模糊/马赛克与箭头/高亮框；
  6. **字幕叠层**：底部居中双行文字纹理（`cosmic-text` 精准中文排版 + 描边/半透明底条 + **当前朗读词高亮块**）。

### 5.2 剪映式多轨时间轴与异步 DAG 媒体调度（`lumen-media` + UI）
- **音频主时钟（Audio Master Clock）**：播放时由 `cpal` 音频回调维护精确 `timeline_us`，`wgpu` VSync 呈现跟随音频时钟（半帧容差自动追帧），杜绝长视频音画漂移。
- **三级优先级 DAG 调度器（借鉴 ClipFlow 思想）**：
  - **P0 抢占轨**：播放头 Scrubbing 与实时帧解码（新 Seek 立即取消在途旧解码请求，利用低 GOP + 最近解码帧 LRU 缓存把 Seek 压到 `< 33ms`）；
  - **P1 视口轨**：当前可见时间范围的视频缩略图条与音频多级峰值波形；
  - **P2 后台轨**：全片缓存预热、本地 Whisper 转录、原生 OCR 补提词表。
- **多轨时间轴交互规范**：
  - 5 条标准轨：**主画面轨（缩略图）**、**人像轨**、**音频轨（双轨波形）**、**独立缩放轨（可视化胶囊，显示 `语义`/`手工` 与倍率）**、**字幕轨（句子块 + 纠错徽标）**；
  - 统一 8px 屏幕像素阈值磁吸（吸附播放头、剪切口、字幕边界、点击事件点）；
  - 支持 `Ctrl/Cmd+B` 拆分、Delete 波纹删除（自动合拢空隙并实时重投影缩放/字幕）、片段变速、拖拽缩放与字幕两端调时长；
  - 右侧抽屉无缝切「属性精调」与「文字稿审阅/改字联动」。
- **硬件编码 + LGPL 动态 FFmpeg 导出**：
  - 逐帧调用 `FrameComposer` 渲染到 `OffscreenHeadlessHost` → 优先送 OS 硬件编码器（Windows Media Foundation NVENC/AMF/QSV，macOS VideoToolbox）→ 经严格 LGPL 动态库 FFmpeg 完成 MP4 封装、双音轨混音（支持口播压低系统音）、硬字幕烧录、优化调色板 GIF 与标准 `.srt` 导出。

### 5.3 语义智能缩放三层降级与摄像头避让算法（`lumen-ir`）
- **三层降级智能构图（落实 Q10）**：
  1. **L1 控件语义层**：有 UIA/AX 控件框且占屏 `<= 55%` 时，小控件（`w < 15%`）向上取一层语义父容器并扩 `12%` 安全边距，计算刚好完整容纳该语义块的中心与倍率（`1.15×–2.2×`），保证标签与报错文字绝不裁切；
  2. **L2 温和点击兜底层**：控件树缺失或仅返回整窗框时，退化为点击点居中 + `1.45×` 温和倍率；
  3. **L3 翻页防晕车守卫**：点击后 `300ms` 内画面像素变化率 `> 55%` 或顶层窗口切换，一律抑制自动缩放并平滑回 `1.0×` 全景。
- **连续点击聚类**：同一局部 `1.5s` 内连续点击合并为平滑漫游段，最短停留 `1.5s` 防抖；手工改动自动锁定 `user_manual`。
- **摄像头画中画四象限避让**：实时评估当前缩放视口内焦点框 + 底部字幕安全区的重叠惩罚，叠加 `400ms` 滞回切换阈值，仅在持续遮挡时平滑滑移到最优角落。

### 5.4 本地字幕与屏幕上下文增强校准（`lumen-asr` + `lumen-ir`）
- **纯本地识别**：集成 `whisper.cpp`（MIT），Windows 走 Vulkan GPU 加速，macOS 走 Metal/CoreML 加速，产出词级 `WordSpan`；应用内仅提供语音识别模型管理，**绝无 LLM API Key 设置**。
- **屏幕上下文 L1 确定性本地校准**：
  - 从 `telemetry/semantic.jsonl`（以及 L2 降级场景下录后闲时原生 OCR 补提结果）按 `source_us ± 3s` 提取屏幕真实出现过的专有名词/标识符/按钮文案词表；
  - 对词级 ASR 结果执行中文拼音同音距离 + 英文音近/编辑距离匹配，命中后生成带 `corrected_from` 溯源标记的纠错建议；
  - UI 与字幕轨高亮标出所有纠错词，支持一键全部接受或逐词点击还原。

### 5.5 外部 Agent / Harness 接入协议（`lumen-cli`，参照 `oil-studio-skill`）
- **零侵入设计**：外部 Agent（Claude Code / Codex / OpenCode / 自定义 Harness）永远不直接读写 `.lumenproj` 内部文件，一律通过 `lumen` CLI（结构化 JSON stdout）交互：
  - `lumen status`：回报客户端/CLI/Skill 版本兼容性与能力位；
  - `lumen context <proj> --out <json>`：导出当前 `projectFingerprint`、`contextFingerprint`、词级口播文稿、屏幕上下文词表、操作事件、缩放列表与字幕状态；
  - `lumen subtitles generate / get / batch / apply`：本地识别、确定性清理、提交词级校对补丁；
  - `lumen plan validate <plan.json>` / `lumen plan submit <plan.json>`：校验并提交包含删重说/停顿、增改缩放、布局切换、字幕校对与翻译的声明式提案；
  - `lumen frame <proj> --output-ms <ms> --out <png>`：调用同源 `wgpu` 渲染指定时刻成片帧供多模态 Agent 视觉自检；
  - `lumen export <proj> --out <file.mp4>`：触发与 GUI 完全一致的导出管线。
- **安全与审阅闭环**：提交提案经双指纹校验后，App 内弹出可视化 diff 审阅条供用户勾选确认（或开启自动应用），每次应用均为**一步 `Ctrl+Z / ⌘Z` 原子撤销**。随仓同步提供 `skills/huanyu-lumen/SKILL.md` 供各类 Agent Harness 直接加载。

### 5.6 双端语义采集适配器（M3 接入，`lumen-capture`）
- **Windows 11（首发）**：WGC（屏幕/单窗，排除自身浮窗 `WDA_EXCLUDEFROMCAPTURE`）+ Media Foundation 摄像头 + WASAPI Loopback/Capture 双音轨 + Raw Input/低级鼠标钩子 + `IUIAutomation::ElementFromPoint` 语义控件框与文本抓拍；所有轨统一锚定 `QueryPerformanceCounter` 单调时钟 `t0`。
- **macOS 15+（M5 次发）**：`ScreenCaptureKit`（`SCContentFilter` 排除自身浮窗）+ `AVCaptureSession` + `AVAudioEngine` + `CGEventTap` + `AXUIElement`；统一锚定 `mach_continuous_time` 单调时钟 `t0`。

---

## 6. 单向门架构决策记录（Minimal ADRs）

1. **ADR-01（Tauri 2 + 纯 Rust Core，2026-12-21）**：放弃 Electron 多语言维护栈与 Swift-on-Windows Sidecar，全领域/渲染/媒体/CLI 统一纯 Rust Workspace，换取双端零分叉与极致包体性能。
2. **ADR-02（`wgpu` 原生合成层打洞 + 预览/导出同源，2026-12-21）**：M1 即用 Windows `DirectComposition`（macOS `CAMetalLayer`）在透明 WebView 下直出 `wgpu` 帧，彻底规避 WebView `<video>` Seek 卡顿与双套渲染漂移。
3. **ADR-03（Material/Track/Segment 解耦 + `i64` 微秒源时间锚定，2026-12-21）**：剪切/变速不破坏原片、不漂移缩放与字幕；GUI 与 CLI 共享 `Transaction` 事务与双指纹撤销模型。
4. **ADR-04（应用内无 LLM BYOK，LLM 全面 Agent/Harness 插件化，2026-12-21）**：应用本体聚焦本地 Whisper（Vulkan/Metal）+ 屏幕词表确定性校准，深度语义校对与翻译经 `lumen` JSON CLI + Skill 委派给外部 Agent，保持桌面端纯净与高复用性。
5. **ADR-05（洁净室边界 + OS 硬编优先 + LGPL 动态 FFmpeg，2026-12-21）**：零 GPL/AGPL 源码复制，硬件编解码走原生框架，动态链接严格 LGPL 编译态 FFmpeg（CI 自动校验构建参数），兼顾自主版权与多容器/GIF 扩展性。
