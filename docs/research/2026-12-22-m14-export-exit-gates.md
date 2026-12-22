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

## 仍待后续切片项

- 本次门禁覆盖静音无窗 1080p60 视频轨同源导出吞吐与首帧 SSIM；桌面冷启动 `< 2s` 实测与 FFmpeg LGPL 附加格式（GIF / SRT / 双音轨混音）留待后续切片/阶段（依赖面扩展需所有者批准）。
- `decode_active_secs`（5.33 s）与 `encode_active_secs`（5.98 s）为当前余量约束，暂无需再引入 D3D11 Device Manager 零拷贝（保留至 M4 零拷贝阶段）。
