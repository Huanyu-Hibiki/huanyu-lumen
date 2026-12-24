# ADR-0008: macOS 输入追踪采用 `NSEvent` 全局按键监听 + 指针位置轮询，不用 `CGEventTap` / `rdev`

**日期**：2026-12-21 · **状态**：已接受 ·【轮询频率与功耗已回填 2026-12-23，见文末】

- **背景与约束**：录屏需要在无辅助功能权限或用户拒绝授权时仍能稳定采集鼠标按键与位置；若监听器在权限缺失时**静默丢事件**，后续点击簇、缩放触发与音画遥测同步（红线 `< 16ms`）将全部失真且难以诊断。Windows 侧对应方案已定为 `WH_MOUSE_LL`。
- **最终决定**（裁决 C9 / 决策 T10）：macOS 15+ 采用 `NSEvent` 全局鼠标按键监听（无需辅助功能权限即可获取按键）+ 指针位置轮询；Windows 采用 `WH_MOUSE_LL`。两者统一归一化坐标并按单调时钟（Win `QueryPerformanceCounter` / Mac `mach_continuous_time`）对齐，遥测每 250ms 批量刷盘。
- **放弃的备选与理由**：`CGEventTap` 需要辅助功能权限且被拒绝时无显式失败信号；`rdev` 在 macOS 上底层依赖类似机制，存在"无权限静默丢事件"的已知问题；两者都会让录制看起来正常而数据实际残缺。
- **后果**：`InputTracker` 接缝（`WinMouseLlTracker` / `MacNseventTracker` / `FakeTracker`）让 `lumen-ir` 的点击聚类可完全离线回放测试；macOS 轮询频率与功耗需在 M3-2 实机验证并回填。

---

## M3-2 前置实测回填（2026-12-23，macOS 26.7.1 / Apple M5，数据见 `docs/research/2026-12-23-adr0008-macos-nsevent-polling-prototype.md`）

在 `AXIsProcessTrusted() == false` 且 `CGPreflightListenEventAccess() == false` 的真实无权限环境下实测锁定：

- **无权限能力核验**：`CGEvent.tapCreate(listenOnly, keyDown)` 返回 `nil`、`CGEvent.tapCreate(listenOnly, mouse)` 返回非空但无权限状态提示；`NSEvent.addGlobalMonitorForEvents(mouse)` 注册成功，且 `NSEvent.mouseLocation` / `NSEvent.pressedMouseButtons` / `NSCursor.currentSystem` / `CGEventSource.buttonState` 全部无权限可读；`mach_continuous_time`（`125/3` ns 时基）与 `systemUptime` 最大漂移 `10.2 µs`。
- **锁定轮询频率与定时器**：采用 **60 Hz**（与 60 fps 录屏及 Windows `WH_MOUSE_LL` 节流一致）+ **`DispatchSourceTimer(.strict, leeway ≤ 500 µs)`**（纯坐标+按键仅占 **0.25% CPU**、周期抖动 p95 **0.41 ms**；120 Hz 亦仅 **0.51% CPU**；对比裸 `nanosleep` 受 timer coalescing 抖动放大 9× 至 3.84 ms）。
- **关键功耗陷阱与光标形态策略**：`NSCursor.currentSystem` 每帧调用会触发 WindowServer IPC 使 60 Hz CPU 暴涨 7×（1.74%），若调用 `image.tiffRepresentation` 判重更飙至 **9.37% CPU**（37×）。M3-2 必须将 `NSCursor.currentSystem` **降采样至 10 Hz** 且仅比对轻量元数据（`hotSpot` + `image.size`，禁用 `tiffRepresentation`），整套 60 Hz 输入追踪总 CPU 实测稳定在 **`0.63%`**（抖动 p95 `0.33 ms`）。
