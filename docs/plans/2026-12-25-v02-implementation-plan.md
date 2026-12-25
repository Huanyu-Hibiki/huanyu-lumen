# huanyu-lumen v0.2 — 垂直切片实现计划

> **日期**：2026-12-25 · **档位**：**L3**（跨 IR / 渲染 / 媒体 / 前端 / CI 双端同日达标）  
> **唯一输入依据**：[v0.2 决策对齐最终版](../designs/2026-12-25-v02-decision-alignment.md)（D1–D10） · [CODING_STANDARDS.md](../CODING_STANDARDS.md)  
> **执行铁律**：每片在**全新上下文窗口**按 `tdd`（Pre-agreed Seam 红绿循环）实现；并发改同仓必用独立 `git worktree`；同一前提连修 2 轮失败立刻停手转 `bug-fix`；全片合流后执行独立双轴 `code-review` 并跑唯一一次完整门禁。

---

## 1. 垂直切片依赖图（DAG）

```mermaid
flowchart LR
    V21["V2-1 IR v2 多画幅契约\n& 统一布局几何纯核"] --> V22["V2-2 smart_crop 焦点追踪器\n(语义焦点 + 死区光标 + L3 守卫)"]
    V21 --> V23["V2-3 FrameComposer 多画幅渲染\n(9:16/1:1 · split_top · 竖屏安全字幕)"]
    V22 --> V23
    V23 --> V24["V2-4 工作台画布切换 UI\n& 预览槽逆变换 + 9:16 导出"]

    V25["V2-5 预览≡导出统一双音轨\n变速混音引擎"]
    V26["V2-6 Timeline.tsx 模块拆分\n+ 字幕/步骤拖边交互"]
    V27["V2-7 lumen context 补齐\n屏幕词表与点击摘要"]

    V24 --> V28["V2-8 macOS DMG 发布流\n& v0.2 双端 9:16 退出门禁"]
    V25 --> V28
    V26 --> V28
    V27 --> V28
```

> **第一批可并行 Frontier（现在即可分 4 个独立 `git worktree` 并行启动）**：`V2-1`、`V2-5`、`V2-6`、`V2-7`（四者修改面互不交叉，零合并冲突）。

---

## 2. 切片契约与测试接缝（Pre-agreed Test Seams）

### V2-1 — IR v2 多画幅契约 & 统一布局几何纯核（`lumen-ir`）
- **Blocked by**：无（第一批 Frontier）。
- **接口与不变量**：
  - `Canvas` 新增可选字段 `framing_mode: FramingMode`（`FitCard` | `SmartCrop`，`#[serde(default)]` 在缺省时按 `aspect` 自动推导：`16:9` → `FitCard`，`9:16`/`1:1` → `SmartCrop`），保持 `SCHEMA_VERSION = 2` 向后兼容；
  - `VALID_CAMERA_LAYOUTS` 扩展 `"split_top"`（仅竖屏生效，16:9 或无摄像头素材时在求值期确定性退化，不破坏原字段）；
  - 新增 `Command::SetCanvasLayout { aspect, framing_mode }`（走 `ApplyPolicy::Proposal` 或 GUI 一步撤销，同步归一标准画布尺寸 `1920×1080` / `1080×1920` / `1080×1080`）；
  - **深模块收敛（消除 `lumen-render/geometry.rs` 与 `src-tauri/preview_layout.rs` 的几何重复）**：在 `lumen-ir` 暴露单一纯函数接缝 `resolve_stage_layout(canvas, video_aspect, camera_layout, has_camera) -> StageLayout`，统一输出主屏卡片 UV 框、人像分屏/画中画框、以及字幕安全区底边距与最大换行宽度。
- **Pre-agreed Test Seam**：`EditorSession::commit(SetCanvasLayout)` + `resolve_stage_layout` 纯函数契约 + v0.1 原始 `project.json` 字面量反序列化/重序列化快照测试。
  - *能抓什么*：v0.1 工程包破坏性反序列化、非法画幅/布局逃逸、Undo 后画布未还原、渲染与前端坐标映射几何漂移。
  - *会漏什么*：GPU 采样像素误差（由 V2-3 抓）。

---

### V2-2 — `smart_crop` 焦点追踪纯核（`lumen-ir`）
- **Blocked by**：`V2-1`。
- **接口与不变量**：
  - 在 `lumen-ir` 提供纯函数接缝 `eval_reframe_viewport(ir, cursor_track, material_id, source_us, stage_layout) -> ViewportCrop`；
  - 有活跃 `Zoom` 片段（`UserManual` 优先于 `SemanticAuto`）时：以目标焦点框为中心计算不裁字视口裁剪区域并平滑过渡；
  - 无缩放空闲段：以**中央 ~50% 安全死区**平滑跟随光标/最近点击焦点，遇 L3 切窗/大画面切换事件时抑制追随并平稳过渡至安全视口，绝不拉回黑边条抽搐；
  - 全部边界坐标夹紧在 `[0, 1]` 内，保证任意源分辨率与目标比例下裁剪框面积非空、零越界采样。
- **Pre-agreed Test Seam**：`eval_reframe_viewport` 确定性时间序列断言 + `proptest`（任意光标轨迹/缩放叠加/切窗序列下裁剪框越界率 = 0、死区内位移 = 0、帧间速度有界）。
  - *能抓什么*：竖屏裁字越界、空闲段抖动抽搐、`user_manual` 焦点被覆盖、非有限浮点。
  - *会漏什么*：真实录屏观感节奏（由 V2-8 自用验收确认）。

---

### V2-3 — `FrameComposer` 多画幅渲染、竖屏分屏与安全字幕（`lumen-render` + `lumen-export`）
- **Blocked by**：`V2-1`, `V2-2`。
- **接口与不变量**：
  - `FrameComposer` 全部 6 个 Pass 改消费 `lumen_ir::resolve_stage_layout` + `eval_reframe_viewport`，删除旧的孤立 `card_rect_uv` 副本；
  - `card.wgsl` / uniform 支持 `smart_crop` 视口 UV 窗口与 `fit_card` 完整卡片；
  - `webcam_pass` 支持 `split_top`（上 35% 圆角/满幅人像 + 下 65% 主屏，无摄像头自动退化全主屏）；
  - `subtitle_pass` / `cosmic-text` 消费 `StageLayout` 的安全宽与底部安全距（9:16 距底 ~15% 避开短视频平台 UI 遮挡）；
  - `lumen-export` 编码器按 `Canvas.width × Canvas.height` 输出 1080×1920 / 1080×1080 偶数尺寸硬编 MP4（Win MF / Mac VideoToolbox 同步验证）。
- **Pre-agreed Test Seam**：`OffscreenHeadlessHost` 多画幅离屏金图测试（16:9 / 9:16 `smart_crop` / 9:16 `fit_card` / 9:16 `split_top` / 1:1）+ 9:16 预览帧 ≡ 导出帧 `SSIM >= 0.995`。
  - *能抓什么*：着色器宽高比拉伸、竖屏人像/字幕重叠或越界、9:16 硬编 stride/色偏、预览与导出像素分叉。
  - *会漏什么*：前端交互拖拽对齐与实机 30s 吞吐（由 V2-4 / V2-8 抓）。

---

### V2-4 — 工作台画布切换 UI、预览槽逆变换与 9:16 导出联动（`src-tauri` + `src/`）
- **Blocked by**：`V2-3`。
- **接口与不变量**：
  - `src-tauri/src/preview_layout.rs` 删除重复的 `card_uv_bounds`，改调 `lumen_ir::resolve_stage_layout` + `eval_reframe_viewport`，保证 9:16 `smart_crop` / `split_top` 下画布框选缩放与标注拖拽与渲染像素 1:1 往返精确对齐；
  - 预览槽 `fit_stage` 动态读取当前 `Canvas.width / Canvas.height` 比例（不再硬编码 16:9），切换画幅后原生预览层遵循「几何与显隐解耦」铁律平滑重排；
  - 顶部工作栏新增画幅切换（`16:9 / 9:16 / 1:1`）与构图切换（`智能跟随裁剪 / 完整横屏卡片`），竖屏时在人像布局列表展示 `上下分屏`；全部文案双语落 `src/i18n.ts`（`zh-CN` / `en` 对称）。
- **Pre-agreed Test Seam**：`preview_layout` 9:16/1:1/split_top 双向 UV 往返单测 + Tauri 命令契约测试（切 9:16 → 框选缩放 → Undo → 切回 16:9 校验原坐标无损）+ `xtask check-guardrails`（i18n 对称）。
  - *能抓什么*：竖屏预览槽比例错位、画布点击/标注坐标偏斜、切换画幅破坏原 16:9 数据、漏译键。
  - *会漏什么*：双端混 DPI 窗口缩放实机手感（V2-8 手工核验）。

---

### V2-5 — 预览 ≡ 导出统一双音轨变速混音引擎（`lumen-media` + `lumen-export` + `src-tauri`）
- **Blocked by**：无（第一批 Frontier）。
- **接口与不变量**：
  - 将 `lumen-export` 现有双音轨（`MicAudio` + `SystemAudio`）按 `origin_us` 对齐、`gain_db` / `muted`、与片段 `speed` 重采样混音的纯 PCM 逻辑下沉为共享单一接缝（`lumen-media`），零新增第三方依赖；
  - `src-tauri/src/playback.rs`（`AudioClock`）与 `lumen-export/src/export_audio.rs` 共用该混音器；改 `SetSpeed` / 删除片段 / 静音或调增益后，预览时钟同步重建并保持原播放位置，音画同步误差 `< 16ms`。
- **Pre-agreed Test Seam**：共享混音器确定性 PCM 单测（双音轨不同 `origin_us` + `0.5x/2.0x` 变速 + 单轨静音 + 削波软限幅）+ 预览缓冲与导出 PCM 逐样本一致性断言。
  - *能抓什么*：预览只播单轨、变速后音画脱节或静音、增益溢出爆音、预览与导出听感分叉。
  - *会漏什么*：长片大内存峰值（附带 60s 双轨缓冲内存上限断言）。

---

### V2-6 — `Timeline.tsx` 模块拆分 + 字幕/步骤拖边交互（`src/`）
- **Blocked by**：无（第一批 Frontier）。
- **接口与不变量**：
  - 先按深模块边界拆分 841 行的 `src/Timeline.tsx`（轨道渲染子组件与纯交互计算移至 `timelineLogic.ts` / 聚焦子文件，确保所有新建/拆分 `.tsx`/`.ts` 控制在 `<= 400` 行内）；
  - 字幕块与步骤块左右边缘增加拖动手柄，复用 8 px 磁吸与 `window` 级拖拽取消机制，释放时调用既有 Tauri 命令 `timeline_set_subtitle_range` / `timeline_set_step_range`（不新增重复后端命令），并做好最小有效时长与边界夹紧。
- **Pre-agreed Test Seam**：`timelineLogic.test.ts` 纯函数手势单测（左/右拖边、8 px 磁吸、反向越界夹紧、变速片段源时间反算）+ `npm test` + `npm run build` + `npx tsc --noEmit`。
  - *能抓什么*：变速下源时间换算错位、拖出负时长或 NaN、拆分重构引入既有拖拽/拆分回归。
  - *会漏什么*：高刷新屏实际拖拽手感（V2-8 实机自用确认）。

---

### V2-7 — `lumen context` 补齐屏幕词表与点击摘要（`lumen-ir` + `lumen-cli` + `skills/`）
- **Blocked by**：无（第一批 Frontier）。
- **接口与不变量**：
  - 严守 `lumen-ir-pure-deps`（`lumen-ir` 零文件 I/O）：在 `lumen-ir` 定义只读摘要结构（`ScreenTermSummary`、`ClickSummary`），由 `lumen-cli` 在包加载边界读取 `telemetry/input.jsonl`、`telemetry/semantic.jsonl` 与 OCR 词表注入 `context` JSON 输出（支持按 `timeline_range` 过滤、密码字段严禁泄漏）；
  - 同步更新随仓 `skills/huanyu-lumen/SKILL.md` 中的 `context` schema 说明与 `lumen status` 能力位。
- **Pre-agreed Test Seam**：`lumen-cli` 黑盒集成测试（对含遥测/词表的标准样例包跑 `lumen context`，断言输出含非空 `screen_terms` 与 `clicks`、脱敏密码项被过滤、`--timeline-range` 精确裁剪，且 `xtask check-guardrails` IR 纯度 0 报错）。
  - *能抓什么*：CLI schema 漂移、密码遥测泄露、意外把 `std::fs` 带入 `lumen-ir`。
  - *会漏什么*：外部 Agent 实际消费效果（用随仓 `SKILL.md` 做一次真实端到端干跑校验）。

---

### V2-8 — `macos-release` DMG 流水线、自用打磨槽位与 v0.2 双端退出门禁
- **Blocked by**：`V2-4`, `V2-5`, `V2-6`, `V2-7`。
- **交付范围**：
  - `.github/workflows/ci.yml` 新增 `macos-release`（`workflow_dispatch` 触发，默认产出 DMG，配齐 Apple Secrets 时自动签名公证），落盘 `docs/guides/macos-release.md`；
  - `xtask cross-ssim` 与 CI 双向互开作业增加 **9:16 竖屏金图**（Win⇄Mac `SSIM >= 0.99`）；
  - 预留轻量「自用体验打磨」槽位：双端实录 1 条真实技术教程并导出一横一竖，收敛暴露出的真实小痛点；
  - 补齐 v0.1 原始 `.lumenproj` 夹具向后兼容回归测试，并将双端 9:16（1080×1920@60fps）30s 导出 `< 10s` 与 `SSIM >= 0.995` 实测报告写入 `docs/research/2026-12-25-v02-exit-gates.md`。
- **Pre-agreed Test Seam**：完整门禁命令集 + 9:16/16:9 双向 `cross-ssim` + `LUMEN_DIAG_EXPORT=1`（9:16 模式）+ `LUMEN_DIAG_COLDSTART=1`。

---

## 3. 上下文与验证控频契约
- **隔离执行**：每个切片在全新上下文窗口 + 独立 `git worktree` 中按 `tdd` 推进；仅喂入本计划对应切片契约与一手源码路径，不带历史会话噪音。
- **验证节奏**：编码途中仅跑 `cargo clippy` / `npx tsc --noEmit`；每片收口跑对应 crate/模块快测；同一前提连修 2 轮挂立刻停手转 `bug-fix`。
- **收尾合并检查单（L3 强制）**：
  1. 核对 `git diff` 无越界、无遗留调试日志、新拆 Rust/ObjC/TS 文件 `<= 400` 行；
  2. 在独立 fresh 上下文执行双轴 `code-review`（Spec 合规 vs Standards + 6D + Fowler）并闭环全部 Must Fix；
  3. 跑通唯一一次完整门禁：`cargo fmt --all --check` + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo deny check` + `cargo xtask check-guardrails` + `npm run build` + `npm test` + `cargo test --workspace` + 双端 9:16 导出与跨端 SSIM 实测；
  4. 收尾执行 `retro`，沉淀新教训至 `CODING_STANDARDS.md` 与 `agent-kit` 复利池。
