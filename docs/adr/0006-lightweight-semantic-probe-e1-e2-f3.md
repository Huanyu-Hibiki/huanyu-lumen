# ADR-0006: 轻量点查询 `SemanticProbe` + M0 前置证伪 E1/E2 + 降级预案 F3

**日期**：2026-12-21 · **状态**：已接受 ·【E1 已回填 2026-12-22；E2 待 macOS 机器】

- **背景与约束**：「语义采集 → 不裁字智能缩放」是两大独门壁垒之一，但其可行性取决于 OS 无障碍 API 在真实应用矩阵上的有名控件率与延迟；Chrome / Electron 对整树遍历有显著内存与 CPU 副作用；macOS 需要辅助功能权限。
- **最终决定**（裁决 C7 / 决策 T2 / T3 / T8）：
  - 采用点击 / 停留（`>= 600ms`）/ 快捷键瞬间的**轻量点查询**（Windows `ElementFromPointBuildCache` / macOS `AXUIElementCopyElementAtPosition`），**绝不**挂常驻桌面根树监听、不做整树快照；节流 `>= 100ms`；无名向上最多查 2 层；密码元素（`is_password`）禁止记录名称与值；支持按进程禁用。录后闲时原生 OCR 仅用于补提屏幕词表。
  - M0 阶段以独立 spike **E1**（Windows UIA）与 **E2**（macOS AX）量化验证。通过线：五类常见应用有名控件率 `>= 80%`、延迟 `p95 < 20ms`、Chrome/Electron 内存副作用 `< 300 MB`；若 `< 50%` 立即触发**降级预案 F3**（缩放改以启发式为主、语义层降为尽力而为、对外定位去"语义化"）。
  - 三层降级：L1 控件框（占屏 `<= 55%`，小控件 `< 15%` 上提一层容器 + `12%` 安全边距，`1.15–2.2×`）→ L2 控件缺失 / 过大时退化为点击居中 `1.45×` + 录后 OCR 补词表 → L3 300ms 内画面像素变化 `> 55%` 或顶层窗口切换时抑制缩放防晕车。
- **放弃的备选与理由**：常驻 UIA/AX 树监听在 Chrome/Electron 上内存与 CPU 副作用不可接受且被列入 v0.1 明确不做；纯 OCR 方案延迟与准确率无法满足"录时知控件"；跳过 M0 验证直接投入 M3 会在核心卖点上承担未量化风险。
- **后果**：`SemanticProbe` 作为独立接缝（`UiaPointProbe` / `AxPointProbe` / `OcrRegionProbe` / `FakeProbe`）让 `lumen-ir` 的三层降级算法可完全离线测试；**回填项**：M0-4 产出 `docs/research/2026-12-21-e1-e2-semantic-probe-prototype.md` 后，回填语义字段取舍、`AXManualAccessibility` 耗时与是否触发 F3。
- **E1 回填（2026-12-22，Windows 11 实测）**：**不触发 F3**（最低真实应用 named ~57%，触发线 < 50%）。notepad 98.3% / terminal 100% / edge 94.2% 达 80% 线，explorer ~73% 与 settings ~76-79% 未达但稳定 > 50%——缺口集中在"命中大面积无名 pane/document"，由 L2 降级（点击居中 + 录后 OCR）覆盖，M3-1 按原设计推进。延迟 p95 4.7–11.2ms（线 < 20ms）✓；热窗内存副作用 ≤ 108 KiB（线 < 300MB）✓——单次点查询 + 缓存读取与"常驻树监听"的副作用量级不同，本决定的前提成立。语义字段取舍：`name + control_type(+localized) + rect + is_password + depth` 足够。**实现警告**：windows-rs 0.62 的 `CachedBoundingRectangle` 便捷 getter 在所有提供者上返回 E_INVALIDARG，必须用 `GetCachedPropertyValue(30007)` + VARIANT SAFEARRAY 解码（详见研究文档）。`AXManualAccessibility` 耗时随 E2 回填（未测）。
