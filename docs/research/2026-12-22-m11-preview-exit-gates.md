# M1-1 出口实测：预览通道 fps / 对齐门禁（切片⑤）

**日期**：2026-12-22 · **协议**：`LUMEN_DIAG=1`（后台启动、自退出、磁盘字节断言，
复利指针 `windows-tauri-background-e2e-verification-pattern`）· **报告**：
`.scratch/diag/report.json`（gitignored）

## 结果：PASS（fps ≥55 ✓ · 对齐 ≤1px ✓，实测全轴 0px）

| 尺寸块 | fps | p50 | p95 | max | over33 | 槽位 surface(px) | 对齐 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1200×780 | 59.33 | 16.68 | 17.05 | 33.20 | 1 | 1168×657 | 0px |
| 1100×700 | 59.33 | 16.68 | 17.08 | 33.18 | 1 | 1031×580 | 0px |
| 960×640 | 59.33 | 16.68 | 16.89 | 33.03 | 1 | 924×520 | 0px |
| 1500×950 | 59.33 | 16.69 | 16.93 | 31.64 | 0 | 1468×825 | 0px |
| screen-max | 58.00 | 16.66 | 17.06 | 46.99 | 2 | 2204×1240 | 0px |

- 对齐口径：前端 `getBoundingClientRect`×dpr（每边 round）vs `GetWindowRect` −
  父客户区原点；每块 3 次采样全 0px 偏差（比 ≤1px 门禁严）。
- fps 口径：present-to-present 帧间隔；每块首帧吸收 resize 突发后排除。
- 2520×1360 窗口（screen-max）槽位 2204×1240 = 2.73MP **大于** 1080p60 的
  2.07MP 面积，fps 仍 58.00 ≥ 55 —— 门禁以高于规格的难度通过。
- 肉眼（所有者截图）：透明孔洞透出子 HWND 渐变画布、无黑屏、贴合无错位；
  孔洞外透出桌面为占位期设计（页面全透明），M1-3 不透明 UI 落地后消失。

## 过程中抓到并修复的真 Bug

**`Limits::downlevel_defaults()` 纹理维度 2048 上限**：screen-max 槽位
2204×1240 超限 → `Surface::configure` 验证错误 → 渲染线程 panic → 0 帧
（首轮 release 诊断 fps 门禁红）。wgpu-types 24.0.0 `lib.rs` L1342-1343 证据 +
debug 复跑日志原文（`Requested was (2204, 1240), maximum extent for either
dimension is 2048`）。修复：产品平台（D3D12 / Metal）改 `Limits::default()`
（8192+）；另修协议缺口：首扫块尺寸与配置窗口尺寸相同导致无 resize 事件、
块 0 无对齐样本 → 首块改 1200×780。

## 未决与移交

- **拖拽 <35ms 门禁推迟**：真拖拽手势 M1-3 才有；先验证据 = E5' 同机实测
  （拖拽→GPU 完成 p50 26.9ms / p95 34.0ms，见 `2026-12-21-e5-preview-channel-prototype.md`）。
- **IME / 焦点 runbook**：待所有者手动实操一次（切中文输入法、输入、焦点往返）。
- 诊断模块保留（`LUMEN_DIAG=1` 门控），M1-4 导出门禁复用。
