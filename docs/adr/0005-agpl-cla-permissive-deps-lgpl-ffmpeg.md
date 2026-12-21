# ADR-0005: 产品 `AGPL-3.0-only` + CLA/DCO；依赖宽松白名单 + 严格 LGPL 动态 FFmpeg

**日期**：2026-12-21 · **状态**：已接受

- **背景与约束**：项目需 100% 洁净室从零编码（不抄袭 OBS / Recordly / Cap / 闭源产品源码与资源），同时所有者希望保留未来双重许可或商业化的完整权利；硬件编解码优先走 OS 原生框架，但 MP4 封装 / GIF / 混音需要 FFmpeg。
- **最终决定**（裁决 C11 / 决策 L1–L3）：
  - 产品许可 **`AGPL-3.0-only`** + CLA（DCO + 仓内个人 CLA 文本，见 `CLA.md` / `DCO.md`）。
  - 全部 Rust / 前端第三方依赖一律限定在宽松许可白名单（`MIT / Apache-2.0 / BSD / Zlib / ISC / OFL`，另含 `Unicode-3.0` / `CC0-1.0` 等数据许可）；**严禁引入 GPL/AGPL 第三方代码或 Crate**——产品自身用 AGPL 不代表依赖可用 AGPL，唯有如此才保留商业再许可权。由 `cargo deny check` 强制门禁 + `cargo about generate` 自动生成 `THIRD_PARTY_NOTICES`。
  - 硬件编解码优先 OS 原生框架（Windows Media Foundation / macOS VideoToolbox），允许动态链接**严格 LGPL 编译态 FFmpeg**；CI（`cargo xtask check-guardrails` 的 `ffmpeg-lgpl-only` 规则）自动校验不含 `--enable-gpl` / `--enable-nonfree` / `libx264` / `libx265`；软件回退使用 OS 自带编码器。
- **放弃的备选与理由**：`MIT/Apache-2.0` 双许可（spike-0 原型用法）会放弃对衍生作品的网络分发约束，与"保留商业化筹码"目标冲突；静态链接或 GPL 构建 FFmpeg 会污染整个产品许可；`libx264` 软编虽兼容性最好但属 GPL。
- **后果**：`deny.toml` 以白名单 + `[licenses.private] ignore = true`（自有 crate 不参与）实现"依赖宽松、产品 AGPL"的双重目标；git 依赖默认拒绝，若需携带未合并 `wry` 补丁必须在 `allow-git` 显式登记。
