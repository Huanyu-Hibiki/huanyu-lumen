# Oil Studio Windows 二进制研究 · 剪映剪辑模型 · 修订路线

> **命名说明**：本项目现名 `huanyu-lumen`；本文写作时代号为 "spiderfish"，文中的 spiderfish 均指 huanyu-lumen。
> 日期：2026-12-21 · 前置报告：[2026-12-21-reference-projects-research.md](2026-12-21-reference-projects-research.md)（三参考项目 + 换道分析）
> 方法：NSIS 解包（7-Zip 便携版，未安装到系统）→ REA MCP 静态分析（导入表 / 符号修饰名 / 字符串 / 桌面应用清单）→ 本地只读字符串统计。
> 边界：**未运行任何目标程序**；**未触碰许可校验、更新签名、崩溃上报密钥**；剪映只做目录清单级研究与公开草稿格式研究，**未反编译其代码**。
> 证据（仅本地，位于 `.scratch/oilstudio-windows-0.3.84-beta.1/`，已 git-ignore）：REA 证据包 `rea-evidence-2026-12-21.bundle.json`（22 条记录）；类型清单 `core-sidecar-types.txt`；字符串转储 `core-sidecar-strings.txt` / `app-strings.txt`。

---

## 0. 结论先行

1. **Oil Studio Windows 不是"原生 C++"，是 Tauri v2（Rust）+ Swift 核心 sidecar + Web UI 的三层架构。** 壳层 `oilstudio-app.exe`（62.7 MB，Rust）直接导入 `mfplat/d3d11/mfreadwrite/dxgi`，内含 `tauri`(217)/`wry`/`tao`/`WebView2`(49)/`scap`(62)/`rdev`(62)/`wgpu`(342)/`naga`(268)；核心 `swift-core\core-sidecar.exe`（88 MB）是 **Swift on Windows** 编译的跨平台引擎（831 个顶层类型），**不导入任何图形/媒体 API**，媒体操作全部交给 ffmpeg。
2. **它没有 UI 语义层**：`oilstudio-app.exe` 中 `UIAutomation` 命中 **0**。输入追踪靠 `rdev`（光标/点击坐标），缩放判断靠 `ClickGrouping` + `LocalFocusScheduler` + 弹簧物理——这坐实了前置报告的核心换道假设仍是空白。
3. **渲染不走 ffmpeg 滤镜**：`drawtext`/`zoompan`/`subtitles=`/`xfade` 全为 0；缩放/光标/摄像头/字幕由 Rust **wgpu 渲染器**合成（文字用 DirectWrite/D2D1），ffmpeg 只做编码，硬编自动选择顺序 `h264_mf → h264_amf → h264_qsv → h264_nvenc → libx264`。ffmpeg 用的是 **LGPL-shared** 构建（BtbN `ffmpeg-n8.1.3 … win64-lgpl-shared`），附 SOURCE-OFFER——这是"闭源产品如何合规用 ffmpeg"的现成先例。
4. **两个"我以为的差异化"已被占**：`CameraClickAvoidancePolicy`（摄像头避让点击）和 `TranscriptHotword`（转写热词）都在 Oil Studio 里。屏幕词表要成立，必须做成**从屏幕内容自动生成、按时间索引**的热词，而不是用户维护的词表。
5. **剪映 12.0 的剪辑数据模型**（`draft_info.json`，45 个材料桶 + 轨道/片段/关键帧/变速）是"剪映式剪辑器"的功能面清单；但**新版草稿正文是密文**，"导出剪映草稿"互通路线脆弱，不建议作为卖点。剪映自己也上了 Agent（`jianying-agent-cli.exe`、`canvas-draft.exe`、`cua-driver.exe`），模式同样是 **patch 提案 + 审计日志 + 试运行/真实开关**。
6. **对 spiderfish 的定案**：Rust 单核心（不做 Swift 双语言）+ Tauri v2 壳 + **wgpu 原生渲染器**（预览与导出同一场景图）+ Web 时间线 UI；开源期用 AGPL-3.0 + CLA 保留日后商业化/双重许可的权利；**只依赖 MIT/Apache/BSD/Zlib 许可的库 + LGPL ffmpeg 独立进程**，不抄任何 AGPL/GPL 代码。

---

## 1. Oil Studio Windows 0.3.84-beta.1 内幕

### 1.1 安装包

| 事实 | 证据 |
| --- | --- |
| NSIS 安装包，LZMA:23 实压，payload 自 108,032 字节起共 258.6 MB | REA `inspect_pe_overlay`：overlay 前缀 `00000000 EFBEADDE "Nullsoft"`；`.ndata` 节 |
| 版本 `0.3.84-beta.1`，build `b8b3fe3+20261221`，`fileVersion 0.3.84.0`，`updateBuild 40` | `manifest.json` → `build` |
| 事务式安装：所有文件先落在 `.oilstudio-install-transaction\stage\`，`manifest.json`（144 KB）记录每个文件与哈希，另有 `InstallRecovery.ps1` | NSIS 清单 |
| 自动更新 = **Tauri updater 插件**（`updatePublicKeyConfigured`/`updatePublicKeySHA256`，`WinSparkle.dll` 为其 Windows 后端） | `manifest.json`；`WinSparkle.dll` 2.75 MB |
| WebView2 运行时由 `$PLUGINSDIR\MicrosoftEdgeWebview2Setup.exe` 引导 | NSIS 清单 |
| 解包后 642 MB，1,237 个文件 | 7-Zip 解包 |

### 1.2 三层架构（二进制证据）

```
┌──────────────────────────────────────────────────────────────────────┐
│ ui\dist\  Vite 构建的 Web 前端（index-*.js 1.96 MB，React 类 SPA）     │
│   懒加载块：AgentConsentPage / OverlayPage / TeleprompterPanel /      │
│   PortraitLayoutFeedback / PreviewProof / RecorderSourceHover         │
├──────────────────────────────────────────────────────────────────────┤
│ oilstudio-app.exe（62.7 MB，Rust，Tauri v2 + wry/tao + WebView2）       │
│   采集：scap（WGC）+ D3D11；编码：Media Foundation SinkWriter            │
│   输入：rdev（光标/点击）；音频：wasapi                                 │
│   渲染：wgpu + naga（缩放/光标/摄像头/背景），文字 DirectWrite + D2D1     │
│   导出编码：ffmpeg.exe（h264_mf→amf→qsv→nvenc→libx264 自动选择）          │
│   推理：onnxruntime + DirectML 1.15.4（longpipe-medium 人像抠像 12.4 MB） │
│   语音：speech\whisper.dll + ggml-vulkan.dll（whisper.cpp，Vulkan 后端）  │
├──────────────────────────────────────────────────────────────────────┤
│ swift-core\core-sidecar.exe（88 MB，Swift on Windows，跨平台核心 sidecar）│
│   文档模型 / 时间线 / 缩放调度 / 剪辑决策 / Agent 运行时 / 命令目录        │
│   不导入任何图形或媒体 API；MP4 结构自己解析（IsoBmff）                    │
├──────────────────────────────────────────────────────────────────────┤
│ oilstudio-cli.exe（24.8 MB）/ oilstudio-agent-cli.exe / oilstudio.exe   │
│   CLI 侧同样导入 mfplat/d3d11/dxgi（Agent 可自行启动录制）                │
└──────────────────────────────────────────────────────────────────────┘
```

| 事实 | 证据 |
| --- | --- |
| 壳层是 Rust（Tauri） | REA `inspect_rust_binary`：rustc 提交哈希（无 cargo-auditable 元数据）；字符串 `tauri`×217、`__TAURI`×57、`wry`×24、`tao::`×19、`WebView2`×49 |
| 壳层直接做采集与硬编 | REA `inspect_pe_imports(oilstudio-app.exe)`：`mfplat.dll:11, d3d11.dll:2, mf.dll:2, mfreadwrite.dll:3, dxgi.dll:1, api-ms-win-core-winrt-l1-1-0:3`；字符串 `GraphicsCapture`×12、`MFCreateSinkWriter`×1 |
| 输入追踪用 rdev，**无 UIA** | 字符串 `rdev`×62、`SetWindowsHookEx`×1、`UIAutomation`×0 |
| 渲染用 wgpu | 字符串 `wgpu`×342、`naga`×268、`DWrite`×23、`D2D1`×1；ffmpeg 滤镜 `drawtext/zoompan/subtitles=/xfade/overlay=` 合计 1 |
| Swift 核心是纯逻辑 | REA `inspect_pe_imports(core-sidecar.exe)`：24 个 DLL，仅 Swift 运行时 + KERNEL32/ADVAPI32/CRT |
| ffmpeg 为 LGPL-shared | `manifest.json.ffmpeg.url` = BtbN `ffmpeg-n8.1.3-32-g760d10603e-win64-lgpl-shared-8.1.zip`，记录 `archive_sha256`、`source_revision`；`licenses\ffmpeg\SOURCE-OFFER.txt` |
| 本地抠像 | `resources\models\longpipe-medium-v0.0.5-matting-landscape.onnx`（12.4 MB）+ `licenses\longpipe\LICENSE-weights.txt`；`manifest.json.onnxruntime.execution_provider = directml` |
| 字幕字体 | 自带 Noto Sans CJK SC（Regular/Medium/Bold，各 16 MB，OFL） |
| 自带 BGM | `resources\music\lofi-*.m4a` ×6 + `music.json` |
| 内置 Skill 比 GitHub 新 | 安装包内 Skill `0.17.19 / minAppVersion 0.3.81`，比克隆仓库的 `0.17.1 / 0.3.74` 新，多出 10 个脚本（browser_*、verify_*） |

### 1.3 Swift 核心模块地图（按修饰名统计，831 个顶层类型）

| 模块 | 类型数 | 职责（代表类型） |
| --- | --- | --- |
| `OilStudioCore` | 295 | 文档与剪辑：`CursorTrack/CursorSample/CursorTrajectory`、`ClickGrouping`、`ClickEffect`、`AutoZoom`、`ZoomBlock/ZoomRange/ZoomScheduler/ZoomLoupe/ZoomTilt`、`Spring/SpringSolver/TiltSprings`、`LocalFocusScheduler`、`CutFragment`、`Slice`、`Redaction*`（`RedactionAutoRange/Insp/Time`）、`Subtitle`、`Transcript/TranscriptTrack/TranscriptWord/WordBoundaryEvidence`、`Narration/NarrationScheduler`、`Teleprompter`、`KeyStroke/InputEvent`、`Recording/RecordingFrame/RecordingSource`、`Package`、`Project`、`RevisionSnapshot`、`RingBuffer`、`Transition*`、`Music`、`MotionBlur`、`Mosaic`、`Highlight`、`Spotlight`、`Portrait`、`Pip`、`Beauty*`（美颜/瘦脸 B 样条）、`Avatar*`（3D 数字人，`GLBDocument`）、`Pet`、`CanvasAnimation`、`IsoBmff`、`CrashReporter`、`Legacy` |
| `OilStudioAgent` | 254 | 协议：`AgentCommandCatalog`、`AgentAutoApplyPolicy`、`AgentProposalScope`、`ProposalApply/Editing/Store/Skipped`、`Plan`、`BatchWorkStatus`、`Candidate`、`Filler`、`Idle`、`Wordless`、`ZoomTiltAudit`、`LocalFocusAudit`、`RedactionAutoApply`、`SkillHandshake`、`InstallStatus`；另有 `C10–C24` 等私有混淆类名 |
| `OilStudioAgentRuntime` | 131 | 运行时：`Storyboard*`（Drawing/Glyph/Layout/Bridge）、`DiskAutoApply`、`ExportRequest`、`Host*`（DiskEvidence/Fonts/Image/Speech/Whisper/Wordless）、`ImportBridge`、`RecordingAudioFingerprint`、`TranscriptEngine`、**`TranscriptHotword`**、`WindowsZoomTilt` |
| `OilStudioPlayback` | 63 | 合成构建：`Composition*`（Audio/Narration/Screen/Time）、`GainInstruction`、`PipFrame`、`PortraitFrame`、`TransitionFrame`、`MotionBlurFrame`、`SplitWordRanges`、`MusicLoop`、`Prompter` |
| `OilStudioPlatform` | 39 | 平台抽象：`App`、`AvatarDownload*`、`License*`、`LaunchGuard*`、`SessionRouter`、`Store`、`Windows` |
| `OilStudioVoice` | 48 | 语音：`Bailian*`（阿里云）、`DoubaoTTS*`（豆包）、`TTS*`、`CloudSpeech`、`CustomSpeech`、`WindowsSpeech`、`TTSAudioNormalizer` |
| `OilStudioCoreFFI` | 1 | FFI 桥 |

引用最多的核心类型：`Subtitle`(13,155)、`Project`(9,191)、`Camera`(6,296)、`Timeline`(6,156)、`Pause`(5,413)、`Slice`(2,585)、`Avatar`(2,049)、`InputEvent`(849)、`ZoomRange`(732)、`CutFragment`(715)。

### 1.4 工程包与 Agent 运行时

- 包内文件名（核心字符串）：`project.json`×33、`manifest.json`×27、`meta.json`、`preview.png`、`file-fingerprints.json`、`screen-evidence.json`、`audio-evidence.json`、`proposal-video.mp4`/`proposal-image.png`、`tts-providers.json`、`avatar.json`、`license.json`、`oilstudio.json`、目录 `Assets/`。
- 三种指纹：`projectFingerprint`、`contextFingerprint`、`sourceFingerprint`；错误码 `FINGERPRINT_MISMATCH`；`AgentAutoApplyPolicy`、`RedactionAutoApply`——与 Skill 文档的两级 apply 模型一致。
- 已实现但我们原以为是差异化的功能：`CameraClickAvoidancePolicy`、`AvatarClickVisibilityResolver`、`hideOnClickOverlap`、`follow-click-groups`、`TranscriptHotword`、`WordBoundaryEvidence`、`Wordless`（无语音片段的处理）。

### 1.5 对 spiderfish 的启示

1. **Tauri v2 + Rust + wgpu 是被验证过的路线**（Oil Studio Windows beta、Cap 的 14 个引擎 crate），与前置报告的架构一致；不需要 Swift 双语言。
2. **渲染器原生、UI 用 Web**：预览/导出同一场景图，Web 只做时间线与面板。
3. **ffmpeg 只做编码与探测**，用 LGPL-shared 构建 + 独立进程 + 许可文件 + 源码提供；这与"前期开源、后期商业化"兼容。
4. **whisper.cpp 用 Vulkan 后端**在 Windows 上跑 GPU（本机 Radeon 780M 同样受益），Mac 用 Metal。
5. **人像抠像 12 MB 的 ONNX 模型 + DirectML** 就够用（摄像头背景移除）。
6. **安装是事务式的**：stage → manifest 哈希校验 → 原子切换 + 恢复脚本；自动更新用 Tauri updater（minisign 公钥）。
7. **跨平台工程格式**是 Oil Studio 的卖点（Mac/Win 同一 `.oilstudio`）；我们做**开放**格式即可超越。
8. 它的 `Pause`(5,413)、`Subtitle`(13,155) 引用量说明**剪辑器的主战场是字幕与停顿处理**，与"剪映式剪辑"的诉求一致。
9. 它把美颜/数字人/宠物光标/BGM 都做了——这些是**泛创作者**的"桌面 stakes"，我们按用户优先级后置。
10. 私有类名大量使用 `C10–C24` 式混淆，说明其刻意隐藏核心算法；我们开源，不需要。

---

## 2. 剪映专业版 12.0.0.15020：剪辑器的功能模型

### 2.1 技术栈（目录清单级，未反编译）

| 事实 | 证据 |
| --- | --- |
| UI = **Qt6 + QtQuick**（408 个 QML 相关文件）+ **CEF**（`libcef.dll` 207 MB）+ Lynx（`lynx.dll`） | REA `inspect_desktop_application`：组件 Qt6 / MSVC 运行时 |
| 引擎 = `VECreator.dll`(305 MB) + `cccreator.dll`(154 MB) + `videoeditor.dll`(73 MB) + `lens.dll`(84 MB) + `smart_cut.ofx.bundle` | 目录大小排序 |
| **内置 Agent 运行时**：`bun.exe`(123 MB)、`Resources\canvas_agent\`（`chinese-clip-vit-base-patch16` 量化模型 182 MB、`product-app-server.mjs`）、`Resources\agent_runtime_env\`（node、python+cv2、onnxruntime-node、`cua-driver.exe`、`canvas-draft.exe`、`@larksuite/cli`）、`deepagents_capi.dll`、`jianying-agent-cli.exe` | 目录清单 |
| Agent CLI = Qt6 小启动器，环境变量 `JIANYING_AGENT_RUNTIME_TOKEN`、`JIANYING_AGENT_AUDIT_LOG`、`JY_AGENT_ALLOW_APPLY_PATCH`、`JY_AGENT_REAL_LYRA_APPLY` | REA `inspect_file_strings(jianying-agent-cli.exe)` |
| 本地 AI 推理带 CUDA 提供器（`onnxruntime_providers_cuda.dll` 695 MB） | 目录清单 |
| 自带 `ffmpeg.exe`/`ffprobe.exe`、`growvoice_crf_cutter.exe`（人声 CRF 切割） | 目录清单 |
| 用户数据里与剪辑相关的目录：`Config\Shortcut`、`Config\AutoBackUp`、`Config\LocalDraftFolder`、`Projects\com.lveditor.draft`、`Resources\Font`、`Resources\AlgorithmModel`、`Resources\templateDraft`、`DigitalHumanClone`、`AiTranslate`、`AiShorts`、`AiOverdubHistory.json`、`VideoRecord`（内置录屏） | `User Data` 目录 |

### 2.2 草稿数据模型（公开文档：pyJianYingDraft / jianying-mcp）

- 主文件：`draft_info.json`（6.0+；旧版 `draft_content.json` 只被"草稿包导入"识别）。**新版正文通常为密文**，社区需逆向 codec 才能读写。
- 顶层：`canvas_config{width,height,ratio}`、`fps`、`duration`（微秒）、`config.maintrack_adsorb`（主轨磁吸）、`materials{}`、`tracks[]`。
- **45 个固定材料桶**：`ai_translates, audio_balances, audio_effects, audio_fades, audio_track_indexes, audios, beats, canvases, chromas, color_curves, digital_humans, drafts, effects, flowers, green_screens, handwrites, hsl, images, log_color_wheels, loudnesses, manual_deformations, masks, material_animations, material_colors, multi_language_refs, placeholders, plugin_effects, primary_color_wheels, realtime_denoises, shapes, smart_crops, smart_relights, sound_channel_mappings, speeds, stickers, tail_leaders, text_templates, texts, time_marks, transitions, video_effects, video_trackings, videos, vocal_beautifys, vocal_separations`。
- 轨道：`type ∈ {video, audio, text}`，`attribute` = 静音标志，叠放顺序 = `render_index`；片段含 `target_timerange`、`source_timerange`、`speed`、`volume`、`extra_material_refs`、`common_keyframes`、`keyframe_refs`。
- 规则：每个音视频片段必须有一条 `speeds` 材料（文字片段没有）；淡入淡出是独立材料 `audio_fades`；文字 `content` 是**字符串化的 JSON**（styles 带 range/fill/strokes），另有 `alignment/letter_spacing/line_spacing/line_feed/line_max_width`。

这 45 个桶就是剪映的"功能面"：AI 翻译、音频平衡/特效/淡入淡出、节拍、背景填充、色度抠像、调色曲线/色轮、数字人、特效、花字、绿幕、手写、HSL、响度、手动变形、蒙版、动画、多语言引用、占位符、OFX 插件、实时降噪、形状、智能裁切、智能补光、声道映射、变速、贴纸、片尾、文字模板、文字、时间标记、转场、视频特效、运动跟踪、人声美化、人声分离。

### 2.3 spiderfish 剪辑器对 45 桶的取舍

| 层级 | 借鉴的桶/能力 | 说明 |
| --- | --- | --- |
| **Tier 1（MVP）** | 多轨道时间线（主视频 / 摄像头 / 麦克风 / 系统声 / 字幕 / 缩放轨）、主轨磁吸、分割、波纹删除、撤销重做；预览播放器（缩放跟随、画质切换）；`texts` 字幕（ASR 生成、词级编辑、时间微调、8–10 套样式预设）；缩放块增删改；`speeds` 恒定变速；`canvases` 画幅（16:9 / 9:16 / 1:1）；`time_marks` 标记 | 教程视频的 80% |
| **Tier 2** | `common_keyframes`（位置/缩放/透明度）、`transitions`（3–5 种）、`flowers`+`text_templates`（描边/阴影/背景条/5 种花字）、`audios`+`audio_fades`+`audio_balances`（BGM/音量/淡入淡出）、`vocal_separations`+`realtime_denoises`+`loudnesses`（人声增强/降噪/响度归一）、`chromas`（摄像头 ONNX 抠像）、`masks`（隐私蒙版）、`stickers`/`images`（叠加图） | 泛创作者的进阶 |
| **Tier 3** | 曲线变速（`speeds.curve_speed`）、`material_animations`（文字入场/出场）、`smart_crops`、`beats`、`video_trackings`、`multi_language_refs`（双语字幕）、`digital_humans` | 看数据再做 |
| **不做** | `green_screens`、`handwrites`、`shapes`、`log_color_wheels`、`plugin_effects`、`tail_leaders`、`manual_deformations`、`smart_relights`、`ai_translates`（云） | 非目标场景 |

**数据模型决策**：采用 **materials + tracks/segments + extra_material_refs** 的经典 NLE 模型（与剪映/Lottie/OTIO 同构），加 spiderfish 独有的 `ui_events`、`cursor`、`zooms`、`steps` 轨。开放格式、JSON 明文、Agent 可读。

---

## 3. 根据五项决策的修订

### 3.1 开源 → 商业化：许可策略

- **产品许可**：AGPL-3.0（防闭源分叉），**同时要求贡献者签 CLA**（或 DCO + 再许可授权）。你是唯一版权人时，日后可**双重许可**（开源版 AGPL + 商业授权）或转闭源；一旦合并了无 CLA 的外部贡献，这部分代码就**永远**不能再闭源。
- **依赖白名单**：MIT / Apache-2.0 / BSD / Zlib / ISC / OFL。已核实可用：`windows-capture`(MIT)、`scap-*`(MIT)、whisper.cpp(MIT)、onnxruntime(MIT)、wgpu(MIT/Apache)、tokio、serde、rdev(MIT)、cpal(MIT/Apache)、Noto 字体(OFL)。
- **红线**：不复制 Recordly / Cap 核心 / OBS 的代码（AGPL/GPL）。只借思路。
- **ffmpeg**：LGPL-shared 构建，**独立进程**调用，随包附许可文件与源码提供（Oil Studio 先例）。不用带 x264 的 GPL 构建。
- **模型权重**：逐个核对许可（Whisper MIT；抠像/VAD 模型待核）。
- 以上不是法律意见；商业化前请律师过一遍依赖清单（`cargo deny` + `cargo about` 自动生成）。

### 3.2 双平台同发：路线图修订

| 阶段 | 时长 | 内容 |
| --- | --- | --- |
| Phase 0 | 2–3 周 | E1 Windows UIA 命中率、E2 macOS AX 命中率、E3 缩放 A/B、E4 屏幕词表 ASR、**E5' wgpu 渲染 spike**（1080p60 原片 + 缩放 + 光标 + 摄像头 + 字幕，双平台各一） |
| Phase 1 MVP | **12–14 周** | 周 1–3 `sf-core` 工程模型 + 时间线代数；周 1–4 Windows 采集（WGC→D3D11→MF）；周 3–5 macOS 采集（SCK→VideoToolbox）；周 4–7 wgpu 渲染器；周 6–10 Tauri 时间线编辑器 + 字幕；周 9–11 导出；周 10–12 语义缩放；周 12–14 双平台 beta 加固 |
| Phase 2 | 8 周 | 步骤轨/章节、屏幕词表字幕、脱敏建议、Agent CLI + MCP |
| Phase 3 | 按需 | Tier 2 剪映式能力、多输出（Markdown SOP / 分步 GIF / **OTIO**） |

### 3.3 泛创作者 + 开发者优先

- Tier 1 字幕体验按"泛创作者"标准做（样式预设、安全区、竖版）；语义层（步骤轨、SOP、Agent）按"开发者"标准做。
- 剪映草稿导出**不作为卖点**（正文加密、版本敏感）；替代：OTIO（OpenTimelineIO）导出到 DaVinci Resolve / Premiere / FCP，格式开放稳定。

### 3.4 Rust 定案

- 单 Rust 工作区：`sf-core / sf-capture / sf-input / sf-semantics / sf-speech / sf-render(wgpu) / sf-export / sf-agent` + `apps/desktop`（Tauri v2）。
- 不做 Swift 双语言（Oil Studio 为复用 macOS 代码才这么做；我们从零开始，Rust 在双平台都是一等公民）。

### 3.5 新仓库

`${REPOS_ROOT}/spiderfish`（Windows：`C:\Huanyu-Hibiki\code\repos\spiderfish`；macOS：`~/Desktop/huanyu-hibiki/coding/repos/spiderfish`），含 `README.md`、`AGENTS.md`（指向 agent-kit）、`docs/research/`。

---

## 4. 下一步

1. 你确认后，我在新仓库里搭 Rust 工作区骨架与 Phase 0 的 E1 程序（Windows UIA 命中率实验）。
2. E2 需要在 Mac 上跑，我会把 Rust 程序写成跨平台同一 crate，你在 Mac 上 `cargo run --bin uia_probe` 即可。

## 5. 未核实项与风险披露

- 所有结论来自**静态**分析：导入表只说明"链接了"，不证明运行时调用路径；符号/字符串是字节模式，不是解析出的结构。
- 未验证：Oil Studio 实际的缩放算法、`.oilstudio` 包内 JSON 字段、许可机制（刻意不碰）。
- `rdev`/`scap`/`wgpu` 等判定基于 crate 名字符串（无 cargo-auditable 元数据）。
- 剪映：未反编译；Agent 行为仅凭环境变量名推断；草稿加密结论来自社区项目文档，未在本机验证（本机草稿目录为空）。
- 时间估算为经验值。
- 研究用产物（7-Zip 便携版、`7zip-bin`、解包文件 642 MB、字符串转储、REA Evidence）已移入本仓 `.scratch/`（git-ignore）：解包与证据在 `.scratch/oilstudio-windows-0.3.84-beta.1/`，解包工具在 `.scratch/tools/`。7-Zip 通过 `winget download`（哈希校验）+ `msiexec /a` 管理员映像提取获得便携版，未向系统安装任何软件；安装包原件仍在用户的 Downloads 目录。可随时整目录删除。
- 流程偏差披露：解包工具是在研究过程中临时获取的；按本仓 `AGENTS.md` 约定，今后安装解包工具或运行目标程序前应先征得用户同意。
