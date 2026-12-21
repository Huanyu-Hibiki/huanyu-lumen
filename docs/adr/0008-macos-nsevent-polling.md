# ADR-0008: macOS 输入追踪采用 `NSEvent` 全局按键监听 + 指针位置轮询，不用 `CGEventTap` / `rdev`

**日期**：2026-12-21 · **状态**：已接受

- **背景与约束**：录屏需要在无辅助功能权限或用户拒绝授权时仍能稳定采集鼠标按键与位置；若监听器在权限缺失时**静默丢事件**，后续点击簇、缩放触发与音画遥测同步（红线 `< 16ms`）将全部失真且难以诊断。Windows 侧对应方案已定为 `WH_MOUSE_LL`。
- **最终决定**（裁决 C9 / 决策 T10）：macOS 15+ 采用 `NSEvent` 全局鼠标按键监听（无需辅助功能权限即可获取按键）+ 指针位置轮询；Windows 采用 `WH_MOUSE_LL`。两者统一归一化坐标并按单调时钟（Win `QueryPerformanceCounter` / Mac `mach_continuous_time`）对齐，遥测每 250ms 批量刷盘。
- **放弃的备选与理由**：`CGEventTap` 需要辅助功能权限且被拒绝时无显式失败信号；`rdev` 在 macOS 上底层依赖类似机制，存在"无权限静默丢事件"的已知问题；两者都会让录制看起来正常而数据实际残缺。
- **后果**：`InputTracker` 接缝（`WinMouseLlTracker` / `MacNseventTracker` / `FakeTracker`）让 `lumen-ir` 的点击聚类可完全离线回放测试；macOS 轮询频率与功耗需在 M3-2 实机验证并回填。
