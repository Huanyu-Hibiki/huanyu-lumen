# ADR-0009: 许可白名单纳入 MPL-2.0 定向例外（仅 Tauri 硬依赖 5 crate）

**日期**：2026-12-22 · **状态**：已接受（所有者裁决，M1-1 切片④门禁触发）

- **背景与约束**：L2 决策（ADR-0005）把第三方依赖白名单定为 MIT/Apache/BSD/Zlib/ISC/OFL，定稿于壳框架选型之前。切片④落地产品 `src-tauri` 后，`cargo deny check` 拒绝了 Tauri 2（决策 T4 / ADR-0001）的 5 个硬依赖：`cssparser` / `cssparser-macros` / `dtoa-short` / `selectors`（`tauri-utils → dom_query`，配置解析）与 `option-ext`（`dirs → dirs-sys`，路径解析），许可均为 MPL-2.0。
- **最终决策**：白名单**原则不变**，改用 cargo-deny `[[licenses.exception]]` 仅对这 5 个 crate 豁免 MPL-2.0；`about.toml` 同步收录其 NOTICE 文本；AGENTS.md 硬约束行补注。理由：① MPL-2.0 是 file-level copyleft，未修改文件只需保留声明，以库链接对 AGPL-only 产品无传染，不侵蚀双重许可权利；② 5 crate 无替代品，拒绝等于推翻 T4；③ 定向例外比全局放行 MPL 更保守，其余 MPL crate 仍然拒绝。
- **放弃的备选与理由**：全局纳入 MPL-2.0（放宽整个许可面，超出本次需要）；放弃 Tauri 改裸 `wry + tao` 自建运行时（架构级回退，推翻 T4 与 ADR-0001，代价与风险不成比例）。
- **后果**：tauri 依赖树整体过 `cargo deny check` / `cargo about generate` 门禁；未来引入任何新的 MPL crate 仍会被拒绝并触发同类裁决；若日后双重许可谈判中买方对 MPL 敏感，此 ADR 即决策留痕。
