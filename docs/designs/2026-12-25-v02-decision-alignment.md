# huanyu-lumen v0.2 — 决策对齐最终版

> **日期**：2026-12-25 · **前置基线**：v0.1 双端核心与双轴 Review 已合入 `main`（`475199d`）  
> **地位**：本文件为 `huanyu-lumen` v0.2 的唯一权威决策真相源，承接 [v0.1 决策对齐最终版](2026-12-21-decision-alignment-final.md) 并与其全部硬约束保持一致。  
> **关联计划**：[v0.2 垂直切片实现计划](../plans/2026-12-25-v02-implementation-plan.md)

---

## 1. 已定决策（D1–D10）

| ID | 决策项 | 最终决定 |
| --- | --- | --- |
| D1 | **v0.2 定位与唯一主卖点** | 以 **9:16 竖屏（1080×1920）与 1:1 方形（1080×1080）语义多画幅重排**为核心主卖点，同时闭环高频剪辑/预览短板与双端发版打包流水线。 |
| D2 | **规划与打磨节奏** | 直接收敛 v0.2 范围并拆垂直切片，在收尾阶段预留 1 个轻量「自用体验打磨」槽位承接实录痛点。 |
| D3 | **多画幅构图双模式** | `Canvas` 支持 `smart_crop`（非 16:9 默认，沿语义焦点不裁字裁剪填满主视觉区）与 `fit_card`（16:9 默认，完整横屏卡片居中留白）双模式切换，共用 `FrameComposer` 相机 UV 变换。 |
| D4 | **空闲段镜头策略** | `smart_crop` 在两次点击缩放之间的空白段采用**死区平滑跟随光标/最近焦点**（中央 ~50% 安全死区 + 弹簧平滑 + L3 切窗守卫），绝不反复拉回黑边条造成呼吸抽搐。 |
| D5 | **竖屏人像与字幕排版** | 保留现有 4 种摄像头布局，新增竖屏专属 **`split_top`**（上 35% 人像 + 下 65% 主屏；无摄像头素材自动退化为全主屏，16:9 下隐藏）；9:16 下字幕按窄画幅自适应换行并上移留出底部 ~15% 短视频平台 UI 安全区。 |
| D6 | **非破坏画布切换模型** | 单工程新增 `SetCanvasLayout` 事务（支持 Undo/Redo）切换 `aspect` / `framing_mode`；所有 `Zoom / Subtitle / Step / Annotation` 继续锚定源画面归一化坐标 + `SourceAnchor`，零副本复制，切回 16:9 无损还原。 |
| D7 | **v0.1 延后债纳入清单** | ① 预览端双音轨变速混音（与导出端共用重采样变速混音核心，零新依赖，预览 ≡ 导出）；② 时间轴字幕/步骤拖边（接通 IR 既有 `SetSubtitleRange` / `SetStepRange`，同步拆分 841 行 `src/Timeline.tsx`）；③ `lumen context` 补全屏幕词表（`semantic.jsonl` + OCR）与点击摘要；④ CI 补齐 `macos-release` DMG 流水线与 `docs/guides/macos-release.md`。 |
| D8 | **Schema 兼容性** | 保持 `.lumenproj` `SCHEMA_VERSION = 2` 向后兼容；v0.2 新增字段一律带 `#[serde(default)]`，v0.1 工程包无需迁移直接打开、编辑与导出。 |
| D9 | **双端发版与打包策略** | `.github/workflows/ci.yml` 新增 `macos-release`（`workflow_dispatch` 触发，对齐 `windows-release`；默认产出可本机安装测试的 DMG，配置 Apple 签名/公证 Secrets 时自动签名公证），延续 Windows + macOS 双端同日达标门禁。 |
| D10 | **v0.2 新增量化退出门禁** | 叠加在 v0.1 7 项红线之上：① 9:16（1080×1920@60fps）预览 ≡ 导出 `SSIM >= 0.995`、30s 硬编导出 `< 10s`；② CI 双向跨端 `SSIM >= 0.99` 覆盖 9:16 金图；③ v0.1 原始工程包向后兼容回归全绿；④ 预览双音轨 + 字幕/步骤拖边契约测试全绿且 `Timeline.tsx` 拆分后无新超 400 行前端热点。 |

---

## 2. 明确不做（v0.2 Out-of-Scope）

- 不接回 `zero_copy_dx12` 到实时解码路径（隔离历史 `0xC0000005` 驱动风险，留作独立硬件实验）；
- 不接入 `tauri-plugin-updater` 线上托管服务端点与 `latest.json` 分发基础设施；
- 不做薄 stdio MCP Server、不做 `lumen subtitles generate`（保持 CLI 零模型下载副作用）；
- 不做 WSOLA 保调时间拉伸、自由拖拽分屏分隔线、`split_bottom`，或按画幅维护多套独立轨道副本；
- 维持 v0.1 全部红线：零应用内 LLM BYOK、100% 洁净室、许可白名单（`AGPL-3.0-only` + 宽松第三方依赖 + LGPL FFmpeg）、全链路 `TimeUs(i64)` 微秒与 `SourceAnchor`。

---

## 3. 遗留假设

1. v0.1 收口改动与本轮 v0.2 文档提交前先保持工作树职责清晰，v0.2 实现切片一律在独立 `git worktree` + fresh 上下文窗口推进；
2. 9:16 / 1:1 实机 30s 硬编 `< 10s` 门禁在 Windows 11 与 macOS M5 双机分别实测验证，CI 无头环境持续运行 16:9 与 9:16 双向 `SSIM >= 0.99` 回归。
