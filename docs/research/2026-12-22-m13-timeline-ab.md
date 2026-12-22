# M1-3 切片② 原型 A/B：时间轴渲染层（Canvas 2D vs DOM）裁定

**日期**：2026-12-22 · **协议**：`LUMEN_PROTO_AB=1`（产品壳内 `?proto=ab` 页，
真实 WebView2 + GPU，自动滚动 6s×2 模式，报告自写
`.scratch/diag/proto-ab.json` 后自退出）· **合成数据**：5 轨 × 100 clips
（500 总数，确定性波形装饰）

## 结果（500 clips，同数据同滚动）

| 形态 | mount | avg fps | worst frame |
| --- | --- | --- | --- |
| Canvas 2D（逐帧全量重绘 + 视口裁剪） | 6.7 ms | 56.2 | 25.0 ms |
| DOM（500 绝对定位节点原生滚动） | 5.4 ms | 56.3 | 18.8 ms |

**统计打平**——500 clips 数量级下两者都稳 55fps+。

## 裁决：混合形态——时间轴内容层用 Canvas，面板/浮层用 DOM

理由（超出本次测量范围的部分）：
1. **规模有界性**：Canvas 重绘成本随**视口内可见 clips** 增长（裁剪后恒定）；
   DOM 成本随**总节点数**线性增长——时间轴缩放到小时级录像（数千 clips）时
   DOM 无界、Canvas 有界。编辑器行业实践（Premiere/Resolve/Cap 时间轴）亦
   为 canvas/自绘为主。
2. **编辑态变更**：拖拽/拆分/变速改变 clips 时，Canvas 重绘自然覆盖；DOM 需
   逐节点 patch。本次原型只测了滚动稳态，未测编辑态（已知局限，见下）。
3. DOM 保留给文字稿面板/属性面板（文本、无障碍、样式一致性天然优势）。

## 已知局限

- 未测编辑态变更（拖动/拆分时的重绘 vs DOM patch）——拖拽 <35ms 实测
  （M1-3 出口）会以真实实现复核此裁定，若 Canvas 编辑态不达标可低成本
  回切 DOM（控制器层与视图无关，两形态共用同一命令接口）。
- 软件光标与文本选中在 Canvas 层需自绘/自管（无障碍代价已知，接受）。

## 产物

- 原型页：`src/ProtoAB.tsx`（`LUMEN_PROTO_AB=1 cargo run --release -p
  huanyu-lumen` 自动运行；报告命令 `report_proto_ab`）
- 数据：`.scratch/diag/proto-ab.json`（gitignored）
