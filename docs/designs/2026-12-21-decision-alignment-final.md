# huanyu-lumen — 决策对齐最终版（Final）

> **日期**：2026-12-21  
> **地位**：本文件综合 Gemini（Q1–Q12）与 GLM 5.4（v1/v2）两套独立 `grilling` 成果及用户对 12 项冲突（C1–C12）的最终裁决，是 **`huanyu-lumen` 项目唯一权威决策真相源**。  
> **关联定稿**：[架构设计最终版](2026-12-21-architecture-design-final.md) · [实现计划最终版](../plans/2026-12-21-implementation-plan-final.md)  
> **参考溯源**：[Gemini 决策](2026-12-21-decision-alignment-gemini.md) · [GLM 决策 v2](2026-12-21-decision-alignment-glm.md) · [冲突裁决清单](2026-12-21-merge-review-glm.md)

---

## 1. 产品身份、范围与发布节奏

| ID | 最终决策 |
| --- | --- |
| P1 | **命名与工程包**：产品与仓库名 `huanyu-lumen`（拉丁语 *lumen*，取中国古典「烛照 / 流光」之意），工程包后缀 `.lumenproj`，Windows 与 macOS 字节级互通。 |
| P2 | **核心定位与两大独门押注**：面向创作者（优先开发者/技术教程）的跨平台智能录屏与剪辑器。v0.1 聚焦打穿两项独门壁垒：① **语义采集 → 不裁字智能缩放**；② **屏幕上下文反向校准本地字幕**。改字剪片与 Agent 提案依托源时间 IR 顺推。 |
| P3 | **双平台开发与发布节奏（裁决 C1）**：目标平台为 **Windows 11 x64** 与 **macOS 15+ Apple Silicon**。**开发阶段 Windows 先行验证**，macOS 两个核心风险点（AX 覆盖率、WKWebView 透明 + `CAMetalLayer` 预览槽）提前至 M0 做独立 spike；**公开发布双平台同一天**。 |
| P4 | **v0.1 画幅切刀（裁决 C2）**：v0.1 仅做 **16:9 横屏**闭环；`Project IR` 预留画布比例字段，9:16 竖屏与 1:1 多比例重排延后至 v0.2。 |
| P5 | **剪辑工作台主心智与 Tier 1 范围（裁决 C10）**：顶部预览画布 + 底部**剪映式多轨时间轴**（主画面 / 人像 / 音频波形 / 独立缩放胶囊 / 字幕块）+ 右侧「**属性 ↔ 文字稿改字联动**」面板。支持 8 px 磁吸、播放头拆分、删除与波纹合拢、恒定变速、缩放与字幕块拖拽调时长、撤销/重做，以及 MP4 / GIF / SRT 导出。局部打码与基础标注列为 **Tier 2（采集闭环之后、M4 阶段）**。 |
| P6 | **摄像头布局（裁决 C3）**：v0.1 支持 4 种布局（`画中画-自动避让` / `画中画-固定角` / `纯人像全屏` / `隐藏人像`）+ 圆形/圆角/镜像/尺寸调节；**摄像头避让定性为 baseline 基础能力**（不作差异化卖点）；AI 实时人像抠图延后至 M4。 |
| P7 | **剪辑态缩放交互与保护**：支持画布直接框选目标区域新增缩放（自动计算不裁字中心与倍率，同时支持点选焦点与倍率滑条）+ 缩放轨拉边调时长；手工改动即锁定 `origin: user_manual`，一键重算自动缩放时绝不覆盖。 |
| P8 | **字幕呈现与校准**：支持时间轴字幕改字/拉边/拆分/合并 + **屏幕词表纠错词高亮审阅（一键接受/还原）**；画面底部居中双行 + 描边/半透明底条 + **当前朗读词高亮**；支持硬字幕烧录 MP4 与标准 `.srt` 导出。 |
| P9 | **应用内零 LLM BYOK（硬约束；2026-12-24 修订 ASR 条款）**：**应用内绝不设 LLM API Key 配置**，一切 LLM 深度校对、断句与翻译统一经外部 Agent / Harness 调用。ASR 语音识别默认采用本地 Whisper（100% 离线可用），并按 [ADR-0004（2026-12-24 修订）](../adr/0004-local-whisper-zero-llm-byok.md) 开放可选云端 ASR 适配器（火山引擎豆包 ASR / 阿里云百炼 Paraformer，本机 `0600` 存储凭据）。 |
| P10 | **多语言（裁决 C12）**：首发支持 `zh-CN` 与 `en`，所有 UI 文案从第一天走 i18n，不硬编码中文/英文字符串。 |

---

## 2. 许可与洁净室合规

| ID | 最终决策 |
| --- | --- |
| L1 | **产品许可（裁决 C11）**：采用 **`AGPL-3.0-only` + CLA**（DCO + 仓内个人 CLA 文本），保留项目所有者未来双重许可/商业化的完整权利。 |
| L2 | **第三方依赖白名单**：全部 Rust/前端第三方依赖一律限定在宽松许可白名单（`MIT / Apache-2.0 / BSD / Zlib / ISC / OFL`），**严禁引入 GPL/AGPL 第三方代码或 Crate**（产品自身用 AGPL 不代表依赖可用 AGPL，唯有如此才保留商业再许可权）；由 `cargo deny` 强制门禁 + `cargo about` 自动生成 `THIRD_PARTY_NOTICES`。 |
| L3 | **洁净室与媒体库策略**：100% 洁净室从零编码，不抄袭 OBS / Recordly / Cap / 闭源产品源码与资源；硬件编解码优先走 OS 原生框架（Windows Media Foundation / macOS VideoToolbox），允许动态链接**严格 LGPL 编译态 FFmpeg**（CI 自动校验不含 `--enable-gpl` / `--enable-nonfree` / `libx264` / `libx265`）；软件回退使用 OS 自带编码器。 |

---

## 3. 技术路线与核心架构决策

| ID | 最终决策 |
| --- | --- |
| T1 | **技术栈**：Tauri 2 + 纯 Rust Core Workspace + `wgpu` 统一 GPU 合成器 + React 19 UI（不做 Electron，不做 Swift-on-Windows Sidecar）。 |
| T2 | **语义采集形态（裁决 C7）**：采用点击/停留（`>= 600ms`）/快捷键瞬间的**轻量点查询**（Windows `ElementFromPointBuildCache` / macOS `AXUIElementCopyElementAtPosition`），**绝不挂常驻桌面根树监听、不做整树快照**；密码元素（`is_password`）禁止记录名称与值；录后闲时原生 OCR 仅用于补提屏幕词表。 |
| T3 | **语义层前置验证（E1 / E2，裁决 C7）**：在 **M0 阶段**以独立 spike 量化验证 Windows UIA（E1）与 macOS AX（E2）。通过线：五类常见应用有名控件率 `>= 80%`、延迟 `p95 < 20ms`、Chrome/Electron 内存副作用 `< 300 MB`。若 `< 50%` 立即触发**降级预案 F3**（缩放改以启发式为主、语义层降为尽力而为、对外定位去“语义化”）。 |
| T4 | **预览通道决策机制（E5'，裁决 C4）**：鉴于 `wry` DirectComposition 托管 PR #1762 截至 2026-12 仍未合并，在 **M0 阶段**以独立 spike `E5'` 量化对比：优先实测 **(a1) 原生子 HWND（无 `WS_CLIPSIBLINGS`，置底）+ 透明 WebView2**；若不达标则评估 **(a2) DirectComposition**（需记录携带未合并 wry 补丁的维护成本）或 **(b) WebView 内 WebGPU**；**(c) 二进制 IPC 字节推帧仅保留给离屏金图测试**。判据：1080p60 `>= 55fps`、手柄拖拽 `< 35ms`、DPI/Resize 对齐 `<= 1px`、焦点与中文 IME 正常。 |
| T5 | **视频解码帧上屏路线**：M1 采用硬件解码 → **NV12 平面 CPU 回读上传至 `wgpu`（WGSL 内完成 BT.709→sRGB 转换，带宽仅为 BGRA 的 37.5%）**；M4 再升级为硬件纹理零拷贝（MF/VideoToolbox → D3D11/Metal 外部纹理）。 |
| T6 | **本地 ASR 引擎**：`whisper.cpp`（MIT），Windows 走 Vulkan GPU 后端、macOS 走 Metal/CoreML 后端；模型首次按需下载 + SHA-256 固定校验 + 支持离线导入（默认 `small`，可选 `large-v3-turbo`）。 |
| T7 | **外部 Agent / Harness 接入（裁决 C5）**：以 `lumen` 结构化 JSON CLI（`status / context / subtitles / plan validate / plan submit / frame / export`，参照 `oil-studio-skill` 契约）+ 随仓 `SKILL.md` 为主入口；双指纹校验 + 两级 apply（`Immediate` / `Proposal`）+ 一步撤销；薄 MCP Server 作为 M2 末低优先级可选加壳，不阻塞里程碑。 |
| T8 | **语义缩放三层降级**：L1 控件框（占屏 `<= 55%`，小控件 `< 15%` 上提一层容器 + `12%` 安全边距，`1.15–2.2×`）→ L2 控件缺失/过大时退化为点击居中 `1.45×` + 录后闲时 OCR 补词表 → L3 300ms 内画面像素变化 `> 55%` 或顶层窗口切换时抑制缩放防晕车。 |
| T9 | **跨平台字幕排版**：统一采用 **`cosmic-text`**（MIT）+ 随包 **Noto Sans CJK（OFL）** 栅格化进 GPU 字形图集，保障 Windows/macOS 换行一致与预览=导出像素一致。 |
| T10 | **双端输入追踪（裁决 C9）**：Windows 采用 `WH_MOUSE_LL`；macOS 采用 **`NSEvent` 全局鼠标按键监听 + 指针位置轮询**（不用 `CGEventTap` 或 `rdev`，避免无权限静默丢事件）。 |
| T11 | **播放调度**：`cpal` 音频主时钟驱动视频呈现；P0（Seek 抢占）/ P1（视口缩略图与波形）/ P2（后台预热/转写/OCR）三级异步 DAG；录制强制低 GOP（`<= 1s`）。 |

---

## 4. 工程模型与量化验收红线

| ID | 最终决策 |
| --- | --- |
| I1 | **IR v2（裁决 C6）**：采用通用 `tracks`（`main_video / camera / audio / zoom / subtitle / annotation / step`）+ `materials` 解耦模型；**全链路所有时间字段强制使用 `i64` 微秒（`TimeUs`）**，严禁浮点或毫秒字段混入。 |
| I2 | **可编辑 `steps` 轨（裁决 C6）**：由点击分组与语义事件自动推导生成，v0.1 用于章节划分与缩放分组。 |
| I3 | **`.lumenproj` v2 崩溃安全契约（裁决 C12）**：含 `project.json` + `manifest.json`（文件 SHA-256 / `schema_version` / 生成器与编码器元数据）+ `media/`（录制期写分片 MP4，停止时流拷贝整理；每轨记录相对 `t0` 的 `origin_us`）+ `telemetry/*.jsonl`（250ms 定期刷盘）+ `transcript/` + `.cache/`。 |
| I4 | **双指纹与 CAS 并发保护**：提案携带 `project_fingerprint` + `context_fingerprint`；字幕改字携带 `expected_text` 比较并交换（CAS），任一失配即拒绝并回报最新状态。 |
| I5 | **源时间锚定不变量**：`zoom / subtitle / step / annotation` 片段持久化其 `Source Time` 锚点（而非持久化易漂移的成片时间），所有剪辑/变速通过纯函数实时投影到 `Timeline Time`。 |
| I6 | **统一命令核**：`EditorSession` 四入口 `validate(tx)` / `commit(tx)` / `undo·redo` / `query_context(opts)`；两级 apply 作为 `Transaction.apply_policy` 参数。 |
| I7 | **七项硬性量化验收红线**：① 1080p60 合成预览 `>= 55fps`；② Scrubbing 任意帧解码呈现 `< 33ms`；③ 预览与导出同帧 `SSIM >= 0.995`；④ 30s 1080p60 硬编导出 `< 10s`；⑤ 冷启动 `< 2s`；⑥ Win/Mac 跨机同帧导出 `SSIM >= 0.99`；⑦ 音画与遥测同步误差 `< 16ms`。 |
| I8 | **标准样例工程包**：内置 `xtask sample gen` 生成 30s 1080p60 标准 `.lumenproj` 夹具驱动整个 M1 剪辑核开发与自动化回归。 |

---

## 5. 流程、明确不做与待回填项

- **流程纪律（裁决 C8）**：不执行整套 `project-init` 重写，仅取 `agent-kit/runtime/compound.py list` 复利条目写入 `AGENTS.md` 指针；前期实验留在隔离分支 `prototype/spike-0-wgpu`，新原型隔离在 `experiments/` 与 `.scratch/worktrees/`；**双模型实现与审查交叉执行（一方实现、另一方跑双轴 `code-review`）**。
- **v0.1 明确不做（Out-of-Scope）**：直播/推流、多场景、独占全屏、HDR、Linux、Win10/ARM64、Intel Mac；通用关键帧曲线、转场库、滤镜/调色轮、贴纸、花字；应用内 LLM BYOK/云账号/云分享；竖屏 9:16 自动重构图（v0.2）；AI 抠像与无痕提词器（M4）；独立故事板视图；SOP/剪映草稿导出；常驻 UIA/AX 树监听；云 ASR；第三方崩溃上报；任何绕过第三方许可校验的研究。
- **待 M0 原型回填**：
  1. `E1`（Windows UIA 点查询）→ 回填语义字段取舍与是否触发预案 F3；
  2. `E2`（macOS AX 点查询，需在 MacBook Air M5 执行）→ 回填 macOS 语义字段与 `AXManualAccessibility` 耗时；
  3. `E5'`（Windows 预览通道 + macOS `CAMetalLayer` 预览槽）→ 锁定最终预览渲染通道并回填 ADR-0002。
