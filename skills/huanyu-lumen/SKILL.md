---
name: huanyu-lumen
description: "Operate local huanyu-lumen screen-recording edit projects (.lumenproj) through the `lumen` JSON CLI: read context, submit edit proposals (ripple cuts, zooms, step titles), proofread subtitles with compare-and-swap text edits, compose frames for visual QA, and export MP4. 用 lumen 命令行读取工程上下文、提交剪辑提案、校对字幕、抽帧质检并导出成片；提到 huanyu-lumen 或 .lumenproj 工程时使用，不用于直接修改工程包文件。"
metadata:
  version: 0.1.0
  minAppVersion: 0.1.0
---

# huanyu-lumen

通过 `lumen` 命令行操作 `.lumenproj` 工程。**你负责理解内容和做判断，命令行负责读写工程、校验和执行。** 命令行把结果写成一个 JSON 信封：成功 `{"ok":true,"data":…}`，失败 `{"ok":false,"error":{"code","message",…}}`，退出码 0/1。错误码是稳定契约；`message` 是给人看的。

本版 Skill 覆盖 M2 能力面：**context / plan validate+submit / subtitles get+apply / frame / export**。录制、素材导入、章节、旁白、翻译尚不存在——不要尝试，也不要向用户承诺。

## 开始前

1. 构建并定位 CLI（仓库根目录）：
   ```sh
   cargo build -p lumen-cli
   LUMEN=./target/debug/lumen        # Windows: ./target/debug/lumen.exe
   ```
2. 确定工程路径：`.lumenproj` 是一个**目录**（用户给出即用；未给时请用户提供，CLI 不做工程搜索）。
3. 每次会话先跑 `$LUMEN status` 核对 `data.cli.version` 与 `data.capabilities`；能力位为 false 的命令不要调用。
4. 失败时读 `error.code`：同一命令失败两次就停下，把 `message` 转告用户。
   - `PACKAGE_NOT_FOUND` / `PACKAGE_ERROR`：路径不存在或工程损坏；请用户确认，不要重试。
   - `STALE_PROJECT_FINGERPRINT` / `STALE_CONTEXT_FINGERPRINT`：工程在你读取后已被修改（用户改过，或你刚落地过一次 Immediate 修改）。**重新 `context` 取新指纹后重建方案**，不要把旧指纹贴进新方案。
   - `STALE_TEXT`：字幕 CAS 失配。`error.actual` 是最新文本——基于它改写后重试，不要凭记忆盲改。
   - `PROPOSAL_PENDING`：包里已有一个待审提案。等用户在 App 审阅条里应用或拒绝后再提交。
   - `INVALID_PLAN` / `INVALID_EDITS` / `INVALID_COMMAND` / `INVALID_ARGUMENT`：你的输入写错了，修正后重试。
   - `IMMEDIATE_NOT_ALLOWED`：该命令改动时间轴或画面，必须走 Proposal。
   - `FRAME_OUT_OF_RANGE`：抽帧时刻超出成片时长；先看 `context.timeline_duration_us`。

## 共同规则

- **绝不直接读写工程目录内的文件**（`project.json` / `manifest.json` / `media/` / `telemetry/`），一律经 `lumen`。
- 修改走两级 apply（决策 T7）：
  - **Proposal**（默认）：改动时间轴或画面的命令（剪切、缩放、步骤、删停顿）。`plan submit` 把提案写入包内 `proposal/pending.json`，返回 `status:"staged"`——**不要说"已剪好"**，要说"已提交，等你在 huanyu-lumen 审阅条里确认"。用户点「应用」后才生效（恰好一个撤销步），点「拒绝」则丢弃。
  - **Immediate**：仅字幕改字、步骤改名这类纯文本修改。返回 `status:"applied","auto_applied":true` 表示已生效；撤销在 App 内进行（Ctrl+Z / 撤销按钮）。CLI 无 headless 撤销。
- 提交前必须先 `plan validate`；校验不过就修正再校验，不要跳过。`plan validate` 只检查你提交的条目，不能发现漏写进方案的删减。
- 任何一次落地（Immediate 生效或审阅应用）都会改变 `project_fingerprint`。**落地后继续工作前重新取 `context`**。
- 大输出（context / subtitles）加 `--out <文件>` 落盘后读文件；`--out` 目标已存在会直接覆盖，自选新文件名。`context` 可选 `--timeline-range <start_us>:<end_us>` 同时按成片时间裁剪 `items`、`screen_terms` 与 `clicks`；标记为 `is_password: true` 的语义记录会整条剔除，绝不输出密码控件名、值或词表。
- 时间字段一律微秒（`*_us`）；`frame` 的 `--output-ms` 按架构契约用毫秒。

## 命令参考

| 命令 | 用途 | 关键返回 |
| --- | --- | --- |
| `status` | 版本与能力位 | `cli.version` · `capabilities`（含 `context_telemetry`） |
| `context <proj> [--timeline-range <start_us>:<end_us>] [--out <f>]` | 只读快照：双指纹、成片时长、缩放/字幕/步骤条目投影、脱敏屏幕词表与点击摘要 | `project_fingerprint` · `context_fingerprint` · `timeline_duration_us` · `items[]` · `screen_terms[]`（`source_us`/`timeline_us`/`terms`）· `clicks[]`（`id`/`source_us`/`timeline_us`/`u`/`v`/`control_name`）· `pending` |
| `plan validate <proj> <plan.json>` | 校验提案（不写工程） | `valid:true` 或错误信封 |
| `plan submit <proj> <plan.json>` | 提交提案 | Immediate → `status:"applied"`；Proposal → `status:"staged","proposal_id"` |
| `subtitles get <proj> [--out <f>]` | 字幕工作副本（词级时间戳、置信度、`corrected_from`） | `cues[]` |
| `subtitles apply <proj> <edits.json>` | 批量改字（每条 `expected_text` CAS） | `applied` 条数 |
| `frame <proj> --output-ms <ms> --out <png>` | 同源 wgpu 合成一帧成片画面（含缩放与硬字幕） | `width`/`height`/`bytes` |
| `export <proj> --out <mp4> [--bitrate-bps <bps>]` | 导出整条已剪时间轴 | `duration_us` · `frames` · `ssim_frame0` · `encoder_backend` |

`plan.json` 结构（`Transaction`，与 IR 契约一致）：

```json
{
  "policy": "proposal",
  "expected_project": "sha256:…",
  "expected_context": "sha256:…",
  "summary": "一句话说明",
  "commands": [
    { "kind": "ripple_delete_range", "timeline_range": [3600000, 9200000] },
    { "kind": "set_step_title", "step_id": "p1", "new_title": "部署" },
    { "kind": "upsert_zoom", "segment": { "…": "见 IR v2 §5.2" } }
  ]
}
```

`subtitles apply` 的 `edits.json`：

```json
{
  "expected_project": "sha256:…",
  "edits": [
    { "cue_id": "u2", "expected_text": "点击Deploy按钮部暑应用吧", "new_text": "点击Deploy按钮部署应用吧" }
  ]
}
```

## 任务导航

| 用户要什么 | 走哪节 |
| --- | --- |
| 剪掉口误/停顿，或调整缩放、步骤名 | 精剪提案 |
| 改字幕错词、专有名词 | 字幕校对 |
| 画面质检（确认缩放对准、字幕在画面内） | 抽帧质检 |
| 导出成片 | 导出 |

### 精剪提案

1. `$LUMEN context <proj> --out ctx.json`，读 `items[]` 与两份指纹。
2. 写 `plan.json`：把可执行修改写成 commands（`ripple_delete_range` / `upsert_zoom` / `set_step_title` / `set_step_range` / `move_segment` / `set_speed`）。语义判断用 Source 时间；`ripple_delete_range` 用成片时间。
3. `$LUMEN plan validate` → 修正所有拒绝项 → `$LUMEN plan submit`（只提交一次）。返回 `staged` 即等待审阅，不要轮询、不要代用户点确认。
4. 用户应用后如需继续，重新取 `context` 再做下一步。

### 字幕校对

1. `$LUMEN subtitles get <proj> --out subs.json`，通读 `cues[]`：错字看词置信度（低置信词优先核）、专有名词对照屏幕词表（`context` 内 `corrected_from` 有溯源标记）。
2. 写 `edits.json`，**每条 `expected_text` 原样复制 `text`**；拿不准的词先 `frame` 抽帧核对屏幕原文，不要凭猜测改写原话。
3. `$LUMEN subtitles apply`；`STALE_TEXT` 时按 `error.actual` 重新改写。批次是原子的：一条失配，整批不落。
4. 应用后用 `subtitles get` 复核已改条目，汇报实际生效数。

### 抽帧质检

在关键节拍（缩放进入/退出、字幕切换、导出前抽查）运行 `$LUMEN frame <proj> --output-ms <毫秒> --out <png>` 并亲眼核对：缩放没裁字、字幕没越界、无意外弹窗。`frame` 渲染的是**已生效**的工程状态；已提交待审的提案不在画面里。

### 导出成片

1. 确认没有待审提案（`context` 的 `pending` 为 null，或用户已应用）。
2. `$LUMEN export <proj> --out <成片.mp4>`；默认 24 Mbps，可用 `--bitrate-bps` 调整。
3. 用 `duration_us` 与用户预期核对时长；需要画面抽查按「抽帧质检」处理。

## 能力边界（M2 现状）

- 无录制、无素材导入、无章节、无旁白、无翻译——这些需求请用户在 App 内完成或明确告知尚不支持。
- 应用内不提供 LLM API Key（零 BYOK，ADR-0004）：深度校对与翻译由你（外部 Agent）经本 CLI 完成，`subtitles get/apply` 就是入口。
- 撤销只存在于持有会话的 App / 审阅条内；CLI 是无状态的，落地后的修改请通过反向提案或 App 内撤销回退。
