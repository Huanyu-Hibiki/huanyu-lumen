# Coding Standards & Rule-to-Enforcer Table

> 按需加载的评审期标准（供 `code-review` 轴 B 与重构审查读取，不塞入常驻 `AGENTS.md`）。凡能下沉为架构、编译器、Lint 或 CI 守卫的机械规则，均记入 §1 并从常驻入口删除重复散文。

## 1. Rule → Enforcer 对照表

| 规则 | 执守层（Enforcer） | 执守位置 |
| --- | --- | --- |
| `AGENTS.md <= 4096 B`（UTF-8 字节） | `xtask check-guardrails` (`agents-md-size`) | `xtask/src/lib.rs` |
| 产品源码文件 `<= 400` 行软提示 | `xtask check-guardrails` (`source-file-length`) | `xtask/src/lib.rs` |
| FFmpeg 严格 LGPL（零 `--enable-gpl` / `--enable-nonfree` / `libx264` / `libx265`） | `xtask check-guardrails` (`ffmpeg-lgpl-only`) | `xtask/src/lib.rs` |
| CI 使用 `cache: npm` / `npm ci` 必配 `package-lock.json` | `xtask check-guardrails` (`ci-npm-lockfile`) | `xtask/src/repo_checks.rs` |
| `tauri.conf.json` 打包 `licenseFile` / `icon` / `resources` 路径存在 | `xtask check-guardrails` (`tauri-bundle-paths`) | `xtask/src/repo_checks.rs` |
| `lumen-ir` 零 OS/GPU/异步/反向依赖 | `xtask check-guardrails` (`lumen-ir-pure-deps`) | `xtask/src/repo_checks.rs` |
| `src/i18n.ts` `zh-CN` / `en` 键完全对称、无重复且非空 | `xtask check-guardrails` (`i18n-key-parity`) | `xtask/src/repo_checks.rs` |
| 第三方依赖许可白名单（+ ADR-0009 定向例外） | `cargo deny check` | `deny.toml` |
| `TimelineSession` 持久化不变量（禁绕过 `persist_if_enabled`） | Rust 编译器（`session` 私有 + `commit` / `commit_immediate` 唯一写入入口） | `src-tauri/src/timeline_session.rs` |
| 全链路时间 `TimeUs(i64)` 微秒 & 衍生轨 `SourceAnchor` | Rust 类型系统 + `lumen-ir` 契约测试 | `crates/lumen-ir/` |
| 零编译告警与统一格式 | `cargo clippy --workspace --all-targets -- -D warnings` + `cargo fmt --all --check` | `.github/workflows/ci.yml` |
| 洁净室 / 零 LLM BYOK / 非机械化评审判断 | 人工双轴 `code-review` | §2 清单 |

## 2. 评审期高危缺陷清单（供 `code-review` 轴 B 按需读取）

以下条款提炼自 Windows M0–M4 开发、双轴审查与 CI 修复实证，用于审阅后续切片（含 macOS M3-2 与跨端发布门禁）：

1. **内存 / 切片 / 句柄安全**
   - DX12 / Metal 共享句柄导入必须标为 `unsafe fn`，且调用 `texture_from_raw` 前通过 `GetDesc()`（或对等元数据 API）校验维度、宽高、格式、mip 与 array count。
   - 像素 / NV12 / alpha-matte 缓冲大小计算须先将 `u32` 扩宽为 `usize`（优先 `checked_mul`），防范 `u32 * u32` 溢出。
   - 校验帧尺寸下界（如 `frame_w >= 2` 防无符号下溢）与平面字节长度（防截断切片 panic）。
   - release `panic=abort` 下禁止对外部文本使用字节下标切片，统一使用 `.get()` 或字符迭代。

2. **异步任务与衍生状态**
   - ASR、OCR 与模型下载等异步任务必须绑定项目/录制/代次标识，防止切换项目或重开录制后旧结果串改新状态。
   - 取消后允许立即重启时，旧任务的清理逻辑不得按全局槽位误删新任务的运行态或临时文件。
   - 修改派生文本（如字幕 `text`）必须同步收敛关联结构（如 `words` 词级时间戳），防止预览烧录与导出 `.srt` 分叉。

3. **Windows / WinRT / COM 专项**
   - `WH_MOUSE_LL` 等消息泵线程须在通知主线程就绪前调用 `PeekMessageW(..., PM_NOREMOVE)` 强制建队列，防止 `PostThreadMessageW(WM_QUIT)` 丢失导致 `join` 死锁。
   - `GetMessageW` 失败返回 `BOOL(-1)`（`ret.as_bool()` 为 `true`），循环退出条件必须写 `ret.0 > 0` 防 100% CPU 空转。
   - WinRT `IVectorView` 大数组使用 `GetMany(0, &mut buf)` 批量读回，禁用逐元素 `GetAt(i)` 造成每帧数万次 COM 往返。
   - WinRT / COM FFI 回调内对可空 `Ref<T>` 必须判空，禁止 `unwrap()` 跨 FFI panic。
   - `D3D11_USAGE_STAGING` 纹理必须配齐对应 `CPUAccessFlags`，且不与 SRV 绑定标记混用。
   - `MFStartup` / `MFShutdown` RAII 守护字段必须放在结构体末尾，保证 COM 接口严格先于 `MFShutdown` 释放。
   - `WinMfDecoder::ReadSample` 可在 `S_OK` 下返回 `sample = None` 并置 `CURRENTMEDIATYPECHANGED` / `STREAMTICK`（未置 `ENDOFSTREAM`）：必须有界重试并在类型变更时通过纯函数 `parse_mf_media_type_meta` 刷新尺寸/stride/aperture（校验 `>= 2px`、非负 stride、零偏移，并用 `buffer_height` 计算 NV12 UV 偏移）。

4. **冷启动与热路径**
   - 禁止在 `tauri::Builder::run()` 主线程启动路径上同步扫描 `PATH` 探测外部 CLI，改用 `OnceLock` 惰性初始化。
   - 内嵌大字体注入 `fontdb` 使用 `Source::Binary(Arc::new(STATIC_BYTES))`，避免每次构造拷贝数 MB。
   - `> 512 KB` 帧缓冲跨线程池化复用（规避 Windows `HeapAlloc` 直走 `VirtualAlloc` 清零与 TLB shootdown）。
   - 防录屏浮窗须先 `.visible(false)` 创建，成功应用 `WDA_EXCLUDEFROMCAPTURE` 后再 `.show()`，失败即关闭防止入镜。
   - 60 Hz 渲染循环与高频 IPC 严禁在 `state.timeline.lock()` 内同步读盘解析 JSONL 或从第 0 条事件重算整段轨迹：使用按 `(path, len, mtime)` 失效的锁外 `Arc<CursorTrack>` 缓存（`CursorTrackCache`）与 `O(N)` 预计算 / `O(log N)` 查询的 `ReframeSampler`，并用 `audio_projection_signature` 跳过非音频编辑引发的重载。

5. **无头 CI、跨端布局与凭据安全（双端对等）**
   - `wgpu::Instance::request_adapter` 在无物理 GPU 环境须链式回退 `force_fallback_adapter: true`（WARP）。
   - 静音播放时钟在无物理输出音频设备时须回退 `Instant` 墙钟。
   - 仅真正依赖物理显示器 / WGC / 摄像头 / `SendInput` 的实机测试在 `CI` 或硬件缺失时显式跳过。
   - 打开共享 `.lumenproj` 样例的测试一律使用 `open_package`（只读内存会话），仅需写盘验证的临时拷贝测试使用 `open_package_persisting`。
   - **原生预览层几何与显隐解耦**：`place_slot`（Windows 子 HWND / macOS `CAMetalLayer`）仅负责几何与缩放同步，严禁顺手 `show()` / `setHidden(false)`；显隐状态必须由独立的 `set_visible` 幂等原语控制。
   - **外部 CLI 凭据与管道安全**：调用系统 `curl` 等子进程传密钥或带签名 URL 时，严禁走命令行 `argv`，改写 `0o600`（Unix）或句柄级受保护 owner-only NTFS DACL（Windows，零 TOCTOU）临时 `-K` 配置文件，且必须并发排空 stdout/stderr 防 >64 KB 管道死锁；外部 `base_url` 须做 host allowlist 校验，密钥结构体手写脱敏 `Debug`。
   - **遥测 JSONL 脱敏与限额**：`semantic.jsonl` 须两遍扫描（先汇总全部 `is_password == true` 的 id/时间戳，再过滤输出 `screen_terms` 与点击名）并使用 `from_utf8_lossy`；读取遥测文件必须校验 `is_file()`、`File::take` 限额（64 MiB）且 `.cache` 大小写无关拒绝（防 Windows `.CACHE` 绕过）。
   - **前端异步初始化竞态与多屏混合 DPI**：`settings_get` 首次返回前触发的主题/语言变更不得整块写回覆盖既有凭据；多屏混合 DPI 采集与指针映射须以全局物理锚点（`max(main, active displays)`）统一正逆变换，浮窗缩放锚定自身 `current_monitor()`。
