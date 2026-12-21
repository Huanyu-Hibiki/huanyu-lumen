# huanyu-lumen — 决策对齐摘要（GLM 5.4，v2，2026-12-21）

> v2：在 GLM v1（两轮 grilling 的 27 项决策）基础上合并 Gemini 的 Q1–Q12 决策，并记录用户对 12 项冲突的裁决（2026-12-21，全部采纳推荐）。v1 见 Git 历史。
> 来源：[Gemini 决策对齐](2026-12-21-decision-alignment-gemini.md) · [冲突裁决清单](2026-12-21-merge-review-glm.md)。架构见 [架构设计 GLM 版](2026-12-21-architecture-design-glm.md)，计划见 [实现计划 GLM 版](../plans/2026-12-21-implementation-plan-glm.md)。本文件与 Gemini 的决策文档并列，供汇总。

## 0. 冲突裁决记录（全部采纳推荐）

| # | 议题 | 裁决 |
| --- | --- | --- |
| C1 | 发布节奏 | 开发 Windows 先行；**公开发布双平台同一天**；"次发"作废 |
| C2 | 画幅 | v0.1 仅 16:9；IR 预留画布参数；9:16 / 1:1 延后 |
| C3 | 摄像头避让 | baseline 功能，不作卖点 |
| C4 | 预览通道 | E5' 先测 (a1) 原生子 HWND；DirectComposition (a2) 为后备（需携带未合并的 wry PR #1762）；(b) WebGPU 备选；(c) IPC 字节仅留金图测试 |
| C5 | MCP | M2 做 `lumen` CLI + SKILL；MCP 为 M2 末低优先级薄壳，不阻塞 |
| C6 | IR 结构 | 通用 `tracks` + `steps`，全 i64 微秒 |
| C7 | 语义层验证 | M0 独立 spike |
| C8 | project-init | 不执行；只取复利匹配（`compound.py list`） |
| C9 | macOS 输入 | `NSEvent` 全局监听鼠标按键 + 轮询指针，不用 CGEventTap / rdev |
| C10 | 打码/标注 | Tier 2，采集闭环之后 |
| C11 | 许可 | `AGPL-3.0-only` + CLA |
| C12 | i18n、manifest | 补入 |

## 1. 产品与范围

| ID | 决策 |
| --- | --- |
| P1 | 产品名 `huanyu-lumen`，工程包后缀 `.lumenproj`，双平台字节级互通 |
| P2 | 定位：跨平台智能录屏与剪辑器。两项独门押注：**语义采集 → 不裁字智能缩放**、**屏幕上下文反向校准本地字幕**；改字剪片与 Agent 提案依托源时间 IR 顺推。面向泛创作者，优先开发者/技术教程 |
| P3 | 平台：Windows 11 x64 + macOS 15+ Apple Silicon；开发 Windows 先行；macOS 两个风险点（AX 覆盖、WKWebView 透明 + CAMetalLayer 预览槽）提前 spike；**公开发布同一天** |
| P4 | v0.1 画幅 16:9；IR 预留画布比例参数 |
| P5 | v0.1 剪辑范围（Tier 1）：多轨时间轴（主画面 / 人像 / 音频波形 / 缩放胶囊 / 字幕块）、8 px 磁吸、播放头拆分、删除与波纹合拢、恒定变速、缩放与字幕块拖拽调时长、撤销/重做；右侧「属性 ↔ 文字稿改字联动」面板；MP4 / GIF / SRT 导出。关键帧、转场、BGM、花字、独立故事板视图后置 |
| P6 | 摄像头：4 种布局（画中画自动避让 / 固定角 / 纯人像 / 隐藏）+ 圆形/圆角/镜像/尺寸；自动避让为 baseline；AI 抠图 M4 |
| P7 | 缩放编辑：画布框选新增缩放 + 拉边调时长；手工改动锁定 `origin: user_manual`，重算不覆盖 |
| P8 | 字幕：时间轴改字/拉边/拆分/合并；屏幕词表纠错词高亮审阅（一键接受/还原）；底部居中双行 + 逐词高亮；硬字幕烧录 MP4 + 标准 SRT |
| P9 | 应用内**无 LLM BYOK**：本体只做本地 Whisper + 确定性词表校准；深度校对/翻译经外部 Agent |
| P10 | 首发界面语言 zh-CN + en，文案从第一天走 i18n |

## 2. 许可与合规

| ID | 决策 |
| --- | --- |
| L1 | 产品许可 `AGPL-3.0-only` + CLA（DCO + 个人 CLA 文本）；保留日后双重许可/商业化权利；`cargo deny` 白名单 + `cargo about` 生成 NOTICE |
| L2 | 100% 洁净室：不复制 OBS / Recordly / Cap 核心 / 闭源软件的代码、着色器、样式、资源 |
| L3 | 硬编硬解优先 OS 原生（Media Foundation / VideoToolbox）；FFmpeg 仅以严格 LGPL 动态库使用，CI 校验不含 `--enable-gpl` / `--enable-nonfree` / libx264 / libx265；软件回退用 OS 自带编码器 |

## 3. 技术路线

| ID | 决策 |
| --- | --- |
| T1 | Tauri 2 + 纯 Rust Core Workspace + wgpu 统一合成器 + React 19；不做 Swift 双语言 |
| T2 | 语义采集 = 点击/停留瞬间**点查询**（Windows `ElementFromPointBuildCache` / macOS `AXUIElementCopyElementAtPosition`），不挂桌面根监听、不做树快照；录后闲时原生 OCR 仅用于补词表 |
| T3 | E1（Windows UIA）、E2（macOS AX）在 M0 以独立 spike 验证；通过线：五类应用有名控件率 ≥80%、p95 <20 ms、Chrome/Electron 副作用可接受；<50% 启用预案 F3 |
| T4 | 预览通道待 E5'：判据 1080p60 稳定 ≥55 fps、拖拽 <35 ms、DPI/resize 对齐 ≤1 px、焦点与 IME 正常 |
| T5 | 解码帧上屏：M1 CPU 回读上传；零拷贝列 M4 |
| T6 | ASR = whisper.cpp（Windows Vulkan / macOS Metal）；模型首次使用下载 + sha256 固定 + 离线导入；默认 `small`，可选 `large-v3-turbo` |
| T7 | Agent：`lumen` 结构化 JSON CLI（`status / context / subtitles / plan validate / plan submit / frame / export`）+ 随仓 `SKILL.md`；MCP 为薄壳；两级 apply；双指纹；一步撤销 |
| T8 | 语义缩放三层降级：L1 控件框（占屏 ≤55%，小控件上提一层 + 12% 边距，1.15–2.2×）→ L2 点击居中 1.45× → L3 300 ms 内像素变化 >55% 或切窗则抑制 |
| T9 | 字幕排版 `cosmic-text`；随包 Noto Sans CJK（OFL） |
| T10 | 输入追踪：Windows `WH_MOUSE_LL`；macOS `NSEvent` + 轮询指针位置 |
| T11 | 播放：`cpal` 音频主时钟驱动视频跟随；P0/P1/P2 三级 DAG 调度；录制 GOP ≤1 s |

## 4. 工程模型

| ID | 决策 |
| --- | --- |
| I1 | IR v2：通用 `tracks`（main_video / camera / audio / zoom / subtitle / annotation / step）+ `materials`；所有时间字段 `i64` 微秒 |
| I2 | 可编辑 `steps`（点击分组 + 语义事件推导）；v0.1 用于章节与缩放分组 |
| I3 | `.lumenproj` v2：`project.json` + `manifest.json`（sha256 / schema_version / 生成器）+ `media/`（分片 MP4、独立音轨）+ `telemetry/*.jsonl`（定期刷盘）+ `transcript/` + `.cache/`；每轨 `origin_us` |
| I4 | 双指纹：`projectFingerprint` + `contextFingerprint`；字幕编辑 `expectedText` 比较并交换 |
| I5 | 源时间锚定投影：剪切/删除/变速只改主轨片段，其余轨道按纯函数重投影 |
| I6 | 命令核：`EditorSession` 四入口 `validate / commit / undo·redo / query_context`；`Transaction` 携带 `ApplyPolicy::Immediate | Proposal` |
| I7 | 量化红线：1080p60 预览 ≥55 fps；Scrubbing 呈现 <33 ms；预览/导出 SSIM ≥0.995；30 s 成片导出 <10 s；冷启动 <2 s；跨机同帧 SSIM ≥0.99；音画/遥测同步 <16 ms |
| I8 | 标准样例工程包：可重复生成的 30 s 1080p60 `.lumenproj`（主屏 + 1080p30 人像 + 48 kHz 中英混排口播 + `cursor.jsonl` + `semantic.jsonl`） |

## 5. 流程

| ID | 决策 |
| --- | --- |
| F1 | 基线锁定：Gemini v1.1 脚手架在 `prototype/spike-0-wgpu`；main 只承载共识文档与最终代码 |
| F2 | 原型隔离：E1 → `prototype/e1-uia-probe`，E5' → `prototype/e5-preview-channel`（worktree 在 `.scratch/worktrees/`）；结果写 `docs/research/` |
| F3 | 语义层预案：<50% 时保留启发式缩放、语义层降为尽力而为、定位去掉"语义化"；50–80% 按"尽力而为"继续 |
| F4 | 汇总流程：GLM 出 `-final` 第一稿 → Gemini 审 → 用户定稿；定稿前不写业务代码 |
| F5 | 计划纪律：M0 切片已细化；预览槽与语义采集切片待 E5' / E1 数据后细化 |

## 6. 明确不做（v0.1）
直播/推流、多场景、独占全屏、HDR、Linux、Win10/ARM64、Intel Mac；关键帧曲线、转场库、滤镜/调色轮、贴纸、花字；应用内 LLM/云账号/云分享；竖屏自动重构图（v0.2）；AI 抠像与提词器（M4）；独立故事板视图；SOP/剪映草稿导出；常驻 UIA/AX 树监听；云 ASR；第三方崩溃上报；任何第三方许可校验的绕过或研究。

## 7. 遗留假设（默认采用，可推翻）
- A1 崩溃报告：开源期本地 dump + 手动反馈；自动更新 Tauri updater（M4）
- A2 CLA 形式：DCO + 仓内个人 CLA 文本
- A3 Windows 主窗口不透明、仅 WebView 透明；wgpu 子窗口不带 `WS_CLIPSIBLINGS`（以 E5' 为准）
- A4 时间轴控件实现（Canvas / DOM / 库）在 M1 用 UI 原型对比后定
- A5 软件编码回退：MF 软件 H.264 MFT / VideoToolbox 软件编码器
- A6 语义事件字段取舍待 E1/E2 可用率数据

## 8. 待原型回填

| 原型 | 回答的问题 | 通过线 | 回填到 |
| --- | --- | --- | --- |
| E1 Windows UIA 点查询 | 有名控件率、延迟、副作用 | 见 T3 | T2 字段、F3 触发 |
| E2 macOS AX 点查询 | 同上（含 `AXManualAccessibility` 等待） | 同 E1 | T2、P3 |
| E5' 预览通道 | (a1) 子 HWND vs (b) WebGPU | 见 T4 | T4、ADR-0002 |

## 9. 外部阻塞项
- E2 与 macOS 预览槽 spike 需在 MacBook Air M5 上运行。
