# huanyu-lumen 参考项目研究 与 换道分析

> **命名说明**：本项目现名 `huanyu-lumen`；本文写作时代号为 "spiderfish"，文中出现的 spiderfish 均指 huanyu-lumen。
> 日期：2026-12-21 · 方法：3 个 fresh-context 只读子代理分别盘点 OBS / Recordly / oil-studio-skill（带文件路径证据），外加市场与平台 API 一手信源核查。
> 证据标注：`(路径:行号)` 为代码事实；「已核实」为官方文档/官网当日核对；「未验证」为待 Phase 0 实验确认的假设。
> 本文不含法律意见；许可证部分只陈述事实。
>
> **决策更新（2026-12-21 晚）**：本文 §7 的五项待决事项已由用户拍板——前期开源后期商业化、**两平台一起发布**（§6 的"单平台首发"作废，修订路线见第二份报告 §3.2）、泛创作者但优先开发者/技术教程、技术栈 Rust、新建仓库。Oil Studio Windows 安装包的二进制研究与剪映剪辑数据模型见 [2026-12-21-oilstudio-jianying-research.md](2026-12-21-oilstudio-jianying-research.md)；其中确认 Oil Studio 已实现"摄像头避让点击"（`CameraClickAvoidancePolicy`）与"转写热词"（`TranscriptHotword`），本文 §3.5 第 5 条应降为 baseline。

---

## 0. 一页结论

1. **三个参考各解决一层问题**：
   - **OBS** = 通用实时「采集→合成→编码→录制/推流」引擎。光标只被画进像素，没有光标/点击数据、没有时间线、没有缩放关键帧——它是"直播引擎"，不是"后期产品"。
   - **Recordly** = 最贴近你原始需求的开源全功能参照（Electron + 平台 sidecar）。证明了一组关键工程决策：光标不烧录、摄像头独立轨、音频独立 sidecar、点击优先的缩放启发式。
   - **oil-studio-skill** = 闭源 App 的 **Agent 自动化协议**（提案/校验/审核 + 指纹并发 + 证据先行）。它已经在工程里记录 OCR 文本时间线和输入事件，但**没有 UI 控件语义**，缩放判断靠"让 LLM 看帧"。

2. **直言：按你描述的规格做，做出来是第 11 个。** "摄像头 + 点击自动缩放 + 后期改缩放 + 字幕校对"在 2026 年至少 10+ 产品在卖，多家免费/开源；"Agent 驱动剪辑"也已成标配（Screen Studio 4.2.1 MCP、Cursorful MCP、Oil Studio CLI）。Oil Studio 官网原话："Auto zoom and backgrounds are table stakes."

3. **换道假设（未验证）**：把录制从"像素流"升级为 **"像素 + 语义事件流"**——录制时通过 Windows UIA / macOS AX 知道你点的是哪个控件、它的边界、类型、是否密码框——并让采集、剪辑、导出、Agent 四层都围绕这条语义时间线工作。
   - 这是韬(τ)定律的结构：**换优化变量（像素→语义事件）+ 用同一个变量贯穿全栈协同**。
   - 这是新能源汽车的结构：**不碰在位者的护城河（引擎/渲染打磨），用平台原生的成熟能力（WGC/SCK + 硬编 + whisper.cpp）当"电池电机"，在大家同一起跑线的新维度竞争**。
   - 该假设的生死由 Phase 0 的两周实验决定，证伪标准见 §6。

4. **许可事实决定"借思路不借代码"**：OBS GPLv2、Recordly AGPLv3、Cap AGPLv3 → 闭源产品不能抄；oil-studio-skill MIT、`windows-capture` MIT、`scap-*` MIT、whisper.cpp MIT 可用。

5. **建议路线**：Rust 核心（工程模型/时间线/缩放规划/语义层）+ Tauri v2 壳（UI）+ 平台原生采集 → Phase 0 两周证伪实验 → MVP 8–10 周（单平台首发）→ 语义功能 + Agent 面 → 多输出。

---

## 1. 三个参考项目各解决了什么问题

### 1.1 OBS Studio（`C:\Huanyu-Hibiki\code\reference\obs-studio`）

版本 33.0.1+100（master@8057a2e64，2026-12-02），15,919 commits，近 30 天 100 commits。GPLv2（`libobs/audio-monitoring/monitoring-mix.h:6` 一个文件为 GPLv3）。

**解决的问题：高效的实时采集、合成、编码、录制与推流。**

| 层面 | 事实（证据） |
| --- | --- |
| 引擎模型 | 四类插件对象：源（输入/滤镜/转场/场景）、输出、编码器、服务（`docs/sphinx/backend-design.rst:8-36`）。根是 64 个输出通道（`libobs/obs-defs.h:21`）。三条线程：graphics / video-io / audio（`backend-design.rst:39-50`）。两条帧路径：同步 GPU 直绘 vs 异步 CPU 帧→纹理上传（`obs-source.c:3646,2565`）。6 路音频混音（`audio-io.h:28`）。 |
| Windows 采集 | `monitor_capture`：Auto → **DXGI 默认**，仅混合 GPU 笔记本用电池时 → WGC（`duplicator-monitor-capture.c:260-288`）。`window_capture`：Auto → **BitBlt 默认**，WGC 只对硬编码类名列表（Chrome、UWP `ApplicationFrameWindow`、Office、SDL）（`window-capture.c:113-169`）。WGC 零拷贝 GPU 纹理、去边框、HDR RGBA16F（`libobs-winrt/winrt-capture.cpp:96-192,346-351`）。`game_capture` = DLL 注入 + IPC。 |
| macOS 采集 | SCK 在 `plugins/mac-capture/`（**不是** `mac-screencapture`），macOS 12.5+，Display/Window/Application（`mac-sck-common.m:4-20`）；macOS 15+ ARM 用 `64RGBAHalf`（`mac-sck-common.m:13-29`）。`libobs-metal` 是 Swift/Metal 3 **alpha、仅 Apple Silicon**；OpenGL 仍是 Intel/旧后端。部署目标 13.0（`CMakePresets.json:100`）。 |
| 光标 | **只画进像素**：每帧 `GetCursorInfo` → sprite（`win-capture/cursor-capture.c:198-247`）；WGC 路径交给 OS 合成（`winrt-capture.cpp:353-355`）；macOS `setShowsCursor`（`mac-sck-video-capture.m:202`）。**全仓无全局鼠标钩子、无点击记录、无光标数据持久化**（grep NOT FOUND）。 |
| 摄像头/音频 | dshow（Windows，`win-dshow.cpp:2096-2098`）、AVFoundation（`mac-avcapture/plugin-main.m:289-322`）、v4l2。WASAPI：麦克风 / 设备 loopback / **进程 loopback**（Application Audio Capture，`win-wasapi.cpp:717-730`）。macOS：CoreAudio + SCK audio（13+，`mac-sck-audio-capture.m:16-25`）。 |
| 合成 | 场景栈 + **静态** transform（`obs.h:1697-1827`）+ 滤镜（色键/亮度键/遮罩/缩放/色彩，`obs-filters/obs-filters.c:45-76`）。**没有**圆角/阴影滤镜；**没有**关键帧动画；**没有**时间线/非线性编辑（grep NOT FOUND）。 |
| 编码/输出 | x264、NVENC、AMF、QSV、VideoToolbox、VAAPI、AV1（`obs-encoder` 各插件）。`ffmpeg_muxer` 多轨（`obs-ffmpeg-mux.c:612`）。**Hybrid MP4**：自研 fMP4，关键帧写 `moof`，正常停止时软 remux 回非分片 moov，支持章节（`plugins/obs-outputs/mp4-mux.c:2918-2979`）。 |
| 字幕 | 仅 Windows SAPI → CEA-708 内嵌（`frontend-tools/captions.cpp:229`）。无 SRT/VTT sidecar、无词级时间。 |
| 自动化 | obs-websocket 随包但为必需子模块（本克隆未检出源码）；Lua/Python 脚本在 `shared/obs-scripting/`；frontend API 仅随完整 Qt 前端（`frontend/api/obs-frontend-api.h`）。 |
| 嵌入可行性 | 官方文档给出嵌入流程（`docs/sphinx/frontends.rst:7-35`），libobs 本体不依赖 Qt；但音频无法在不重启的情况下重配（`frontends.rst:43-45`）；GPU 采集锁定 D3D11 后端；Metal 后端 alpha。**仓库未列出任何第三方嵌入者。** |

**对 spiderfish 的含义**：OBS 解决的是"实时引擎"，我们需要的"光标数据 + 语义 + 时间线 + 可重渲染"它一样都没有。**不建议嵌入 libobs**：GPLv2 传染 + 模型不匹配（实时栈 vs 后期工程）+ Metal 后端 alpha。值得学的是：采集后端选择策略（DXGI vs WGC、BitBlt vs WGC 的取舍）、Hybrid MP4 的崩溃可播设计、多轨音频模型。

### 1.2 Recordly（`C:\Huanyu-Hibiki\code\reference\Recordly`）

v2.0.0（HEAD d6efddf0，2026-12-21），AGPL-3.0。首提交 2025-10-09，3,051 commits，144 作者（主作者 2,770），**近 30 天 826 commits，约 150 条 `codex/*`、`copilot/*` 分支**——基本是 AI Agent 驱动开发出来的（后者为推断）。

**解决的问题：录完即成片——自动缩放、摄像头叠加、光标特效、字幕、时间线、分享，全平台免费。**

| 层面 | 事实（证据） |
| --- | --- |
| 架构 | Electron 43 + React 19 + TS + Vite（`package.json:100-129`）。所有原生能力走 **独立 sidecar 进程**：macOS Swift SCK helper（`electron/native/ScreenCaptureKitRecorder.swift`，71 KB）、Windows C++ `wgc-capture.exe`（`electron/native/wgc-capture/`）、Linux Rust portal（`electron/native/portal-cursor/`）。无 `utilityProcess`。 |
| Windows 采集 | WGC 60 fps，三种目标（HWND / 区域 / HMONITOR）（`electron/ipc/recording/handlers/startWindowsCapture.ts:128-170`）；帧池 `B8G8R8A8`（`wgc_session.cpp:157-161`）；**`IsCursorCaptureEnabled(false)`**（`:165`）；Media Foundation `IMFSinkWriter` H.264→MP4，NV12，BT.709 limited（`mf_encoder.cpp:80-113`）；码率 18/28/45 Mbps 按分辨率；硬编失败自动回退软编（`startWindowsCapture.ts:49,249`）；最终兜底 ffmpeg `gdigrab`。 |
| macOS 采集 | SCK：`minimumFrameInterval=1/fps`、`queueDepth=6`、`420YpCbCr8BiPlanarVideoRange`、**`showsCursor=false`**、`excludesCurrentProcessAudio=true`（`ScreenCaptureKitRecorder.swift:419-428`）；窗口/区域 = 整屏 BGRA 裁剪（`:486-503`）；`AVAssetWriter` 写文件，码率 `max(8Mbps, 0.15·W·H·fps)`，2s 关键帧（`:544,1439-1445`）。 |
| 摄像头 | `getUserMedia` + `MediaRecorder` 8 Mbps → **独立 webm 文件**（`src/hooks/useRecorderWebcam.ts:9,169-193`）；渲染时才合成；`WebcamOverlaySettings{positionX/Y, size, shape, cropRegion, mirror, timeOffsetMs, reactToZoom…}`（`src/components/video-editor/types.ts:266-305`）。 |
| 音频 | 永远独立 sidecar：macOS SCK 系统声 `.system.m4a` + SCK 麦克风 `.mic.m4a`（macOS 15+，`:430-432`）；Windows WASAPI loopback `.system.wav` + `.mic.wav`（`startWindowsCapture.ts:172-196`）；导出时混音（`AudioRegion`，`types.ts:750-760`）。 |
| 光标/点击 | 坐标：`screen.getCursorScreenPoint()` 每 **33 ms（≈30 Hz）** 轮询，归一化到 0–1（`electron/ipc/constants.ts:30`；`cursor/telemetry.ts:469-498`）。点击：`uiohook-napi`（Windows/X11）；**macOS 刻意不用 uiohook（会卡主线程）**，改用原生 cursor-monitor helper 的 stdout `INTERACTION:mousedown:<1\|2\|3>`（`cursor/interaction.ts:199-206`）。Schema：`CursorTelemetryPoint{timeMs, cx, cy, cursorType?, interactionType?: move\|click\|double-click\|right-click\|manual-zoom…}`（`electron/ipc/types.ts:134-153`），存 `<video>.cursor.json`。 |
| 自动缩放 | `buildInteractionZoomSuggestions`（`src/components/video-editor/timeline/zoomSuggestionUtils.ts:198-349`）：**只用显式点击**（停留检测算了但过滤掉，`:227-237`）；按点击类型打分：双击 1500 / 选中文本 1300 / 下拉框 1200 / 输入框 1100 / 普通 900（`cursorInteractionCandidates.ts:83-92`）——类型来自**点击后光标轨迹的几何分类器**（`:145+`）和光标形状；2.5s 内点击聚簇取最强（`:57,171-196`）；提前 `max(1000ms, entryMs)` 进场（`:59-61,287-345`）；模型 `ZoomRegion{id,startMs,endMs,depth,focus{cx,cy},mode:auto\|manual}`，深度档 `1.25/1.5/1.8/2.2/3.5/5.0`（`types.ts:12-21,901-911`）；弹簧平滑 ζ≈1.05（`motionSmoothing.ts:297-335`）；手动缩放热键 `Ctrl+Alt+Z` = 推一条 `manual-zoom` 遥测样本（`zoomShortcut.ts:5,19-28`）。 |
| 工程模型 | `.recordly` = JSON：媒体引用 + 剪辑决策（`projectPersistenceTypes.ts:23-89`）。轨道：`zoomRegions, trimRegions, clipRegions{speed}, speedRegions, annotationRegions, audioRegions, autoCaptions` + webcam/crop/padding/cursor 设置。撤销栈 3000 步快照（`editorHistory.ts:11-34`）。 |
| 渲染/导出 | 预览 = pixi.js v8 WebGL；导出三级：`native-static-layout`（ffmpeg filter_complex）→ **`breeze-stream`**（WebGL 逐帧渲染 → `extract.pixels` → rawvideo RGBA → ffmpeg stdin）→ WebCodecs（`backendPolicy.ts:40,68-160`）。编码器优先 videotoolbox / nvenc / qsv / amf / mf / libx264。 |
| 字幕 | whisper.cpp sidecar（base 148MB / small 488MB，sha256 校验，`captionModels.ts:20-32`）+ Parakeet TDT 0.6b（sherpa-onnx，`parakeet.ts:173-207`）；`-ojf` token 级时间戳；`silencedetect -30dB:0.5` 切断幻觉长句（`silence.ts:18-20`）；词级卡拉 OK；50+ 样式预设。 |
| Redact | **仅 macOS**：Vision 人脸 + OCR(fast) + 正则（邮箱/手机号），100ms 扫描，SHA-256 行文本跨帧跟踪（`electron/native/VisionMasks.swift:55-80`；`register/visionMasks.ts:228`）。Windows/Linux 无等价物。 |
| 分享/许可 | 自托管 Cloudflare Worker + R2 + D1（`services/recordly-share/`）；Supabase 鉴权；桌面买断 `$69` Ed25519 签名设备绑定收据（`electron/desktopLicense.ts:166-205`）。 |
| 历史 | 遗留扩展名 `.openscreen`（`electron/ipc/constants.ts:5`）→ 源自 OpenScreen 的分支谱系。 |

**对 spiderfish 的含义**：Recordly 已经验证了"录完即成片"所需的全部工程决策，且这些决策在 Oil Studio / Cap 中基本一致（见 1.4 共识清单）。它没做的：UI 控件语义（只能用轨迹几何 + 光标形状近似）、Windows 脱敏、Agent 接口。它的 Redact 用 OCR 行文本做跟踪，UI 一改版就断。

### 1.3 oil-studio-skill（`C:\Huanyu-Hibiki\code\reference\oil-studio-skill`）

Skill 0.17.1 / 要求 App 0.3.74；MIT；仓库只有 Skill 文档 + Python 辅助脚本，**App 本体闭源**（买断 ¥199，2 设备，macOS 15+ / Windows 11 x64 Beta）。21 commits，2026-11-05 → 12-16（6 周）。

**解决的问题：让 AI Agent（Claude Code / Codex）能"听、看、判断"，让 App 负责"读写工程、校验、执行"。** 原文："你负责理解内容和做判断，命令行负责读写工程、校验和执行"（`oil-studio/SKILL.md:13`）。

**Agent 协议（最值得照搬的设计）**
- **两级生效**：剪辑/缩放/布局/遮罩/叠加等动时间线的操作 → `plan submit` 进"待人工审核提案"，返回 `{proposalId, autoApplied, applied[], skipped[]}`；字幕/章节/配音等纯文本可逆操作 → 立即生效；全局开关「AI 的修改直接生效」；一个提案 = 一步撤销（`SKILL.md:85-91`；`proposal-formats.md:300-311`）。
- **乐观并发**：每个方案携带 `projectFingerprint` + `contextFingerprint`，不匹配则重读、禁止手补；字幕编辑用 `id` + `expectedText` 做比较并交换（`proposal-formats.md:68,336`）。
- **校验器是安全网不是裁判**：>30s 的语义剪切、与屏幕活动重叠的剪切自动取消勾选，除非 Agent 附上 `visualAssessment`；`plan validate` 永不改工程（`proposal-formats.md:66`；`SKILL.md:214-215`）。
- **证据先行**：`frame --text`（单帧 + OCR 框）、`storyboard`（帧 + 波形 + 词位置）、`audio`（WAV）、`plan preview`（听接缝）、`audit`（转场条带）——Agent 只允许在候选点采样，不许全片看（`editing-judgment.md:18`）。
- **确定性优先于语义**：`subtitles batch --all`（去填充词/修断词/去重/修大小写）先跑，LLM 只处理 `remainingDiagnostics`（`subtitle-proofreading.md:11-19`）。
- **措辞协议**：必须说"已提交，等你在 Oil Studio 里确认"，禁止说"已剪好"（`SKILL.md:86`）。

**工程里已记录的数据**（`context` JSON，`dump_transcript.py:38-148`）：`utterances[]`（词级时间、置信度）、`fillerCandidates[]`、`pauses[]`、`activity[]`（`click|scroll|key|mouseUp|screenChange`）、**`screen[]`（带时间戳的 OCR 文本）**、`zooms[]`（`origin: recorded|user|auto|generated`）、`chapters` 等。

**缩放判断规则（人写的启发式，`zoom-judgment.md:19-35`）**：控件点击 1.15–1.28×；小字/代码 1.25–1.40× 且**对准内容中心而非鼠标**；保持 ≥1.5s；回到 1× ≥1.8s；<0.9s 的点击合并；**页面/标签切换不缩放**；<600ms 不缩放；audit 阈值 `max-zoom 1.25 / gap 1800ms / duration 1500ms`（`audit_project.py:87-90`）。

**它没有的**：UI 控件语义（只有输入事件 + OCR）；脱敏是**固定矩形、无跟踪**（`proposal-formats.md:119-298`）；光标路径不可读、不可后期编辑；工程包 `.oilstudio` 封闭、禁止 Agent 读取内部（`SKILL.md:44,84`）。

**一个巧妙设计**：Agent 录制时的光标是**合成的**——Agent 先声明 `record click` 再执行，于是光标、点击涟漪、缩放锚点都来自声明而非 CV（`recording.md:32`；`SKILL.md:118-119`）。

### 1.4 三者对照与借鉴清单

| 维度 | OBS | Recordly | Oil Studio（经 Skill） |
| --- | --- | --- | --- |
| 定位 | 实时引擎 | 录完即成片 | 录剪一体 + Agent |
| 技术栈 | C/C++ + Qt | Electron + React + TS；Swift/C++/Rust sidecar | 闭源原生 + CLI/Skill |
| 光标 | 画进像素 | 30 Hz 坐标 sidecar，不烧录 | 真实光标重绘；Agent 录制用合成光标 |
| 自动缩放 | 无 | 点击启发式（打分/聚类/弹簧） | 点击弹簧缩放；LLM 看帧判断 |
| UI 语义 | 无 | 轨迹几何 + 光标形状近似 | 无（输入事件 + OCR） |
| 摄像头 | 实时场景合成 | 独立 webm，渲染时合成 | 独立轨，四种布局 |
| 字幕 | SAPI 内嵌 | whisper.cpp + Parakeet，词级 | 本地 Whisper / 系统 / 百炼云 |
| 后期 | 无 | 完整时间线 | 完整 + 提案 |
| Agent | websocket / 脚本 | 无 | CLI + Skill，两级 apply |
| 工程格式 | 场景 JSON | `.recordly` 引用 + 决策 | `.oilstudio` 封闭包 |
| 许可 | GPLv2 | AGPLv3 | App 闭源 / Skill MIT |

**三者共识（必学，否则进不了场）**：光标不烧录、坐标归一化；摄像头独立轨；麦克风/系统声独立 sidecar；平台原生采集（SCK / WGC）；点击优先的缩放启发式；非破坏工程；崩溃可播的分片文件。
**从 Oil 学**：两级 apply、指纹并发、证据先行、确定性优先、"提交而非完成"。
**从 Recordly 学**：sidecar 进程隔离、预览 = 导出（同一场景图两个渲染器）、手动缩放 = 遥测样本、词级字幕。
**从 OBS 学**：采集后端选择策略、Hybrid MP4、多轨音频。**不嵌入 libobs。**

---

## 2. 2026-12 市场与平台事实

### 2.1 竞品格局（官网核对，2026-12-21）

| 产品 | 平台 | 价格 | 开源 | 自动缩放 | 摄像头 | 字幕 | Agent |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Screen Studio | **macOS only，官方称近期无 Windows 计划** | $108/年 或 $29/月 | 否 | 自动 + 手动，4.0 新渲染引擎 | 抠像/分屏 | 本地 | **4.2.1（2026-12-01）MCP**：录/剪/搜"说过或显示过的文字"/导出 |
| Oil Studio | macOS 15+ / Win11 beta | ¥199 买断 2 设备 | App 否 | 点击弹簧 | 有 | 本地 Whisper | CLI + Skill + 提案 |
| Cursorful | Chrome 扩展 + Pro 桌面 | 免费非商用 / $79 买断 | 否 | 录制时实时 | Pro | Pro | **MCP，Agent 可写 shader/动效片段** |
| Cap | Mac/Win/Linux | 个人免费；商用 $29/年 | AGPLv3 | Studio Mode | 有 | 有 | — （0.6.1 迁移 GPUI） |
| Recordly | Mac/Win/Linux | 免费 | AGPLv3 | 光标活动建议 | 有 | 本地 | 无 |
| Clarcut / CANVID / AutoZoom / FocuSee / Rapidemo / Tella / Zumie | Win+Mac 或 Win only | $44–$199 买断或订阅 | 否 | 有 | 部分 | 部分 | 未见 |

结论：功能集已商品化；Agent 面正在商品化（2026-11～12 三家同时落地）。

### 2.2 平台能力（两台机器）

| 能力 | Windows（本机 Ryzen 8845HS / Radeon 780M，Win11 26300） | macOS（MacBook Air M5） |
| --- | --- | --- |
| 屏幕采集 | WGC（Win10 1903+ 按 HWND；`IsCursorCaptureEnabled=false` 可不烧录光标；Win11 24H2+ 脏区；**不能抓独占全屏**） | ScreenCaptureKit；`showsCursor=false`；`SCRecordingOutput`（15+）直写 H.264/HEVC（**更新配置会停止录制；每流仅一个**）；或 `SCStream`→`AVAssetWriter` |
| 光标/点击 | `WH_MOUSE_LL` 全局钩子 | `NSEvent.addGlobalMonitorForEvents` 鼠标事件**无需权限**（键盘事件才需辅助功能）；`CGEventTap` 需"输入监控"权限 |
| UI 语义 | UIA `ElementFromPointBuildCache`（Name/ControlType/BoundingRectangle/IsPassword/PID）；**无需权限** | AX `AXUIElementCopyElementAtPosition` + 系统级元素；**需辅助功能权限**；Electron 需 `AXManualAccessibility=true` 再等 ~500ms |
| 语义盲区 | Chromium/Electron 树懒激活且**粘性**（Chrome 多标签时内存/CPU 飙升的已知 bug，issues.chromium.org/40875659）；canvas/游戏/视频编辑器无树 | 同上；原生 Cocoa 应用覆盖较好 |
| OCR | `Windows.Media.Ocr`（系统自带） | Vision `VNRecognizeTextRequest` |
| 音频 | WASAPI 麦克风 + loopback；Win10 2004+ 进程级 loopback | SCK `capturesAudio`（系统声，无需虚拟声卡）；AVFoundation 麦克风 |
| 摄像头 | Media Foundation / DirectShow | AVFoundation |
| 硬编 | Media Foundation Sink Writer 硬件 MFT；780M = VCN 4.0：H.264/HEVC/AV1。**风险**：AMF 预分析 + 静态场景检测在 780M 多编码器并发会 bugcheck 0x119（AMF issue #644，2026-11） | VideoToolbox H.264/HEVC |
| ASR | whisper.cpp（CPU 8 核够用 small/medium；非 Copilot+ PC，无 Phi Silica） | whisper.cpp（Metal）/ Apple Speech |
| 已装工具链 | Rust 1.100.1、Node 26、uv、git；无 ffmpeg、无 pnpm | 未检查（假定 Xcode） |

### 2.3 Rust 生态可复用件与许可

- `windows-capture`（MIT，WGC 绑定，2.0 起支持 DXGI）；`scap-*`（MIT，Cap 的 SCK/D3D11 封装）；Cap 其余 AGPL；EasySpecy / gleem-capture / PixelSnap / capshot 等 Rust+Tauri 录屏器证明路线成熟。
- Windows 常规管线：WGC → `ID3D11VideoProcessor`（BGRA→NV12）→ MF Sink Writer（`MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS`）→ 分片 MP4；有界队列（Cap 240 帧，5s 内丢帧 >5% 告警）；偶数宽高、单边 ≤4096；硬编失败回退软编并记忆。
- whisper.cpp（MIT）：`initial_prompt` ≈224 token 偏置解码器，默认只作用于首个 30s 窗口；`--carry-initial-prompt` 每窗口前置；已知坑：句首与词表重复时小模型会**吞掉句首**（boostN.ai 2026-06）。
- ffmpeg：含 libx264 的构建是 GPL；闭源产品分发需用 LGPL 构建（无 x264）或只用硬件编码器 + 自研/MP4 封装，或以独立进程调用并履行 GPL 义务——需法务确认。

---

## 3. 换道分析

### 3.1 两个类比的精确结构

**新能源汽车**（在位者 = 百年内燃机/变速箱积累）：换道 = 换动力范式（油→电），**让对方的累积贬值**；竞争维度换成电池、电驱、智能座舱、软件、供应链——大家起点接近；再叠加本土市场与规模。本质：**不在对方的累积曲线上追赶，而是让对方的累积失效**。诚实的另一面：换道降低的是*技术*差距，没降低*执行力与分发*的要求（电池供应链、制造、渠道都是硬仗）。

**韬(τ)定律**（已核实：华为何庭波 2026-05-25 ISCAS 提出，"以时间(τ)缩微替代几何缩微"，器件/电路/芯片/系统多层级围绕 τ 协同优化）：换道 = **换优化变量**（尺寸→时间常数），并用**同一个变量贯穿全栈**，而非各层各自为战。诚实的另一面：业界对其"新范式"成色有争议——先进封装与系统级优化别人也在做，它是在制程受限下的"叠加增量"而非替代。**对产品的启示：换道不是魔法，是重新选择竞争维度；假设必须被实验证伪或证实。**

### 3.2 在位者的"制程"（不要硬拼）

- 像素级打磨引擎：缩放缓动、光标平滑、运动模糊、4K60 硬编、背景/圆角/阴影——Screen Studio 4 年多打磨、v4.0 换了渲染引擎；Oil Studio 0.3.74；Recordly/Cap 都有。做"够用"（80 分）用平台原生 API 即可，做"更好"几乎不可能且无意义。
- 平台边缘案例：HDR、多显示器、独占全屏、5K 黑边、DPI——OBS 十年积累。
- 剪辑器成熟度：Camtasia、剪映。
→ 这些做到"够用"，不投入"超越"。

### 3.3 候选新变量评估

| 候选 | 在位者是否已占 | 用户价值 | 双机可行性 | 全栈协同潜力 | 结论 |
| --- | --- | --- | --- | --- | --- |
| A. Agent 驱动剪辑 / MCP | **已占**（Screen Studio 4.2.1、Cursorful、Oil） | 高 | 高 | 高 | 必须 baseline，不是卖点 |
| B. 视频即代码 / 开放工程格式 | Cursorful 已让 Agent 写 shader；Oil 封闭 | 中 | 高 | 高 | baseline：格式开放、文本友好 |
| **C. 语义层**（UIA/AX 命中→控件身份/边界/类型/密码标记） | **未见任何产品做**（在位者 = 像素 + 输入事件 + OCR；Oil 靠 LLM 看帧判断缩放） | 高 | 中高（Win UIA 强；macOS 需权限；Chromium 懒树；canvas 无树→OCR 兜底） | **极高**（四层都用） | **核心换道** |
| D. 屏幕即词表（时间索引的 UI/OCR 词表偏置 ASR） | 无人自动化（Oil 只把 OCR 当 Agent 校对证据） | 高（中英混说痛点） | 高（依赖 C） | 高 | 差异化功能 |
| E. 一次录制多输出（视频 + 步骤文档 SOP + 分步 GIF） | Tango/Scribe 仅浏览器；桌面端空白 | 中高 | 高（依赖 C 的步骤） | 高 | 第二阶段卖点 |
| F. 语义脱敏（`IsPassword`/字段名 → 自动建议遮罩 + 元素跟踪） | Recordly Redact 用 CV 且仅 macOS；Oil 固定矩形无跟踪 | 中高 | 高（依赖 C） | 中 | 差异化功能 |
| G. 分镜/Take 模式（先大纲后录制，按步骤重拍） | Oil 有提词器与 Agent playbook；人工分镜空白 | 中（改变习惯） | 中 | 中 | 后期 Pro 模式 |
| H. 中国本地化（中英混说、剪映草稿导出、竖版） | Oil 中英双语；剪映互通空白 | 中 | 中 | 低 | 辅助卖点，剪卓草稿格式稳定性待核实 |

### 3.4 选定：语义化录制（Semantic Recording）

**统一变量 = 语义事件时间线**（什么控件在何时被操作、它的边界与类型）。这就是 τ 的角色：
- **采集层**产出它：点击瞬间点查询 UIA/AX，取 Name/ControlType/BoundingRectangle/IsPassword/进程，只在点击/停留时刻查询（**不**在桌面根挂常驻监听，规避 Chromium 激活副作用）；OCR 作为无树应用的兜底。
- **剪辑层**按它编辑：步骤轨（"点击「导出」"）取代时间码；缩放对准控件边界框而非光标圆圈；弹出菜单/对话框自动扩大取景；页面/标签切换**确定性**不缩放；同一控件重复点击 = 重拍候选。
- **导出层**从它多形态渲染：MP4、SRT、分步 GIF、Markdown SOP。
- **Agent 层**用它推理：提案基于结构化事件而非视觉猜测——更便宜、更确定、可校验。

**EV 的角色**：引擎（采集/编码/渲染）全部用平台原生成熟能力（WGC/SCK + MF/VideoToolbox + whisper.cpp），不在引擎上追赶任何人。

### 3.5 用户可见差异（为什么有人会换）

1. 缩放对准控件，弹出菜单/对话框自动取景，页面切换不乱缩——不靠 LLM 看帧，确定性。
2. 自动步骤轨：每一步带控件名 → 章节免费、SOP 文档免费、重拍识别免费。
3. 字幕专有名词错误率下降（屏幕上出现的词就是词表）。
4. 脱敏建议：密码框（UIA `IsPassword`）、邮箱/手机字段——元素边界跟踪比 OCR 行文本稳。
5. 摄像头自动避让：缩放目标区域 vs 摄像头位置冲突时自动停靠另一侧。
6. Agent 提案基于结构化事件：便宜、可校验、可撤销。

### 3.6 反证、风险、窗口期

- **覆盖率风险**：Chromium/Electron/Qt/Java/canvas 覆盖不一；Chrome UIA 激活副作用；游戏/视频编辑器无树。缓解：点击时查询 + OCR 兜底 + "尽力而为"语义。
- **权限阻力**：macOS 第二道"辅助功能"权限提示；Windows 无需权限。
- **价值假设**：用户是否愿为"缩放对准控件"换工具？Phase 0 E3 盲评 + 自用 dogfood 验证。
- **在位者跟进**：Screen Studio 已有屏幕文字搜索，离 UIA 一步之遥；但他们 macOS-only 且当前走 LLM 视觉路线。窗口期估计 6–12 个月（未验证）。
- **隐私**：UI 文本可能含敏感信息 → 全本地、可关闭、密码元素**永不取值**（只记"此处有密码框"）。

---

## 4. 产品定义

**核心对象**：`Semantic Recording` = 媒体轨（屏幕 / 摄像头 / 麦克风 / 系统声，各自独立文件）+ 输入轨（光标 60–120 Hz + 点击 + 滚轮）+ **UI 轨**（点击时刻的控件语义）+ OCR 轨（可选）+ 转写轨 + 剪辑轨（缩放 / 剪切 / 步骤 / 字幕 / 遮罩 / 标注）。全部时间对齐到同一个录制时钟；所有效果是非破坏叠加，可随时重渲染。

**功能分层**：
- **Baseline（没有就进不了场）**：屏/窗/区域录制、摄像头独立轨、麦克风 + 系统声、光标不烧录、点击自动缩放、后期增删改缩放、字幕生成与校对（词级）、MP4/GIF/SRT 导出、光标平滑/点击特效/背景圆角阴影、撤销重做、崩溃可播。
- **Differentiator（语义层衍生）**：语义缩放、步骤轨/章节、屏幕词表字幕、语义脱敏建议、摄像头自动避让、Agent CLI + MCP（两级 apply）。
- **Later**：多输出（SOP/分步 GIF/剪映草稿）、分镜/Take 模式、分享链接、Linux。

**不做**：直播/推流、多场景切换、游戏独占全屏捕获、HDR、云剪辑。

**Agent 面**：CLI（`spiderfish` 二进制）+ MCP server；照搬 Oil 的两级 apply / 指纹并发 / 证据工具；但工程格式**开放可读**（Cursorful 方向），不学 Oil 的封闭包。

---

## 5. 技术架构

```
spiderfish/
  crates/
    sf-core        # 工程模型、时间线代数（源时间↔输出时间映射）、缩放规划器、字幕对齐、步骤推导 —— 纯 Rust，无平台依赖，单测重镇
    sf-capture     # trait CaptureSource；windows: WGC + D3D11 VideoProcessor + MF Sink Writer；macos: SCK + AVFoundation
    sf-input       # 光标/点击/滚轮钩子 → 输入轨（Windows WH_MOUSE_LL；macOS NSEvent 全局监听）
    sf-semantics   # UIA / AX 点查询 + OCR 兜底 → UI 轨；查询预算与节流；密码元素不取值
    sf-speech      # whisper-rs + 时间索引词表 initial_prompt + 词级时间戳
    sf-render      # wgpu 渲染器：缩放/光标/摄像头/背景/字幕烧录；预览与导出共用同一场景图
    sf-export      # 硬编 + 封装（MF / VideoToolbox）；MP4 / GIF / SRT / Markdown
    sf-agent       # CLI + MCP；提案 / 校验 / 撤销
  apps/desktop     # Tauri v2 + React 前端（时间线编辑器）；Phase 0 E5 后决定是否改 GPUI
```

**关键工程决策（来自三者共识）**
- 光标不烧录（WGC `IsCursorCaptureEnabled=false)`，SCK `showsCursor=false`），坐标归一化到 0–1 + 录制时间。
- 摄像头/麦克风/系统声各存独立文件；导出时才混流。
- 分片 MP4 + 轨道 sidecar 定期刷盘（崩溃可播、可恢复）。
- 帧管线：采集与编码分离线程 + 有界队列；丢帧率告警；硬编失败回退软编并记忆。
- 预览 = 导出：同一场景图，预览走 GPU 实时，导出走逐帧→硬编（Recordly 的 `breeze-stream` 思路）。
- 手动缩放热键 = 输入轨里一条 `manual-zoom` 事件（Recordly 做法）。
- Windows 780M：避开 AMF 预分析/静态场景检测，优先 MF 硬件 MFT。

**双机分工**：`sf-core` 纯 Rust 双机同测（golden-file 测试工程 JSON）；平台层薄、藏在 trait 后；macOS 层只能在 Mac 上开发验证，Windows 层在本机。

---

## 6. 开发路线

### Phase 0：两周证伪实验（先于一切产品代码）

| # | 实验 | 做法 | 通过线 | 不过怎么办 |
| --- | --- | --- | --- | --- |
| E1 | Windows UIA 命中率（本机，~3 天） | Rust 小程序：`WH_MOUSE_LL` 钩子 + 点击瞬间 `ElementFromPointBuildCache`，向上取 1–2 层有意义祖先。矩阵：Explorer / 设置 / 记事本 / Office / Chrome 网页 / Edge / VS Code / 微信 / 一个 WPF 应用，各 20 次 | Win32/WinUI/WPF/Electron/Chrome 五类 **有名控件率 ≥80%**；查询 p95 <20ms；Chrome/Electron 激活后 5 分钟内存增量 <300MB、无持续 CPU | 降级为"OCR 主 + UIA 辅" |
| E2 | macOS AX 命中率（Mac，~2 天） | `AXUIElementCopyElementAtPosition` 系统级 + `AXManualAccessibility`；同矩阵 | 同 E1 | 同上 |
| E3 | 缩放质量 A/B（~3 天） | 同一段 3 分钟录屏：A = Recordly 式点击启发式（光标点 + 固定倍率），B = 语义（控件边界框 + 自适应倍率 + 页面切换不缩放），各 3 段盲评 | B 胜率 ≥2/3 | 语义缩放降为可选模式 |
| E4 | 屏幕词表 ASR（~2 天） | 3 分钟中英混说（15 个专有名词），whisper.cpp small / large-v3-turbo 有无"时间索引词表"对比 | 专有名词错误下降 ≥30%，无吞句首回归 | 字幕只做常规校对 |
| E5 | 预览渲染路径（~2 天） | Tauri WebView2 + WebGL：1080p60 + 实时缩放 + 光标 + 摄像头 + 背景，测帧率与占用；对比 wgpu 原生窗口 | 预览 ≥50fps、CPU <30% | UI 栈改 GPUI 或原生渲染窗口 |

**总开关**：若 E1 与 E2 都 <50%，语义层只能是"锦上添花"，产品退化为"开放格式 + Agent"——差异化不足以支撑新产品，**此时应重新考虑是否做**（或者去给 Recordly/Cap 贡献）。

### Phase 1：MVP（8–10 周，单平台首发）
录制（屏/窗/区域 + 摄像头独立轨 + 麦克风 + 系统声 + 输入轨 + UI 轨尽力而为）→ 自动缩放（语义优先，启发式兜底）→ 编辑器（缩放增删改、剪切、字幕增删校对、裁切、摄像头位置/形状）→ 导出 MP4/SRT/GIF → 撤销重做、崩溃恢复。首发平台待你决策（§7）。

### Phase 2：语义功能 + Agent（6–8 周）
步骤轨/章节、屏幕词表字幕、脱敏建议、摄像头自动避让、Agent CLI + MCP（两级 apply、指纹并发、证据工具）、开放工程格式文档化。

### Phase 3：扩展（按需）
多输出（Markdown SOP / 分步 GIF / 剪映草稿）、分镜/Take 模式、第二平台打磨、分享链接。

---

## 7. 待你决策

1. **开源还是商业？** 决定许可策略：闭源 → 不能碰 OBS/Recordly/Cap 代码，ffmpeg 需 LGPL 构建或独立进程；开源 → 可直接借 Cap 的 AGPL 代码（但整个产品也得 AGPL）。
2. **首发平台**：Windows（市场空位 + UIA 最强 + 本机在手）还是 macOS（主力机可日常 dogfood + SCK 最简单）？我的建议：Phase 0 两台都跑，按 E1/E2 结果定；平手则 Windows 先。
3. **目标用户**：开发者/技术教程（E、D、Agent 优先）还是泛创作者（视觉打磨、竖版优先）？决定 Phase 2/3 排序。
4. **UI 栈**：Tauri（你有 huanyu-editor 经验；Recordly/Cap 老路）vs GPUI（Cap 新路）——建议 E5 后定。
5. **仓库落点**：home repo 是薄壳、不收业务文档；建议新建 `${REPOS_ROOT}/spiderfish`，本文随迁为 `docs/research/`。

---

## 8. 未核实项与风险披露

- 未运行任何代码；三个项目的行为均为读码推断，未经执行验证。
- OBS：`obs-websocket`、`obs-browser`、`libdshowcapture` 子模块未检出；Windows 最低版本是从代码门控推断。
- Recordly：macOS 编码器为推断（委托给 `AVOutputSettingsAssistant`）；光标 monitor 底层 API 未读；Linux 系统声未验证。
- Oil Studio：CLI 二进制不在仓库内，所有命令行为仅为文档描述；`.oilstudio` 内部布局未知。
- 竞品"未做语义层"基于各官网/文档（2026-12-21），不排除内部在做。
- Chrome UIA 副作用数据来自公开 issue，未在本机复现。
- AMF 780M bugcheck 来自公开 issue（特定预分析配置），我们计划规避该配置。
- 剪映草稿导出格式稳定性未核实。
- 时间估算（8–10 周等）为"一人 + Agent"经验值，未做 WBS 分解。
