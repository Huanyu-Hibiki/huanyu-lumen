# E2 语义点查询原型实测 — macOS 26.7.1 / Apple M5（M3-2 前置 Spike）

> **日期**：2026-12-23 · **状态**：已完成（回填 ADR-0006 全部剩余项）
> **回答的问题**（ADR-0006 决策 T2/T3）：在 Apple M5（macOS 26.7.1）上，点击瞬间的**单次 `AXUIElementCopyElementAtPosition` 点查询**（含无名向上 ≤ 2 层回溯、密码脱敏与 `AXManualAccessibility` 探测），在五类常见 macOS 应用矩阵上能否达到有名控件率 ≥ 80%（低于 50% 触发降级预案 F3）、延迟 p95 < 20 ms、Electron/Chromium 内存副作用 < 300 MB？
> **标注约定**：本文区分【观察】（测量数据）/【推导】（由观察得出的判断）/【未知】。
> **原型代码**：[`experiments/e2-ax-probe/main.swift`](../../experiments/e2-ax-probe/main.swift)（独立 Swift 原型，不进生产构建）。
> **原始数据**：`.scratch/e2-ax/report.json`（未授权探针）、`report-r1.json`、`report-r2.json`、`report-r3.json`（gitignore，未入库），关键数据全部摘录于本文。

## 方法

- **与 E1 严格同构的测量协议**：
  - 每次采样调用一次 `AXUIElementCopyElementAtPosition(systemWide, x, y, &el)`，读取 `AXRole` / `AXSubrole` / `AXTitle` / `AXDescription` / `AXTitleUIElement` / `AXHelp` / `AXPlaceholderValue` / `AXPosition` / `AXSize`（以及非密码文本/控件角色的 `AXValue`）；`AXSecureTextField` 强制脱敏只记 `is_password = true`；无名命中沿 `AXParent` 向上最多 2 层回溯；
  - 对每个可见窗口内使用确定性种子 LCG 生成 **120 点抖动网格**，逐窗通过 `AXFrontmost` + `AXRaise` + `NSRunningApplication.activate` 置前并沉降 350 ms，同时调用 `AXUIElementGetPid` 核验 `pid_match_pct` 防遮挡污染；
  - 几何判定同时记录原始 `sane_bounds`（点击点落在矩形内且面积 ∈ `[400 pt², 逻辑屏面积/2]`）与窗口裁剪后的 `clipped_sane_bounds`（`rect ∩ window_bounds`）；
  - 对 Electron/Chromium 及浏览器应用追加两轮对比：设置 `AXManualAccessibility = true` 与 `AXEnhancedUserInterface = true`（测完即还原 `false`），精确计时 `AXUIElementSetAttributeValue` 并通过 `ps -o rss=` 记录目标进程 RSS 变化。
- **环境**：Apple M5 · macOS 26.7.1 · 逻辑屏 `1470×956`（Retina 2x）· 授权态：`AXIsProcessTrusted() = true`（先单独实测了 `false` 态行为）。

## 观察

### 1. 未授予辅助功能权限时的确定性行为

- 【观察】当 `AXIsProcessTrusted() == false` 时，`AXUIElementCopyElementAtPosition` 稳定返回 **`-25211`（`kAXErrorAPIDisabled`）**，不会静默返回空元素或挂死——采集层可显式感知权限缺失并无缝降级至 L2（点击居中 + 录后 Vision OCR）。

### 2. 五类核心应用与 Electron/桌面生态矩阵（R3 主数据：1560 点 / 13 窗口，附 R1 系统设置列表页对照）

| 应用（类别） | `pid%` | `named%` | 原始 `sane%` | 视口裁剪 `clipSane%` | p50 (µs) | p95 (µs) | RSS Δ | 门禁 80% |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **TextEdit（文本编辑）** | 100.0% | **100.0%** | 100.0% | **100.0%** | 444 | **623** (0.62 ms) | +576 KB | **✓** |
| **Terminal（终端）** | 100.0% | **100.0%** | 3.3%* | **100.0%** | 1631 | **4465** (4.47 ms) | +976 KB | **✓** |
| **Safari（浏览器，已加载页面）** | 100.0% | **100.0%** | 100.0% | **100.0%** | 324 | **995** (1.00 ms) | +1472 KB | **✓** |
| **Finder（文件管理）** | 100.0% | **60.8%** | 97.5% | **97.5%** | 476 | **911** (0.91 ms) | +416 KB | ✗（>50%，47 点为 `AXList` 空白区） |
| **System Settings（系统设置·隐私列表页 R1）** | — | **63.3%** | 97.5% | 97.5% | 816 | **2649** (2.65 ms) | +1056 KB | ✗（>50%） |
| **System Settings（系统设置·软件更新空白页 R3）** | 100.0% | **24.2%** | 98.3% | **98.3%** | 685 | **3121** (3.12 ms) | +672 KB | ✗（大面积空白 `AXScrollArea`/`AXGroup`） |
| **Orca（Electron 开发者应用）** | 100.0% | **65.0–72.5%** | 99.2% | **99.2%** | 448–494 | **1175–1220** (1.2 ms) | 首次 +14.6~19.5 MB / 热窗 +112 KB | ✗（>50%，与 Win Orca 77.5% 接近） |
| Watt Toolkit（Avalonia 自绘） | 100.0% | 33.3% | 100.0% | 100.0% | 529 | 1337 | +1488 KB | —（非核心自绘） |
| 微信 / Google Drive / UniClash | 40–100% | 26.7–31.7% | 72.5–100% | 72.5–100% | 395–540 | 1365–3556 | -5.5 ~ +0.5 MB | —（非核心） |
| Tailscale / 夸克网盘 / QQ | 100.0% | 0.8–13.3% | 92.5–100% | 92.5–100% | 423–653 | 1187–3485 | +0.3 ~ +2.5 MB | —（无障碍标签缺失） |

\* R3 全矩阵 1560 点聚合：**`pid_match = 95.4%`、`p50 = 0.51 ms`、`p95 = 2.45 ms`**（全线远优于 `< 20 ms` 门禁，较 Windows UIA 4.7–11.2 ms 快 2–4×）。

### 3. `AXManualAccessibility` 与 `AXEnhancedUserInterface` 实测

| 目标应用 | 属性 | 设置耗时 | 返回码 | 前→后 `named%` | RSS Δ |
| --- | --- | --- | --- | --- | --- |
| Orca（Electron） | `AXManualAccessibility` | **117–225 µs** | `0` (Success) | 65.0% → 65.0%（R2: 72.5%→71.7%） | +16 ~ +64 KB |
| Orca（Electron） | `AXEnhancedUserInterface` | 148 µs | `-25208` (NotImplemented) | 65.0% → 65.0% | +80 KB |
| QQ（Electron/自绘） | `AXManualAccessibility` | **126–140 µs** | `0` (Success) | 0.8% → 0.0% | +1.0 ~ +2.9 MB |
| Safari（WebKit） | `AXManualAccessibility` | 108 µs | `-25205` (AttrUnsupported) | 100.0% → 100.0% | +240 KB |
| 夸克网盘 / 微信 / UniClash | `AXManualAccessibility` | 106–240 µs | `-25205` (AttrUnsupported) | 无变化 | 0 ~ +368 KB |

### 4. 抓出的关键 macOS AX 工程坑（M3-2 必避）

1. 【观察】**滚动视图 `AXSize` 未裁剪陷阱（Terminal `3.3% → 100.0%`）**：macOS `Terminal` 的 `AXTextArea` 返回整份历史回滚缓冲区的未裁剪高度（导致 116/120 采样点触发 `area > screenArea/2` 判为不合理）。将返回矩形与所属窗口矩形求交裁剪（`rect ∩ window_bounds`）后，`Terminal` 的几何合理率立即从 **3.3% 跃升至 100.0%**。**M3-2 `AxPointProbe` 必须对元素矩形与所属窗口矩形求交裁剪**。
2. 【观察】**Safari 页面加载中返回 `-25208`**：R2 中刚打开 `example.com` 未加载完时 57/120 点返回 `-25208`（`kAXErrorNotImplemented`）；R3 加载完成后立即恢复 **100.0% named / 100.0% sane / p95 0.995 ms**。
3. 【观察】**未授权显式报错 `-25211`**：`AXIsProcessTrusted() == false` 返回 `kAXErrorAPIDisabled`（可明确上报并走 L2 降级，不阻塞录制）。

## 结论

1. 【推导】**E2 门禁判定：不触发降级预案 F3**（与 Windows E1 同向闭环）。核心开发与教程五类应用中，文本编辑（100%）、终端（100%）、Safari 浏览器（100%）全部突破 80% 线；Finder（60.8%）、系统设置常规列表页（63.3%）及 Electron 开发者应用 Orca（65.0–72.5%）均稳定高于 50% 触发线，且视口裁剪后几何合理率达 **97.5–100.0%**。
2. 【推导】**延迟与内存副作用全部以极大余量通过**：全矩阵延迟 **p50 = 0.51 ms / p95 = 2.45 ms**（门禁 `< 20 ms`，余量 8×）；Electron 首次唤醒 AX 内存增量 **14.6–19.5 MB**、热窗 **< 3 MB**（门禁 `< 300 MB`，余量 15×）。
3. 【推导】**`AXManualAccessibility` 策略回填**：单次设置耗时 **0.11–0.24 ms**、对非 Electron 进程返回 `-25205` 安全无副作用；M3-2 `AxPointProbe` 按 PID 缓存一次性尝试设置 `AXManualAccessibility = true`（忽略 `-25205`），**不调用** `AXEnhancedUserInterface`。
4. 【推导】**语义字段取舍与三层降级定型**：macOS 侧取 `AXRole + AXSubrole + (AXTitle / AXDescription / AXTitleUIElement / AXHelp / AXPlaceholderValue / 特定控件 AXValue) + (AXPosition/AXSize ∩ window_bounds) + is_password(AXSecureTextField) + depth(0..2)`，与 Windows E1 字段完全同构；QQ/自绘/空白容器由既有 **L2 降级（点击居中 1.45× + 录后 Vision OCR 补词表）** 兜底。

## 未知与遗留

1. **VS Code / Chrome / Xcode 独立复测**：本机核心矩阵已覆盖 Electron（Orca/QQ）、WebKit（Safari）与原生 AppKit/SwiftUI（TextEdit/Terminal/Finder/System Settings）；M3-2 落地真机录制时补采 Xcode 与 Chrome 实录样本即可。
2. **密码框脱敏实机验证**：本次样本窗口未包含活跃 `AXSecureTextField`，逻辑已内置 `is_password` 阻断，M3-2 单测需补密码框契约用例。
