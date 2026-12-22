# M1-4 出口实测：30s 1080p60 同源硬编导出吞吐 / SSIM 门禁

**日期**：2026-12-22 · **协议**：`LUMEN_DIAG_EXPORT=1`（无窗 30s 1080p60 24Mbps H.264 导出，写 `.scratch/diag/export-report.json` 后自动退出）· **构建**：release（LTO, `codegen-units = 1`, `opt-level = 3`）· **硬件**：AMD Ryzen 7 PRO 8845HS w/ Radeon 780M Graphics

## 结果：PASS（切片③ 7.73× 提速，吞吐与质量双门禁均达标）

| 指标 | 门限 | 切片② 基线（FAIL） | 切片③ 实测（PASS） |
| --- | --- | --- | --- |
| 导出墙钟 | < 10.0 s | 65.78 s（FAIL） | **8.51 s（PASS）** |
| 导出帧数 | 1800 | 1800 | **1800** |
| 聚合吞吐 | ≥ 180 fps | 27.36 fps | **211.39 fps** |
| SSIM（frame 0） | ≥ 0.995 | 0.9993（PASS） | **0.9998（PASS）** |
| 编码后端 | 硬件 MFT 优先 | 未开启（CPU 软编） | **`mf-hw-requested (async=true, d3d11=true)`** |
| 产物路径 / 大小 | `.scratch/diag/lumen-export-30s.mp4` | 双重 `.scratch` bug | `lumen-export-30s.mp4`（180,020,041 B） |

> 注：`content_seconds` 报告值为 `29`，来自整数步长截断（`1800 × 16666 µs = 29_998_800 µs` 整除 `1_000_000`）。

### 切片③ 三线程重叠分阶段活跃耗时

| 阶段 | 活跃耗时 | 说明 |
| --- | --- | --- |
| `setup_secs` | 0.42 s | 编码线程初始化 MF 硬件 MFT |
| `decode_active_secs` | 5.33 s | 独立 MTA 解码线程（`WinMfDecoder::read_sequential`） |
| `gpu_active_secs` | 2.63 s | 合成 + WGSL BT.709 NV12 打包 + 3 槽异步回读（含等待最老帧槽） |
| `encode_active_secs` | 5.98 s | 独立 MTA 编码线程（`WinMfEncoder::write_frame`） |
| `finalize_secs` | 0.32 s | `IMFSinkWriter::Finalize` |
| `ssim_secs` | 0.54 s | 导回首帧 + 8×8 窗口 SSIM 校验 |

串行累计 `5.33 + 2.63 + 5.98 ≈ 13.94 s`，三线程有界队列（深度 4）重叠后墙钟压到 **8.51 s**（瓶颈在编码提交 `5.98 s` 与解码 `5.33 s`），NV12 输出缓冲通过回收通道复用消除 Windows 大内存 `VirtualAlloc`/`VirtualFree` 抖动。

## 抓到并修复的根因

1. **`WinMfEncoder` 未启用硬件 MFT**（`crates/lumen-media/src/mf.rs`）：`MFCreateSinkWriterFromURL(..., None, None)` 缺少 `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS = 1`，导致本机存在 `AMDh264Encoder` 却回落到 CPU 软件 `H264 Encoder MFT`。修复：默认开启硬件 transform，失败自动清理 `MfSession` RAII 守卫并回退软件 MFT；暴露 `is_hardware()` / `backend_label()`。实测 1080p60 选中 `async=true, d3d11=true`，64×64 自动走软件 MFT。
2. **离屏渲染逐帧分配 + 同步阻塞 + CPU 色彩转换**（`crates/lumen-render/src/export_nv12.rs`、`nv12_pack.wgsl`）：原 `OffscreenHeadlessHost` 每帧创建销毁 8.3 MB 纹理与暂存缓冲、两次 submit、同步 `Maintain::Wait`、`readback_rgba()` 整帧 clone 并做标量浮点 `rgba_to_nv12()`。修复：复用渲染目标（`Rgba8UnormSrgb` 渲染、`Rgba8Unorm` 视图采样防二次 sRGB 解码），新增 compute shader 直出 BT.709 limited-range NV12（3.11 MB）+ 3 槽 `MAP_READ` 异步环形回读。独立 BT.709 参考逐字节偏差 `≤ 1 LSB`。
3. **Windows 大块 `Vec<u8>` 反复分配与错误吞没**（`src-tauri/src/export_service.rs`）：3.11 MB NV12 缓冲在编码线程写完后经 `recycle_tx` 归还 GPU 线程原地复用；三线程错误完整回传不再静默吞掉，并移除 `export_diag.rs` 重复相对路径写入。

## 切片④：IR 驱动全链路导出、预览≡导出 SSIM 与桌面冷启动 `< 2s` 实测

### 1. 全操作链路 E2E（`src-tauri/tests/export_e2e_chain.rs`）：PASS

- 链路：真实样例包 `split(1s/3s/4s)` → 波纹删除 `[1..3s]` 与 `[4..30s]`（30s → **2s**，120 帧，`mvhd ≈ 2.0s`）→ 画布框选 `add_manual_zoom`（`UserManual` 锁定 `[3..4s]`）→ 切人像布局 `pip_fixed` → `export_project`（IR 驱动 3 线程 GPU NV12 管线 + MF 硬编）+ `export_srt`（投影 + 按 `timeline_duration` 裁剪）。
- 断言结果：
  - 第 0 帧（恒等缩放 + `pip_fixed`）：预览≡导出 `SSIM ≥ 0.995` **PASS**
  - 第 90 帧（`t = 1.49994s`，波纹后源 `~3.5s` + 活跃 `UserManual` 缩放 + `pip_fixed`）：预览≡导出 `SSIM ≥ 0.995` **PASS**
  - 反同义反复：第 90 帧对比未编辑恒等帧 `SSIM < 0.95` **PASS**
  - SRT：`u1` 裁剪至 `00:00:00,800 --> 00:00:02,000` 并保留 `"大家好，欢迎来到Lumen教程"`；超过 2s 的 `u2..u5`（含 `"Deploy"`）已省略 **PASS**
  - debug 全链路耗时：**5.32 s**

### 2. 桌面冷启动 `< 2s` 实测（release，`LUMEN_DIAG_COLDSTART=1`，静音）

| 轮次 | `internal_ready_ms`（`run()` → 首帧 `report_ready`） | `external_ms`（OS 进程启动至退出） | 门限 `< 2000 ms` |
| --- | --- | --- | --- |
| Run 1 | **819.2 ms** | 2861.9 ms（差值 2042.7 ms） | internal PASS（未签名新产物首次启动疑似触发 Windows Defender 同步扫描） |
| Run 2 | **742.3 ms** | **917.4 ms** | **PASS** |
| Run 3 | **721.7 ms** | **918.0 ms** | **PASS** |

- 结论：应用自身冷启动稳定 **~722–819 ms**（热缓存进程外部端到端 **~917–918 ms**，均低于 2s 门限一半）；Run 1 外部多出的 2042.7 ms 发生在 `PROCESS_START -> report_ready` 之外，如实披露并待 M4 签名安装包复测。

## M1 双轴 `code-review` 闭环后复测（`e424335` 之后）

- **导出门禁复测**（修复 BT.709 limited-range 解码、`MFShutdown` 销毁顺序、精确 PTS、管线去重与失败清理后）：
  - `wall_secs`: **8.65 s**（`< 10.0 s` PASS） · `frames`: **1800** · `content_seconds`: **30**（精确整除修复原 `29` 截断） · `export_fps`: **207.99 fps**
  - `ssim_frame0`: **0.9998**（`0.999778 ≥ 0.995` PASS） · `backend`: `"mf-hw-requested (async=true, d3d11=true)"`
  - 分阶段活跃耗时：`setup=0.44s · decode=6.07s · gpu=2.37s · encode=5.95s · finalize=0.31s · ssim=0.27s`
- **桌面冷启动 `< 2s` 复测**（移除 `proto_mode` 阻塞 IPC 并开启 `ProjectPackage::open_and_verify` 全量 SHA-256 校验后）：
  - Run 1：`internal=835.8 ms` · `external=1024.6 ms` **PASS**
  - Run 2：`internal=717.8 ms` · `external=906.3 ms` **PASS**
  - Run 3：`internal=724.8 ms` · `external=899.9 ms` **PASS**
- **已闭环双轴审查核心缺陷**：`MoveSegment` 越界 panic 与 `Timeline` 非主轨误拖拽、`TranscriptPanel` 读取 `s.ir.tracks` + 恢复 CAS、`TimelineSession::state` 媒体段紧排投影、`timeline_add_manual_zoom` 源时间投影、`card.wgsl` BT.709 limited-range 往返不压缩、`WinMfDecoder`/`WinMfEncoder` RAII `MfSession` 末字段释放顺序、`host_windows` `WM_PAINT` `ValidateRect` 与 `Drop`、`PlaybackEngine` `pending` 内存泄漏/channel 阻塞/LRU 去重/前后向跳转 re-seek、`AudioClock` 无锁回调+暂停/Seek、`open_package` 全量包校验、`color.rs` 非 ASCII hex 安全、`Timeline` 视口裁剪滚动 Canvas、`ProtoAB`/`DragBench` 移出产品包、`export_service`/`export_project` 管线去重、`GLOSSARY` 禁用词 `"clip"` 清理。

## 仍待后续切片项

- **FFmpeg LGPL 动态库**（GIF 调色板导出 / 双音轨混音）已由所有者批准顺延至 M2 之后或 M4。
- **签名安装包冷启动复测**：M4 阶段对签名后的 NSIS/DMG 包重测外部冷启动时间。
- **后续架构增强（不阻塞 M2-1）**：`media/camera.mp4` 真实纹理 + `telemetry/input.jsonl` 合成光标接入实时播放/导出、`DirProjectStore::save` 自动持久化写盘、右侧面板属性精调页签与 P1 缩略图/波形 DAG、跨 `m_mic` 字幕随主轨剪辑联动策略统一、人工中文 IME/焦点 runbook。
- `decode_active_secs`（6.07 s）与 `encode_active_secs`（5.95 s）为当前余量约束，D3D11 Device Manager 零拷贝保留至 M4 阶段。
