# E1/E2 语义点查询原型实测 — Windows 11（M0-4 产出）

> **日期**：2026-12-22（运行与成文） · **状态**：E1（Windows）已完成；**E2（macOS AX）未做**——需要 MacBook（M5 机器），本机为 Windows 11 单机，回填项保留在 ADR-0006
> **回答的问题**（ADR-0006 决策 T2/T3）：点击瞬间的**单次 UIA 点查询**（`ElementFromPointBuildCache` + 缓存属性读取 + 无名向上 ≤2 层）能否在真实应用矩阵上达到：五类常见应用有名控件率 `≥ 80%`、延迟 `p95 < 20ms`、Chrome/Electron 内存副作用 `< 300MB`？低于 `50%` 则触发降级预案 F3。
> **标注约定**：本文区分【观察】（测量数据）/【推导】（由观察得出的判断）/【未知】。
> **原型代码**：分支 `prototype/e1-uia-probe`（commit `353feaa`），工作树 `.scratch/worktrees/e1-uia-probe/experiments/uia-probe/`（独立 crate；24 个单元测试；`record` 实时模式随 M3-1 落地）。
> **原始数据**：每轮 JSONL 日志在工作树 `.tmp/probe-log.jsonl`（gitignore，未入库；R1 1440 / R2 960 / R3 1320 行），关键数字已全部摘录于本文。

## 方法

- **probe 机制（T2/T3 原样实现）**：每次探测一次 `ElementFromPointBuildCache` 跨进程调用，缓存请求含 8 个属性（Name / ControlType / ClassName / AutomationId / FrameworkId / IsPassword / ProcessId / BoundingRectangle）；无名命中用 `ControlViewWalker` 向上最多 2 层找有名祖先（`BuildUpdatedCache` 重读缓存）；密码元素只记 `name_redacted` 标志不落名称；COM 按线程 STA 初始化（`COINIT_APARTMENTTHREADED`）。
- **selftest 采样**：对每个目标窗口在其矩形内取 120 个确定性均匀采样点（种子化 LCG 抖动网格，可复现）。
- **测量保真度**：UIA 点查询命中的是**屏幕物理点**——目标窗口若被遮挡会命中覆盖窗口的控件，按目标窗口归因的数据会被污染。因此每个窗口先 `SwitchToThisWindow` 置前 + 300ms 沉降再采样；最小化窗口跳过（现实中也不可点击）。
- **分类判定**（`record::from_probe` 统一判定）：`named` = 名称非空且非类名回显（先于脱敏判定）；`sane_bounds` = 点击点在元素矩形内（含边）且面积 ∈ [400px²（20×20 最小控件）, 虚拟屏面积/2]——上限刻意排除"命中整个 pane/document"的假控件。
- **环境**：Windows 11 · 2560×1440 @100%（DPI 96，单显示器）· rustc 1.100.1 MSVC · windows-rs 0.62.2 · 目标窗口 = 可见、有标题、非工具窗口、非本进程（17 个，含抖音悬浮件等桌面噪声——保留，桌面真实环境如此）。

## 观察（R3 主数据：1320 pts / 11 窗口 / 10 exe，五类目标齐全）

### 有名控件率与边界合理率（R3）

| 应用（类别） | named% | sane% | p50 (µs) | p95 (µs) | max (µs) | 门禁 80% |
| --- | --- | --- | --- | --- | --- | --- |
| Notepad（文本编辑） | **98.3** | 95.0 | 2938 | 4713 | 6491 | ✓ |
| WindowsTerminal（终端） | **100.0** | 97.5 | 2822 | 5017 | 6817 | ✓ |
| msedge `about:blank`（浏览器） | **94.2** | 95.0 | 3115 | 5058 | 6366 | ✓ |
| 文件资源管理器（文件管理） | **73.3** | 90.0 | 3382 | 5260 | 6902 | ✗ |
| 系统设置 ApplicationFrameHost（系统设置） | **78.3** | 91.7 | 3510 | 9567 | 15792 | ✗（贴线） |
| TextInputHost（输入体验） | 96.7 | 83.3 | 3040 | 4677 | 5869 | ✓ |
| Steam++ Watt Toolkit（Avalonia 自绘） | 82.5 | 91.7 | 3572 | 9830 | 14883 | ✓ |
| Orca（Electron/Chromium 桌面应用） | 77.5 | 90.8 | 3935 | 10128 | 15870 | ✗（边缘） |
| ego（Electron/Chromium 桌面应用） | 74.2 | 86.7 | 3501 | 11196 | 17366 | ✗ |
| 抖音悬浮件 ×2（透明 overlay） | 64.2* | 73.8* | 3613* | 5119* | 20679* | —（噪声类） |

\* 悬浮件其一在 R3 中被置前后自隐藏，120/120 点返回"无元素"（0% / 全错），另一悬浮件 64.2%；表中为两窗合计。聚合：1320 pts，named 76.3%，sane 79.8%，p50 3181µs，p95 7131µs。

### 延迟与内存副作用

- 【观察】单次点查询 + 缓存读取：全部窗口 p95 ∈ [4.7, 11.2] ms，**全部 < 20ms 门禁**；p50 ∈ [2.8, 3.9] ms。R2 曾见 ego p95 19.8ms / max 44.6ms（Chrome 后台任务瞬时负载），R3 回落 11.2ms——运行间方差真实存在但 p95 门禁三轮均过。
- 【观察】内存副作用（逐窗口 working-set 前后差）：热窗 ≤ 108 KiB；冷启动首个窗口一次性 ~7.6 MiB（UIA/COM 基础设施）。**对 `< 300MB` 门禁余量约三个数量级**——单次点查询 + 缓存读取不触发 Chromium 的可访问性树序列化副作用（与"常驻树监听"的副作用量级完全不同，ADR-0006 的担忧专指后者）。
- 【观察】错误率：除自隐藏 overlay 外全部窗口 err = 0。

### 关键工程发现：windows-rs 0.62 的 `CachedBoundingRectangle` 投影损坏

- 【观察】便捷 getter `get_CachedBoundingRectangle` 在**所有提供者**（Win32 / Chromium / UWP CoreWindow / Avalonia）上一律返回 `E_INVALIDARG (0x80070057)`（错误消息提及 CacheRequest）；同一元素上泛型 `GetCachedPropertyValue(UIA_BoundingRectanglePropertyId=30007)` 正常返回 `VT_ARRAY|VT_R8` 安全数组 `[left, top, width, height]`（物理屏 px）。
- 【推导】疑似 windows-rs 元数据的 vtable 槽位错位（诊断 example `examples/rect_debug.rs` 保留为证据；根因未验证，见未知项 1）。
- 【推导】修复路径：解码 VARIANT（`SafeArrayGetElement` × 4，`VariantClear` 释放）→ **保住"单次跨进程调用"的原始设计**，几何与命名同一次 cache fetch 返回。中间方案（`CurrentBoundingRectangle` 现场回退）实测每次 +1.5~2ms（R2 p50 4.5ms vs R3 p50 3.2ms）；产品实现必须走 VARIANT 解码路径。
- 【观察】R1（rect 读取缺失）证明该 bug 的隐蔽性：named% 完全正常（78.8%）而 sane% = 0——只看 named 会漏检。

## 结论

1. 【推导】**E1 门禁判定：不触发 F3**（触发线 < 50%；最低真实应用 ~57%）。五类中 notepad / terminal / edge 显著达标（94-100%），explorer（~73%）与 settings（~76-79%）未达 80% 但稳定高于 50%——**M3-1 按原设计推进**（`UiaPointProbe` 落地 + 无名命中记空名），无需修订为启发式为主。
2. 【推导】**explorer/settings 的 80% 缺口是应用 UI 树的属性，不是探测方法的缺陷**：缺口集中在"点击命中了大面积无名 pane/document 区域"（文件区空白、装饰性分组）。同轮 sane% 高达 90-92%——UIA 几乎总能返回几何正确的命中目标，缺的只是名字。M3-1 的 L2 降级（控件缺失/过大 → 点击居中缩放 + 录后 OCR 补词表）恰好覆盖这类命中，三层降级设计无需修改。
3. 【推导】**语义字段取舍回填**（ADR-0006）：`name + control_type(+localized) + rect + is_password + depth` 足够；`automation_id/framework_id` 对产品价值有限但成本为零（同一次缓存读取）保留；`depth`（0/1/2 父级提升）与 `sane_bounds` 是 L1 控件框算法的直接输入。
4. 【观察】点击穿透层（透明 overlay）在 UIA 侧返回"无元素"而非底层元素——产品语义层对这类点击应呈现"无语义目标"，不缩放（与 L3 抑制路径一致）。
5. 【推导】**windows-rs 投影坑需写进 M3-1 的实现笔记**：`CachedBoundingRectangle` 不可用，必须走 `GetCachedPropertyValue` + VARIANT 解码；此外 COM STA 初始化每线程一次（`OnceLock` 包裹）。

## E2（macOS AX）——已完成（2026-12-23 补齐）

macOS（Apple M5 / macOS 26.7.1）侧 `AXUIElementCopyElementAtPosition` + `AXManualAccessibility` 实测已于 2026-12-23 完成，完整数据、矩阵与工程坑见独立报告：[`docs/research/2026-12-23-e2-macos-ax-probe-prototype.md`](2026-12-23-e2-macos-ax-probe-prototype.md)（结论：**不触发 F3**，TextEdit/Terminal/Safari 100%、Finder 60.8%、系统设置常规页 63.3%、Orca 65.0–72.5%，p95 2.45 ms，`AXManualAccessibility` 0.11–0.24 ms，已回填 ADR-0006）。

## 未知与遗留（按影响排序）

1. **`CachedBoundingRectangle` E_INVALIDARG 根因未验证**（vtable 槽位错位为推测）。对策（VARIANT 解码）已实测可靠，根因只影响"是否值得给 windows-rs 提 issue"。
2. **explorer/settings 的命名率能否再抬升**：如对无名 pane 尝试 LabeledBy / UIA Label 关联查询。留给 M3-1 设计决策（L2 降级已覆盖，非阻塞）。
3. **单屏 DPI 96 / 缩放 100%**：150%/125% 缩放与跨屏迁移未测（与 E5' 未知项 2 同因，需多屏机器）。
4. **hover ≥600ms 与快捷键触发路径未测**：selftest 只驱动点击同款 UIA 调用；产品侧节流 ≥100ms 与"按进程禁用"是 M3-1 实现项，不影响本测有效性。
5. **CPU 副作用未持续采样**：内存以 working-set 采样（空闲态），录制期间持续查询的 CPU 影响由 M3-1 实测（p50 ~3ms/次的调用频率受节流约束，量级上不足以担忧）。
6. **控制台输出 CJK 乱码**（GBK 代码页）：仅影响 stdout 观感；JSONL 与 summary 文件为 UTF-8，数据无损。

## 对后续切片的输入

- **M3-1**：`UiaPointProbe` 按 `probe_win.rs` 机制实现（含 rect VARIANT 解码与 STA 初始化）；`WH_MOUSE_LL` 实时录制管道在该切片落地（spike 的 `record` 子命令为其占位）；节流 ≥100ms、按进程禁用为该切片实现项。
- **M0 收口**：E1（本文）+ E5'（`2026-12-21-e5-preview-channel-prototype.md`）完成 → M0 全部核心任务完成；E2 留待 macOS 机器（不阻塞 M1）。
- **M1-1**：与本文无依赖，可立即开工。
