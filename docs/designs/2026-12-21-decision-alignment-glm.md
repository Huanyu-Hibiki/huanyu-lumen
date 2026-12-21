# huanyu-lumen — 决策对齐摘要（GLM 5.4，2026-12-21）

> 由 `grilling` 两轮访谈收敛而来，是 [架构设计 GLM 版](2026-12-21-architecture-design-glm.md) 的决策基线。与 Gemini v1.1（位于分支 `prototype/spike-0-wgpu`）并列，供汇总。用户已于 2026-12-21 确认共识。
> 标注：【裁决】= 用户明确选择；【原型】= 已决定转原型实证，结论回填本文件。

## 1. 已定决策

### 产品与范围
| ID | 决策 | 来源 |
| --- | --- | --- |
| P1 | 产品名 `huanyu-lumen`，工程包后缀 `.lumenproj` | Gemini v1.1，用户默认接受 |
| P2 | 定位：跨平台智能录屏与剪辑器；差异化 = 语义采集驱动的"不裁字"缩放 + 屏幕上下文字幕校准 + 开放工程与 Agent 协议；面向泛创作者、优先开发者/技术教程 | 研究报告 + 用户决策 3 |
| P3 | **同一天发布** Windows 11 x64 与 macOS 15+ Apple Silicon；开发 Windows 先行；macOS 两个风险点提前 spike（AX 覆盖率、WKWebView 透明 + CAMetalLayer 预览槽） | 【裁决】R1-Q1(a) |
| P4 | 首发剪辑范围 = Tier 1：多轨时间线（主画面/摄像头/麦克风/系统声/字幕/缩放轨）、磁吸/分割/波纹删除/撤销重做、预览播放器、字幕（ASR、词级编辑、时间微调、8–10 套样式预设）、缩放增删改、恒定变速、画幅 16:9/9:16/1:1、标记；导出 MP4/SRT/GIF。关键帧、转场、BGM、花字进 Tier 2 | 【裁决】R1-Q2 |
| P5 | 首发只做"转写文本轨 + 按词剪切/删停顿"；独立故事板视图后置 | 【裁决】R1-Q3 |
| P6 | 摄像头自动避让 = baseline 功能，不作卖点 | 【裁决】R1-Q8 |

### 许可与商业
| ID | 决策 | 来源 |
| --- | --- | --- |
| L1 | 产品许可 `AGPL-3.0-only` + CLA（保留日后双重许可/商业化的权利）；`cargo deny` / `cargo about` 校验依赖白名单 | 【裁决】R1-Q4 |
| L2 | 100% 洁净室：不复制 OBS / Recordly / Cap 核心 / 闭源软件的代码、着色器、样式、资源 | Gemini 合规边界，沿用 |
| L3 | 硬编硬解优先 OS 原生（Media Foundation / VideoToolbox）；FFmpeg 仅以严格 LGPL 动态库使用，禁止 `--enable-gpl` / `--enable-nonfree` / libx264 / libx265；软件回退用 OS 自带软件编码器 | Gemini ADR-0005，沿用 |

### 核心技术路线
| ID | 决策 | 来源 |
| --- | --- | --- |
| T1 | Tauri 2 + 纯 Rust Core Workspace + wgpu 统一合成器 + React 19 UI；不做 Swift 双语言 | Gemini ADR-0001/0002，用户决策 4 |
| T2 | 语义采集 = **点击/停留瞬间的点查询**（Windows `ElementFromPointBuildCache` / macOS `AXUIElementCopyElementAtPosition`，取 Name / ControlType / BoundingRectangle / IsPassword / ProcessId，向上取 1–2 层祖先）；不挂桌面根监听、不做树快照；OCR 仅在点击时刻对控件区域做 | 【裁决】R1-Q5 |
| T3 | 语义层在 M0 用独立 spike 验证（E1 Windows UIA、E2 macOS AX），不进产品代码 | 【裁决】R1-Q6 |
| T4 | 预览通道转原型 E5'：(a) 原生子表面 + 透明 WebView 优先，(b) WebView 内 WebGPU 备选，(c) 现状 IPC 字节仅留给金图测试 | 【裁决】R1-Q9 【原型】 |
| T5 | 解码帧上屏：M1 先 CPU 回读上传，零拷贝（MF/VideoToolbox → D3D11/Metal 外部纹理）列 M4 | 【裁决】R1-Q10 |
| T6 | ASR = whisper.cpp（Windows Vulkan / macOS Metal）；模型首次使用时下载 + sha256 固定 + 支持离线导入；默认 `small`，可选 `large-v3-turbo` | 【裁决】R2-Q5 |
| T7 | Agent 协议 = 两级 apply（纯文本可逆操作立即生效可撤销；动时间线/画面的进待审提案）；`lumen-cli` 与 MCP server 共用同一命令核；M2 交付 | 【裁决】R2-Q4 |

### 工程模型
| ID | 决策 | 来源 |
| --- | --- | --- |
| I1 | IR 改为通用 `tracks: Vec<Track>`（kind：main_video / camera / audio / zoom / subtitle / annotation / step）+ `materials`；所有时间字段 `i64` 微秒 | 【裁决】R1-Q11 |
| I2 | IR 增加**可编辑的 `steps`**（由点击 + 语义事件推导）；首发用于章节与缩放分组，SOP 导出后置 | 【裁决】R1-Q7 |
| I3 | `.lumenproj` 增加 `manifest.json`（sha256 + schema_version + 生成器版本）、录制期分片 MP4、轨道 sidecar 定期刷盘、每轨起点偏移 | 【裁决】R1-Q12 |
| I4 | 双指纹 = `projectFingerprint` + `contextFingerprint`；字幕编辑加 `expectedText` 比较并交换 | 【裁决】R1-Q12 |
| I5 | 源时间锚定投影：剪切/删除/变速只改主轨片段，缩放/字幕/遥测按纯函数重投影 | Gemini ADR-0003，沿用 |
| I6 | 首发界面语言 zh-CN + en，文案从第一天走 i18n | 【裁决】R2-Q6 |

### 流程
| ID | 决策 | 来源 |
| --- | --- | --- |
| F1 | ~~基线提交锁定 Gemini v1.1~~ → 已由用户以分支 `prototype/spike-0-wgpu`（`9b86176`）完成隔离；main 只承载共识后的文档与最终代码 | 【裁决】R2-Q1(a)，2026-12-21 17:25 完成 |
| F2 | 原型 E1（Windows UIA 命中率）与 E5'（预览通道）先行，隔离在独立目录 / 分支，结果写 `docs/research/`；E2 与 macOS 预览槽 spike 写成跨平台 crate，由用户在 Mac 上运行 | 【裁决】R2-Q2 |
| F3 | 语义层不过线的预案：五类应用有名控件率 <50% 时保留启发式缩放、语义层降为尽力而为的增强、定位去掉"语义化"；50–80% 按"尽力而为"继续不改定位 | 【裁决】R2-Q3 |
| F4 | 两模型协作：GLM 只新增 `-glm` 后缀的设计/计划文件，不改 Gemini 文件；冲突点由用户裁决后由一方统一修订并写 ADR | 【裁决】R1-Q13 |
| F5 | M0 出口 = 基线提交完成 + 许可改为 AGPL-3.0-only + IR v2 测试绿 + E1/E5' 有量化结论 + macOS 两项 spike 完成或已排期；交付顺序：设计文档先落盘（两处标注待原型），任务规划等 E1/E5' 数据 | 【裁决】R2-Q7 |

## 2. 明确不做（Out-of-Scope）
- 直播/推流、多场景切换、游戏独占全屏捕获、HDR、Linux、Windows 10 / ARM64、Intel Mac。
- 首发不含：关键帧、转场、BGM、花字/文字模板、独立故事板视图、SOP 文档导出、剪映草稿导出（新版草稿正文加密，互通脆弱；需要时走 OTIO）。
- 常驻的 UIA/AX 树监听、桌面级语义快照、云 ASR、第三方崩溃上报（开源期）。
- 绕过或研究任何第三方软件的许可校验。

## 3. 遗留假设（默认采用，可随时推翻）
- A1 崩溃报告：开源期不做第三方上报，仅本地 dump + 用户手动反馈；自动更新用 Tauri updater（minisign），M4。
- A2 CLA 形式：DCO（`Signed-off-by`）+ 仓内个人 CLA 文本；GitHub 阶段再加 Action 检查。
- A3 输入追踪：Windows 用 `WH_MOUSE_LL`；macOS **不用 rdev**（其 CGEventTap 需辅助功能权限且无权限时静默丢事件），改用 `NSEvent` 全局监听鼠标按键（实测无需权限）+ 轮询指针位置。
- A4 Windows 主窗口保持不透明、仅 WebView 透明（避免 DWM blur-behind 与长期透明窗口的已知 bug），wgpu 子窗口不带 `WS_CLIPSIBLINGS`——以 E5' 实测为准。
- A5 时间轴控件实现（Canvas / DOM / 第三方库）留到 M1 用 UI 原型对比后定。
- A6 软件编码回退：Windows 用 Media Foundation 自带软件 H.264 MFT，macOS 用 VideoToolbox 软件编码器。

## 4. 待原型回填
| 原型 | 回答的问题 | 通过线 | 回填到 |
| --- | --- | --- | --- |
| E1 Windows UIA 点查询 | 五类应用有名控件率、查询延迟、Chrome/Electron 副作用 | ≥80% 有名控件、p95 <20 ms、副作用可接受 | T2 字段取舍、F3 预案触发 |
| E2 macOS AX 点查询 | 同上（含 `AXManualAccessibility` 处理 Electron 的等待时间） | 同 E1 | T2、P3 |
| E5' 预览通道 | (a) 原生子表面 vs (b) WebGPU-in-WebView：1080p60 帧率/CPU/GPU、DPI 切换、resize、输入焦点、IME | 1080p60 稳定 ≥55 fps、拖拽延迟 <35 ms、对齐误差 ≤1 px | T4、ADR-0002 修订 |

## 5. 外部阻塞项
- E2 与 macOS 预览槽 spike：需要在 MacBook Air M5 上运行（跨平台 crate 由 E1/E5' 一并提供，用户在 Mac 上 `cargo run`）。
- F1 基线锁定已完成（`prototype/spike-0-wgpu` @ `9b86176`），无阻塞。
