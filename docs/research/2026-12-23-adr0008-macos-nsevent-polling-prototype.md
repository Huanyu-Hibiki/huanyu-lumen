# ADR-0008 输入追踪原型实测 — macOS 26.7.1 / Apple M5（无权限 `NSEvent` + 轮询频率与功耗）

> **日期**：2026-12-23 · **状态**：已完成（回填 ADR-0008 轮询频率、功耗与权限实证）
> **回答的问题**（ADR-0008 决策 T10）：在 Apple M5（macOS 26.7.1）且**未授予辅助功能/输入监控权限（`AXIsProcessTrusted() == false`）**的真实条件下：`NSEvent` 监听与坐标/按键/光标状态读取能否无权限工作（对比 `CGEventTap`）？不同轮询频率（60 / 120 / 240 Hz）、定时器原语与光标形态采样方式下的 CPU 占用与采样抖动是多少，M3-2 应锁定哪一档配方？
> **标注约定**：本文区分【观察】（测量数据）/【推导】（由观察得出的判断）/【未知】。
> **原型代码**：[`experiments/adr0008-nsevent-polling/main.swift`](../../experiments/adr0008-nsevent-polling/main.swift)（独立 Swift 原型，不进生产构建）。
> **原始数据**：`.scratch/adr0008/report.json`（gitignore，未入库），关键数据全部摘录于本文。

## 方法

- **权限隔离前提**：本原型**刻意在授予辅助功能权限之前运行**，实测环境确认 `AXIsProcessTrusted() == false`、`CGPreflightListenEventAccess() == false`、`CGPreflightPostEventAccess() == false`。
- **对比项**：
  1. 权限与注册能力对照：`CGEvent.tapCreate(listenOnly, mouse)`、`CGEvent.tapCreate(listenOnly, keyDown)`、`NSEvent.addGlobalMonitorForEvents(mouse / key)`、`NSEvent.mouseLocation`、`NSEvent.pressedMouseButtons`、`NSCursor.currentSystem`、`CGEventSource.buttonState`。
  2. 单调时钟漂移检查：`mach_continuous_time()`（经 `mach_timebase_info` 换算微秒）对比 `ProcessInfo.systemUptime`（20 样本 × 10 ms）。
  3. 轮询频率 × 定时器 × 光标读取 9 组对照（每组持续 3s/5s，记录实际频率、间隔 p50/p95/p99/max、相对目标周期抖动 p95、进程 `getrusage` user+sys CPU%）。
- **环境**：Apple M5 · macOS 26.7.1 · `mach_timebase = 125/3`（24 MHz Apple Silicon 硬件计数器）。

## 观察

### 1. 无权限条件下的 API 可用性矩阵（`AXIsProcessTrusted = false`, `CGPreflightListenEventAccess = false`）

| API | 无权限结果 | 工程含义 |
| --- | --- | --- |
| `CGEvent.tapCreate(listenOnly, keyDown)` | **`false`（返回 `nil`）** | 无输入监控/辅助功能权限直接创建失败 |
| `CGEvent.tapCreate(listenOnly, mouse)` | `true`（返回非空，但无显式权限告警） | 存在 ADR-0008 所述“权限态不透明”风险 |
| `NSEvent.addGlobalMonitorForEvents(mouse)` | **`true`（注册成功）** | 无需辅助功能权限即可挂载全局鼠标按键/滚轮监听 |
| `NSEvent.mouseLocation` | **`true`（可读有限坐标）** | 无权限实时读取全局指针位置 |
| `NSEvent.pressedMouseButtons` | **`true`（可读按键掩码）** | 无权限实时读取当前按下键位，可做点击状态交叉兜底 |
| `NSCursor.currentSystem` | **`true`（可读非空对象）** | 无权限读取系统光标形态 |
| `CGEventSource.buttonState(.combinedSessionState)` | **`true`** | 无权限读取按键状态 |

### 2. 单调时钟核验

- 【观察】Apple M5 上 `mach_continuous_time()` 的 `mach_timebase_info` 为 **`125 / 3` ns**（24 MHz 恒定计数源）；跨 20 次 10 ms 采样与 `systemUptime` 最大偏差 **`10.2 µs`**（远低于 16 ms 音画遥测同步红线 3 个数量级）。

### 3. 轮询频率、定时器与光标形态 CPU / 抖动对照（Apple M5 实测）

| 配方变体 | 目标频率 | 定时器原语 | 实测频率 | 间隔 p50 / p95 (ms) | 抖动 p95 (ms) | **进程 CPU%** | 结论 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 纯坐标 + 按键（`pos_buttons_only`） | **60 Hz** | `DispatchSourceTimer(.strict)` | 59.66 Hz | 16.67 / 16.97 | **0.41 ms** | **0.25%** | 极低功耗 + 亚毫秒抖动 |
| 纯坐标 + 按键（`pos_buttons_only`） | **120 Hz** | `DispatchSourceTimer(.strict)` | 119.64 Hz | 8.33 / 8.69 | **0.43 ms** | **0.51%** | 仍 < 1% CPU |
| 纯坐标 + 按键（`pos_buttons_only`） | 240 Hz | `DispatchSourceTimer(.strict)` | 239.62 Hz | 4.17 / 4.52 | 0.43 ms | 0.92% | 无必要（录屏为 60fps） |
| 坐标 + 按键 + 光标元数据（每帧） | 60 Hz | `DispatchSourceTimer(.strict)` | 59.66 Hz | 16.67 / 16.79 | 0.15 ms | 1.74% | `NSCursor.currentSystem` 触发 7× CPU |
| 坐标 + 按键 + 光标元数据（每帧） | 120 Hz | `DispatchSourceTimer(.strict)` | 119.64 Hz | 8.34 / 8.51 | 0.37 ms | 3.12% | 过重，不建议每帧读 |
| **坐标 + 按键 + 光标 10 Hz 降采样** | **60 Hz** | `DispatchSourceTimer(.strict)` | **59.65 Hz** | **16.67 / 16.93** | **0.33 ms** | **0.63%** | **推荐默认配方** |
| 坐标 + 按键 + 光标 10 Hz 降采样 | 120 Hz | `DispatchSourceTimer(.strict)` | 119.64 Hz | 8.33 / 8.75 | 0.47 ms | 0.88% | ProMotion 可选档 |
| 反模式基线（每帧 `tiffRepresentation`） | 60 Hz | `DispatchSourceTimer(.strict)` | 59.65 Hz | 16.67 / 16.98 | 0.44 ms | **9.37%** | **严重陷阱（37× CPU）** |
| 纯坐标 + 按键（补偿 `nanosleep`） | 60 Hz | `nanosleep_compensated` | 59.28 Hz | 16.48 / 20.22 | **3.84 ms** | 0.18% | 受系统 timer coalescing 抖动大 9× |

### 4. 抓出的关键工程坑（M3-2 必避）

1. 【观察】**`NSCursor.currentSystem` 热循环陷阱**：每次访问 `NSCursor.currentSystem` 都会向 WindowServer 发起一次 IPC，60 Hz 每帧调用使 CPU 占用从 `0.25%` 跃升 **7×** 至 `1.74%`；若再调用 `image.tiffRepresentation` 做哈希判重，60 Hz 下会暴涨 **37×** 至 **`9.37%` CPU**（240 Hz 高达 `25.64%`）。**正确做法**：将光标形态轮询降采样至 **10 Hz**（每 6 帧采一次，且仅在坐标变化或按键变化时采），并只读取轻量元数据（`hotSpot` + `image.size` + 指针/对象比对），**热路径严禁调用 `tiffRepresentation`**——实测 60 Hz 总 CPU 可压在 **`0.63%`**。
2. 【观察】**`nanosleep` vs `DispatchSourceTimer(.strict)`**：裸 `nanosleep` 受 macOS 节电 timer coalescing 影响，60 Hz 实测掉频至 51.6–59.3 Hz、抖动 p95 达 **3.84–4.00 ms**（max > 20.8 ms）；改用 `DispatchSourceTimer(.strict, leeway ≤ 500 µs)` 后抖动骤降 **9×** 至 **0.33–0.41 ms**，额外 CPU 仅 **+0.07%**。

## 结论

1. 【推导】**锁定 ADR-0008 macOS M3-2 轮询配方**：
   - **默认指针轮询频率**：**60 Hz**（与 60 fps 录屏及 Windows `WH_MOUSE_LL` ≤ 60 Hz 节流完全对齐），采用 `DispatchSourceTimer(.strict, leeway = 500 µs)` 驱动；
   - **事件互补**：`NSEvent.addGlobalMonitorForEvents` 监听鼠标点击/滚轮，同时用轮询帧中的 `NSEvent.pressedMouseButtons` 边沿变化做兜底校验；
   - **光标形态降采样**：`NSCursor.currentSystem` 降采样至 **10 Hz** 且禁用 `tiffRepresentation`，实测整套输入追踪在 Apple M5 上仅占 **`0.63%` CPU**、周期抖动 p95 **`0.33 ms`**；
   - **时钟**：使用 `mach_continuous_time()` + `mach_timebase_info`（`125/3` ns）换算 `TimeUs(i64)`，跨 200 ms 对照漂移 `10.2 µs`。

## 未知与遗留

1. **无权限状态下真实人工点击投递对照**：本次自动化运行期间无人手点击鼠标，未在同一 2s 窗口内对比 `NSEvent` 与 `CGEventTap` 的实时点击投递计数；M3-2 落地 `MacNseventTracker` 集成测试时需在撤回辅助功能权限后手点 10 次核验 10/10 捕获无丢包。
2. **电池供电低电量模式（Low Power Mode）下的 `DispatchSourceTimer(.strict)` 抖动**：本次在常规电源模式下测得；低电量模式下的 timer coalescing 行为留待 M3-2 实机复核。
