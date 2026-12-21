# huanyu-lumen — 垂直切片实现计划最终版（Final）

> **日期**：2026-12-21 · **档位**：**L3**（跨模块、高图形/媒体风险、Windows + macOS 双平台同日发布）  
> **唯一输入依据**：[决策对齐最终版](../designs/2026-12-21-decision-alignment-final.md) · [架构设计最终版](../designs/2026-12-21-architecture-design-final.md)  
> **执行铁律**：每片在**全新上下文窗口**按 `tdd`（Pre-agreed Seam 红绿循环）实现；并发改同仓必用独立 `git worktree`；**双模型交叉审查（一方实现、另一方跑双轴 `code-review`）**；同一前提连修 2 轮失败立刻停手转 `bug-fix`。  
> **细化状态**：`M0`（`M0-1` ～ `M0-5`）已细化至可直接开工；标有【待 E5'】【待 E1/E2】的切片须在对应 M0 原型数据回填后再做最后细化并开工。

---

## 1. 里程碑与垂直切片依赖图（DAG）

```mermaid
flowchart LR
    M01["M0-1 治理·许可·ADR\n& 复利护栏"] --> M02["M0-2 lumen-ir v2\n纯核与事务引擎"]
    M02 --> M03["M0-3 工程包 v2\n& 1080p60 样例生成器"]
    M04["M0-4 Spike E1/E2\n语义点查询量化"] -. 回填字段/F3 .-> M31
    M05["M0-5 Spike E5'\n预览通道量化"] -. 定通道/ADR-02 .-> M11

    M03 --> M11["M1-1 预览槽 Tracer Bullet\n【待 E5'】"]
    M05 --> M11
    M11 --> M12["M1-2 媒体引擎\nNV12硬解·cpal主时钟·DAG"]
    M12 --> M13["M1-3 剪映式 5 轨时间轴\n+ 框选缩放 + 文字稿联动 + i18n"]
    M13 --> M14["M1-4 同源硬编导出\n& 7 项红线出口门禁"]

    M14 --> M21["M2-1 本地 Whisper\n(Win Vulkan / Mac Metal)"]
    M21 --> M22["M2-2 屏幕词表 L1 校准\n+ cosmic-text 字幕轨与烧录"]
    M22 --> M23["M2-3 Steps 章节\n& 文字稿改字闭环"]
    M23 --> M24["M2-4 lumen JSON CLI\n+ SKILL.md (+低优薄 MCP)"]

    M14 --> M31["M3-1 Windows 语义采集闭环\nWGC·WASAPI·MF·UIA【待 E1】"]
    M31 --> M32["M3-2 macOS M5 双端打通\nCAMetalLayer·SCK·NSEvent·AX【待 E2】"]

    M24 --> M4["M4 发布准备\nTier 2 打码/标注 · AI 抠图 · 零拷贝 · 提词器 · 双端同日发布门禁"]
    M32 --> M4
```

> **第一批可并行 Frontier（现在即可分 worktree 启动）**：`M0-1`、`M0-4`（Spike E1 Windows UIA）、`M0-5`（Spike E5' 预览通道）。其中 `M0-4` 与 `M0-5` 严格隔离在 `experiments/`（`.scratch/worktrees/`），不污染产品主干。

---

## 2. M0：风险量化与纯核地基（已细化，可直接执行）

### M0-1 — 治理、许可、ADR 与复利装配（手工，不整套跑 `project-init`）
- **Blocked by**：无（已定稿即可开工）。
- **交付范围**：
  - 落盘 `LICENSE`（`AGPL-3.0-only`）、`CLA.md`、`DCO.md`、`deny.toml`（宽松依赖白名单，严禁 GPL/AGPL 依赖）、`about.toml` → 自动生成 `THIRD_PARTY_NOTICES`；
  - 查阅 `agent-kit/runtime/compound.py list --stack rust|tauri`，将命中避坑条目以指针写入精简 `AGENTS.md`（`<= 4 KB`）+ 单行 `CLAUDE.md`；
  - 落盘最终版 `GLOSSARY.md` 与 `docs/adr/0001–0008`；建立 `xtask` 护栏（检查 `AGENTS.md` 字节上限、新源码文件 `<= 400` 行提示、LGPL FFmpeg 构建配置零 GPL/nonfree 校验）。
- **Pre-agreed Test Seam**：`cargo deny check` + `cargo about generate` + `cargo xtask check-guardrails`。
  - *能抓什么*：第三方依赖许可污染、NOTICE 缺失、入口文档膨胀、意外引入 GPL 编解码器。
  - *会漏什么*：CLA 法律措辞妥当性（由你人工复核）。

### M0-2 — `lumen-ir` v2 纯核与四入口事务引擎
- **Blocked by**：`M0-1`。
- **交付范围**：
  - 实现 `TimeUs(i64)`、通用 `Track / Segment`（媒体轨存 `source + speed`，衍生轨 `zoom / subtitle / step / annotation / markers` 严格持久化 `SourceAnchor`）、`materials`（含 `origin_us`）、双指纹（`project_fingerprint` + `context_fingerprint`）与字幕 `expected_text` CAS；
  - 实现 `EditorSession` 四入口：`validate(tx)` / `commit(tx)`（含 `ApplyPolicy::Immediate | Proposal` 与一步撤销）/ `undo·redo` / `query_context(opts)`；
  - 实现 `ProjectStore`（`DirProjectStore` 原子写盘 + `MemProjectStore`）；
  - 实现三层降级语义缩放规划器（`user_manual` 保护锁 + 翻页/切窗抑制）、摄像头 `400ms` 滞回避让与 `steps` 推导算法（可参考自有分支 `prototype/spike-0-wgpu` 并按 v2 升级改造）。
- **Pre-agreed Test Seam**：`EditorSession` 公开四入口 + 纯函数 `project_source_to_timeline` / `project_timeline_to_source` / `compute_semantic_zoom` / `solve_webcam_corner` + 独立字面量 Golden JSON + `proptest` 任意剪辑序列后投影往返一致性 + 序列化快照断言零毫秒/浮点时间字段。
  - *能抓什么*：剪辑/变速后衍生轨坐标漂移、过期指纹或过期 `expected_text` 覆盖、手改缩放被重算覆盖、摄像头抖动、毫秒字段回流。
  - *会漏什么*：真实 OS 控件树噪声（由 M0-4 / M3-1 验证）。

### M0-3 — 工程包 v2 校验器与标准 1080p60 样例生成器
- **Blocked by**：`M0-2`。
- **交付范围**：
  - `ProjectPackage::open_and_verify`：校验 `manifest.json` 全部 SHA-256、跨平台路径分隔符归一、只读媒体存在性与每轨 `origin_us`；
  - `cargo xtask sample gen`：生成 30s 标准 `.lumenproj`（1080p60 含清晰文本/按钮/动画主屏 + 1080p30 人像占位 + 48kHz 中英混排口播音频 + 含点击簇与页面切换的 `input.jsonl` + 覆盖有名/无名/缺失三档的 `semantic.jsonl`），编码走 OS 原生硬编（MF / VideoToolbox，绝不用 `libx264`）。
- **Pre-agreed Test Seam**：`open_and_verify` 反向故障注入测试（缺文件、篡改 SHA-256、反斜杠路径、越界时间戳全部拒绝）。
  - *能抓什么*：包损坏、跨机路径不兼容、样例生成退化。
  - *会漏什么*：不同驱动版本下硬编比特流微小差异（在 `manifest.json` 登记编码器型号）。

### M0-4 — Spike E1 / E2：语义点查询前置量化【独立原型，不进产品】
- **Blocked by**：无（可与 `M0-1` / `M0-5` 并行，工作树 `.scratch/worktrees/e1-uia-probe`）。
- **交付范围**：
  - `experiments/e1-uia-probe`（Windows `WH_MOUSE_LL` + `ElementFromPointBuildCache`，无名向上最多查 2 层，密码脱敏）与 macOS M5 上运行的 `E2`（`AXUIElementCopyElementAtPosition` + `NSEvent`）；
  - 对 9 类典型应用矩阵（IDE/浏览器/终端/系统设置/文档/桌面 Electron/自绘 Canvas 等）采集有名控件率、边界合理率、延迟分位（p50/p95）与 Chrome/Electron 内存/CPU 副作用。
- **产出与退出门禁**：写入 `docs/research/2026-12-21-e1-e2-semantic-probe-prototype.md`（标注观察/推导/未知）。通过线：五类常见应用有名控件率 `>= 80%`、`p95 < 20ms`、副作用 `< 300 MB`；若 `< 50%` 立即触发预案 F3 并修订 M3-1。

### M0-5 — Spike E5'：Windows 预览通道前置量化【独立原型】
- **Blocked by**：无（可与 `M0-1` / `M0-4` 并行，工作树 `.scratch/worktrees/e5-preview-channel`）。
- **交付范围**：
  - 基于 `prototype/spike-0-wgpu` 实测 **(a1) 原生子 HWND（无 `WS_CLIPSIBLINGS`，置底）+ 仅 WebView2 透明 + `no_redirection_bitmap`**；同步探针 **(b) WebGPU-in-WebView**；若 (a1) 不达标则评估 **(a2) DirectComposition** 并记录携带未合并 `wry` PR #1762 补丁的代价；
  - 60s 持续压测帧时间 p50/p95、CPU/GPU 占用、拖拽缩放手柄延迟、窗口 Resize/跨屏 DPI 对齐误差、键盘焦点与中文输入法（IME）交互 runbook。macOS `WKWebView + CAMetalLayer` 按同判据在 M5 复测。
- **产出与退出门禁**：写入 `docs/research/2026-12-21-e5-preview-channel-prototype.md`，锁定最终预览通道并回填 ADR-0002。通过线：1080p60 `>= 55fps`、拖拽 `< 35ms`、对齐 `<= 1px`、焦点与 IME 正常。

---

## 3. M1：剪映式剪辑核（由 M0-3 标准 1080p60 样例包驱动）

### M1-1 — 预览槽 Tracer Bullet【待 E5' 结论细化】
- **Blocked by**：`M0-3`, `M0-5`。
- **范围**：实现 `SurfaceHost` 的 `OffscreenHeadlessHost` 与 E5' 锁定的 Windows 实时预览宿主；`FrameComposer` 首个 4-Pass WGSL（背景 / 主屏 NV12 BT.709 + 弹簧缩放 / 合成光标波纹 / 人像 4 布局）；前端 `<PreviewSlot />` 几何/DPI 同步与 React 缩放框浮层。
- **Test Seam**：离屏金图确定性断言 + Windows 实测脚本（1080p60 `>= 55fps`、对齐 `<= 1px`）。
  - *能抓什么*：着色器/色彩空间回归、预览与离屏像素差异、DPI 错位、透明打洞黑屏。*会漏什么*：真实视频解码吞吐（M1-2）。

### M1-2 — 媒体引擎（NV12 硬解 · `cpal` 音频主时钟 · 三级 DAG）
- **Blocked by**：`M1-1`。
- **范围**：`WinMfDecoder` 输出 NV12 平面上传 `wgpu`；`cpal` 音频主时钟驱动播放；P0（Seek 抢占取消 + LRU 帧缓存）/ P1（视口缩略图与音频多级波形）异步 DAG 调度器。
- **Test Seam**：`PlaybackEngine::seek_and_render` 对样例包随机 100 次 Seek 基准（**p95 `< 33ms`**）+ 30s 连续播放音画时钟误差 **`< 16ms`** + 帧率 **`>= 55fps`**。
  - *能抓什么*：播放掉帧、Seek 卡顿、音画漂移、高并发拖动死锁与显存泄漏。*会漏什么*：时间轴手势手感（M1-3）。

### M1-3 — 剪映式 5 轨时间轴、画布框选缩放、右侧文字稿面板与 i18n
- **Blocked by**：`M1-2`。
- **范围**：先用一次性 UI 原型 A/B 对比时间轴 Canvas vs DOM 渲染性能并锁定实现；落地 5 轨（主画面缩略图 / 人像 / 双音轨波形 / 缩放胶囊 / 字幕占位）、8 px 磁吸、播放头拆分、Delete 波纹删除、恒定变速、拖拽缩放块调入出时间、Undo/Redo；画布直接框选目标新增缩放并自动锁定 `user_manual`；右侧「属性 ↔ 文字稿」联动面板；`zh-CN` / `en` 全量 i18n 文案。
- **Test Seam**：UI 交互控制器配合 `MemProjectStore` + `FakePlayback` 跑全套手势→`Transaction` 契约测试。
  - *能抓什么*：手势映射事务错误、波纹删除后缩放/字幕重投影错位、i18n 缺失键。*会漏什么*：真实视觉交互流畅度（实机自用验收）。

### M1-4 — 同源硬编导出与 M1 出口量化门禁
- **Blocked by**：`M1-3`。
- **范围**：`FrameComposer` 离屏逐帧 → Windows Media Foundation 硬编（失败自动回退 MF 软件 MFT）→ 严格 LGPL 动态 FFmpeg 封装 MP4 / 调色板优化 GIF / 双音轨混音 / SRT 占位；CI 运行 LGPL 零 GPL 校验。
- **Test Seam**：端到端全操作链路（拆分 + 波纹删 + 画布框选缩放 + 切人像布局 + 导出 MP4）抽帧对比预览帧 **`SSIM >= 0.995`**；30s 1080p60 导出 **`< 10s`**；桌面冷启动 **`< 2s`**。
- **里程碑验收**：M1 结束即具备完整的 Windows 剪映式本地自用剪辑闭环。

---

## 4. M2：本地 ASR、屏幕词表字幕校准与 Agent CLI

- **M2-1 — 本地 Whisper 引擎（`lumen-asr`）**（`Blocked by: M1-4`）：集成 `whisper.cpp`（Win Vulkan / Mac Metal），模型按需下载 + SHA-256 校验 + 离线导入，接入 P2 后台 DAG；应用内零 LLM BYOK。
  - *Test Seam*：`MockAsrEngine` 契约 + 固定中英混排音频夹具词级时间戳单调性断言。
- **M2-2 — 屏幕上下文 L1 词表校准 + `cosmic-text` 字幕轨与烧录**（`Blocked by: M2-1`）：`±3s` 屏幕词表拼音/音近确定性纠错（产出 `corrected_from` 标记）；时间轴字幕改字/拉边/拆分/合并 + 高亮纠错一键接受/还原 UI；`FrameComposer` 增加 `cosmic-text`（Noto Sans CJK）底部双行与**当前朗读词高亮** Pass；硬字幕烧录 MP4 与标准 `.srt` 导出。
  - *Test Seam*：术语口播夹具纠错命中率与误替换率基准 + `.srt` 解析合规测试 + 字幕帧预览/导出一致性 `SSIM >= 0.995`。
- **M2-3 — `steps` 章节与文字稿改字剪片闭环**（`Blocked by: M2-2`）：`steps` 轨展示与编辑、文字稿删词/删停顿自动触发波纹删除并同步重投影缩放/字幕/步骤。
  - *Test Seam*：`EditorSession` 改字删段联动多轨重投影回归测试。
- **M2-4 — `lumen` JSON CLI + `SKILL.md` + 审阅条（+ 低优薄 MCP 壳）**（`Blocked by: M2-3`）：参照 `oil-studio-skill` 落地 `status / context / subtitles / plan validate / plan submit / frame / export` 与随仓 `skills/huanyu-lumen/SKILL.md`；App 内两级 apply 审阅确认条与一步撤销；薄 stdio MCP Server 作为本片末低优先级加壳（不阻塞 M2 出口）。
  - *Test Seam*：黑盒 CLI 集成测试（`context → plan validate → plan submit → frame → export` + 过期双指纹 / 过期 `expected_text` 拒绝 + 一步撤销还原）。

---

## 5. M3：Windows 语义采集闭环 → macOS M5 双端打通

- **M3-1 — Windows 11 语义采集闭环【待 E1 回填】**（`Blocked by: M1-4, M0-4`；可与 M2 部分并行）：`WinWgcCapture`（隐藏光标 + 排除自身浮窗）+ MF 硬编分片 MP4 + MF 摄像头 + WASAPI 双音轨 + `WinMouseLlTracker` + `UiaPointProbe`（按 E1 结论或 F3 预案）+ 录后闲时 WinRT OCR 补词表 + QPC 时钟对齐 + finalize 写 `manifest.json` → 停录自动进入剪辑器触发智能缩放。
  - *Test Seam*：真实 Windows 录制回放校验——音画与点击遥测同步 **`< 16ms`**、录制条 0 像素穿帮、典型控件精准构图、切窗自动抑制缩放、强制中止后分片可读。
- **M3-2 — macOS 15+ Apple Silicon（M5）双端打通【待 E2 / Mac 预览槽 Spike】**（`Blocked by: M3-1`）：`MacMetalSurfaceHost`（`CAMetalLayer`）+ `MacVtCodec` + `WhisperMetalEngine` + `MacSckCapture` + `AVCaptureSession` + `MacNseventTracker` + `AxPointProbe` + Vision OCR。
  - *Test Seam*：双机 `.lumenproj` 互开回归——Windows 录、Mac M5 剪导（及反向），同帧导出 **`SSIM >= 0.99`**，抓出路径/字体/着色器坐标系差异。

---

## 6. M4：Tier 2 体验增强与双平台同日发布门禁

- **Blocked by**：`M2-4`, `M3-2`。
- **交付范围**：Tier 2 局部模糊/马赛克打码与基础箭头/高亮标注；摄像头 AI 实时抠图（Win DirectML ONNX / Mac Vision）；零拷贝硬件纹理上屏；无痕悬浮提词器；NSIS（Win）与 DMG（macOS）打包、Tauri updater、自动更新的 `THIRD_PARTY_NOTICES` 与 LGPL 动态库合规声明；冷启动 `< 2s` 实测。
- **最终出口门禁**：Windows 11 x64 与 macOS 15+ Apple Silicon **同一天达到全部 7 项量化红线 + 全套许可/洁净室核验通过**，方可执行首次公开发布。

---

## 7. 里程碑收尾合并检查单（L3 强制执行）
1. 核对 `git diff` 无越界、无遗留调试日志、新代码文件尽量 `<= 400` 行；
2. 由另一模型（Gemini ⇄ GLM 5.4）在独立上下文执行双轴 `code-review`（Spec 合规 vs Standards + 六维质量）并闭环全部 Must Fix；
3. 运行唯一一次完整门禁：`cargo test --workspace` + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo deny check` + `npm run build` + `cargo xtask check-guardrails` + 对应里程碑量化性能实测；
4. 里程碑收尾运行 `retro`，将高价值避坑沉淀至 `agent-kit` 跨项目复利池。
