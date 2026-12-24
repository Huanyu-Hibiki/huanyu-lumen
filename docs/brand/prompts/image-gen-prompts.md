# 生图提示词与参考图指引 — Lumen（Lumen）

> 由 `huanyu-sigil/prompt_forge.py` 基于 `LOGO-DESIGN.md` 与 `brand-dna.json` 编译 · 建议工艺：**矢量骨架 + 生图精修（hybrid-ref）**

## 0. 具体问题具体分析：路由与执行通道
- **推荐工艺**：矢量骨架 + 生图精修（hybrid-ref） — 当前原型兼顾结构识别与形象亲和力（如角色/印记/动态折带）。建议先以确定性矢量 PNG 作参考图锁死轮廓比例，再按需调用生图模型探索质感、表情或氛围延展。
- **如果你是具备生图能力的模型（Gemini / ChatGPT / Grok / 已挂 `image-generator` 工具）**：仅在任务适合生图（如有机角色、肌理探索、复杂中文字标草图或终稿氛围展示）时，按下方对应模块 **带参考图直接调用生图能力**，生成后必须检查零伪字与几何一致。
- **如果你不具备生图能力（纯文本/纯代码模型）**：直接把本文件连同下方参考图路径交给用户，由用户在 Gemini / ChatGPT / Grok / Recraft V3 / Ideogram / Midjourney 中执行。

## 1. 建议随提示词附带的参考图
- `icons/lumen-master-512.png`
- `svg/lumen-master.svg`
- `svg/lumen-black.svg`
- *使用说明*：精修与氛围展示**必须**上传 `*-master-512.png` 或 `*-black.svg`（若平台支持 SVG）以锁死主标轮廓；概念发散可不传参考图。

## 2. Prompt A — 概念探索（Concept · 纯白平底）
> 适合：`image-first` 造型发散、手绘角色 IP、中文字标灵感草图。**不放 Mockup，不加氛围背景。**

**中文 Prompt**
```text
为「Lumen / Lumen」（Semantic Screen Capture & Intelligent Focus Editor）设计一枚极简扁平矢量 Logo 核心图形。
主角与结构：自定义纯净矢量结构；硬朗建筑直角（Sharp Architectural） · 敦实厚重（Heavy Block，强远距离识别）；平头直角端点（Butt / Miter）。单一主角、一个主记忆动作，至少保留 40% 留白。
配色：纯白不透明背景 #FFFFFF；主体墨色 #14171D，单一强调色 #C86A08，共不超过 2 色，无渐变、无阴影、无发光、无 3D 效果。
构图：1:1 正方形画布绝对居中，四周保留 >= 20% 白边，保证缩小到 16px 依然一眼可辨，且可转换为单色黑白版。
严格禁用：纯红点套圆圈、摄影机与镜头光圈、胶片齿孔、剪刀与播放三角、AI四角星与紫蓝霓虹；避免杂乱纹理与不可复现的微小细节；不要任何样机、文字口号、网格标尺或装饰性点阵。
```

**English Prompt（推荐用于 Recraft V3 / Ideogram / Midjourney / Gemini）**
```text
Minimalist flat vector logo mark for "Lumen" (Semantic Screen Capture & Intelligent Focus Editor).
Subject & form: clean minimal flat vector brand symbol with balanced negative space and sharp reproducible silhouette. Line grammar: uniform medium-bold weight, corner ratio ~0.00, real negative-space cutouts, single focal idea, generous 40%+ whitespace.
Palette: solid pure white #FFFFFF background, primary ink #14171D, single accent #C86A08. Flat solid colors only, strictly monochrome-viable.
Composition: 1:1 square, centered with >=20% margin, razor-sharp edges, legible at 16px favicon size.
Negative / Avoid: 纯红点套圆圈, 摄影机与镜头光圈, 胶片齿孔, 剪刀与播放三角, AI四角星与紫蓝霓虹, gradients, drop shadows, glow, glassmorphism, 3D mockup, dot-matrix particles, cluttered details, extra text, watermarks.
```

## 3. Prompt B — 参考图精修（Ref-Guided · 锁死几何）
> 适合：上传 `icons/lumen-master-512.png` 后微调圆润度、角色表情或手绘质感，**不改变整体轮廓与品牌色**。

**中文 Prompt（需同时上传参考图）**
```text
严格以参考图中的「Lumen / Lumen」核心轮廓、比例和负形结构为唯一基准，保持 1:1 居中纯白背景 #FFFFFF。
只做细微工艺精修：硬朗建筑直角（Sharp Architectural） · 敦实厚重（Heavy Block，强远距离识别），统一边缘弧度与视觉重心，确保各构件间距宽松不粘连。
锁定配色：墨色 #14171D、强调色 #C86A08，纯平填色，禁止添加渐变、阴影、外发光或额外装饰元素。
严禁重新发明图形、严禁增删构件、严禁添加文字；禁止出现：纯红点套圆圈、摄影机与镜头光圈、胶片齿孔、剪刀与播放三角、AI四角星与紫蓝霓虹。
```

**English Prompt (attach reference PNG)**
```text
Use the attached logo mark for "Lumen" as a strict geometric reference. Preserve its exact silhouette, proportions, and negative-space cutouts on a solid pure white #FFFFFF 1:1 canvas.
Apply subtle craft polish only: uniform crisp edges, refined 0.00 corner tension, balanced optical center, clean flat solid fills (#14171D and #C86A08).
Do NOT redesign, redraw into a different metaphor, add text, add shadows, add gradients, add backgrounds, or introduce small details that disappear at 16px.
```

## 4. Prompt C — 终稿氛围展示（Showcase · 严禁篡改主标）
> 适合：**终稿拍板后**生成材质海报、纸本压纹或办公场景。上传 `icons/lumen-master-512.png` 作参考图；若要求 100% 几何零误差，优先让生图模型只出「空白场景底图」，再在本地把透明 SVG 精准叠合上去。

**English Prompt (attach reference PNG)**
```text
Create an editorial brand presentation photograph featuring the exact attached logo mark for "Lumen".
Preserve the logo geometry verbatim without distortion or redrawing. Place it cleanly on a tactile warm paper surface (#F7F8FA) or matte anodized dark slate (#0B0C0E) with subtle soft natural daylight and generous negative space.
Color discipline: stick strictly to #14171D, #C86A08, and #F7F8FA. Calm, architectural, understated craftsmanship — zero neon glow, zero cyberpunk clutter, zero extra logos or gibberish text.
Note: For Moodboard / Presentation preview only, not a replacement for the master SVG.
```

## 5. 分平台调用建议
- **Gemini（原生生图 / Nano Banana）**：适合同时上传 `*-master-512.png` 与完整中英规范段，要求「strictly preserve silhouette, flat vector look on #FFFFFF」。
- **ChatGPT（GPT Image）**：擅长理解结构化语义约束与中文品牌语境；若做 `Concept`，建议一次要求 3 个**不同结构思路**而不是微调同一图。
- **Grok（Aurora / Image）**：对高对比海报与氛围展示响应快；做概念标时务必强调 `flat solid vector, no 3D, no glossy reflection`。
- **Recraft V3 / Ideogram**：`Recraft V3` 支持直接输出干净扁平 SVG 矢量风格；`Ideogram` 对英文/短字标排版更稳（复杂中文仍须人工核字）。
- **Midjourney**：追加 `--no gradient, shadow, mockup, 3d, realistic, photo, busy, sparkles` 与 `--style raw`。

## 6. 生成后验收清单
- [ ] 纯白底/单色成立，缩到 `16px` 仍能一眼辨认；
- [ ] 若含中文，逐字核对笔画与偏旁，确认零伪字；
- [ ] 未混入黑名单陈词滥调；
- [ ] 若作为正式主标，先矢量化/描边清理并跑 `sigil_audit.py --strict`，再进入 `compile_touchpoints.py` 编译触点包。
