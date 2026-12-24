# LOGO-DESIGN.md — Lumen（Lumen）

> 标准化 Logo 设计规范 v1.0（人机共读，同步自 `brand-dna.json`）· 任何衍生变体、前端组件或生图 Prompt 须遵守本文件。

## 1. Identity & Lineage（身份与血缘）
- **品牌名**：Lumen / `Lumen`
- **Handle / Slug**：`@huanyu-lumen`（`lumen`）
- **一句话定位**：Semantic Screen Capture & Intelligent Focus Editor
- **实体类型**：`personal-product`
- **血缘归属**：`@huanyu`（继承模式：`endorsed`）
- **唯一主角与风格**：`custom-svg`（自定义纯净矢量结构）

## 2. Form & Line Grammar（造型与线条规范）
- **线条性格**：硬朗建筑直角（Sharp Architectural） · 敦实厚重（Heavy Block，强远距离识别）
- **端点与转角**：平头直角端点（Butt / Miter）
- **基准画布**：`viewBox="0 0 256 256"`（整数网格，坐标 `<= 2` 位小数）
- **关键几何度量**：
  - 笔画粗细比 `stroke_ratio`: `0.160`（`≈ 41.0px @256`；Micro 加粗后 `≈ 3.07px @16`）
  - 最小留白间隙 `gap_ratio`: `0.125`（`≈ 32.0px @256`，防缩小时粘连）
  - 圆角张力 `corner_ratio`: `0.00`（主容器 `rx ≈ 0.0px @196`）
  - 光学重心偏移 `optical_offset_y`: `0.000`（负值微上移补偿视觉下沉）
- **角度纪律**：斜线与切口严格锁定 `0° / 15° / 30° / 45° / 60° / 75° / 90°`（允许偏差 `<= 0.3°`）。
- **负形规则**：所有镂空/内洞使用真实 `fill-rule="evenodd"` 或分离路径；**严禁**在深色图形上盖白色补丁做假挖孔。

## 3. Color System（色彩系统与 WCAG）
- **面积比例**：`70%` 主识别形态（`ink`） / `20%` 辅助识别或结构锚点（`accent`） / `10%` 环境留白与描述信息。

| 角色 | Hex | RGB | 对比度与用法 |
| --- | --- | --- | --- |
| **Ink（主墨）** | `#14171D` | `rgb(20, 23, 29)` | 对 Paper `16.9:1` · 浅底主体 |
| **Accent（强调色）** | `#C86A08` | `rgb(200, 106, 8)` | 对 Paper `3.6:1` · 记忆重音 / 色底瓷砖 |
| **Accent Dark（暗底强调）** | `#F59E0B` | `rgb(245, 158, 11)` | 对 Dark `9.1:1` · 暗黑模式提亮 |
| **Paper（浅底）** | `#F7F8FA` | `rgb(247, 248, 250)` | 主展示/头像浅底 |
| **Dark Surface（深底）** | `#0B0C0E` | `rgb(11, 12, 14)` | 暗黑 UI / Favicon 深底 |

- **反转规则**：深底自动将 `ink` 切至 `#F5F6F8` 并启用 `accent_dark`；纯色 `accent` 底上须同时把 `ink` 与 `accent` 替换为高对比单色（`#FFFFFF` 或 `#141619`）。

## 4. Typography & CJK Lockup（字体与中英双语锁排）
- **中文配对（开源免商用）**：`PingFang SC, Noto Sans SC, sans-serif`
- **英文配对**：`Inter, system-ui, -apple-system, sans-serif`
- **等宽代码/Handle**：`JetBrains Mono, SF Mono, ui-monospace, Menlo, monospace`
- **中文字标原则**：先字后概念、低可见度改造优先；复杂中文名走「结构选型卡 + 共享基线锁排」，不在主标 SVG 中强塞 LLM 盲写汉字路径。
- **锁排模数**：图形与文字间距取主标高度的 `0.35–0.5×`，中英文共享同一水平视觉轴线；正式印刷或商标注册前需在矢量工具中 *转曲（Create Outlines）*。

## 5. Optical Scale & LOD（多尺度光学分级）
| 档位 | 适用尺寸 | 策略 |
| --- | --- | --- |
| **Hero** | `>= 128px` | 完整结构与精致重音细节 |
| **Standard** | `32–128px` | 均衡母版（默认导航、README、名片） |
| **Micro** | `16–24px` | 笔画 `+20%`、间隙 `+25%`、剔除细碎装饰点 |

- **最小尺寸红线**：`< 32px` 强制使用 `micro.svg` 或自适应 `favicon.svg`。

## 6. Container & Safe Zones（容器与安全区）
- **容器风格**：`squircle`（应用图标圆角 `22.5%`）
- **四周留白（Clear Space）**：至少保留画布宽度的 `15%`
- **圆形头像（X / GitHub / Discord）**：主标居中缩放 `62%`，防止四角裁切
- **圆角方标（微信 / macOS）**：主标居中缩放 `66%`
- **PWA Maskable Icon**：核心视觉落在中心 `80%` 安全圆内
- **Social Banner（`1500×500`）**：左下角 `x: 0–280, y: 260–500` 留给头像覆盖

## 7. Living Motion & Terminal Identity（微态与终端）
- **动效语法**：`fold-unfold`（必须包在 `@media (prefers-reduced-motion: no-preference)` 内）
- **终端字符标**：随 `product/cli-banner.txt` 输出纯 Unicode 方块字符标，零强制 ANSI 依赖。

## 8. Rendering & Image-Gen Contract（工艺路由与生图契约）
- **推荐路径**：**矢量骨架 + 生图精修（hybrid-ref）**
  - 判定依据：当前原型兼顾结构识别与形象亲和力（如角色/印记/动态折带）。建议先以确定性矢量 PNG 作参考图锁死轮廓比例，再按需调用生图模型探索质感、表情或氛围延展。
- **宿主双通道规则**：
  - 具备生图能力的模型（Gemini / ChatGPT / Grok / `image-generator`）：在判定适合生图时，按本规范与 `prompts/image-gen-prompts.md` **附参考图直接调用**并逐字核验；
  - 不具备生图能力的模型：输出 `prompts/image-gen-prompts.md` 与参考图路径，交由用户在专业生图模型中生成。
- **陈词滥调黑名单**：纯红点套圆圈、摄影机与镜头光圈、胶片齿孔、剪刀与播放三角、AI四角星与紫蓝霓虹；避免杂乱纹理与不可复现的微小细节。

## 9. Hard Don'ts & Quality Gate（红线与质量门禁）
- 严禁拉伸/压扁/擅自旋转主标；
- 严禁添加模糊阴影、外发光、玻璃拟态滤镜掩盖弱图形；
- 严禁在终稿主标保留活 `<text>`、内嵌位图或 `>= 10` 个装饰性点阵小圆；
- 严禁将生图模型重绘或篡改过的氛围图当作正式 Logo 源文件；
- 当前主标评分：`99/100`（锚点 `16` · 颜色 `2` 种）。
