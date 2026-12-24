# huanyu-lumen — 架构与深模块设计最终版（Final）

> **日期**：2026-12-21  
> **依据**：[`2026-12-21-decision-alignment-final.md`](2026-12-21-decision-alignment-final.md)  
> **地位**：本文件综合 Gemini 与 GLM 5.4 两份架构设计的全部优点，消除了初稿中的 4 处细节冲突（详见 §10 融合修补说明），是 **`huanyu-lumen` 唯一权威架构真相源**。标注【待 E1 / E2 / E5' 回填】的局部实现细节将在 M0 量化原型完成后更新锁定。

---

## 1. 一页总览与核心设计洞察

**一句话定位**：以**轻量语义事件流**为跨维变量的跨平台录屏与剪辑器——采集层按点击点查询产出语义，剪辑层按它智能构图与校准字幕，渲染层以单一 `wgpu` 管线同源预览与导出，外部 Agent 通过确定性 CLI 提案协作。

**五条不可动摇的架构底座**：
1. **引擎做减法，语义做乘法**：采集/编解码/渲染/ASR 全部复用 OS 原生框架或 MIT 成熟件，把研发精力集中在“录时知控件、剪时不裁字、字幕知屏幕词表”的跨维优势上。
2. **一切落盘为只读数据，渲染时才合成**：光标不烧录、摄像头分轨、麦克风/系统声分轨、遥测与语义流独立记录，后期可无损重绘、避让、变速与重渲染。
3. **剪辑即源时间投影**：一切裁剪与变速只改主轨，缩放、字幕、步骤与标注均持久化 **Source Time** 锚点，按纯函数实时投影到 **Timeline Time**，杜绝坐标漂移。
4. **预览 ≡ 导出**：单一 WGSL `FrameComposer` 同时服务实时预览与离屏导出，CI 自动化金图断言 `SSIM >= 0.995`。
5. **人与 Agent 共用同一事务核**：GUI、CLI（及可选薄 MCP）全走 `EditorSession` 四入口，共享双指纹校验与一步撤销。

---

## 2. 领域通用语言（GLOSSARY 权威集）

| 标准词 | 概念定义（不含实现类名） | 禁用别名（Avoid） |
| --- | --- | --- |
| **Project** | 自包含工程包目录（`.lumenproj`），封装只读媒体、遥测流、完整清单与 **Project IR**，Win/Mac 互通。 | workspace / file / draft |
| **Project IR** | `project.json` 中描述素材、通用轨道片段与渲染参数的确定性文档（v2），唯一真相源。 | state / config / metadata |
| **Manifest** | `manifest.json`，记录包内全部文件 SHA-256、schema 版本、生成器与编码器指纹以保障完整性。 | index / meta |
| **Source Time** | 原始录制素材自身的单调整型微秒坐标（`i64`），每轨记录相对录制基准 `t0` 的 `origin_us`。 | raw time / media ms |
| **Timeline Time** | 经裁剪、删除、拼接与变速后最终输出时间轴上的微秒呈现时刻，由纯函数投影得出。 | output time / playhead ms |
| **Material** | 与轨道解耦的原始媒体或样式预设资源，按稳定 ID 被多个 **Segment** 引用。 | asset / clip |
| **Track / Segment** | 承载同类片段的通道及其区间实例；媒体轨存 `source` 区间与 `speed`，衍生轨存 **Source Time** 锚点与类型载荷。 | layer / lane / block / region |
| **Step** | 由点击聚类与语义事件推导出的可编辑操作步骤片段，v0.1 用于章节划分与缩放分组。 | chapter / beat |
| **Zoom Cue** | 缩放轨上的 **Segment**，含目标构图框、倍率、微秒级缓动与来源（`semantic_auto` / `user_manual`）。 | zoom region / camera keyframe |
| **Semantic Probe** | 仅在点击、停留或快捷键瞬间发起的轻量 OS 控件点查询（绝不常驻监听整树）。 | tree watcher / DOM dump |
| **Input Tracker** | 跨平台鼠标位置、按键与光标形态采样模块（Win `WH_MOUSE_LL` / Mac `NSEvent`）。 | hook / mouse logger |
| **Subtitle Cue / Word Span** | 字幕轨上的句子展示单元及其逐词时间戳单元（含 `corrected_from` 纠错溯源与置信度）。 | caption line / token |
| **Transaction / ApplyPolicy** | 送入事务核的原子编辑批（含命令集、双指纹与 `Immediate` / `Proposal` 应用策略）。 | patch / diff |
| **Preview Surface** | 承载 `wgpu` 硬件视频输出并与前端透明占位槽像素对齐的预览渲染通道。 | video tag / canvas preview |

---

## 3. 系统分层与七条真实跨平台接缝（Seam）

```mermaid
flowchart TB
    subgraph UI["UI 交互层 (React 19 + TypeScript + i18n zh-CN/en)"]
        TopBar["顶栏 / 导出 / 提案审阅条"]
        Stage["PreviewSlot 透明占位 + React 框选缩放/焦点浮层"]
        Side["右侧面板: 属性精调 <-> 文字稿改字联动 & 词表纠错审阅"]
        Timeline["剪映式 5 轨时间轴 (缩略图/人像/波形/缩放胶囊/字幕块 + 8px 磁吸)"]
    end

    subgraph Host["Tauri 2 宿主 (src-tauri)"]
        IPC["命令路由 & 摘要事件流 (UI 不自持 IR 副本)"]
        SlotMgr["PreviewSlot 几何/DPI 同步"]
    end

    subgraph PureCore["进程内纯逻辑深模块 (零 OS/GPU 依赖)"]
        IR["lumen-ir\nIR v2 · 微秒投影 · EditorSession 四入口 · ProjectStore\n三层语义缩放 · 人像滞回避让 · 步骤推导 · L1 词表校准"]
    end

    subgraph Subsystems["媒体 / 渲染 / 语音 / 采集 / CLI 模块"]
        Render["lumen-render (统一 WGSL FrameComposer + cosmic-text)"]
        Media["lumen-media (硬解 NV12 · cpal 主时钟 · P0/P1/P2 DAG · 硬编+LGPL FFmpeg)"]
        ASR["lumen-asr (whisper.cpp Vulkan/Metal + 模型校验)"]
        Cap["lumen-capture · lumen-input · lumen-semantics (M3 接入, M0 先行 Spike)"]
        CLI["lumen-cli (JSON CLI + SKILL.md + 低优薄 MCP 壳)"]
    end

    UI <--> IPC
    Stage -. 逻辑坐标/DPR .-> SlotMgr
    IPC --> IR
    IPC --> Media
    IPC --> ASR
    CLI --> IR
    CLI --> Media
    CLI --> ASR
    Media --> Render
    SlotMgr --> Render
    Cap --> IR
```

### 七条真实接缝总表（每条均存在 `>= 2` 个真实 Adapter，经得起“删除测试”）

| Seam（Trait） | 所在 Crate | 真实 Adapters | 隐藏的复杂度 | 测试接缝 |
| --- | --- | --- | --- | --- |
| `ProjectStore` | `lumen-ir` | `DirProjectStore` / `MemProjectStore` | `.lumenproj` 原子写盘、manifest 校验、双指纹计算 | `MemProjectStore` 驱动全部 IR 单测 |
| `SurfaceHost` | `lumen-render` | Windows 预览宿主【待 E5'】 / `MacMetalSurfaceHost` / `OffscreenHeadlessHost` | 平台 Surface 绑定、DPI/Resize 同步、离屏读回 | `OffscreenHeadlessHost` 金图回归 |
| `FrameDecoder` · `HardwareCodec` | `lumen-media` | `WinMfCodec` / `MacVtCodec` / `LgplFfmpegAdapter`（封装/GIF/混音） | 硬解硬编会话、NV12 平面提取、低 GOP 帧缓存、色彩空间 | 固定样本编解码往返 + SSIM/耗时断言 |
| `AsrEngine` | `lumen-asr` | `WhisperVulkanEngine` / `WhisperMetalEngine` / `MockAsrEngine` | 模型下载/SHA-256、16kHz 重采样、VAD、词级时间戳 | `MockAsrEngine` 契约 + 术语纠错夹具 |
| `CaptureBackend` | `lumen-capture` | `WinWgcCapture` / `MacSckCapture` / `FakeCapture` | 窗口/屏采集、隐身排除自身浮窗、分片防崩溃写盘、中断恢复 | `FakeCapture` 固定帧序列回放 |
| `InputTracker` | `lumen-input` | `WinMouseLlTracker` / `MacNseventTracker` / `FakeTracker` | 钩子/事件线程、归一化坐标、单调时钟对齐、250ms 批量刷盘 | `FakeTracker` 合成点击序列回放 |
| `SemanticProbe` | `lumen-semantics` | `UiaPointProbe` / `AxPointProbe` / `OcrRegionProbe` / `FakeProbe` | 点查询节流（`>=100ms`）、祖先提升、密码过滤、按进程禁用 | `FakeProbe` 注入三档语义上下文 |

> **依赖方向铁律**：一切依赖只允许指向 `lumen-ir`；`lumen-ir` 严禁引入任何 OS/GPU/异步运行时依赖；独立实验原型放在 `experiments/`（独立 target，绝不进入产品构建）。

---

## 4. Workspace 布局与合规门禁

```text
huanyu-lumen/
├── Cargo.toml                  # Rust Workspace (edition 2024, resolver 3, license = "AGPL-3.0-only")
├── LICENSE                     # GNU AGPL-3.0-only
├── CLA.md / DCO.md             # 贡献者许可协议，保障所有者双重许可权
├── deny.toml / about.toml      # cargo-deny 宽松依赖白名单 + cargo-about 自动生成 THIRD_PARTY_NOTICES
├── AGENTS.md / CLAUDE.md       # <= 4 KB 入口（含 compound.py 复利指针）
├── GLOSSARY.md                 # 唯一领域通用语言
├── docs/{designs,plans,research,adr}/
├── skills/huanyu-lumen/SKILL.md # 随仓分发的 Agent Harness 协议指南（参照 oil-studio-skill）
├── xtask/                      # 样例工程生成器 (`sample gen`)、LGPL FFmpeg 校验、文档/体积护栏
├── experiments/                # 独立隔离 Spike：e1-uia-probe、e5-preview-channel（不进产品构建）
├── crates/
│   ├── lumen-ir/               # 纯领域核（零 OS/GPU）
│   ├── lumen-render/           # 统一 wgpu WGSL FrameComposer + cosmic-text + SurfaceHost
│   ├── lumen-media/            # 硬解 NV12、cpal 音频主时钟、P0/P1/P2 DAG、硬编 + LGPL FFmpeg 导出
│   ├── lumen-asr/              # whisper.cpp (Vulkan/Metal) + 模型管理 + 屏幕词表对齐
│   ├── lumen-capture/          # (M3) WGC / ScreenCaptureKit / 摄像头 / 双音轨
│   ├── lumen-input/            # (M3) Win WH_MOUSE_LL / Mac NSEvent
│   ├── lumen-semantics/        # (M3, M0 先行 E1/E2 Spike) UIA / AX 点查询 + 录后闲时 OCR
│   └── lumen-cli/              # (M2) 结构化 JSON CLI (+ M2 末低优先级薄 MCP 壳)
├── src-tauri/                  # Tauri 2 宿主壳（预览槽几何同步、IPC、窗口、updater）
└── src/                        # React 19 + TypeScript + i18n (zh-CN/en) 前端 UI
```

---

## 5. Project IR v2 契约（修正源时间锚定不变量）

### 5.1 `.lumenproj` v2 目录结构
```text
Demo.lumenproj/
├── manifest.json               # schema_version, generator, encoder_profile, sha256(全部只读文件)
├── project.json                # Project IR v2（BTreeMap 规范排序，确定性 project_fingerprint）
├── media/
│   ├── screen-000.mp4          # 录制期分片 MP4（低 GOP <=1s），finalize 时流拷贝整理为普通 MP4
│   ├── camera.mp4              # 独立摄像头轨（可选）
│   ├── mic.wav                 # 48kHz 独立人声轨
│   └── system.wav              # 48kHz 独立系统音轨（可选）
├── telemetry/
│   ├── input.jsonl             # 60–120Hz 归一化鼠标轨迹、按键 down/up、光标形态（250ms 刷盘）
│   └── semantic.jsonl          # 点击/停留/快捷键瞬间的点查询语义结果与局部屏幕词表
├── transcript/
│   └── raw.json                # 本地 ASR 原始词级输出缓存（纳入 context_fingerprint）
└── .cache/                     # 可丢弃本机派生缓存（缩略图精灵、多级波形峰值、预渲染 LRU 帧）
```

### 5.2 统一 `project.json` Schema v2（全 `i64` 微秒 + 媒体轨/衍生轨锚定严格分离）

```json
{
  "schema_version": 2,
  "project_id": "01J...",
  "canvas": {
    "width": 1920,
    "height": 1080,
    "fps": 60,
    "aspect": "16:9",
    "background": { "kind": "gradient", "angle_deg": 135, "stops": ["#131b2e", "#090d17"] },
    "padding_ratio": 0.06,
    "corner_radius_px": 16.0,
    "shadow_intensity": 0.35
  },
  "materials": {
    "m_screen": { "kind": "screen_video", "rel_path": "media/screen-000.mp4", "width": 2560, "height": 1440, "duration_us": 30000000, "origin_us": 0, "has_cursor_baked": false },
    "m_camera": { "kind": "camera_video", "rel_path": "media/camera.mp4", "width": 1920, "height": 1080, "duration_us": 30000000, "origin_us": 12000 },
    "m_mic":    { "kind": "mic_audio", "rel_path": "media/mic.wav", "sample_rate": 48000, "channels": 1, "duration_us": 30000000, "origin_us": 0 }
  },
  "telemetry": {
    "input": "telemetry/input.jsonl",
    "semantic": "telemetry/semantic.jsonl"
  },
  "transcript": {
    "rel_path": "transcript/raw.json",
    "model": "ggml-small",
    "engine": "whisper-vulkan"
  },
  "tracks": [
    {
      "id": "t_main",
      "kind": "main_video",
      "segments": [
        { "id": "s1", "material_id": "m_screen", "source": [0, 30000000], "speed": 1.0, "payload": { "type": "plain" } }
      ]
    },
    {
      "id": "t_camera",
      "kind": "camera",
      "segments": [
        { "id": "c1", "material_id": "m_camera", "source": [0, 30000000], "speed": 1.0, "payload": { "type": "camera", "layout": "pip_auto_avoid", "shape": "rounded", "mirror": false, "size": 0.20, "margin": 0.03 } }
      ]
    },
    {
      "id": "t_audio_mic",
      "kind": "audio",
      "segments": [
        { "id": "a1", "material_id": "m_mic", "source": [0, 30000000], "speed": 1.0, "payload": { "type": "audio", "gain_db": 0.0, "muted": false } }
      ]
    },
    {
      "id": "t_zoom",
      "kind": "zoom",
      "segments": [
        {
          "id": "z1",
          "anchor": { "kind": "source", "material_id": "m_screen", "source": [2000000, 6000000] },
          "payload": {
            "type": "zoom",
            "rect": [0.52, 0.14, 0.32, 0.30],
            "scale": 1.75,
            "easing_in_us": 320000,
            "easing_out_us": 380000,
            "origin": "semantic_auto"
          }
        }
      ]
    },
    {
      "id": "t_sub",
      "kind": "subtitle",
      "segments": [
        {
          "id": "u1",
          "anchor": { "kind": "source", "material_id": "m_mic", "source": [1000000, 4200000] },
          "payload": {
            "type": "subtitle",
            "text": "点击右上角部署按钮",
            "words": [
              { "word": "部署", "source": [2100000, 2450000], "confidence": 0.96, "corrected_from": "部暑" }
            ]
          }
        }
      ]
    },
    {
      "id": "t_step",
      "kind": "step",
      "segments": [
        {
          "id": "p1",
          "anchor": { "kind": "source", "material_id": "m_screen", "source": [2000000, 6000000] },
          "payload": { "type": "step", "title": "点击「部署」", "click_ids": ["clk_17"] }
        }
      ]
    }
  ],
  "cursor": { "visible": true, "smoothing": 0.35, "size_scale": 1.15, "click_ripple": true },
  "markers": [ { "id": "mk1", "anchor": { "kind": "source", "material_id": "m_screen", "source": [12000000, 12000000] }, "label": "重拍" } ]
}
```

### 5.3 核心不变量与统一四入口事务核
- **源时间锚定不变量**：`main_video / camera / audio` 轨道按顺序紧密排列（Timeline 区间由 `source` 与 `speed` 确定性求和算出）；`zoom / subtitle / step / annotation / markers` 全部持久化 `anchor: { kind: "source", material_id, source }`，**绝不持久化易漂移的成片 `target` 坐标**，由纯函数 `project_source_to_timeline` 实时计算呈现区间。
- **全 `i64` 微秒时间铁律**：所有时长、起止点、缓动参数（`easing_in_us` / `easing_out_us`）均使用 `TimeUs(i64)`，序列化快照测试拦截任何毫秒/浮点时间字段回流。
- **双指纹 + CAS**：`project_fingerprint` 哈希规范 `project.json`；`context_fingerprint` 哈希只读输入（`telemetry` + `transcript`）；字幕改字额外校验 `expected_text`（CAS）。
- **`EditorSession` 四入口统一接口（GUI ≡ CLI ≡ 可选 MCP）**：
  1. `validate(&self, tx: &Transaction) -> ValidationReport`
  2. `commit(&mut self, tx: Transaction) -> Result<CommitReceipt, IrError>`（`Transaction` 携带 `ApplyPolicy::Immediate | Proposal`，单次提交 = 一步撤销；`Immediate` 仅限字幕文案/步骤标题/标记，动时间线或画面的默认走 `Proposal` 审阅）
  3. `undo(&mut self)` / `redo(&mut self)`
  4. `query_context(&self, opts: ContextQuery) -> ProjectContext`

---

## 6. 渲染、预览通道与媒体调度引擎

### 6.1 预览通道验证与锁定机制（E5' 驱动）
- **通道候选优先级**：
  1. **(a1) 首选测试**：Windows 原生子 HWND（不带 `WS_CLIPSIBLINGS`，置底 `HWND_BOTTOM`）+ 主窗口不透明、仅 WebView2 透明 + `no_redirection_bitmap`，React 浮层直接叠加在透明槽上方处理框选缩放与手柄拖拽；
  2. **(a2) 后备方案**：DirectComposition（`IDCompositionVisual` 置 WebView2 下层），仅在 (a1) 无法通过 DPI/Resize/焦点/IME 判据时启用，并显式登记携带未合并 `wry` PR #1762 补丁的维护成本；
  3. **(b) 备选方案**：WebView 内 WebGPU（WASM 运行同一合成器）+ 原生离屏导出，需通过跨实例金图 `SSIM >= 0.995` 验证；
  4. **(c) 仅测试用**：Tauri 二进制 IPC 字节传帧（`prototype/spike-0-wgpu` 已有）只留给离屏金图自动化测试，不作为生产预览路径。
- **macOS 对称通道**：`WKWebView` 透明 + `CAMetalLayer` 置底，在 MacBook Air M5 上以同一套判据验证。

### 6.2 统一 `FrameComposer` WGSL 合成管线（预览 ≡ 导出）
- **NV12 高效纹理直传（M1 即达标 1080p60）**：硬件解码输出 NV12（Y 平面 `R8Unorm` + UV 平面 `Rg8Unorm`），每帧仅 ~3.1 MB（1080p60 总带宽 186 MB/s，比 BGRA 省 62.5%），直接 `queue.write_texture` 上传并在 WGSL 采样阶段完成精确 BT.709→sRGB 转换；M4 再平滑替换为外部硬件纹理零拷贝（零着色器改动）。
- **合成 Pass 序列**：
  1. 16:9 画布背景（渐变/纯色 + 四周留白）；
  2. 主屏圆角卡片 + 软阴影 + 弹簧相机缩放（含轻量运动模糊）；
  3. 合成矢量光标 + 轨迹平滑 + 点击水波纹/回弹；
  4. 摄像头人像层（4 布局 + 圆形/圆角/镜像/尺寸，M4 挂载可选抠图 Alpha 蒙版）；
  5. 局部打码与标注层（Tier 2，M4）；
  6. 字幕叠层：**`cosmic-text`（MIT）+ Noto Sans CJK（OFL）** 栅格化进字形图集，支持底部居中双行、描边/半透明底条与**当前朗读词高亮块**。

### 6.3 `cpal` 音频主时钟与三级异步 DAG（`lumen-media`）
- **音频主时钟**：`cpal` 音频输出回调推进唯一 `timeline_us`，`wgpu` VSync 按音频时钟拉帧（超半帧误差自动丢帧追齐），确保音画同步误差 `< 16ms`。
- **三级优先级 DAG 调度**：
  - **P0 抢占轨**：Scrubbing 与实时解码（新 Seek 立即取消在途旧任务，利用低 GOP `<= 1s` + 最近帧 LRU 缓存实现 `< 33ms` 呈现）；
  - **P1 视口轨**：当前可见时间轴区间的视频缩略图精灵与多级音频峰值波形；
  - **P2 后台轨**：全片缓存预热、本地 Whisper 转录、录后闲时原生 OCR 补词表。
- **导出管线**：`FrameComposer` 离屏渲染 → OS 硬编（Windows MF NVENC/AMF/QSV，macOS VideoToolbox；失败自动回退 OS 软件编码器并记忆）→ 严格 LGPL 动态库 FFmpeg 完成 MP4 封装、双音轨混音、调色板优化 GIF 与 `.srt` 导出。

---

## 7. 语义缩放、字幕校准与 Agent CLI 协议

### 7.1 三层降级智能构图 + 摄像头避让 + 步骤推导（`lumen-ir`）
- **L1 语义控件层**：命中 UIA/AX 控件框且占屏 `<= 55%`；小控件（`w < 15%`）向上提升 1 层语义容器（上限 `<= 55%`）并扩 `12%` 安全边距，计算刚好完整容纳该语义块的倍率（`1.15×–2.2×`），绝不裁字；
- **L2 温和点击兜底层**：控件缺失或仅返回整窗框时，退化为点击点居中 `1.45×`，录后闲时由原生 OCR 补提关键词供字幕校准；
- **L3 翻页/切窗抑制守卫**：300ms 内像素变化率 `> 55%`（由上游解码/采集传入）**或** `window_changed == true` 时一律抑制缩放并拉回 `1.0×` 全景防晕车；
- **聚类与保护**：`< 0.9s` 同区域连续点击合并平滑跟随，提前 `300ms` 推近、停留 `>= 1.5s`；任何手工改动自动标 `origin: user_manual` 锁定不覆盖；
- **摄像头避让（baseline）**：四象限与当前焦点框 + 底部字幕区重叠评分 + `400ms` 滞回防抖；
- **步骤推导**：点击簇自动生成 `step` 片段（标题取控件 `name`，缺省为坐标占位），用于章节划分与缩放分组。

### 7.2 本地字幕与屏幕上下文 L1 校准（`lumen-asr` + `lumen-ir`）
- **本地 Whisper**：Windows 走 `ggml-vulkan`，macOS 走 Metal/CoreML；应用内仅提供模型下载、SHA-256 校验与离线导入（**零 LLM BYOK**）；
- **L1 确定性屏幕词表校准**：提取每句 `source ± 3s` 窗口内 `semantic.jsonl` 与 OCR 补提的真实屏幕术语词表 → 拼音同音距离 + 英文音近/编辑距离匹配 → 生成带 `corrected_from` 溯源标记的词级纠错建议，时间轴与右侧文字稿面板高亮展示，支持一键接受/还原。

### 7.3 `lumen` JSON CLI + Skill 协议（参照 `oil-studio-skill`）
- 外部 Agent/Harness 严禁直改 `.lumenproj`，全部经 `lumen` CLI（JSON stdout）交互：
  - `lumen status`（客户端/CLI/Skill 版本兼容性与能力位）
  - `lumen context <proj> --out <json>`（双指纹、词级口播、屏幕词表、点击/步骤、现有缩放与字幕）
  - `lumen subtitles generate / get / batch / apply`（含 `expected_text` CAS 校验）
  - `lumen plan validate <plan.json>` / `lumen plan submit <plan.json>`（双指纹提案，App 内审阅条确认或自动应用 + 一步撤销）
  - `lumen frame <proj> --output-ms <ms> --out <png>`（同源 `wgpu` 渲染成片帧供多模态视觉质检）
  - `lumen export <proj> --out <file.mp4>`
- 随仓分发 `skills/huanyu-lumen/SKILL.md`；M2 末在 `EditorSession` 上按需套一层薄 stdio MCP Server（低优先级，不阻塞里程碑）。

---

## 8. 双端录制与语义点查询管线（M3 接入，M0 先行 E1/E2 验证）

- **单调时钟与崩溃安全**：启动时锁定基准 `t0`（Win `QueryPerformanceCounter` / Mac `mach_continuous_time`），每轨记录 `origin_us`；录制期写**分片 MP4** + 遥测每 250ms 刷盘，正常停止时经原生无损流拷贝整理器（`MfStreamCopyRemuxer` / `MacAvfRemuxer`，LGPL FFmpeg 作为可移植回退，符合 ADR-0005）整理并写入 `manifest.json` 全部 SHA-256；意外崩溃后已录分片仍可恢复打开。
- **Windows 11**：WGC（`IsCursorCaptureEnabled=false`，浮窗 `WDA_EXCLUDEFROMCAPTURE` 隐身）→ `ID3D11VideoProcessor`（BGRA→NV12）→ Media Foundation Sink Writer 硬编（有界队列 240 帧，5s 丢帧 `>5%` 告警；失败回退 MF 软件 H.264 MFT）；独立 Media Foundation 摄像头 + WASAPI 双音轨；`WH_MOUSE_LL` 输入追踪；`ElementFromPointBuildCache` 语义点查询（节流 `>=100ms`，无名向上最多查 2 层，密码框脱敏，支持按进程禁用）。
- **macOS 15+**：ScreenCaptureKit（`showsCursor=false`，`SCContentFilter` 排除自身浮窗）+ VideoToolbox 硬编；`AVCaptureSession` 摄像头 + `AVAudioEngine`/SCK 双音轨；`NSEvent` 全局鼠标按键监听 + 指针位置轮询（无需辅助功能即可拿按键，杜绝 `rdev` 丢事件）；`AXUIElementCopyElementAtPosition` 语义点查询（无权限时平滑退化为 L2 点击启发式）。

---

## 9. 极简单向门 ADR 清单（最终版共 8 条，落盘 `docs/adr/`）

1. **ADR-0001（Tauri 2 + 纯 Rust Core）**：统一双端领域/渲染/媒体/CLI 核，放弃 Electron 多语言栈与 Swift Sidecar。
2. **ADR-0002（统一 `wgpu` 渲染 + E5' 实证锁定预览通道）**：预览与导出共用单一 WGSL `FrameComposer`；预览通道由 M0 Spike `E5'` 量化裁定 `(a1)` 子 HWND 优先、`(a2)` DComp 后备、`(b)` WebGPU 备选，macOS 用 `CAMetalLayer`。
3. **ADR-0003（IR v2 通用轨道 + `steps` + 全 `i64` 微秒源时间锚定）**：媒体轨与衍生轨锚点分离，`EditorSession` 四入口统一 GUI 与 Agent 事务及双指纹撤销。
4. **ADR-0004（本地 Whisper Vulkan/Metal + 应用内零 LLM BYOK）**：本体 100% 本地离线闭环，LLM 深度校对与翻译经 `lumen` JSON CLI + `SKILL.md` 插件化委派给外部 Agent/Harness。
5. **ADR-0005（产品 `AGPL-3.0-only` + CLA；依赖宽松白名单 + LGPL 动态 FFmpeg）**：保留商业再许可权，`cargo deny` 严禁 GPL/AGPL 第三方依赖，FFmpeg 仅限动态链接严格 LGPL 构建。
6. **ADR-0006（轻量点查询 `SemanticProbe` + M0 前置证伪 E1/E2 + 预案 F3）**：绝不常驻挂桌面根监听，M0 实测未达标即触发 F3 降级。
7. **ADR-0007（跨平台字幕排版统一用 `cosmic-text` + Noto Sans CJK）**：取代分平台 DirectWrite/CoreText 栅格化，确保 Win/Mac 跨机导出 `SSIM >= 0.99`。
8. **ADR-0008（macOS 输入采用 `NSEvent` + 轮询，不用 `CGEventTap` / `rdev`）**：避免辅助功能权限阻力导致无声丢事件。

---

## 10. 双模型融合与修补说明（审计透明记录）
1. **采纳 GLM 的关键强化**：`AGPL-3.0-only` + CLA 与 `cargo deny/about`；通用 `tracks` + `steps`；`.lumenproj` v2 `manifest.json` + 分片 MP4 防崩溃 + `origin_us`；M0 前置 E1/E2/E5' 风险量化（发现 `wry` DComp PR #1762 仍未合入）；`InputTracker`/`SemanticProbe` 独立接缝；macOS `NSEvent` 替代 `CGEventTap`；i18n 首日内建；双平台同日公开发布门禁。
2. **采纳 Gemini 的关键强化**：`EditorSession` 四入口事务契约；7 项硬性量化性能红线；标准 1080p60 样例工程包；`cpal` 音频主时钟 + P0/P1/P2 三级异步 DAG；三层语义缩放降级 + 画布框选与 `user_manual` 保护锁；`cosmic-text` 跨平台字幕排版；应用内零 LLM BYOK；`lumen` JSON CLI + `SKILL.md`（参照 `oil-studio-skill`）。
3. **本次汇总新增修补的 3 处底层隐患**：
   - 修正了 GLM 初稿 JSON 中 `zoom / subtitle / step` 误存成片 `target` 的隐患，改为严格持久化 `anchor: { kind: "source", material_id, source }`，彻底锁死源时间投影不变量；
   - 将 M1 解码帧上传细化为 **NV12 双平面直传 + WGSL BT.709→sRGB 转换**，带宽立减 62.5%，确保 M1 在零拷贝前即稳过 1080p60 `>= 55fps` 红线；
   - 消除了 GLM v1.1 修订头与正文中 `cosmic-text` / `EditorSession` 的两处残留表述冲突。
