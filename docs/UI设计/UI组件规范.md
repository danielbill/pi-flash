# PF UI 组件规范

> 适用范围：`crates/app` 全部界面。
> 本文是**唯一尺寸来源**：界面里出现的一切高度 / 内边距 / 间距 / 图标 / 圆角 / 字号，必须能对到本文的令牌上；对不上的视为 bug。
>
> 配色不在本文范围——色板语义见 `crates/app/src/appearance/theme.rs`（其头部注释即色彩规则）。

---

## 0. 参照体系（为什么是这些数）

按下表四家收敛，**首选参照是 Zed**（其 `crates/ui` 的令牌直接实测提取）；Fluent 2（Windows 平台规范）与 Material 3 / GitHub Primer / shadcn 用于交叉校验。

| 维度 | Zed（实测源码） | Fluent 2 | Material 3 | Primer / shadcn | **PF 取值** |
|---|---|---|---|---|---|
| 间距网格 | 2/4/6/8/12/16/20/24/32 | 4px 基网格：2/4/8/12/16/20/24/32/40/48 | 4dp 基网格 | 4/8/16/24 | **2px 半步进，≥12 走 4 的倍数** |
| 按钮高度 | 18/22/28/32 | 24/32/40 | 40 | shadcn 32/36/40 | **24 / 28 / 32** |
| 图标 | 10/12/14/16/48（菜单默认 14） | 12/16/20/24 | 20（密）/24 | Primer 16/24；shadcn 16 | **10/12/14/16/18** |
| 圆角 | 2/4/6/8/12/16/24 | 2/4/8 | — | shadcn 4/8/12 | **3/6/8/10/12** |
| Switch | 32×20，knob 12 | 40×20，thumb 12 | 52×32（触屏） | — | **28×16，knob 10**（小档 24×14） |
| Checkbox | 16，r2，勾 14 | 20 | — | Primer 16 | **14，r3，勾 10**（12px 密度取小一档） |
| 弹窗 | 宽 544/640，r8，标题 16 | r8 | — | shadcn max-w 512，r8 | **宽 380/500/620/760，r10** |
| 菜单 | r8，min-w 200，图标 14 | — | — | shadcn 行 py6 | **r8，p4，行 px10·py7，图标 14** |
| 滚动条 | 宽 6，悬停加宽 | — | — | — | **宽 6→10（与 Zed 相同）** |
| UI 字号 | 10/12/14/16（默认 14） | — | — | VS Code 13 一档 | **10/11/12/13/14（默认 12）** |

密度取向：PF 字号档以 12px 为设计稿基准（「界面字号」设置默认 15，可调 10–30，见 §2），比 Zed（14）/VS Code（13）密一档；控件高度取 28 档（Zed 为 22 档）。触屏目标尺寸（M3 的 48dp、7–10mm）不适用：PF 是键鼠桌面应用。

---

## 1. 间距体系

所有 `padding / gap / margin` 必须取自下表（单位 px）：

| 令牌 | 值 | 用途 |
|---|---|---|
| SP1 | 2 | 微调：开关滑块内缩、徽标描边外隙 |
| SP2 | 4 | 图标组间隙、菜单容器内衬、行内紧凑 gap |
| SP3 | 6 | 紧凑 gap、卡片行内 padding、分隔线行距 |
| SP4 | 8 | **标准 gap**（图标↔文字、控件↔控件）、卡片内 padding |
| SP5 | 10 | **列表/菜单行水平 padding**、行内稍宽 gap |
| SP6 | 12 | hover 卡 / 工具卡内 padding、表单行距 |
| SP7 | 16 | 弹窗内 padding、区块间距 |
| SP8 | 20 | 大区块间距、分栏 padding |
| SP9 | 24 | 页级区块间距 |
| SP10 | 32 | 容器级留白 |

规则：
- **2px 步进**；**≥12 后必须是 4 的倍数**（12/16/20/24/28/32）。
- 禁止 5/7/9/11/13/15 及一切 `.5` 步进（§10.7 的设置页专用密度除外）。
- 行高（列表行、按钮、顶栏）是**控件高度**，走 §5 的档位表，不受 4 倍数约束（30、33 等合法）。

场景映射：

| 场景 | 值 |
|---|---|
| 图标↔文字（行/菜单/按钮内） | gap 8 |
| 卡片（工具卡/气泡/hover 卡） | px10 py6～p12 |
| 列表行水平 padding | px10 |
| 文件树缩进 | 20/级 |
| 表单行距 / 区块间距 | 12 / 20 |
| 设置页 body | pt22 px30 pb30（大卡特例，保留） |

---

## 2. 字号体系

双轨模型（详见 `docs/UI设计/字体大小设置.md`），本文只固定档位语义：

**面板轨 `ui_size(base)`**（随"界面字号"设置缩放：生效值 = 设置值 + (base − `appearance::UI_BASE`)，设置值钳 10–30（`appearance::FONT_SIZE_MIN/MAX`），档位 小15/中16/大17/特大18；文档字体档单独 16/18/20/22）：

| 档 | 值（默认设置下） | 用途 |
|---|---|---|
| caption | ui(10) | 徽标、scope 标签、stat 标签 |
| secondary | ui(11) | 辅助说明、时间列、git 面板正文、footer |
| **secondary+** | **ui(11.5)** | **行描述（set_row desc）、主题卡名、模型行副文** |
| **body** | **ui(12)** | 面板正文、按钮、输入框、菜单行、设置正文（基准档） |
| **body+** | **ui(12.5)** | **选项文字（语言行/字体列表）、misc 的值文字** |
| emphasized | ui(13) | 设置导航、富菜单主行、列表强调行 |
| title | ui(14) | 弹窗标题、pill 菜单、选中行主文字 |

**会话轨 `sess_size(delta)`**：正文 0、操作栏 −1、气泡/工具卡 −2、bash/meta −3；markdown 内部规则不变。

禁止：
- 绕过双轨的裸 `px(n)` 字号、tailwind `text_sm/text_xs`（存量已收敛，见 §9）。
- markdown / 终端 / TextInput 的内部字号是**渲染特例**，不经 ui_size，但值必须按本文档记载的固定值来（markdown 表头 11 等）。

**终端（派生特例）**：字体 = JetBrains Mono（全应用唯一内置 mono，Regular/SemiBold/Bold/Italic 四字重，终端显式关 calt 连字保持 xterm 语义）；字号 = 面板字号（设置档 15/16/17/18 即终端值），行高 1.25×；面板字号变化后终端下一帧自动重测 cell 并重排（含 PTY resize），无独立设置项。

---

## 3. 图标体系

入口 `ui::icon(name, size, color)`。size 只允许 6 档通用 + 1 个语义特例：

| 令牌 | px | 用途 | 禁止用途 |
|---|---|---|---|
| ICON_INDICATOR | 10 | checkbox 勾、状态点、行内 meta 小图标 | — |
| ICON_XS | 12 | 行内关闭 ×、工具卡小图标、面包屑 chevron、**topbar 标签** | — |
| ICON_SM（默认） | 14 | **菜单项、列表行、按钮内、文件树** | — |
| ICON_MD | 16 | 独立强调图标、statusbar tab、空态图标 | — |
| ICON_LG | 18 | 图标按钮内部（psp 行操作钮、topbar 图标钮） | — |
| ICON_XL | 20 | 窄幅图形光学补偿（墨迹明显窄于 24 盒的 lucide 图形，如 plug ~10/24 宽）：与相邻满幅 ICON_MD 图标视觉等重；目前无在用用例（设置导航 plug 曾试 XL 偏高，定 LG） | 不得当通用放大档随意取用 |
| CHECK_CARD（语义特例） | 24 | **卡片「已启用/已安装」✓，全局唯一尺寸** | 下拉/菜单行选中勾不归它（归通用档）；不得挪作他用 |

规则：
- 图标↔文字 gap 8（SP4）；图标在按钮内默认 ICON_SM，图标按钮走 §5.2 的方形槽。
- 关闭 × 全项目统一 ICON_XS（12）。
- **「更多」图标全项目唯一 = lucide ellipsis（裸三点）**；禁止再引入第二种 more 变体。
- iconfont「新建会话」19px 等**品牌特例**仅限 startup logo（88）与该处，不得扩散。
- icon hover 动效（scale 1.06 + 上抬 1px）见 `docs/UI设计/主界面UI设计说明.md` §14。

---

## 4. 圆角体系

| 令牌 | px | 用途 |
|---|---|---|
| R_XS | 3 | checkbox、徽标、高亮词底 |
| R_INLINE（行内小件） | 5 | **输入框、下拉触发器、列表行、菜单行、主题卡、键帽、行内小图标钮**（见 §10） |
| R_CTRL（默认控件） | 6 | **一切文字按钮、图标按钮、tab** |
| R_CARD | 8 | 菜单/弹层容器、会话/项目列表行、面板内卡片 |
| R_MODAL | 10 | 弹窗卡片（含大卡顶条与整体） |
| R_SHEET | 12 | 大卡片（设置/系统提示词）、hover 浮卡 |
| R_PILL | 16 / full | composer 胶囊、pill、开关、圆点（rounded_full） |

规则：同语义同值。**能点的散件（按钮）走 6、被塞进行里的容器件走 5**（两档语义见 §10 实测表）。"弹窗圆角"只有三条语义：菜单壳 8、标准弹窗 10、大卡 12。窗口装饰（CSD）10px 是系统特例。

---

## 5. 控件规范

### 5.1 文字按钮

三种高度档，变体三种色：

| 尺寸 | 高 | 水平 padding | 字号 | 圆角 |
|---|---|---|---|---|
| BTN_SM | 24 | 8 | ui(11) | 6 |
| BTN_MD（默认） | 28 | 12 | ui(12) | 6 |
| BTN_LG | 32 | 14 | ui(12) | 6 |

| 变体 | 底 | 文字 | 边框 | hover |
|---|---|---|---|---|
| Primary | accent | accent_contrast | accent | accent_hover |
| Secondary | 透明 | text | **t.border（1px）** | bg_hover |
| Danger | 透明 | t.danger | danger_alpha(t, 0x59)（35%） | danger_wash()（红 12%） |

规则：
- 全项目只有这一张按钮表：git 面板小钮 → BTN_SM；弹窗按钮 → BTN_MD。
- **设置页入口 `config_button` 只有两档：`small` = BTN_MD(28)，默认 = BTN_LG(32)**（表单主按钮取 LG；实测表见 §10.4）。
- Danger 三套红（widgets hsla 系 / overlay t.danger 系 / psp danger_alpha 系）**只保留 theme.rs 语义系**：`t.danger` 文字 + `danger_alpha(0x59)` 边 + `danger_wash()` 底。硬编码 0xd8626a 仅允许出现在窗口关闭钮（OS 惯例特例）。
- 弹窗按钮排布：右对齐、gap 8、次要（取消）在左、主要（确认）在右。危险确认钮用 Danger 变体（透明底 → hover 红 12% 洗底）。

### 5.2 图标按钮

方形、无边框，圆角 6，hover = bg_hover：

| 尺寸 | 方形槽 | 内图标 | 用途 |
|---|---|---|---|
| IB_SM | 22 | 14 | tab 关闭 ×、行内 ⋯ 触发钮 |
| IB_MD（默认） | 28 | 16 | 行操作钮、弹窗关闭 × |
| IB_LG | 32 | 18 | topbar、psp 标题行操作 |

特例：窗口控制钮 28×28、hover 芯片圆角 CTRL(6)、组内 gap 2（ZCode 桌面端同款节奏，2026-12-04 用户令替旧 42×40 OS 全高无圆角例；图标仍走 LG 18）；关闭钮 hover 红 = ZCode destructive 中性红（`theme::wc_danger_hover`：dark red-500 / light red-600，**非主题染色 danger_hover**）；composer 发送/停止 36×36 正圆（圆角 18，运行中收成 9）；大卡关闭钮 30×30 红底 hover（破坏性区域语义）；topbar/statusbar 高 40（chrome 层，两条等高；两条 bar 上沿均不画 border_t，激活 tab 上沿不画线只留左右分隔）；**bar 内 tab 高 = bar 高 −4**（topbar tab 底缘 mb(−1) 融入下方内容区，statusbar 激活卡顶缘贴 dock 连体）。

- 行尾动作钮（列表行 hover 显影的图标钮）唯一画法 = `ui/kit/button.rs::icon_btn`：IB_SM 22 槽 + 内图标 MD 16 + 圆角 INLINE + hover `bg_hover`（任务行/子代理行等列表行统一入口；IB_SM=14 的表档留给 tab 关闭等窄行件）。槽位 token：`tokens::ib::{SM,MD,LG}`。

### 5.3 开关 Switch

| 尺寸 | 轨道 | 圆角 | knob | 位置（关/开） |
|---|---|---|---|---|
| SW_MD（默认） | 28×16 | 8（半高） | 10 | ml2 / ml14 |
| SW_SM | 24×14 | 7 | 8 | ml2 / ml10 |

- 双色互换制（2026-10-12 定稿）：开关只用 accent + bg_panel（未选中 chip 同款底色）两色，两态对调：
- 三态（`SwitchMark`：Off / Mixed / On）：
  - **On（全选）** = accent 实底 + bg_panel 色 knob，knob 在开位；
  - **Mixed（部分选中）** = accent 减淡铺底（`tokens::switch::MD_MIXED_ALPHA`）+ 同色调略深描边 + knob（bg_panel 色）在开位；
  - **Off** = bg_panel 底 + border + accent 色 knob，knob 在关位；
  - 用于「一组若干项」的总开关（技能分组 / 扩展全局 / MCP 全局）：部分看轨道浓度，具体数字交给旁边的 `{enabled}/{total}`。禁用仍是整体 opacity 0.5（别拿减淡轨道当禁用）。
- 选中 = accent 底 + bg_panel 色 knob；未选 = bg_panel 底 + border + accent 色 knob；禁用整体 opacity 0.5。
- 开关唯一画法 = `ui/kit/switch.rs`（`switch_base` / `switch_base_sm` / `config_switch` / `group_switch`；settings 侧为转发）。
  - **SW_MD 28×16**：默认档（设置页、组头、模型页）。
  - **SW_SM 24×14**：紧凑档，用于 28px 行高的行内件 —— 当前唯一消费方 = 034 会话区底部状态栏开关（composer 功能栏 MCP 右侧）。需要更小开关必须用它，**禁止自造第三种尺寸**。
- 状态直切、无动画。

### 5.4 复选框 / 单选

| 部件 | 值 |
|---|---|
| 方框 | 14×14，圆角 3，边框 1px（选中 accent 底，未选 border） |
| 勾 | icon CHECK @ ICON_INDICATOR(10)，色 **accent_contrast**（统一） |
| 单选 | 14 圆圈 + 6 内点，选中描边 accent |
| 选项/分项文字 | 统一 `text_muted`，**选中只加粗（SEMIBOLD）不变色**；分项标签比节标题小一档（ui12 常规，节标题 ui13 semibold），层级靠字号字重表达 |

### 5.5 输入框

| 项 | 值 |
|---|---|
| 单行高 | 30（紧凑档 20 = 行内改名/过滤框，见 §10.4） |
| 多行高 | 170（约 8 行，可拖） |
| 圆角 | **5（R_INLINE）** |
| 边框 | 1px；未焦 = t.border，**聚焦 = accent**（不做双圈 focus ring） |
| 底色 | bg_panel |
| 字号 | ui(12)（随面板字号缩放） |
| placeholder | text_faint |

composer 胶囊（rounded16、pt10 pb7、AutoGrow 3–10 行）为既有特例，内部行框契约不变。

### 5.6 菜单 / 下拉弹层

| 部件 | 值 |
|---|---|
| 容器 | min_w 200，p 4，圆角 8，border 1px，shadow_lg，max_h 75% 视口 |
| 行 | 水平 padding 10，垂直 padding 7，图标↔文字 gap 8 |
| 行图标 | ICON_SM(14) |
| 行文字 | ui(12)；副行/描述 ui(11) text_faint |
| 快捷键/右注 | ui(11) text_faint，`ml_auto` 右对齐 |
| 分隔线 | 1px t.border，上下留白 6 |
| 子菜单 | 沿父容器右侧 +4 偏移（间隙恒 4px），行对行；父卡向上弹时行位按卡底缘折算。实现锚定：子卡挂主行 `absolute left:100% + ml8`（主卡右留白4 + 偏移4，不随主卡实宽浮动；**禁止** left 写死像素——主卡 min_w 200 会被长文案撑宽，写死必穿帮） |
| 弹出方向（统一算法） | 锚点在视口**上半 → 向下弹，反之向上弹；左半 → 向右弹，反之向左弹**（两轴独立判定，恰在中线按「反之」）。唯一实现 `ui::popup::PopupEdges`（边锚定制：向上/向左弹给 bottom/right，免量内容尺寸）；toast 与会话栏（psp）全套浮层已接入，新锚定浮层一律走它。**算法只裁方向，精准对齐归调用方**——如 psp 会话/项目右键详情卡：锚右键点四象限，左缘对齐鼠标 x、上/下方各让 12px 防误点 |

锚定与防抖沿用 `ui/dropdown.rs`（弹层 mt4、窗口收口 margin 8、防抖 300ms），不在本文重复。

### 5.7 弹窗

| 部件 | 值 |
|---|---|
| 遮罩 | 黑 35%（模态）；非遮挡菜单 dim=false 走 `ui/overlay.rs::layer` |
| 宽度档 | **380 / 500 / 620 / 760**；大卡 = 相对 0.8×0.98 |
| 内 padding | 16（大卡 body px30 保留） |
| 圆角 | 10 |
| 标题 | ui(14) Semibold；标题行高 36 + 关闭钮 IB_SM/ICON_XS |
| 按钮行 | 见 §5.1：右对齐 gap 8，mt 16 |

宽度档映射：小确认 380；表单/中型 500；模型选择/会话搜索 620；diff/大查看器 760；项目选择维持 500×500。

### 5.8 列表行

| 列表类型 | 行高 | 选中态 | hover 态 |
|---|---|---|---|
| 紧凑（文件树） | 24 | 中性薄纱底 + 1px accent 描边（多选高亮，见下） | bg_hover |
| 标准（设置侧栏、picker、字体列表） | 30 | bg_selected + Semibold | bg_hover |
| 主列表（psp 会话行） | 34（色条 32，上下各内缩 1px，相邻条间留 2px） | 中性薄纱底 + 1px accent 描边 + Semibold | 中性薄纱底（无描边，同色更浅不变） |
| 弹窗选择行（项目选择） | 40 | 行尾 check | bg_hover |
| 任务列表（046） | 36，行间另加 4 间距（SP2） | bg_selected + Semibold | bg_hover |

- **选中态统一 bg_selected**（psp 主列表例外：中性前景薄纱，见 §8）。
- **选中行 1px accent 描边（2026-11-08 用户定夺）**：仅两类——psp 会话行选中（挂绝对定位色条上，不动行体布局）与文件树多选高亮（行框 border_1 恒挂、只换色不抖行）；bg_selected 系列表（设置侧栏/picker 等）不加。
- psp 行高 34 = 真行高，选中/悬停色条 32 与行高分离（上下各内缩 1px），不用 mb 补偿。
- 行内结构：pl10 pr10 gap8；图标 ICON_SM(14)；时间/数字列定宽右对齐。

### 5.9 滚动条

`ui/psp_scrollbar.rs` 既有常量即标准：thumb 宽 6、内缩 4、hover/拖拽 10、min thumb 25、最大不透明 0.7、autohide 3s + 1s 淡出、全圆角。**容器统一 w10**。

### 5.10 悬浮提示 tooltip

唯一入口 `ui/tooltip.rs` 的 `WithTip`，禁止直摸 `gpui_component::tooltip::Tooltip`：

| API | 文案 | 用途 |
|---|---|---|
| `.with_tip(key)` | i18n 键，每次弹出过 tr 随语言切换 | icon 钮/可交互元素的悬停提示 |
| `.with_tip_action(key, action)` | 同上 + 键位 chip（`Kbd` 右挂，样式「Ctrl+P」灰底键帽） | 有全局快捷键的钮；键位查 keymap 自动跟随绑定 |
| `.with_tip_text(text)` | 动态直排（快捷键拼接等），不走 i18n | 动态文案 |
| `.with_tip_detail(text)` | 多行错误详情：固定 350px 宽、高 100–300、超高滚动、pre-wrap | 错误详情浮层（默认盘自适应装不下多行时用） |

机制：gpui 原生 tooltip 手势——悬停 **350ms** 自动弹出（vendored gpui 本地改动，上游 500ms，升级需重套）、移开即收，应用层不写 hover 状态机；手势只挂 stateful 元素（`.id()` 必须先行）。提示卡样式 = gpui-component `Tooltip` 默认盘（tip_view 收口），不另行定制。

不属 tooltip 的悬浮物：psp 项目路径悬浮条 / 会话·项目右键详情卡（自绘 overlay，可交互；右键召唤、点外即收，见 psp_overlays.rs）。

### 5.11 滑块（range slider）

设置页唯一的连续量控件（首用 = 界面页「会话内容宽度」）。代码落点
`ui/kit/slider.rs` 的 `width_slider`（settings 侧经 `widgets` 转发）：

| 项 | 值 |
|---|---|
| 元素高（= 命中带） | 18（轨道只有 4px，命中带必须放大） |
| 轨道 | 4px 高、全圆角、`t.border` |
| 已选段 | 同轨道几何，`t.accent` |
| 旋钮 | 12px 圆，`t.bg_panel` 填充 + 1.5px `t.accent` 描边（中心行程 = 元素宽 − 旋钮径） |
| 默认宽 | 180 |
| 步进 | 数值域自定（宽度 = 20px/档） |

交互：点轨道即跳值、按住连续拖（拖出元素范围仍跟手）；拖动中只写内存预览
并重绘（消息列与 composer 同帧同步变宽），**松手才落盘**。实现走
`canvas` + 窗口级 `on_mouse_event`（与 §5.9 滚动条同一机制），拖拽标志放
thread_local——paint 期每帧重注册闭包，局部变量活不过一次重绘。

### 5.12 面板控制栏（020-1 整合面板）

上下子面板（会话列表 / 文件树）的**控制栏统一 38px 高、一律无下 border**；控制栏钮盒高 30、图标档位左二 LG18（icon+文字）/ 右三 MD16（纯 icon，搜索已降级并入右侧组）；分隔条感应厚度 12px、视觉与交互全按 §5.13 统一分隔线规范，双击复位 50%。代码落点 `tokens::panel_ctrl`（BAR_H=38 / BTN_H=30），分隔线数值归 `tokens::divider`。

### 5.13 分隔线（统一规范）

壳内可拖拽分隔线共用一套契约：**常驻 1px 细线；hover 与拖拽同款 3px accent 粗线；感应厚度统一 12px**（粗线宽度唯一落点 = `tokens::divider::HOVER`；`tokens::divider::HIT`；竖直分隔线的摆位另定：面板侧 3px 避让列表滚动条，其余 9px 落在内容侧）。高亮线一律 absolute 覆盖在常驻线之上、不占布局。

**唯一实现**：`ui::divider`（`LineSpec::{vertical,horizontal}` + `line`）。新增可拖拽分隔线一律调它，禁止就地手画。常驻线/highlight 颜色也由该函数按主题语义 token 统一取（细线灰 `border_alpha(0x99)` / accent），调用方不各传一种灰。

高亮态一律用布尔状态位（`hovered || dragging`）驱动，**不得用 gpui 的 `hover`/`group_hover` 改粗细**。现有四处（末一处为静态分区线，不接交互）：

| 分隔线 | 位置 | 感应带 | 两端缩进 | 高亮状态位 |
|---|---|---|---|---|
| 内容区 ⇆ 左面板（竖） | content-col 左缘 | 12px（板内 3 + 内容侧 9） | 0（全高贴缘） | `LayoutUi::slp_hover` / `slp_drag` |
| dock 上下分区（横） | 会话列表 ⇆ 文件树之间 | 12px | 10（对齐列表右线） | `LayoutUi::split_hover` / `split_drag` |
| 插件面板分区（横） | 快捷面板各 section 之间 | 12px | 0 | `PluginEntry::split_hover` / `split_drag` |
| 任务页分区（静态） | 左列表⇆右列（竖）/ 详情⇆日志（横） | —（无交互） | 15（对齐页边距，横竖同值） | 无（`active` 恒 false） |

横线在感应带内垂直居中（`(band - thick) / 2`）= 粗细变化中线不动；拖拽跟踪各自在壳层/面板层做（内容区在 `app-body`、dock 在 `app-body`、插件在面板透明覆层），不进本组件。代码落点 `tokens::divider`（LINE / HOVER / HIT，数值唯一落点，勿在此复写）。

---

## 6. 颜色使用规则（交互态）

只引用 theme.rs 语义 token，禁止裸 hex（除 §5.2 特例与 bucket_color 固定类别色）：

| 语义 | token |
|---|---|
| hover | bg_hover |
| selected | bg_selected（列表/菜单选中） |
| 主色底 | accent / accent_hover |
| 破坏性 | danger 系（见 §5.1，唯一表达） |
| 占位/最弱文字 | text_faint |
| 通知点三色 | NOTICE(0x3AA6D0 青蓝=完成) / WARN(0xFACC15 黄=内部中断) / danger(红=外部错误)——语义见 §8 会话状态槽 |
| 任务状态四桶 | 成功青 NOTICE / 错误红 danger / 叫停与意外中止黄 WARN / 取消灰 text_dim；子代理、会话后台任务、046 自动任务同一套，代码唯一实现 `tasks::registry::status_color`（2026-11-30 用户定规）。色只落点（状态点/点色/spinner），**状态文字一律正常色不上色**（2026-11-30 用户令） |
| 工具卡/代码底 | tool_bg（bg ±3%） |
| 细微洗色 | bg_subtle |

主题一致性不变量（border 对比、hover<selected 亮度递进、text 五级阶梯单调）由 `theme.rs::semantic_ladder_holds_for_all_themes` 测试守护，新增主题必须过该测试。

---

## 7. 对齐规则

- 图标与文字一律垂直居中（items_center），禁止基线对齐。
- 表单：标签左对齐；标签↔控件 gap 8，控件间 gap 8，行距 12，区块间距 20。控件列起点对齐（不同表单页同一列宽节奏）。
- 列表：行内左对齐起于 pl10（psp 一体列表除外，见下条图标对齐线）；时间/数字/快捷键列右对齐（右缘 pr10）。
- **图标对齐线（topbar 收放钮 ⇄ psp 列表 ⇄ 状态栏首 tab）**：收放钮图标与 psp 列表行图标（项目 folder / 会话 / 伪标签）共用一条视觉左缘，状态栏首 tab 卡片左缘也落在线上，单一来源 `ui/tokens.rs::align::ICON_LINE`（现值 12）。两侧从它反推：收放钮 `ml = ICON_LINE − (钮盒30 − 图标18)/2 = 6`；psp 列容器 `px 10`（唯一水平留白），行内 `pl = ICON_LINE − 10 = 2`（对齐补偿，非留白）；状态栏 tabs 容器 `ml = ICON_LINE`。**改线只改 ICON_LINE 一个数**（规范本条 + tokens 常量 + 锁定测试断言三处记账），两侧边距与 session 渐隐量宽公式全部自动跟随。状态栏设置钮图标右缘对齐列表右线（容器 LIST_PX + 行 pr LIST_PX = 2×LIST_PX，右对齐 + pr 直取）。
- 弹窗：标题左对齐、关闭钮右上；按钮行右对齐。
- 分栏容器：设置页**左列表列宽统一 450**（`ui/kit/layout.rs::LIST_W`，模型/扩展/技能/MCP/子代理五页）；设置**主导航列 160**（settings/form.rs big_card：界面/模型/技能… 那列；勿与 sidebar_shell 混淆）；子页清单基座 `sidebar_shell` 240（未走 LIST_W 的页用）；工具定义左列 200。

---

## 8. 状态与动效

| 状态 | 规则 |
|---|---|
| hover | bg_hover；按钮主色变 accent_hover；危险变 danger_wash |
| selected | bg_selected（唯一表达） |
| focus | accent 1px 边框（仅输入框类）；按钮不做 focus ring，键盘焦点走 hover 同款底 |
| disabled | opacity 0.5，去掉 hover 响应 |
| 图标 hover | scale 1.06 + 上抬 1px（paint 期矩阵实现） |
| toast | 全项目两处（status 居中 / ext notice 右上）统一主题配色：`bg_panel` 底 + `t.text` 文字；边框 status 用 `t.border` 2px、ext 用类型色 1px（右上 7px 类型色圆点）；尺寸自适应内容，max 600×200，超高滚动，自动换行，左右 padding 20；定位纵边走 §5.6 统一弹出算法（status 只取纵向判定、水平居中独立保留；ext 右上槽 = 上半向下+右半向左） |
| 会话状态槽 | 15px 槽：运行 = spinner(accent)；轮歇但后台任务还在跑（095-1 台账 running>0，载体 shell）= monitor-play 图标 `icon::SM` accent（与 spinner 互斥：转圈优先）；无后台任务而有子代理在飞（044-3，2026-12；数据同台账 subagent 载体，决策 #22）= bot 图标 `icon::SM` accent（后台任务外延包含子代理，两标记互斥由优先链保证）；活动态整体压过终态通知点，tip「后台任务运行中」/「子代理运行中」；agent 结束时**窗口无焦点或本会话已转后台** → 通知点三色：**外部错误/崩溃 = 7px 红 `t.danger`**、**内部中断（stopReason length/aborted，超时/上限停止）= 7px 黄 `WARN`**、**正常完成 = 7px 青蓝 `NOTICE`**（只是"跑完了回来看"，不承载对错）；绿色不作通知点（绿色只表达正确性）；点径统一 7px，切入会话即清 |
| topbar 指示区分隔线 | 钮区（收放/菜单）与指示区之间（2026-12 用户令）：1×18 border_alpha(0x8c) 竖线（视觉同窗口钮区 title_sep），**左右 padding 各 20px**（2026-12-03 用户定夺，非 SP 档——钮盒自带内边距，SP4 视觉不均）；仅任一指示可见时渲染（n=m=0 不出线，避免尾悬空）；指示间 ml SP4、icon↔数字 gap SP4 |
| topbar 后台任务总数 | 指示区首位（095-1，2026-12 用户令加）：monitor-play **16**（ICON_MD「独立强调图标」档，2026-12-03 用户令：LG 18 满框字形视觉大于三横细线字形）accent + 运行数 **13px 写死**（2026-12-03 用户令：不随面板字号联动——面板档 15→18 时 ui(10) 会从 13 放大到 16；取 footer ui(10) 在面板最小档 15 的渲染值定死）accent，gap SP4；n=0 不渲染不占位；非交互，tip「后台任务运行中」；数据 = 095-1 台账全 PF 投影（tasks/agent/index.rs：psp 清单 + 观察集） |
| topbar 子代理总数 | 后台任务指示后（**ml 19px**——收放↔菜单钮视觉间距等值，2026-12-03 用户令数字↔bot 视觉等距；044-3，2026-12 用户令加，**分开两个指示不合并**）：bot **16**（同上 ICON_MD 档）accent + 运行数 **13px 写死**（同左：不随面板字号）accent，gap SP4；m=0 不渲染不占位；非交互，tip「子代理运行中」；数据 = 同一张台账的 subagent 载体（tasks/agent/index.rs `total_running_by(Subagent)`，095-1 决策 #22，跨会话、跨重启诚实；池求和口径已退役） |
| psp 会话行局部字号 | 标题 = 面板设置值（ui12 基准）；时间 = **面板−2** `ui(10)` text_faint 右对齐列；「显示更多」= **面板−1** `ui(11)` **text_faint（placeholder 色）**，hover 回正文 |

---

## 9. 存量收敛清单（按热点排序，落地时逐条销账）

历史存量收敛（按钮尺寸/裸字号/图标档位/danger 红/弹窗圆角/行高/滚动条容器/勾色/描边/文档漂移）已全部落地：令牌常量住在 `crates/app/src/ui/tokens.rs`（单测锁定数值，改值须先改本文再改代码），公共控件收口在 `ui/kit/`。仅剩低频图标尺寸与 `ui(9)`、`ui(10.5)` 两处旧字号按「改到即收敛」策略滚动（见 §10.5），新增代码一律直接取本文令牌。

---

## 10. Settings 已实现组件实测表（事实标准 · 新页面照抄）

> 本章把 settings 里**已落地的**组件逐件量下来，作为可复制的清单。
>
> 使用规则：**新页面照本章抄数**；本章与 §1–§9 冲突处以本章为准（通用规则只约束本章未
> 覆盖的新组件）；抄到一半发现缺项，**补进本章再写代码**，不要现推。
>
> 量取基准 = `ui(n)` 的 base 值（base 是设计稿档；`ui_size(base) = 面板设置值 + (base − UI_BASE)`，
> 「界面字号」默认 15 时 ui(12) 渲染为 15）；凡走 `ui_size()` 的尺寸都随「界面字号」缩放，
> 本章只写基准值。括号里是代码落点，抄前读一眼那个函数。

### 10.1 大卡窗框（`ui/overlay.rs::big_card`，设置/系统提示词/工具定义共用）

| 部件 | 值 |
|---|---|
| 整卡 | 宽 `0.8×` 视口、高 `0.98×`、r**12**、1px `t.border`、`shadow_lg` |
| 顶条 | h**36**、`pl` **30**、`bg` chrome、`rounded_t` 12、下边 1px `border_alpha(0x73)` |
| 标题 | ui(13) SEMIBOLD `t.text`（空串 = 无标题，左导航即身份） |
| 关闭钮 | **30×30** r**7** 图标 **13** `text_muted`，hover = 红底白字（`0xd8626a`，OS 惯例特例） |
| 左导航列 | w**160** `bg=t.nav`、`p 8 / pt 12`、`rounded_bl 10`、右边 1px `border_alpha(0x66)` |
| 导航项 | `px 10 / py 7.5`、`mb 1`、r**8**、gap **9**、ui(13)、图标 **15**（`plug` 例外走 ICON_LG **18**：窄幅光学补偿，见 §3；XL(20) 行内偏高已否，2026-12-09 用户定稿）；**图标槽固定 ICON_LG 18 方形、不收缩，字形在槽内居中、各按自身档位**——标签列不随图标大小偏移（2026-12-09，plug 独大曾把 Extensions 标签右推 3px）；激活 `bg_selected`+SEMIBOLD+`t.text`+icon accent，否则 `text_muted`+hover `bg_hover` |
| body 外衬 | 分栏页 wrapper `pt 14 / pb 16`、**px = 0 全出血**（扩展/模型/技能/MCP/子代理五页）；单列页（界面/其他/关于/快捷键）body 自带 `pt 22 / px 30 / pb 30`（§1 大卡特例） |

### 10.2 两栏骨架（`two_pane` + `sidebar_shell` / `sidebar_list` / `detail_shell`）

> 弹窗内页 tab 行（`top_panels.rs::sysprompt_nav`，2026-12-12）：`px 10 / py 7.5`、`mb 1`、r**8**、
> 字号 ui_size(**12**) mono、行高亮 = `border_l_2` accent 选中 / 透明未选，激活 `bg_selected`+SEMIBOLD+
> `t.text`，否则 `text_muted`+hover `bg_hover`。tool_row 同款形态（ui-raw: ok 豁免，kit 无件）。

| 部件 | 值 |
|---|---|
| 侧栏基座 `sidebar_shell` | 默认 w**240**，但**现有五页（扩展/模型/技能/MCP/子代理）一律 `.w(LIST_W=450)` 覆盖**——新建分栏页照 **450** 抄，240 只当兜底默认值；`h_full`、右边 1px `t.border`、**不刷底色**（列表区与详情同底） |
| 列表容器 `sidebar_list` | `px 6 / pt 8`，滚动容器；**列表页统一 `px 7`**（扩展/技能/MCP/子代理） |
| 列表行 `sidebar_item` | h**30**、`px 8`、`mb 1`、r**5**、gap **8**、ui(12)；激活 `bg_selected`+SEMIBOLD+`t.text`，否则 `bg_panel`+`text_muted`，hover `bg_hover` |
| 组头 `group_header` | `px 8 / pt 8 / pb 13`、ui(10) SEMIBOLD `text_dim`，右侧 aside（计数 + 三态开关） |
| 详情区 `detail_shell` | `p 20`、`gap 16`（`gap_4`）、ui(12)、纵向滚动 |
| 详情内区块 | 常见 `p 15`（技能/MCP/自定义模型/子代理表单）；区块内行距 **8**、次级行距 **12** |
| 列宽常量 | `LIST_W = 450`、主导航列 160、侧栏 240、工具定义左列 200 |

### 10.3 行与文本块

| 件 | 值 | 落点 |
|---|---|---|
| set-row（界面/其他页单列行） | `gap 14 / py 13`、下边 1px `border_alpha(0x40)`；左列 title ui(13) SEMIBOLD `text_muted` + desc ui(**11.5**) `text_dim`、左列内 gap 2；控件靠右 | `set_row` |
| field（label 上 / 控件下） | 纵向，`gap 5`；label 走 section_title | `field` |
| section_title | ui(11) SEMIBOLD `text_dim` | `section_title` |
| 说明 / 错误 | ui(11)，`text_dim` / `t.danger` | `note` / `error_note` |
| mono 值块 | ui(11) + `MONO_FAMILY`，`nowrap + ellipsis` | `mono_text` |
| 统计/计数 | mono ui(10) `text_dim`（如组头 `3/12`） | `group_switch` |
| 列表行分隔线 `list_row_divider` | 1px `border_alpha(ROW_ALPHA=0x66)`——**比卡片边框细且淡**；左右内缩对齐行内容留白（模型列表 12/24、任务日志 12/12），绝对定位 overlay 不占布局（行容器须 `.relative()`，首行不挂）；**禁就地手画满宽 border_t**（不满铺顶两头） | `layout::list_row_divider` |

### 10.4 控件族

| 控件 | 值 | 落点 |
|---|---|---|
| 按钮 | **small = §5.1 MD(28/px12/ui12)、默认 = LG(32/px14/ui12)**；设置页表单主按钮一律 LG，行内/列表小按钮 MD | `config_button` → `ui::button` |
| 开关 | **28×16** r8、knob **10**（关 `ml 2` / 开 `ml 14`）；双色互换：关 = `bg_panel`+border+`accent` knob，开 = `accent`+`bg_panel` knob，**Mixed = accent×0.45 轨道 + knob 开位**；禁用整体 opacity 0.5 | `switch_base` / `config_switch` / `group_switch` |
| 输入框 | 单行 **30**、多行 **170**、**紧凑 20**（行内改名/过滤，内件 XSmall 零富余）；r**5**、1px（聚焦 `accent`）、底 `bg_panel`、ui(12)（compact ui(11)）、placeholder `text_faint` | `TextInput`（`ui/text_input.rs`） |
| 下拉/选择器触发器 | **250×30**（字体槽 **100×30**）×1px r**5**、`px 9`；开态边框 `accent`；标签真居中（绝对定位铺满，箭头贴右） | general 字体/字号、agents 下拉 |
| 菜单行（页内小菜单） | h**28**、`px 8~10`、r**5**、gap **6~8**、ui(12)；容器 `p 4~6` + r8 + `shadow_lg` | 排序/字体/语言菜单 |
| 单选 | **14** 圆 + **6** 内点（选中：accent 边框 + accent 点），标签 ui(12)、间距 7 | general 语言行 |
| 档位钮（两/三档选择） | **72×30**（长英文标签档 **116×30**，如终端窗口「PowerShell」）、`px 10`、r**5**、gap **8**、ui(12)；选中 accent 描边 + `bg_selected` + SEMIBOLD，未选中 border + `bg_panel` + `text_muted`（只加粗不变色，§5.4），hover `bg_hover` | misc 发送模式/折叠档/终端窗口、general 放置功能面板（`tokens::seg`，长标签档 `seg::W_LG`） |
| 徽标 scope_tag | `px 5 / py 1`、r**3**、ui(10)；项目 = indigo `hsla(.63,.86,.62, .12/.85)`，其他 = 中性 12% 纱 | `scope_tag` |
| 状态点 | **7** 圆 `rounded_full` | `status_dot` |
| 行内小图标钮 | **24×24** r5（其他页）、垃圾桶 **28×28** r5（danger 35% 边 + 6% 红底） | misc / plugins |
| 工具条开关钮 `icon_toggle` | **24×24** r**6**、图标 **14**；按 = accent 16% 洗底 + accent 图标，否则透明 + `text_muted`，hover `bg_hover`，禁用 0.4 | kit/toggle.rs（083 搜索条） |
| 工具条文字开关 `text_toggle` | 同槽（h**24**、`px 6`、r**6**），文字 mono ui(11) BOLD；按 = accent 16% 洗底 + accent 字 | kit/toggle.rs（083 搜索条 Aa/ab\|/.*） |
| 键帽 Kbd | 高 **22**、`min-w 22`、`px 7`、r5、mono ui(11)；底 `cap_bg`、1px border、底部 1px 硬阴影（edge = border 混深） | shortcuts |
| 主题卡 | 高 **36**、r5、1px border（选中 → **2px** accent）、`px 8`、gap 6、底色 = 该主题 `bg`；**每行 5 槽等宽、gap 8、mt 8**；槽位外包无 padding 容器（否则 flex 不等宽） | general 外观页 |
| 滑块 | 180×18、轨道 4、旋钮 12（同 §5.11） | `kit/slider.rs::width_slider` |
| 步进器 `stepper` | −/+ 两钮各 **24×24** r**5** 1px border 底 `bg_panel`（ui(13) semibold `text_dim`，边界钮置灰 `text_muted`），中间值 **min-w 28** 居中 ui(12.5) semibold `text_muted`，gap **8**；点击 `cur()` 重读当前值、对齐步长网格后夹回 [min,max] 交 `apply` | `kit/stepper.rs`（misc 会话显示数/清理天数、agents 最大并发） |
| 列表行高（可缩放页） | `max(ui(11) + 19, 30)`——随字号长个，不写死 30 | models 侧栏 |
| 表单（子代理页） | label 列 = **最宽标签实测**（[`agent_label_w`]，§9-7；2026-12-03 由 w96 改实测——英文 Instructions/Environment 折行）、控件列 **w250**（下拉/输入框 30 高）、textarea **170**、行距 **8**、区块 gap **12** | agents |

### 10.5 字号补充档（§2 的档位表 +2 档）

| 档 | 值 | 用途 |
|---|---|---|
| secondary | ui(11) | 说明/注释/键帽/mono 值 |
| **secondary+** | **ui(11.5)** | **行描述（set_row desc）、主题卡名、模型行副文** |
| body | ui(12) | 面板正文、列表行、输入框、徽标正文 |
| **body+** | **ui(12.5)** | **选项文字（语言行/字体列表）、misc 里的值文字** |
| emphasized | ui(13) | set_row 标题、导航项、弹窗标题 |

存量 `ui(9)`（`kit/badge.rs::tag` 小标签，pin 徽章/picker 类型标签）、`ui(10.5)`（字号档后缀）两处按「改到即收敛」滚动（§9 策略），新增文案不许再取这两档。

### 10.6 新建设置页 checklist（照做就不会再对不齐）

1. **骨架**：分栏页 = `two_pane(sidebar_shell(...), detail_shell(...))`；单列页 = `set_row` 叠行。侧栏列宽走 `LIST_W`，不要自己量。
2. **行**：`sidebar_item` / `set_row` / `group_header` 三选一，禁止自拼行高与 padding。
3. **控件**：`config_button` / `config_switch` / `TextInput` / `width_slider` 四个入口，禁止自绘按钮与开关（市场页手搓分段控件就是反面教材：同页出现 gap 4/6/8 三种图标间距）。
4. **数字**：新尺寸先在 §10 找；找不到才新增，且**先落 `ui/tokens.rs` 常量 + 本章表格**，再写代码。
5. **抄骨架**：`docs/模板/新页面骨架.md`（一页可复制骨架，整页零字面量；含两栏/单列两种）。
6. **守卫**：`python scripts/check_ui_raw.py`——交互链（`on_mouse_down` / `cursor_pointer` /
   `on_click`）里出现裸几何字面量 = 红；存量冻结在 `scripts/ui-raw-baseline.txt`，只拦新增。
   确属特殊控件在该链写 `// ui-raw: ok <理由>` 并回来登记尺寸。
7. **对齐**：右缘对齐同一列时，宽度由同一个函数算（参见市场页 `side_col_w` 用 `text_system().layout_line` 实测标签宽，禁写死——英文标签比中文长一倍）。

### 10.7 本章收编时的两项判定

- **圆角 5 vs 6**：两条语义——**被塞进行里的容器件（输入框/触发器/列表行/菜单行/键帽）走 5**，**能点的散件（文字按钮/图标按钮/tab）走 6**（§4 的 R_INLINE）。
- **间距出现 7.5 / 9 / 13 / 14 这类非 2px 网格值**：**归 10 章的「设置页专用密度」**，不改；新页面照抄含义（行 py13 / 行内 gap14 / 导航 py7.5 / 标签↔控件 gap5），不要搬去其他面（会话区仍按 §1 网格）。

### 10.8 ui-raw: ok 豁免登记（特殊控件 · 逐条可追溯）

| 位置 | 几何 | 理由 |
|---|---|---|
| `search/results/landing.rs` `landing_row` | 行高 22 / px 4 / gap 4 / rounded 4 | Zed search landing 行逐值复刻，非 PF 档位 |
| `search/results.rs` `card_header` 外壳 | 块 p 4 / 内条 pl 4 pr 8 gap 6 rounded 4 | Zed `render_buffer_header` 逐值复刻（083） |
| `search/results.rs` `card_header` 收展钮 | 28×28 / rounded 2 | Zed `rems_from_px(28)`；不套 `ui_size`（12 基准会放大成 31） |
| `market/pi_native_market/controls.rs` `select_box`/`menu_shell`/`bracket_button` 链 | select 箭头右隙 7.56 / menu py 4 / `[ ]` 括号内距 4.6 | pi.dev Package Catalog 逐值复刻，非 PF 档位 |
| `market/pi_native_market/controls.rs` select 选项行 | py 7 | pi.dev select 选项逐值复刻 |
| `status_bar.rs` 插件 tab（`plugin-tab-*`） | 46px 宽连体卡（w 46 / mt −4 / 底圆角 9） | 与「项目」tab 同形继承（020-1 tab 卡形制） |
| `editor/statusbar.rs` 编辑器状态栏浮层（023） | 高 40、宽随内容（两侧 padding 20）浮卡、贴底 + 与控制面板相对一侧，圆角 15 仅远离窗缘的外上角一个，贴窗缘三角全方 | Obsidian statusbar 同款，用户定夺尺寸（2026-12-08 四改） |
| `status_bar.rs` 项目 tab（`project-tab`） | 同上 46px 连体卡 | 020-1 纯指示位升级为可点 tab，与插件 tab 同形同源 |
| `tasks/popup.rs` time_pick 时/分行 | h 36 | 046 HTML `tpick` 双列拾取行逐值复刻（点选不关卡连续调时刻） |
| `tasks/view.rs` `task_row_actions` 行尾钮列 | 绝对定位贴右缘（top/bottom/right 0）+ 盒 gap 11 | 2026-11-24 用户令视觉图标间距 15px = 盒 gap 11 + 图标内衬 2×2（icon_btn_lg 钮 22 − 图标 18），不在 §1 网格 |
| `tasks/view.rs` `log_output_row` 产出行文件 chip | px 8 / py 2 / rounded 6 / gap 4 / 图标 12 / ui(11) | 复刻轮末写文件块 `turn/render.rs written_files_chips` 逐值同款（2026-12-12 拍板形制），点文件名开编辑器页签 |

---

## 附：参照出处

- Zed `crates/ui`（本地 D:\github\zed 实测）：IconSize（icon.rs）、ButtonSize（button/button_like.rs）、Switch / Checkbox（toggle.rs）、ContextMenu（context_menu.rs）、Modal（modal.rs）、Spacing（styles/spacing.rs）、字号（styles/typography.rs）、圆角族 `gpui_macros rounded_*`、滚动条（scrollbar.rs）
- [Fluent 2 Layout](https://fluent2.microsoft.design/layout)（4px 基网格 spacing ramp）、[Fluent 2 Design tokens](https://fluent2.microsoft.design/design-tokens)、[Fluent UI 主题 spacing](https://storybooks.fluentui.dev/react/?path=/docs/theme-spacing--docs)
- [Material 3 Buttons](https://m3.material.io/components/buttons/overview)、[M3 图标 20/24dp](https://m3.material.io/styles/icons/designing-icons)、[M3 触控目标](https://m3.material.io/foundations/designing/structure)（本文论证其不适用于键鼠桌面）
- [GitHub Primer](https://primer.style)（16px octicons、8px 间距节奏）、[primer/primitives](https://github.com/primer/primitives)
- [shadcn/ui Button](https://ui.shadcn.com/docs/components/radix/button)（h-8/h-9/h-10、icon 16、r8）、[Dialog max-w-lg=512](https://github.com/shadcn-ui/ui/issues/7188)
