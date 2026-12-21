# huanyu-lumen 领域通用语言（GLOSSARY）

> 全仓代码、Schema、UI 与文档统一使用以下标准词；**严禁**混用「禁用别名」列出的称呼。
> 真相源：[`docs/designs/2026-12-21-architecture-design-final.md`](docs/designs/2026-12-21-architecture-design-final.md) §2。

| 标准词 | 概念定义（不含实现类名） | 禁用别名（Avoid） |
| --- | --- | --- |
| **Project** | 自包含工程包目录（`.lumenproj`），封装只读媒体、遥测流、完整清单与 **Project IR**，Win/Mac 互通。 | workspace / file / draft |
| **Project IR** | `project.json` 中描述素材、通用轨道片段与渲染参数的确定性文档（v2），唯一真相源。 | state / config / metadata |
| **Manifest** | `manifest.json`，记录包内全部文件 SHA-256、schema 版本、生成器与编码器指纹以保障完整性。 | index / meta |
| **Source Time** | 原始录制素材自身的单调整型微秒坐标（`i64`），每轨记录相对录制基准 `t0` 的 `origin_us`。 | raw time / media ms |
| **Timeline Time** | 经裁剪、删除、拼接与变速后最终输出时间轴上的微秒呈现时刻，由纯函数投影得出。 | output time / playhead ms |
| **Material** | 与轨道解耦的原始媒体或样式预设资源，按稳定 ID 被多个 **Segment** 引用。 | asset / clip |
| **Track / Segment** | 承载同类片段的通道及其区间实例；媒体轨存 `source` 区间与 `speed`，衍生轨存 **Source Time** 锚点与类型载荷。 | layer / lane / block / region |
| **Step** | 由点击聚类与语义事件推导出的可编辑操作步骤片段，v0.1 用于章节划分与缩放分组。 | chapter / beat |
| **Zoom Cue** | 缩放轨上的 **Segment**，含目标构图框、倍率、微秒级缓动与来源（`semantic_auto` / `user_manual`）。 | zoom region / camera keyframe |
| **Semantic Probe** | 仅在点击、停留或快捷键瞬间发起的轻量 OS 控件点查询（绝不常驻监听整树）。 | tree watcher / DOM dump |
| **Input Tracker** | 跨平台鼠标位置、按键与光标形态采样模块（Win `WH_MOUSE_LL` / Mac `NSEvent`）。 | hook / mouse logger |
| **Subtitle Cue / Word Span** | 字幕轨上的句子展示单元及其逐词时间戳单元（含 `corrected_from` 纠错溯源与置信度）。 | caption line / token |
| **Transaction / ApplyPolicy** | 送入事务核的原子编辑批（含命令集、双指纹与 `Immediate` / `Proposal` 应用策略）。 | patch / diff |
| **Preview Surface** | 承载 `wgpu` 硬件视频输出并与前端透明占位槽像素对齐的预览渲染通道。 | video tag / canvas preview |

## 实现层接缝名（允许出现在代码中，不得替代上表领域词）

`ProjectStore` · `SurfaceHost` · `FrameDecoder` / `HardwareCodec` · `AsrEngine` · `CaptureBackend` · `InputTracker` · `SemanticProbe` · `EditorSession`（四入口：`validate` / `commit` / `undo·redo` / `query_context`）
