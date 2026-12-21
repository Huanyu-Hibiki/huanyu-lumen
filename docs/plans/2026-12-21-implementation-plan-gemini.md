# huanyu-lumen 垂直切片实现计划（Gemini）

> **日期**：2026-12-21  
> **档位**：**L3**（跨模块、高图形/媒体风险、双平台架构）  
> **输入依据**：[`2026-12-21-decision-alignment-gemini.md`](../designs/2026-12-21-decision-alignment-gemini.md) · [`2026-12-21-architecture-design-gemini.md`](../designs/2026-12-21-architecture-design-gemini.md)  
> **执行守则**：每个切片在全新上下文窗口按 `tdd`（Pre-agreed Seam 红绿循环）实现；并发修改同仓必用独立 `git worktree`；编码途中只跑快测，全片合流后跑唯一一次完整门禁。

---

## 1. 阶段总览与切片依赖图（DAG）

```mermaid
flowchart LR
    S0["S0: project-init 装配\n& 标准 1080p60 样例包"] --> S1["S1: lumen-ir 纯核\n(投影/事务/语义缩放/人像避让)"]
    S0 --> S2["S2: Win DirectComposition\n+ wgpu 零拷贝透明预览槽"]
    S1 --> S3["S3: 硬件视频解码 +\n音频主时钟 + 60fps 播放"]
    S2 --> S3
    S3 --> S4["S4: 剪映式多轨时间轴 +\n画布框选缩放 + LGPL 导出"]
    S4 --> S5["S5: 本地 Whisper Vulkan +\n屏幕词表校准 + 字幕轨/烧录"]
    S5 --> S6["S6: 局部打码/标注 +\n文字稿改字联动 + lumen CLI"]
    S4 --> S7["S7: Windows 语义采集闭环\n(WGC+WASAPI+摄像头+UIA)"]
    S7 --> S8["S8: macOS M5 适配\n(CAMetalLayer + SCK + AX)"]
    S6 --> S9["S9: M4 人像抠图/提词器\n& 双端打包发布"]
    S8 --> S9
```

> **初始可并行 Frontier（S0 完成后）**：`S1`（纯 Rust 领域核）与 `S2`（Windows `DirectComposition` + `wgpu` 预览槽高风险攻关）完全解耦，可并行推进。

---

## 2. 垂直切片详情（含 Pre-agreed 测试 Seam 与退出门禁）

### S0 — `project-init` 规范装配与标准样例工程包（前置地基）
- **Blocked by**：最终汇总设计确认（Gemini + GLM 5.4 合并定稿）。
- **交付范围**：
  - 按 `project-init` 流程匹配 `agent-kit` 复利库，预览并确认写入精简 `AGENTS.md`、`CLAUDE.md`、`GLOSSARY.md`、ADR 与静态护栏（含 LGPL FFmpeg 零 GPL 标志校验脚本）；
  - 构建一套可重复生成的标准 1080p60 测试 `.lumenproj` 样例包（含 30s 1080p60 主屏视频、1080p30 人像视频、48kHz 中英混排口播音频、配套 `cursor.jsonl` 与 `semantic.jsonl`）。
- **Pre-agreed Test Seam**：`ProjectPackage::open_and_verify(path)`（加载并校验目录、只读媒体存在性、指纹一致性）。
  - *能抓什么*：工程包缺文件、损坏 JSON、非法时间范围或跨平台路径分隔符问题。
  - *会漏什么*：真实视频解码帧内容与 GPU 渲染效果（由 S2/S3 覆盖）。

---

### S1 — `lumen-ir` 领域纯核（源时间投影 / 事务撤销 / 语义缩放 / 人像避让）
- **Blocked by**：`S0`（可与 `S2` 并行）。
- **交付范围**：
  - `ProjectIr` v1 序列化与规范化 SHA-256 指纹；
  - `project_source_to_timeline` / `project_timeline_to_source`（支持多段拆分、波纹删除与变速）；
  - `EditorSession` 四入口契约（`validate` / `commit` / `undo` / `redo` / `query_context`），支持双指纹提案原子应用与一步撤销；
  - 三层降级语义智能构图算法（含 `user_manual` 保护锁与翻页防晕车抑制）与摄像头 `400ms` 滞回避让算法。
- **Pre-agreed Test Seam**：`EditorSession` 公开事务接口 + 纯函数 `project_*` / `compute_semantic_zoom` / `solve_webcam_corner`（用字面量独立真相源断言，禁止同义反复公式）。
  - *能抓什么*：剪切/变速后的缩放与字幕时间漂移、过期指纹静默覆盖、手改缩放被重算抹掉、摄像头抖动与翻页乱缩放。
  - *会漏什么*：真实 OS 控件树采样噪声（由 S7 实机采集验证）。

---

### S2 — Windows `DirectComposition` + `wgpu` 零拷贝原生预览槽（M1 第一高风险切片）
- **Blocked by**：`S0`（可与 `S1` 并行）。
- **交付范围**：
  - 实现 `SurfaceHost` 接缝的两个首批适配器：`WinDCompSurfaceHost`（透明 WebView2 下挂载 `IDCompositionVisual` + DXGI SwapChain）与 `OffscreenHeadlessHost`；
  - 完成统一 WGSL `FrameComposer`（背景/圆角投影/弹簧缩放/合成光标波纹/摄像头画中画 4 布局）；
  - 前端 `<PreviewSlot />` 透明占位几何 + DPI 实时同步，上方叠加 React 可拖拽缩放焦点框，验证 Resize 无黑边无撕裂、鼠标交互不被原生层劫持。
- **Pre-agreed Test Seam**：
  1. `FrameComposer::render_offscreen_rgba` 与 `WinDCompSurfaceHost` 共享同一渲染路径的离屏金图确定性测试；
  2. Windows 本机实测脚本（记录 1080p60 合成帧率、窗口 Resize 稳态与 GPU 帧耗时）。
  - *能抓什么*：WGSL 着色器回归、预览与导出像素差异、DPI 缩放坐标错位、透明槽打洞失败或黑屏。
  - *会漏什么*：真实解码视频纹理上传带宽压力（由 S3 覆盖）。

---

### S3 — 硬件视频解码、音频主时钟与异步 DAG 播放引擎（`lumen-media`）
- **Blocked by**：`S1`, `S2`。
- **交付范围**：
  - 对接 S0 的 1080p60 样例 `.lumenproj`：实现硬件解码器（Windows Media Foundation / LGPL 动态 FFmpeg 封装）直传 GPU 纹理至 `FrameComposer`；
  - 实现 `cpal` 音频主时钟播放驱动视频同步；
  - 实现三级优先级异步 DAG 调度器（P0 Seek 抢占取消旧请求 + LRU 帧缓存、P1 缩略图与音频波形、P2 后台预热）。
- **Pre-agreed Test Seam**：`PlaybackEngine::seek_and_render(timeline_us)` 与 `MediaDag::submit(job)` 基准测试套件（基于 S0 1080p60 样例包）。
  - *能抓什么*：播放掉帧（红线 `>= 55fps`）、随机 Seek 卡顿（红线 `< 33ms`）、音画时钟偏移、高并发拖拽死锁或显存泄漏。
  - *会漏什么*：用户高频手势与磁吸交互体验（由 S4 覆盖）。

---

### S4 — 剪映式多轨时间轴、画布框选缩放与 LGPL 硬编导出（M1 完整自用闭环！）
- **Blocked by**：`S3`。
- **交付范围**：
  - 底部剪映式 5 轨时间轴（主画面缩略图轨、人像轨、音轨波形、独立缩放胶囊轨、字幕占位轨）：8px 磁吸、播放头拆分、Delete 波纹删除、变速、拖拽缩放块调入出时间、Undo/Redo；
  - 画布透明浮层支持**直接框选目标矩形新增缩放**、拖动焦点与倍率滑条微调（自动标 `user_manual`），右侧面板支持摄像头 4 布局与圆形/圆角切换；
  - 打通与预览 100% 同源的离线硬件编码导出（MP4 + GIF，经 LGPL 动态 FFmpeg 封装与混音）。
- **Pre-agreed Test Seam**：
  1. 端到端导出一致性测试：对样例工程执行“拆分 + 删除 + 新增手工缩放 + 切人像布局 + 导出 MP4”，抽帧对比 `OffscreenHeadlessHost` 预览帧与导出 MP4 解码帧，断言 **`SSIM >= 0.995`** 与 30s 导出耗时 **`< 10s`**；
  2. CI 自动化合规门禁：校验随包 LGPL FFmpeg 动态库零 GPL/nonfree 标志。
  - *能抓什么*：预览与导出色彩/缩放/时长不一致、波纹删除后音画错位、导出慢于红线、意外引入 GPL 编解码器。
  - *会漏什么*：真实口播字幕识别与校准体验（由 S5 覆盖）。

---

### S5 — 本地 Whisper（Vulkan）+ 屏幕上下文词表校准 + 剪映式字幕轨与烧录
- **Blocked by**：`S4`。
- **交付范围**：
  - 集成 `whisper.cpp` Vulkan 后端（无 Vulkan 自动回退 CPU），应用内提供本地语音模型下载/校验管理（**零 LLM BYOK 设置**）；
  - 实现 `lumen-ir` 屏幕上下文 L1 确定性词表校准（按 `±3s` 窗口拉取 `semantic.jsonl` 专有名词，生成带 `corrected_from` 标记的纠错项）；
  - 字幕轨支持点击改字、拖拽两端、拆分/合并、纠错词高亮一键接受/还原；`FrameComposer` 新增 `cosmic-text` 底部双行字幕与**当前朗读词高亮** Pass；支持硬字幕烧录 MP4 与 `.srt` 导出。
- **Pre-agreed Test Seam**：`SubtitlePipeline::transcribe_and_calibrate(project)` 契约与词表纠错基准测试（固定技术术语口播夹具 + 模拟屏幕词表，验证纠错命中率、词级时间戳单调性与 `.srt` 导出格式合法性）。
  - *能抓什么*：中文断行截断、逐词高亮与音频脱节、词表误替换、硬字幕预览与导出位置偏差。
  - *会漏什么*：复杂语境下的整句改写与翻译（按决策交由 S6 的外部 Agent 插件处理）。

---

### S6 — 局部打码/基础标注 + 文字稿改字联动 + `lumen` JSON CLI & Agent Skill
- **Blocked by**：`S5`。
- **交付范围**：
  - 补齐局部高斯模糊/马赛克打码与箭头/高亮框标注（锚定源时间）；
  - 右侧面板打通**文字稿改字即剪片**（删字/删停顿自动派发 `EditorSession` 事务联动多轨重投影）；
  - 交付独立 `lumen` CLI（参照 `oil-studio-skill` 契约：`status` / `context` / `subtitles` / `plan validate` / `plan submit` / `frame` / `export`）与配套 `SKILL.md`，支持 Claude Code / Codex 等外部 Agent 做 LLM 深度字幕校对、口误精剪、翻译与帧视觉自检，App 内可视化审阅应用并支持一步撤销。
- **Pre-agreed Test Seam**：`lumen-cli` 黑盒集成测试（真实子进程调用 `context → plan validate → plan submit → frame → export` 全链路 + 过期指纹拒绝 + 一步撤销还原）。
  - *能抓什么*：CLI JSON 协议破坏、提案与 GUI 并发修改静默覆盖、打码导出漏帧。
  - *会漏什么*：真实 Windows 录屏采集稳定性（由 S7 覆盖）。

---

### S7 — Windows 11 语义采集闭环（WGC + WASAPI + 摄像头 + UIA）
- **Blocked by**：`S4`（可与 `S5/S6` 部分并行）。
- **交付范围**：
  - `WinCaptureAdapter`：WGC 屏幕/单窗采集（低 GOP 硬编、`WDA_EXCLUDEFROMCAPTURE` 隐身录制条）+ Media Foundation 摄像头独立录轨 + WASAPI 双音轨 + Raw Input/鼠标钩子 + `IUIAutomation` 语义控件框与屏幕文本抓拍（加录后闲时 WinRT OCR 兜底）；
  - 统一 `QueryPerformanceCounter` 单调时钟对齐，停止录制直接落盘 `.lumenproj` 并自动进入剪辑工作台触发三层降级智能缩放。
- **Pre-agreed Test Seam**：真实 Windows 录制回放校验（验证音画与点击遥测同步误差 `< 16ms`、录制条在采集帧中 0 像素可见、对记事本/浏览器控件精准框选且对全屏切换自动抑制缩放）。
  - *能抓什么*：多显示器 DPI 坐标偏移、WASAPI 采样率漂移、UIA 阻塞主线程导致录屏掉帧、录制条穿帮。
  - *会漏什么*：macOS 平台特有权限与 Metal/SCK 差异（由 S8 覆盖）。

---

### S8 — macOS 15+ Apple Silicon（MacBook Air M5）双端打通与工程互通
- **Blocked by**：`S7`。
- **交付范围**：
  - 实现 `MacMetalSurfaceHost`（`CAMetalLayer` under `WKWebView`）、`MacVideoToolboxAdapter`、`WhisperMetalAdapter` 与 `MacCaptureAdapter`（`ScreenCaptureKit` + `AVFoundation` + `CGEventTap` + `AXUIElement` + Vision OCR）；
  - 验证“Windows 迷你主机录 → 同步 `.lumenproj` → MacBook Air M5 剪辑导出”及反向全链路一致。
- **Pre-agreed Test Seam**：跨机 `.lumenproj` 互开回归测试（同一工程包在 Win 与 Mac 导出同一帧对比 `SSIM >= 0.99`）。
  - *能抓什么*：路径大小写/分隔符问题、字体回退导致字幕换行漂移、Metal 与 DX12 着色器坐标翻转差异。
  - *会漏什么*：安装分发与高阶增强功能（由 S9 覆盖）。

---

### S9 — M4 体验增强（AI 实时人像抠图 / 无痕提词器 / 双端打包）
- **Blocked by**：`S6`, `S8`。
- **交付范围**：
  - 摄像头实时抠图（Win DirectML ONNX / macOS Vision 蒙版接入 `FrameComposer` Pass 4）；
  - 贴近摄像头的无痕提词器（原生窗口排除录制）；
  - Windows NSIS / macOS DMG 打包、冷启动 `< 2s` 基准核验与第三方 LGPL 动态库合规清单。

---

## 3. 上下文卫生与收尾合并检查单（L3 执行纪律）
- **双模型汇总原则**：本计划（`-gemini`）将与 GLM 5.4 的计划（`-glm`）汇总产出唯一 `*-final.md` 后再进入 `S0` 编码。
- **执行控频**：每个切片启动独立 fresh 上下文（并发改同仓开独立 `git worktree`）；同一前提连续失败 2 轮立刻停手转 `bug-fix` 查根因，禁止盲目叠加补丁。
- **每阶段合流检查单**：
  1. 核对 `git diff` 无越界改动、无遗留调试代码、新文件尽量 `<= 400` 行；
  2. 独立执行双轴 `code-review`（Spec 合规 vs Standards + 六维质量）并闭环 Must Fix；
  3. 跑通完整门禁（`cargo test --workspace` + `cargo clippy --workspace --all-targets -- -D warnings` + 前端 build + LGPL 零 GPL 校验 + 对应阶段量化性能实测）；
  4. 阶段收尾询问是否运行 `retro` 将踩坑沉淀进 `agent-kit` 复利池。
