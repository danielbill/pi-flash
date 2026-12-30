# pi-flash 进度记录

> 唯一进度台账（AGENTS.md 只留铁律与路径）。**维护规则**：
> ① 每轮工作更新「当前状态」，并在「里程碑索引」顶部加**一条一行**纪要；
> ② 实现细节不进本文件——commit message 即详录（本仓库惯例：提交信息自带
>    根因/方案/验证），检索用 `git log --oneline --grep=<关键词>`；
> ③ 用户定案沉淀进下方「产品定案」节；陷阱住 `docs/agents/`（pi-rpc / gpui /
>    engineering），随踩随补去那边。
>
> 2026-10-10 压缩：2716 行 → 现行规模。详版全文在 git 历史——压缩提交的
> 父提交是最后全量版（`git log -p -- docs/progress.md`）。旧文件「当前状态
> （2025-09，…）」两节的 2025 日期为早期 agent 幻觉，已随压缩删除——
> **项目实际始于 2026-09-24**（首次提交 80d80d2）。

## 当前状态（2026-10-17）

- workspace：`crates/pi-link`（协议层，127+3 测试）+ `crates/app`（GPUI 界面，
  ~173 测试）+ `vendor/pi`（**钉版 1.1.0**，2026-10-10）；gpui 0.2.2 vendored。
- 发版：**v0.1.0 已上线**（GitHub Releases 三资产 + npm `pi-flash@0.1.0`）；
  发版操作唯一路径 `docs/RELEASE.md`；OIDC trusted publishing 已就绪，待
  npmjs 配 Trusted Publisher 后发版不碰 npm。
- 功能已通：流式聊天/steer/中断/图片、富渲染（KaTeX/mermaid/raw HTML/表格）、
  工具卡片与会话分支（fork/clone + agent 轮锚点）、模型/思考 7 档/工具预设、
  @ 文件检索、! shell、内置终端、文件树（Zed 移植）+ 文件编辑器、git 面板、
  设置页签×6（「远程控制」页代码保留、入口已隐藏）、三语 i18n、七主题、
  pif-ui UI 自动化测试链路。
- 待用户实机验收：pi 1.1.0 升级、065 拖选手感、080 发布链真机复验。
- 主线文档：`docs/PORT_PLAN.md`（复刻计划）、`docs/模块设计/*`（分模块设计）、
  `docs/bugs.md`（bug 追踪）。beads 清空，新工作 `bd create`。
- 战略（2026-10-17 定夺）：**扩展生态对接 pi，不自建插件生态**——PF 扩展
  生态边界 = pi RPC 协议面；090 自有插件框架降级远期储备。调研归档
  `docs/调研/pi-扩展生态对接调研.md`。

## 里程碑索引
- 2026-12-30 **027 SVG 预览（对齐 Zed svg_preview，beads pi-flash-zyl2）**：svg 从 MARKUP 摘出注册 `SvgKind` 双态——默认源码态（zed `is_image_file` 排除 svg 语义不变，ts html 配置零差异），eye / 右键「预览」/ `file.view_mode` 切预览 = usvg+resvg 后台栅格化（mermaid 管线同款；`usvg_options` / `TextInput` 两处共用改 pub(crate)）→ `RenderImage` 显式逻辑尺寸 img() 直绘（vendored `RenderImage.scale_factor` 是 pub(crate)，走 mermaid 配方不加 vendor patch）；栅格化键 = (rev, DPI)，单边封顶 8192（zed #56466 护栏）；换图 / 关 tab `drop_image`。自动化面 `file_tabs[].svg`；设计 `docs/模块设计/027-SVG预览.md`；用例 `test/027-SVG预览/`。
- 2026-12-25 **切模型就地切换，不再重绑杀任务**：会话 `01a2a7fe` 用户 08:29 切模型 → `set_model` 被拒（`Model not found`，长驻进程目录快照永不刷新）→ PF 重绑 = `session_shutdown(quit)` → pf-taskrunner `stopAll()` 杀掉在跑的编译且按设计不发通知 → agent 死等 13 分钟（用户正常操作即触发）。修：被拒后第一选择发扩展命令 `/pf-model-switch <provider> <modelId>`（新 `crates/app/src/session/model_switch.ts`，全档位恒挂）：同进程 `modelRegistry.refresh({allowNetwork:false})` 重读本地目录 → `ctx.setModel` → `setStatus` 广播结果；PF 侧 `InflightModelSwitch` 纯函数对账（回执 handled + 广播 ok 才算成功；非 handled 立即 Abort 防「找不到命令→文本发给模型」；失败/3s 超时退回原路径）。**运行中也允许切**（扩展命令在 isStreaming 检查之前执行）。新增 i18n `model.switch_not_found` / `model.switch_ext_timeout` / `model.switch_ext_missing`。单测 `cargo test -p app model_switch`（契约 + 结算纯函数 + GPUI 接线 5 条）；真 pi 进程冒烟 `node scripts/smoke-model-switch.mjs`（升级 vendor/pi 后重跑）。**两个只有真跑才能抓到的坑**：`setModel` 在 `pi` 根对象不在 `ctx`（冒烟抓到）；对账必须记住回执已到，否则广播后到的顺序永远等不齐（接线测试抓到）。详见 `docs/agents/pi-rpc.md`「就地切换扩展」节。
- 2026-12-15 **空转复发三修（会话 `01a27bd0`：60 秒 15 次工具调用全在等编译）**：① sleep 闸拦下 `sleep 60 && cat <task.out>` 后那句 until-loop 建议被模型 4 秒后原样照做，起了一个后台「监听器」任务（多占任务 + 多一条完成唤醒 + 自己找了 3 次 tail 轮询的目标）——`evaluateForegroundSleep` 新增 `runningBackgroundTasks` 分叉：有后台任务在跑只教「结束回合，结算会唤醒你」，until-loop 只在无任务时教；② `exit` 进 `NOOP_HEADS`（`exit 0` 曾干净放行且清台账）；③ 读在跑任务输出（bash 命令带它的 taskId）算轮询刻度 `classifyRunningOutputPoll`（文案 `pollTickNote`），不再把连续刻度梯子清零（旧：`exit 0`/`tail <task.out>`/`git status` 反复清零，7 次刻度只拦到 2 次）。模型侧：thinking 反复说「I must end the turn」但 13 轮才发出纯文本（采样顽固，只能不给它进这个状态）。另记：`session_recall` 的 recall 无输出上限，一次灌 150KB 上下文（bac-compress 项目，未动）。taskrunner 148 绿。
- 2026-12-13 **timeout 从硬上限改为预估（到点只延长，不杀）**：会话 `01a26f10` 连杀两次同一个脚本（模型 `timeout:120`、脚本需 444.8s，白烧 240s + 两次重派）——根因是语义错配：模型把 `timeout` 当保险丝而非估计值。修在语义层：声明值到点 = 只算估低，自动延到硬顶 `max(600s, 声明值)`（只延不缩、只延一次）并发**一条唤醒**（`task-extended`；硬顶到点才 `killed`）。为何用唤醒：延长点正是唯一决策点（静默延长会把「挂死发现」推到硬顶，期间模型没有回合可 stop）。四条护栏同写：结束回合最省力 / 明禁 stop+重派 / 结算带预估 vs 实际对照 / noop 闸摘要标注 `auto-extended`；三处措辞同改（schema 描述、`BASH_PROMPT_GUIDELINES`、`backgroundReceipt`）。快照分母改 `capMs ?? timeoutMs`。taskrunner 140 绿（含 `PI_FLASH_TASK_TIMEOUT_MS` QA 旋钮验延长链路）。
- 2026-12-13 **快照补行首时钟（堵「重派」而非拦「重复」）**：会话 `01a26f10` 把 `check_arch.sh \| tail -8` 丢后台，19 秒后 read 只看到 2 行（脚本输出被自己写的 `tail` 缓冲），判「没动静」把同一脚本又派一遍——两个 120s 任务并行撞 cap 被杀，白烧 125s 增钟。修：行首 `[152/600s]`（已跑/cap 同单位秒数，与 bash `timeout` 参数零换算；未声明 timeout 时只写 `[152s]`，`now` 显式入参保纯函数）——写法从分桶→ `[1m45s/2m]` → 终定同单位秒数（用户三次实测）。churn 由 keep-latest 抹平（token 零增量）。重复命令拦截**不做**（用户判它是可见性缺口的并发症）。taskrunner 131 绿。
- 2026-12-13 **空转根因（不是模型笨）**：会话 `01a26e78` 里 10 次 `cd … && echo .` 一个刻度都没记——两道守卫全被 `cd <repo> && ` 前缀挡死（noop 闸「只认单条简单命令」、sleep 闸「只认第一个顶层元素」；单测无 cd 前缀用例，绿是假象），同时 `<running_tasks>` 快照走 `deliverAs:"steer"`，派发瞬间把模型拽起来多跑一轮「无活可干」的回合（ZCode 对照：运行期模型流零注入，同模型 glm-5.3-flash 不空转）。修：快照改非唤醒通道（流式 turn_end 落盘、空闲立即 append）+ 两道闸先剥前导 cd 再判。taskrunner 单测 127 绿。
- 2026-12-07 **删等待协议节**：A/B（注入 OFF 跑真机）证实提示词教学无增量——弱模型照犯（归 noop 刻度守卫机械反馈）、强模型不需要（对照 FreeHand：200 词提示词零等待教学，无托管等待架构即无等待病）；等待治理归一机械层（bash 接管 + sleep 闸 + noop 守卫）。删 `wait-protocol.ts` + 其测试。详见 095-1 §4.5。
- 2026-12-07 **空转刻度守卫（noop-wait）**：echo 空转真机复发（session 01a24f51，glm-5.3-flash 连用户两次 steer 都压不住），重设为「先教后拦」：第 1–2 次刻度（echo/true/pwd/date/短 sleep…）只在真实输出后追加教学注，连续第 3 次拦（registry runningCount 真值、非刻度/结算清零、ls/grep 等永不判刻度）；详见 095-1 §4.5。测 93 绿。
- 2026-12-06 **bash 接管 + 前台预算 10s（`to_async_timer` 10–20s 自调）**：注册同名 `bash` 替换内置，
  只注入 `operations.exec`；预算内同步返回真实输出，超预算**不杀进程**转后台并回回执（旧 run_async 原文），
  `timeout` = 任务总长上限（锅盖 600s，到点杀进程树 + 必达通知）；`hidden` 净屏（预算内完成不写台账、
  面板标题回落命令本体）；`query_tasks` 改名 `query_async_bash_task`。前台预算三轮拍板收敛为**两档制**：
  默认 15s、per-call 参数 `to_async_timer: 0` 直接异步（显式声明收编进同一参数，避免双出口误选）。
  另修：面板标题单行省略号截断；`budgetMsFromEnv` 未设环境变量时返回 undefined（否则覆盖 per-call 档）。测 82 绿。
- 2026-12-06 **恢复前台预算闸**（真机打回，第三轮）：删预算闸是过度修正——模型立刻改成前台
  `bash` + `timeout: 240` 阻塞跑 capture.py，**比空转更贵**（阻塞 turn 四分钟 + 到点被杀活白干）。
  阈值恢复为 zcode 的 `DEFAULT_BASH_TIMEOUT_MS = 120s`，**不是** sleep 闸的 25s（两件事：25s 只作用于
  sleep 命令，120s 才是前台阻塞预算）。zcode 到 120s 会 `auto_on_timeout` 转后台，pi 没有该能力，
  「派发前拒绝并指向 run_async」就是等价物。现两道硬闸（sleep + 预算）+ 回执出路 + 等待协议节。
  测 71 绿。
- 2026-12-06 **run_async 回执补出路**：派发回执是模型决定「下一步干什么」的瞬时位置，旧文案只写禁令
  （「别查状态 / 别 sleep-poll」）不说该做什么，模型于是自己发明 echo 空转（echo 毛病的动机源）。
  改为 zcode 式收敛行 + 明确出路：「end your turn now and do real work, or just wait. There is nothing
  you can call to pass the time; no-op calls wait for nothing and only burn turns.」测 69 绿。
- 2026-12-06 **删空转闸**（用户追问「为什么还需要空转闸」）：裸 echo 闸是无界枚举（true/pwd/date/:/printf
  换原语即绕过）+ 可绕性高（无 running 上下文就放行），且 zcode 根本没这道闸。与 timeout 闸同一种
  Goodhart 学习：每加一个词都在教模型「门在哪里」。现 tool_call 钩子只剩**单道 sleep 闸**，与 zcode
  完全同构；等待引导全在提示词层（background_wait 节 + run_async guideline）+ run_async 必结算必唤醒。
  扩展单测 69 绿。
- 2026-12-06 **删 timeout 闸**（用户指出「25s 这也是 zcode 的方法」→ 复核源码证实是我误读）：zcode 的
  25s 只作用于 `sleep` 命令，其 timeout 参数从不拦截（只 min(输入||120s,600s) 钳制 + 超时转后台）；
  本仓却把 25s 套到 timeout 上（>25 一律拦），误伤 `cargo test`+`timeout:120` 正当用法，并且正是
  「模型退守写 timeout:15」的数学源头 → echo 毛病的直接前因。闸已删，25s 只留给 sleep；
  现存两道闸（sleep + 空转）+ 等待协议全局节。扩展单测 74 绿。
- 2026-12-06 pf-taskrunner 等待协议全局节（zcode 对齐档1，用户问「zcode 为何无 echo/sleep」调研后批）：
  `before_agent_start` 向 sections 注入 `background_wait` 节（结束回合=挂起等闹钟/timeout 是击杀
  上限/无操作原语等不到东西），pi sections 自带 diffing 幂等零成本；timeout 参数改写复查不落地
  （pi bash 无默认击杀上限，摘除=挂死永久挂起，闸②③已覆盖全部误读路径）。扩展单测 75 全绿。
- 2026-12-06 pf-taskrunner **bash 接管**（终版，用户令「bash 命令应该由 harness 接管，然后
  转后台，并直接返回 agent 可以休息了」）：扩展注册同名 `bash` 覆盖内置，只注入
  `operations.exec` —— 前台等待恒 **5s**（用户当天两调：「超时限制改为5秒」；zcode
  `ASSISTANT_BLOCKING_BUDGET_MS = 15_000` 只是原型，不是 zcode bash timeout 缺省值 120s，
  那是 CLI 的前台 deadline，拿它当阻塞窗口会白占 turn 两分钟，用户当场打回），预算内逐字透传内置结果，超预算**不杀进程**转后台
  并立即返回（回执照旧 run_async 话术 + 已产出尾巴），abort 同样转后台；`timeout` 参数改为
  任务总时长上限（**锅盖 600s** = zcode `DEFAULT_BASH_MAX_TIMEOUT_MS`，声明更大即钳制；
  未声明默认同值，到上限杀整棵进程树 + 结算通知；**声明再长也不跳过 5s 前台等待**——
  真机 session `01a24b3e` 发现模型给 `grep`/`sed` 写 `timeout:15`，早期「声明>预算即派发转
  后台」把快命令全丢后台，已修）。**删 `run_async` 工具**，工具面剩
  `query_async_bash_task`/`stop_task`。理由：参数级闸只能拦「声明」，真机 `bash capture.py`（不带
  timeout）照样阻塞 4 分钟——闸零触发。应急开关 `PI_FLASH_BASH_BUDGET`（0=回落内置）。
  扩展单测 80 全绿（新增转后台回执/预算到点转后台/锅盖钳制/快命令+timeout:15 不误丢后台/
  面板净屏（hidden 不写台账）/静默位用例，index 测试改走 `taskrunnerDiagnostics.runner` 起任务）。
- 2026-12-06 pf-taskrunner 空转闸（用户报「echo 毛病又犯」）：run_async 派发后模型用裸
  echo+timeout:15 空转循环等通知（sleep/timeout 两词法闸教出的边界退守，同一病根第四变异）；
  `evaluateNoopWait` 拦等待语境裸 echo（有 running 任务或带显式 timeout 才拦，零误伤），
  教学报错连替代原语（true/pwd/date/短 sleep）一并点名。扩展单测全绿。
- 2026-12-18 会话浮层寄存（用户报障）：ask 问卷卡/扩展阻塞弹窗/计划审批弹窗
  在屏时切会话漂进新会话页 + 隔窗应答错账（路由走 self.rt()）——全局槽只镜
  像活跃会话不变式落地：SessionOverlay 寄存结构 + switch_to 收/放双臂 +
  ext_overlay_restore 原路恢复（ext_show 清零语义后回灌半截输入）+
  delete_session 就地弃。验收表 test/052-会话管理/052-浮层寄存-case.md。
- 2026-11-08 descriptor 机制整体删除（pi-flash-9eck，用户定夺「没用直接删」）：扩展删
  descriptor 落盘全链（内存留 `children` 工具实时统计）；宿主删 `pi-link::subagent_catalog`
  读取整链（stash/1s 读盘轮询/`[perf]` 量尺一并退场），导航第三行/子会话 tab 标题/
  background 卡终态改主会话自足推导（result details + `subagent-completion` 回灌，零读盘）；
  同批修老洪泛会话打开秒开：`read_tail_messages` 尾窗 renderable<10 倍增至 2MB、空 tail
  不入缓存、leaf-repair 只增强不闸门。测试：扩展 143 / pi-link 264 / app 446 全绿。
  设计文档 044-0/1/3/4/5 同步重写（044-3 改写为主会话自足检索）。
- 2026-11-07 子代理完成回传闭环（5554fa4a → 9e911ee4）：background 子代理结算后 toast +
  `subagent-completion` 自定义消息双发（只发 toast 时父模型拿不到回执，实测暴露）；随后
  按 dsh 对齐派发/回传/收尾——派发结果回裸句 `started subagent <id>`、异步契约移入工具
  描述、结算消息三段式（摘要按 stopReason 分档 + `Its closing message:` + `Structured
  result:`，正文不再截断）、忙碌父会话 `followUp`→`steer`。`node --test` 149 绿；真机实派
  sub-1~4 验证通知送达与自动起轮（忙时 steer 待补测）。设计：`044-5-subagent管理.md` §4（派发/回传/收尾契约）。
- 2026-11-07 子代理 044-3 检索层落地（设计 a03fea01 + 本次实现）：`read_catalog`
  改字节预筛 + 每 childId 末条下沉（serde 调用 37,387→90，27 MB 样本 892 ms
  →32 ms，增量空读 0.2 ms）；宿主侧 poll 的读盘/解析全挪 `background_executor`
  （`read_in_flight` 在飞守卫 + offset/file 双校验回灌）、`SubagentPanel` 加
  stash LRU4（父↔子来回切不再重扫）、打开子会话的 tab 标题改查内存（miss 才
  后台补名）。`CatalogScan` 增 `restarted`（文件变短→归零重扫先清旧行）与
  `parsed`（`[perf]` 量尺）。测试 pi-link 15/15（新增伪行回退/候选深度/大文件
  等价 oracle/无 marker/截断五条）。
- 2026-11-05 子代理 044-0 新梳理设计落地（8 项差距全关，7 commits
  9a3f1a2a..24011ef4）：①运行层错误归一 PROVIDER_ERROR（429/5xx/断流不再
  误报 START_REJECTED）+ descriptor/details 增活动计数 stats（turns/
  agentMessages/toolCalls，每 assistant turn 刷新重发，契约表冻结 044-1
  §1.4）；②子会话只读观察窗——sessions::is_subagent_session 头部 marker
  判定，observer runtime 零进程（spawn/ensure_spawned/send_input/steer 四
  闸），composer/消息操作栏/fork 全隐，外部追加跟随复用 3s tick；③面板
  新版式：宽 500/最小高 200/与子代理按钮居中对齐（PillBtns 测量锚点）/
  80px 状态卡两行（会话列表同款 spinner/色点 + 名称 + 任务截断｜时长·轮次
  ·发言数·工具调用·token k）+ 按钮【子代理[N]】文案计数；④主会话渲染
  向 zcode 对齐——啰嗦专属卡改紧凑行「子代理 name 任务名 …」；⑤内置第三
  枚「摘要机」（readonly + injectAgentsMd:false，两侧清单逐字同步+对账测
  试）；⑥工具档位六档（chat-only=noTools:all；full+=per-profile 自选
  pi-ext/MCP）+ skills 定制（skillsOverride 按名过滤，缺省=系统开启），
  Settings 页复选清单；⑦模块设置三项目——**开关默认开**（dev_flags
  default_for，PI_FLASH_SUBAGENTS=0 可关）/并发默认 3（2-5）/深度默认 1
  （1-3），Settings 页 stepper + spawn env 传导（PI_SUBAGENTS_CAPACITY/
  MAX_DEPTH）。测试：pi-link 269 + app 429 + 扩展 96 全绿
- 2026-11-03 扩展重挂工具恢复（pi-flash-3x95）：custom 档中途卸→重挂的扩展
  （mcp-adapter/web-access 实测同症）工具注册但不进 active（pi transcript 工具
  账本 resume 恢复语义：卸载轮 toolsRemoved 后「出现过→不算新」）；修复 =
  full_activate.ts session_start 并回「声明过+已注册+exposure=direct+未激活」
  工具。三步探针 6 断言全绿（`test/041/重挂工具恢复/`），陷阱住 pi-rpc 笔记。
- 2026-11-02 090-10 迁移体验（契约 v5 一刀切后旧包升级路径）：插件用户数据从版本
  目录脱出到 `plugins/<pkg>/data/`（对齐 90-4 设计；`PluginManifest::data_dir()`
  唯一派生口 + 启动期 `migrate_data_dirs` 一次性搬迁，更新不再丢数据）；被本版拒载
  的台账包收成 `PfState.stale` → 揭幕后 toast 一次 + 市场头部常驻通知行 + 已安装页
  「需更新」标签/详情状态。pi-link 5 + app 4 单测、i18n 审计、pif-ui L1–L4 全绿
  （`test/090-10/插件更新/l3-stale-migrate.sh`）。发版顺序定案：市场先发 0.1.5
  （`engines.pf >= 0.3.2`），再发 PF 0.3.2。follow-up：mda8（多版本目录去重/清旧
  目录）、7yle（plugin.log 版本层）。
- 2026-10-25 060 微信通话事故整改：**状态收口 + 会话页模版化**。事故=开着
  【微信通话】关窗口重启后标签/操作栏/渠道全丢，换来一个「新会话」孤儿页。
  根因：同一件事五处编码（wx_tab_closed / content_view==Wx / is_wx_line / 存档
  两 bool），且「标签开合」压根没进存档；影子会话又被当桌面 last_open 恢复。
  整改：新增 `remote_control/state.rs`（Service 状态机带句柄与 token、Health
  三合一、WxLine 单指针、Snapshot 盘镜像=渲染不再读盘、`Chat::wx_ui` 唯一
  位置判据）+ `session/template.rs`（会话页模版 `SessionPageSkin`，微信线只
  注入操作栏簇/欢迎语/空会话策略，骨架零线判定）；TabsState 存 `wx_open` +
  `wx_front`；服务按 002 语义「开关 on 且窗口激活」才在跑（关窗静默停收发，
  重开自动重连）；顺带 16 项打补丁痕迹清理（qr_url 暗渠、沿检测造假前态、
  cfg!(test) 分叉、10 处并行会话态清理、desktop_key 手工存取、魔键 draft-0）
- 2026-10-23 060 微信 Bot 真机联调：正名（历史误称「远程控制」，实为对齐
  ZCode Bot 渠道，iLink 直连腾讯）；修两断链——显式启用被 SELF_START 一刀切
  误杀（扫码成功/开关/wx.enable 全拉不起渠道）、私聊出站全丢（send_loop
  硬要 chat_id，私聊恒 None）；新增微信默认会话（bot 语境独立于桌面选中
  态：泵第一拍认领 + session_key 持久化 + /新建 detached 草稿不抢焦点 +
  /task 改指向 + 删除自愈 + 草稿键迁移跟随）+ 自动化 wx.enable +
  scripts/pif_auto.mjs；真机入站半程全通，出站待复验
- 2026-10-19 subagent M2/M3/044核心：codemode fan-out + usage 回流 + 子会话
  codemode 装配；后台投递/控制工具三件/孤儿对账；PF 专属卡（状态徽标/耗时/
  tokens/成本/打开子会话跳转）。full 档 --tools 纳入 agent；子会话判定改
  自体 marker（parentSession 会误杀 fork）。扩展 69 + app 304 测试全绿。


- 2026-10-19 subagent M1：`extensions/pi-subagents`（dsh 调用机制 + pi 原生执行）
  落地并接进 PF spawn 链（`-e`），PF 内实测委派通过；64 单测全绿。
- 2026-10-19 subagent 子会话判定改 marker（`subagent/child` custom entry），
  修正 parentSession 误杀 fork 分支的回归；INDEX_VERSION 2→3。

（新 → 旧；一行一条，细节看对应提交）

- 2026-10-20 **083 项目搜索（文件 + 内容，无索引）**：取证 Zed 搜索不建索引
  （全仓无 tantivy/trigram/ripgrep，内容搜实时扫盘、文件名搜只查内存路径树），
  照其语义复刻单阶段流水线（路径候选 → glob 过滤 → 读盘扫 → 流式回传，二进制
  早退/CRLF 剥尾/上限 5000 文件·10000 行/相邻命中摘录并块）。Ctrl+Shift+F 开
  单例 `PanelTab::Search`；Zed `ProjectSearchBar` 版式（查询 + Aa/ab|/.* +
  计数/‹› + 过滤行 + 替换行）；结果面板 = 等高虚拟化摘录列表（文件头/行号
  gutter/命中区间洗底/活跃命中竖条）。文件名命中并进同一列表（Zed 是两个面板）
  ——产品级唯一差异，见 083 §3。新增 `kit::icon_toggle`/`text_toggle`。
  app 338 测试 + pi-link 181 全绿。

- 2026-10-18 **会话置顶（020）**：psp 会话标签 pin/unpin——hover 状态槽
  临时换 pin（tracked hover 门控、与状态互斥渲染）、右键卡动作栏最左 pin
  钮；Grouped 新增置顶组（副本引用，id 换 ps-pin- 前缀防撞）、Flat 排会话
  区第一；pin 序持久化 `UiState.session_pins`，启动装载/refresh 双路并集
  保窗口外置顶会话可见；自动化 op `session.pin` + snapshot `session_pins`。
- 2026-10-18 **单一语义回归：当前项目 ≡ 活跃会话的项目**：树/tab/下拉切
  项目改走完整 switch_project（注意力跟过去，内容视图保持），废除「活跃
  会话不动」的错误第二语义——实测会话落错项目且列表隐形（buglist 两条：
  会话消失 + pin 失忆真凶 = purge 测试写穿真实 workspace.json）；send 门
  零判断（兑底判断核查全路径后确认分叉不可达，已删）；purge 纯内核化。
  app 300 + pi-link 146 全绿，pif-ui 双路径
  断言（file.open 跨项目 / 树标题下拉均注意力跟随）。
- 2026-10-29 **会话内容宽度可调（消息列 + inputpanel 同源）**：pi-web
  `--chat-content-max-width` parity。原来 920 硬编码散在消息列 5 处 /
  composer 测量元素 2 处 / 新会话页 1 处 / ask 问卷卡 1 处，改一处必错位。
  收口为 `workspace::CHAT_WIDTH_*` + `chat_content_width()`，落盘
  `app_settings.json` 的 `chat_content_width`；设置-界面页新增滑块（规范
  §5.12，拖动只写内存预览、松手落盘）。阈值（用户定案）：默认 920（历史
  观感）/ 最小 560（放开收窄——左 dock 吃宽，pi-web 的 min 等于默认即只许
  加宽）/ **最大 1200** / **步进 20**。同轮定案：**窗口还原尺寸 1180×760、
  最小尺寸 1180×600**（原 900×0；宽同还原宽 = 「点缩小钮后多大就别想再拖
  更小」，高放开 160 给 1366×768 老屏幕留任务栏空间；`main.rs`
  WINDOW_W/H + WINDOW_W/H_MIN 四个常量）。
- 2026-10-17 **010 重设计：启动无项目态——cwd 是会话的属性**：用户定案
  「启动可以没有工作目录，new session 才让用户指定」。落点 = `PI_FLASH_CWD`
  → restore=on 时最后会话所属项目 → **最近活动项目**（项目注册表打开时刻 ∪
  会话活动取最大，恒生效）→ 新会话页/无项目态；restore 只管是否加载会话
  （off 不清项目记忆），`__last` 工作区键退役；
  `ws.cwd: Option<PathBuf>`（runtime 保持 PathBuf），进程 cwd/exe 目录/
  主目录兜底整族删除（payload 死循环根因不复存在）；无项目态零进程、
  文件树/git/终端空态，composer send 门 → 打开项目 → 文字回填自动发送；
  占位 runtime draft-0 保证 rt() 全路径安全。设计基线见 010-启动.md。
- 2026-10-17 **Ctrl+←/→ 壳层专属化 + 切标签不抢焦点（082 三期）**：用户
  报「切标签遇终端焦点被吞进 shell、遇 md 预览全键失效」。根因：①绑
  定是 Input 上下文，终端无上下文永不命中，`terminal_key` 监听器把
  Ctrl+←/→ 编码成 CSI 1;5D/C 发 PTY 并停传播（逐帧仲裁终端兑底又保
  证终端必持焦）→ 切进终端即单门 trap；②预览态无可聚焦元素，
  `pending_focus_file` 聚焦未渲染的编辑器句柄必悬空（gpui.md 陷阱），
  键事件全落根。方案：Ctrl+←/→ 升级无上下文绑定（任意焦点命中，绑
  定先于监听器，终端吃不到）；终端跳词改 Ctrl+Shift+←/→（修饰符精
  确匹配不被拦截，m=6 编码零代码）；切标签不聚焦内容区，视图真变化
  即 `window.blur()` 截断旧焦点；仲裁收口 Chat→composer、预览→预览
  容器（MdPreview 上下文 ↑↓ 翻页滚动新能力）、Term/源码→中性；
  `pending_focus_file` 仅源码态消费。验证：app 293 + pi-link 140 测试
  全绿。详见 docs/agents/gpui.md 焦点/keymap 两节新增条目。
- 2026-10-17 **pi 扩展生态对接战略**：摸清 vendored pi 1.3.0 扩展 UI 能力
  面（ctx.ui 9 种 = 统一 `extension_ui_request/response` RPC 子协议；
  custom/壳层替换/转录渲染器 = pi-tui 代码级、RPC 下全部 no-op；无扩展
  配置 schema 机制；主题 = schema 化 JSON 资源文件），定夺「**PF 扩展
  生态边界 = pi RPC 协议面**」，090 降级远期储备（090 头部已批注）；
  路线图 M1 补消费缺口（SetStatus 渲染/SetTitle/customType 兜底）→
  M2 pi 主题对接 → M3 扩展设置图形化 → M4 widget 交互化。调研：
  `docs/调研/pi-扩展生态对接调研.md`。
- 2026-10-16 **081 落位机制改版（bead `pi-flash-9hyu`）**：0.1.6~0.1.10 的
  「点重启后版本没更新 / 下载→重启→旧版→重下」死循环，共同根因是在 Windows
  上 rename 一个「里面有东西在用」的整目录必败（孤儿 node sidecar、Defender
  实时扫描、Access denied），而旧方案把整目录 swap 当落位唯一手段。改版：
  **更新 = 解压成新目录 `payload-<版本>/`，交接 = spawn 新载荷的 exe 并退出**
  （开窗前 `handoff_if_newer`）；完整判据唯一（目录名 `-<版本>` + `.payload-version`
  戳 + exe 在位），删掉 helper/标记文件/重试/预热/杀 sidecar/swap 日志，净删
  -660 行；薄壳改为选版本最高的完整载荷跑。真机验：0.1.9 构建 → 真 0.1.10 资产
  → ready → 重启落新目录、state 回 idle 不重下、changelog 自动开；旧 exe 直启
  也交接（081 §7 有对照表与复现配方）。
- 2026-10-16 **033 导航总结栏 icon 化**：「N条消息：用户X条…」文案改 icon+数字
  四组（message-square-text/user-round/bot/wrench 新增两枚 lucide），色
  text_dim、尺寸走规范令牌 icon MD16/SP4/SP5/ui(11)，删 i18n 键
  nav.turn_summary。
- 2026-10-16 **拖拽小手光标两修**（用户实机反馈）：① 样式——图形三轮定稿：
  lucide 描边图改画法两版均被否，最终用户供图实心路径 + 白填充黑描边（系
  统箭头配方，两主题都可辨）；② hover/拖拽同显小手、放下才
  显握住——Windows 平台层 `handle_cursor_changed` 只在句柄 Some/None 翻转时
  `SetCursor`，而拖拽期系统不派发 `WM_SETCURSOR`，改句柄变了即设（陷阱沉淀
  gpui.md）。

- 2026-10-16 **树定位滚动修复**：reveal_tree_row 手写正 y set_offset 违背
  gpui「向下滚为负」约定被夹回 0——长树定位永不跳转；改 Zed project_panel
  autoscroll 同款 scroll_to_item_with_offset(ix, Center, depth)，deferred
  到 paint 夹紧（陷阱沉淀 gpui.md 滚动节）。

- 2026-10-16 **文件标签驱动树跨项目同步**：激活文件 tab 时树定位选中
  （同项目 reveal_tree_row）；标签属已知其它项目则 remount_workspace 切
  工作区（不动会话，PF 与 Zed 多 worktree 的分歧定案）；入口统一挂
  activate_panel_tab，游离文件不同步。

- 2026-10-15 **消息区右键菜单**：单项「复制」= 复制当前消息划选（无划选
  时空转），样式复用输入面板右键菜单 menu_card/menu_item 套件（挂
  psp_overlays 同层 msg_menu_layer，dlg.msg_menu 存锚点，snapshot 增
  msg_menu 键供 pif-ui 断言）。vendor 补丁：TextView mouse-down 仅左键
  起选/清除——右键开菜单不重置/不清划选（浏览器同语义）。

- 2026-10-15 **消息划选一期回归修复**（用户实机反馈 4 项）：①Ctrl+C 无效
  = gpui 键盘派发**绑定先于监听器**（window.rs:3843；composer 空选区
  `ctrl-c→input::Copy` 吞键早退）→ main.rs 注册同 "Input" 深度后注册的
  `ctrl-c→CopyMessageSelection` 抢占，渲染根 on_action 分流：有消息选区
  复制消息、否则转发 input::Copy（None-context 绑定禁用——会抢终端监听
  器的键）；②文件路径 code span 不可点 → vendor `set_path_link_detector`
  钩子（detector = as_file_path → LinkMark → 应用内 tab）；③inline code
  accent 实色底 → secondary 淡底；④表头不加粗/CJK 列截断 → render_table
  表头加粗+底色、去 truncate 改自然换行；⑤表格各行列位漂移（字节长当
  fraction >100% 靠 flex 收缩碰摊）→ 钳制 [6,44] 归一化成和为 1 的分数
  全表共用（自研渲染器同坑同修）。详见 gpui.md keymap 节与 vendor
  清单；UI 验收留给用户。

- 2026-10-15 **agent 消息划选一期**（gpui-component TextView，社区方案
  discussion #1147 / PR #1169，评估见 docs/调研/TextView消息划选评估.md）：
  定稿文本块走 `TextView::markdown().selectable()`（逐行感知划选 + 高亮，
  RenderOnce 包装 AgentMarkdown 在渲染期持 window/cx 构造——list 条目闭包
  借用锁死 cx 传不进），流式块/用户消息仍走自研渲染器；id 带文本哈希防
  会话切换串 keyed state。vendor 三补丁：①`text_view.rs` 选区归属全局
  `take_last_selected_text` + on_action_copy 空选区守卫 ②`text/mod.rs`
  链接路由钩子 `set_link_handler`（本地文件 → 应用内 tab，复用
  dispatch_md_link）③inline/node 两处 open_url 改走钩子。Ctrl+C 兜底挂
  渲染根 on_key_down（TextView 从不持焦、组件自身键绑定不可达；点选区外
  自动清除天然消歧）。二期待办：代码块语言标签/复制按钮对齐 v56、流式
  帧时间与长会话内存实测。UI 验收留给用户。

- 2026-10-13 **架构整理下半场（bead pzy/4ea/o5z，发版前整理续）**：五巨石
  拆分（messages/runtime/input/terminal/markdown 全部入红线，protocol.rs
  假超标随口径修正消除）+ input_area/composer_bar 内切破 300；RPC 直发
  收口 `SessionRuntime::rpc` 门面（域外 12 处归零）；shell/types.rs 单域
  类型十枚下沉；Chat 158 直属字段重组为 8 簇子结构（pool/composer/layout/
  psp/ws/dlg/cfg/aux，跨域摸字段自此在代码里可见可查）；check_arch 口径
  改非测试行数并挂进发版 checklist；ARCHITECTURE.md §2/§3/§8 对齐实际
  （草稿双宿主镜像协议、RPC 纪律成文）。全程纯搬家零行为变更，cargo
  零警告 + app 262+4 / pi-link 133 测试全绿；UI 验收留给用户。

- 2026-10-12 **终端选区可编辑（实机反馈）**：有选区时 Backspace/Delete = 删
  选中内容、粘贴 = 用它替换选区（不再只能删行尾）。PTY 的行缓冲归 shell，
  所以按 xterm `delete-selection` 思路实现：光标左移 N 个字符落到选区首 →
  前向删除 N 次（`deletion_plan` 算键数，单测覆盖中段/词尾多给一格空白/
  只选空白/跨行/alt screen）。宽字符按「字符」而非「格子」计数（CJK 一格
  一个 DEL、一条 Left）→ 中文行也对；删完光标停在接缝处（GUI 文本框语义，
  与粘贴替换配套）。删不了的情形（选区在滚回区/跨屏幕行/全屏程序）只清选区，
  键照旧交给 shell。
- 2026-10-12 **终端选词/选行 + 拖选越界自动滚动**：双击 = 选词、三击 = 选整
  （逻辑）行，边界直接用 alacritty 的 `semantic_search_left/right` 与
  `line_search_left/right`（zed 同口径，含折行逻辑行与 CJK 宽字符）；拖动
  到终端区上下之外朝鼠标方向自动滚动（每 1 行高 1 行、单次封顶 4 行，鼠标
  事件驱动；alt screen 无回滚缓冲不滚）；drag 监听不再要求命中 bounds（否则
  拖出去就断），改成用 `sel_anchor` 判定是否在拖，并在 MouseUp / 点别处时
  清锚点（修掉「残留锚点让别处拖动改到终端选区」的隐患）。
- 2026-10-12 **终端复制粘贴补齐**（实机反馈「不能拷贝粘贴」）：上次的焦点/输入
  目标修复已覆盖「复制读到后台终端的选区、粘贴写进后台终端」这个根因；本次再
  补入口——终端右键菜单（复制/粘贴/全选，挂 psp_overlays 同层浮层）+ Windows
  习惯键（Ctrl+Insert 复制、Shift+Insert 粘贴、Ctrl+Shift+A 全选）；Ctrl+C 有
  选区即复制且**不清选区**、无选区仍是 ^C 中断；菜单开着时 ESC 先收菜单（不把
  ^[ 送进 PTY）。裁定口径承袭 xterm/pi-web：拖动选区、bracketed paste 走
  `terminal::paste_bytes`。
- 2026-10-12 **终端输入/焦点修复（实机验收后反馈）**：双终端切 tab 后键入
  打进后台终端（表现为「数字打不进去/有时无法输入」）——`active_terminal`
  只是索引缓存，切/关 tab 不同步；现在 `active_term`、激活/关 tab 三处均以
  **渲染面**（`active_panel_tab` 上的终端）校正，自动化的
  `input.focus terminal` 同口径；点终端 tab 立即交焦点（文件 tab 同走
  `pending_focus_file`），渲染帧也把焦点回收给当前显示的终端。
- 2026-10-12 **终端开合两改（用户定夺）**：① 开终端不再切 dock 到文件树
  （psp 项目菜单「在终端中打开」留在会话列表面板）；② 同项目不再按 cwd
  复用终端——每次新开一个终端 tab，重名允许、不跳回已有终端；关 tab 同步
  校正 active_terminal 下标。
- 2026-10-11 **081 应用内自动更新落地**（**落位部分已被 2026-10-16 改版取代**）：
  延迟加载阶段后台检查 GitHub release（timeout 30s / 重试 2 次隔 10min /
  不阻塞主进程），on=后台下载 zip→SHA-256→解压 `payload.stage-<ver>`+标记，
  薄壳启动器 swap（e2e 新增 ⑩⑪ 共 32 项绿）；off=新会话页版本号 `↑` 可点击开 release 页；新版本首启
  自动开 topbar「更新日志」tab（release notes 落 `~/.pi-flash/changelog-cache/`）。
- 2026-10-10 **设置页减负**（用户定夺）：删「加载扩展」（v70.3 逃生口
  退役——默认档路径上无效，`client::spawn` 去第三参；扩展装载恒开，
  隔离归档位）与「自动保存」（恒开，行为不变）两开关 + 字段/词条。
- 2026-10-10 **032 复制反馈动画恢复**：会话区操作栏复制 → ✓ 已复制（主题色，
  图标同色）1.5s 复位（runtime `copy_flash` + `spawn_flash_clear`，用户/agent
  两栏均接，点亮期间栏保持显影）；aac8fe0 曾按当时设计稿删除。
- 2026-10-10 **修复：双击 exe 启动凭空多出「debug」项目**：进程 cwd = exe
  所在目录（target\debug）被采纳为工作区，rebuild_projects 把它钉成常驻
  空组、删了下次启动又回来；现 cwd==exe 目录时不采纳，回退上次工作区
  （`__last`，startup_restore 关也用——那只管恢复会话），再兜底主目录。
- 2026-10-11 **full+ 档 `-e` 源消重**（bead `pi-flash-v2g`）：spawn 配方里
  `npm:x` 先解析成 managed 安装路径（`~/.pi/agent/npm/node_modules/<pkg>`，
  user 根优先、项目根兜底，未安装回退 `-e npm:x`）——消除
  `~/.pi/agent/tmp/extensions` 第二份 node_modules（同一插件双份 + 版本漂移 +
  spec 变化重装）。pi 对本地目录包根 `collectPackageResources` 全套挂载，
  资源面与 `-e npm:x` 等价。实现：`pi_link::extensions::managed_npm_source_path`
  + `tools_recipe::resolve_ext_sources_at`；存量 tmp 可随手清，下次不再生成。

- 2026-10-10 **060 远程控制入口隐藏**（用户定夺）：topbar 手机钮删除 + 设置
  「远程控制」页签撤出导航；060 管线/扫码弹窗/自动化 WX_QR_OPEN 原样保留，
  重开 = 导航数组加回一行（或 git revert）。

- 2026-10-10 **vendor pi 1.0.0→1.1.0**（eeaa351）：RPC 面纯增量；22 命令名 +
  CORE_TOOLS 核对无缺口；get_commands 仍无内置命令；live 探针 488 模型同形。
- 2026-10-10 **080-2 发版收口**：v0.1.0 全链路上线；publish-npm.yml（OIDC）；
  RELEASE.md 规范入库；`[perf]` 门控/CHANGELOG 路径/pathspec 提交三坑修入铁律。
- 2026-10-10 **080 软件分发**（xnl）：npm 薄壳 + GH Releases 载荷；esbuild 裁剪
  284MB→下载 ~120MB；e2e 19/19（安装/自愈/SUMS 兜底/更新同一条命令）。
- 2026-10-10 **064/065 编辑卡顿治理**（zr8）：根因 = paint 尾无条件 notify 连坐 +
  syntect 零缓存；LRU 128（280 行块 92ms→0.017ms）+ notify 门控 + PI_FLASH_PERF
  仪器；选区改逐行 quad 去 lyon 曲面细分（对齐 Zed）。
- 2026-10-08 **062/063 大文件提速**（5hf/5z6）：已开 tab 判重提前；set_value
  专用 reset 路径 + TextWrapper 零物化（4.6MB 152→26ms）；>256KB tree-sitter
  全量 parse 后台化 + 纪元作废。
- 2026-10-07 **031 @检索 + !shell**（s49）：pi-web file-fuzzy 移植；bash RPC +
  乐观卡 + 增量渲染；get_messages 携带 bashExecution 的去重。
- 2026-10-07 **034 档位改版**：四条定稿（见定案节）；full = `-ne`+显式 `-e`
  结构性零注入；`pi_link::extensions`/`session_ext`；full+plugin 选择面板。
- 2026-10-07 **023 文件编辑展示页**：CodeEditor 底座 + topbar 标签混排 + 外部
  改动检测 + 面包屑；废弃 GitDiff 旧入口。
- 2026-10-07 **pif-ui 自动化框架**（2kq）+ v1.1 六修：快照/操作/wait/keys，
  隔离实例；误删活登记判死收紧、--arg 转义、input.focus、wait 三断言。
- 2026-10-06 **010 启动装载**：`~/.pi-flash` 自有目录 + 迁移；磁盘目录层
  `catalog.rs`（无进程冷启动可用）；startup.rs 收拢后台任务与闸门。
- 2026-10-06 **012 新会话页**（1bk）+ **004 打开项目菜单**（fresh 语义：新会话页
  选项目 = 强制新草稿，不恢复旧会话）。
- 2026-10-06 **文件树 Zed 移植**：96 图标主题 + natural_sort + gitignore 压栈 +
  vlist 虚拟化 + watcher 去抖；auto_fold 链式折叠；vlist 句柄每帧 new 修复。
- 2026-10-05 **fork 三层根因修复**：serde_json 128 层递归上限吃掉 get_tree →
  `parse_value`；pi 侧深树溢出 → `get_entries` 扁平锚点；`follow_session_file`
  统一 draft/fork/clone 跟随。
- 2026-10-05 **「新分支」改挂 agent 轮**（用户定案）+ 尾部走 clone + 分支自动
  改名（截 20 字）。
- 2026-10-04~05 **v63 会话导航**：刻度条（轮次均分切条 + 20 上限百分比桶，
  逆映射公式两版修正终定）+ 400px 悬浮摘要面板 + 虚拟化 + 总结栏。
- 2026-10-04 **v59 滚屏七修定稿**：`chat_list.rs` 收拢全部滚屏状态；钉顶垫片
  常数化（与测量精度解耦）；快流判定抖动回归锁；PAD_BOTTOM=180。
- 2026-10-04 **v61/v62 性能与字号**：LineLayoutCache 存档层 + markdown 解析
  缓存 + 图片解码缓存；字号改绝对像素差体系；StyledText 字号只认容器继承的
  根因修复（sized_text）。
- 2026-10-04 **设置改版 + v60 最近会话**：主题持久化去污染（app_settings.json，
  严禁写 pi settings.json）；Dropdown 组件；加载改时间窗口 + 每组 10 条分页。
- 2026-10-04 **思考 7 档补全**；模型目录上收 Chat 层项目级共享 + 草稿 lazy
  connect；agent 输出样式对齐 pi-web（间距/margin 折叠/strong 700/JetBrains
  Mono 打包/VS Dark+ 高亮）。
- 2026-10-03 **模型弹窗六项** + Enter 双重租约 defer 修复 + set_model 异步
  响应回填；**PI_FLASH_RPC_LOG** 线缆日志；**vendor 0.87.1→1.0.0**。
- 2026-10-02 **v56 消息渲染对齐 pi-web**（48u，30 commits）：轮结构/工作详情组/
  工具卡/diff 双栏/token 估算/compaction；**v57** KaTeX（RaTeX）/mermaid
  （mermaid-rs）/raw HTML（scraper 安全子集）；实测五修（-ne 隔离、pill_anchor、
  粘贴崩溃两连、长文本折行）。
- 2026-09-30 **v54 主界面按设计稿全量重构**（布局骨架/psp 一体列表/composer
  胶囊/消息区/设置弹窗/七主题）；收尾验收；10-01 v54.6 IME panic 修复 +
  v54.7 主题一致性。
- 2026-09-24~28 **M1-M6 PORT_PLAN 全交付**：pi-link 协议层；分支导航；文件树；
  git 面板；内置终端（alacritty 0.26 + ConPTY）；模型/Provider 面板；插件/技能/
  工具面板；扩展 UI 协议；子代理面板；主题运行时切换；i18n 三语；LLM 生成
  标题；check_arch 收官（a1bfff0/b68faca，09-27）。
- 2026-09-24 **项目起点**：GPUI smoke + pi rpc 桥接 spike（80d80d2）→ 复刻
  pi-web 策略 + 钉版 vendor 决策 + PORT_PLAN（d0c4a87）→ M1 骨架 workspace +
  pi-link（typed RPC + fixture 测试）+ vendor 0.87.1 + markdown 渲染（0b7a9c2）。

## 产品定案与已知行为（勿当 bug 修）

- **Ctrl+←/→ 是壳层专属键（2026-10-17 用户定夺，082 四期 Zed Pane 模式）**：
  出现即截断当前输入区/焦点区的响应、改为切标签——内容区任意焦点下生
  效（终端内同理，双绑定锚定 "ContentTabs" + "Input"），边界为死键不环
  绕；唯模态/弹层（不在内容区子树，天然隔离）与编辑器搜索面板内退回词
  移动。**切标签不自动聚焦内容区**（终端不再每帧抢焦点）：焦点收回
  content-main 可聚焦锚点（勿用 blur()——空焦点派发路径够不着 handler，
  连续切换卡死，已实证；锚点宿主勿放 content-col——topbar_r 在其子树，
  track_focus 监听会吞 NC 按下致窗口控制钮/拖拽全哑，已实证）；键入目
  标由内容区点击决定（终端=点终端本体，文件=显式打开手势），切回 Chat
  由仲裁回 composer。终端内跳词 = Ctrl+Shift+←/→。
- **扩展生态对接 pi（2026-10-17 用户定夺）**：PF 不自建插件生态——扩展
  生态边界 = pi RPC 协议面（数据级通道，040 已 100% 消化 9 种消息）；
  代码级 TUI 定制（custom/壳层替换/渲染器）是 pi 设计下的「TUI 专属
  分叉」，PF 不追、不模拟。**090 自有插件框架降级远期储备**（触发条件 =
  需要扩展 PF 桌面壳自有 UI——文件树/git 面板/编辑器等 pi 扩展覆盖不到
  的面——时再启用）。调研：docs/调研/pi-扩展生态对接调研.md。

- **功能面板与主窗口解绑（2026-10-13）**：状态栏 dock tab 只切功能面板，
  不再联动内容区（旧「会话 tab=chat / files tab=浏览区」绑定过时拆除，
  该联动会把对话窗口顶成第一个打开的文档）；内容区由 titlebar tab 条
  独立管理（置顶会话 tab 回会话视图）。

- **终端开合**（2026-10-12 用户定夺）：开终端**不切 dock 面板**（在会话列表
  面板开终端，dock 留在原处，只有内容区切到终端 tab）；同项目**不限终端
  数量**——每次打开都新开 tab（不按 cwd 复用/聚焦跳转），tab 标题 = 目录名、
  允许重名。

- **滚屏**（pi-web useAgentSession 语义）：发言翻页 = 用户消息钉视口顶；
  「回复只到屏幕中央 + 下方空白」= 钉顶态本身（垫片是真实列表条目）；
  「一滑掉屏底、空白消失」= 滚轮退役锚点（pi-web 同款）。均非 bug。
- **fork**：分支点挂 **agent 轮**操作栏（语义 = 保留到本轮回复为止）；尾部无
  下一条用户消息时走 `clone`；分支自动改名 = 截 20 字不加后缀；用户消息栏
  只剩 复制/编辑。
- **档位四条定稿**：full 禁任何插件注入（个人扩展照常）；自定义 = full + 插件
  清单；对话中途不可改（运行中工具预设置灰）；每会话保存一份；默认 = 自定义；
  configured 档已删。
- **扩展装载**：主会话恒加载扩展（pi-web parity，v70.3 拍板）；全局开关
  已删（2026-10-10 用户定夺：默认档路径上本就无效、无自动恢复语义，
  隔离归档位系统——full/full+ 自带 `-ne`+精确集）。`client::spawn` 两参。
- **编辑器自动保存**：恒开（023 行为不变）；开关已删（2026-10-10 用户
  定夺：无配置价值）。
- **composer 控件分类**：工具预设 = spawn 参数 → 运行中禁换；思考强度/模型 =
  实时 RPC → 随时可换；fork 与压缩运行中均禁。
- **渲染规则**：用户气泡不渲染 HTML（发出内容凭证）；用户消息时间戳
  「9月17日 16:20」hover 淡入；无计费行、无「已复制」反馈；流式当轮平铺
  渲染（isLiveTail），轮末才折叠「工作详情」。
- **psp 加载**：时间窗口 7/14/30 天 + 每组 10 条「显示更多」分页（zcode 式）；
  窗口即归档——显示层隐藏，数据不删。
- **其它**：md 默认打开源码态（用户二改）；html 文件走系统浏览器（wry 内嵌
  三轮失败定案绕行）；主题持久化只写 app_settings.json；模型弹窗短名/思考
  off = 预期（非推理模型）；新会话页判据 = isEmptyNew。

- **052 会话自动清理**：其他页「提示音」前新增【自动清理会话】（−/值/+ 步进，
  [0,100] 默认 3，0 = 关闭）；揭幕后后排任务扫 mtime 超期会话移入回收站（trash，
  铁律删除进回收站），置顶 + 本进程 runtime 持有的会话永不清理；主线程收尾只做
  状态摘除（与 delete_session 同一清单）。stale 扫描落在 pi-link
  `sessions::stale_session_files`（带测试）。
- **052 默认值改 0**（2026-10-18 用户定夺）：自动清理会话默认关闭——上一版
  默认 3 天揭幕即删超期会话，用户实测不接受；显式设置天数后才生效。
- **052 步长 5**（2026-10-18 用户定夺）：自动清理天数 −/+ 步进步长 5
  （0/5/…/100）；通用 stepper 加 step 参数 + 网格对齐（存量非格点值如老
  默认 3 也能干净落到格点），会话显示数 step=1 不受影响。
- **084 会话查询**（2026-10-21 用户定案「照文件查询的界面改造，只查询、不要
  replace 之类」）：删掉 013 的 `Dialog::SessionSearch` 弹窗，改成与 083 同版式的
  内容区面板 `PanelTab::SessionSearch`（Ctrl+K / psp 钮，Esc 收起）；组头直接复用
  `search::results::card_header`（2 行块 + 4px 留白 + 28×28 收展钮）、正文复用
  `match_highlights`（单色 + 中性命中底色）、滚动条常显；查询框 flat、打开当帧
  聚焦（`focus_soon`）；引擎与防抖/代际丢弃沿用 013（`search_sessions_for_cwd`）。
- **060 微信 Bot 设置页迁左列面板**（2026-10-23 用户定夺）：设置里的微信 Bot
  内容实现为左侧面板【微信】，设置页签**永久删除**。`DockPanel::Wx` 新面板态；
  状态栏「项目」旁新增【微信】tab（smartphone 图标，激活/运行态 accent）；
  面板本体 `remote_control::panel`（控制栏 = 标题+启用开关，body = 状态/绑定码/
  扫码绑定三节），二维码本体仍走 `Dialog::WxQr` 大卡弹窗（面板 250–500 宽放不下
  49 模块方块码），面板按钮 = `begin_qr`（幂等）+ 开窗；titlebar 手机钮已绑路径
  改开左列面板（原开设置页），未绑路径不变（扫码弹窗）；automation `panel.dock wx`
  同步可达；`settings/remote.rs` 删除、TAB_REMOTE(6) 清干净，`mono_lines` 迁
  `remote_control::panel`（扫码弹窗共用）。

## 090-5 wasm 渲染面切片（加密包面板全链，2026-10-24）
- tab 入口：插件仓 `dist.mjs` 加密包清单模板补 `[[contributes.status_bar]]`（宿主内置
  icon，加密包无 assets）+ `[[contributes.panels]]`（id=slug，无 entry）；PF 侧
  `parse_manifest` 对 wasm 包跳过 entry 文件校验——加密包装上不再「无门可点」
- 懒装载：`PluginEntry.wasm`（主线程 `load_cached`，cwasm 缓存毫秒级；验签门与
  启动后台那次解耦，init 二跑=全新实例自拒门）+ `paints`/`wasm_focus` 字段
- 渲染：`panel.rs` `wasm_canvas_view`——Paint(rect/text) → absolute div 画布，
  canvas prepaint 检测尺寸变化异步回灌 `on_resize`
- 交互：鼠标（move/down/up×左右键，面板内相对坐标）/键盘（点击抢焦后 on_key，
  host 补 `on_key` 导出 + `on_mouse` 改收 WIT 枚举）/`wants_repaint` 100ms 轮询
  循环（仅装载后，实例丢即停）；`pump_actions` 四动作复用 JS 同款落点
  （Toast/OpenFile/RunScript/ToggleQuickPin→tree_pin_toggle）
- 宿主钩子：`install_host_hooks` 首次装载时懒注入——quick-pins 走 thread_local
  快照（fn 指针拿不到 Chat，装载/动作后重灌）；measure-text 用 App 级 TextSystem
  逐字符 advance 求和（WindowTextSystem.layout_line 需 window，fn 指针不可达）
- 提交：栈顶 `wasm-render` 分支（含 branch-2/3 两枚先行 hunks）；测试 9+3 全绿

## 090-5 加密插件端到端跑通（2026-10-24 晚）
- **契约收敛**：wasm `render()` 回到 01 规范组件树 JSON（与 `main.js` 逐字段一致），
  宿主 `panel::resolve` 单一解释器渲染——wasm/JS 两种载体视觉必然一致；Paint 直绘面退役
- **事件通道**：WIT `on-event(plugin-event{kind,id,path})`，`contributes.*` 回调
  （panel-open / menu / command）全走一条；宿主 `plugin_menu_fire`/`plugin_command_fire`
  双路分发；wasm 补 `file-icon`/`is-executive` 两个与 JS `ctx` 对等的宿主能力
- **安装即终态**：预编译 cwasm 压在安装里（pi-link 安装尾声钩子 + 失败回滚），
  缓存改绑 `<插件目录>/.cache/`（卸载随删、拷走跟走、启动 sweep_orphans 收尾）
- **卸载 bug 修复**：先就地撤运行态释放 cwasm mmap，再删目录；台账先摘，
  目录删不掉也不会「显示已卸装又复活」（os error 32）
- **开发构建自签 proof**：build.rs 仅 `PROFILE=debug` 时用本机开发签名材料现签，
  `cargo run -p app` 即可装内层插件；release 仍只认流水线注入；
  另修「证明钩子只在后台验签线程注入 → 面板先 init 读 fallback 拒载」的竞态
- 实测：市场装 `quick-panel@0.1.4` → 验签通过（装载 3.2s/init 2.7ms，缓存命中毫秒级）
  → tab 闪电图标 → 面板分区/图标/色调与 JS 版一致 → 右键「设为快捷」写收藏可用

## 090-10 PF 插件更新（2026-11-01）
- **检测**：市场卡片/已装页逐条比对台账版本 vs 索引版本（`pf_updatable`，
  semver 逐段，非 semver 回落字符串不等；降级/空版本不出更新）；有新版 =
  版本号 ↑（accent）+ 按钮换「更新」
- **动作三步（设计稿对齐）**：停（`plugin_evict` 自带 unload + purge 会话清单
  + 摘活跃进程 ext，释放 cwasm mmap 防 os error 32）→ 覆盖（`pf_plugins::install`
  本就是覆盖语义，SRI 校验 + 失败回滚）→ 重载（`reload_plugin_by_pkg` 新增
  `reattach` 参：更新链路装完把包内 pi 扩展重挂回当前会话；原安装/启用链路传 false）
- **UI**：市场卡 install_btn 三态化（安装/更新/✓）；已装页列表 ↑ + 详情
  「更新 ↑」按钮（更新中 → 「更新中…」+ spinner，pending 单飞防并发）
- i18n 零新增（`market.btn.update`/`market.pf.updating` 存量死键激活）
- 测试：`pf_updatable` 单测 2 例；test/090-10/插件更新/testcase.md（人工清单 M1-M10）
- 验收：dev-market 本地假 registry 全链路人工验收通过（0.1.5→0.2.0→0.3.0 两轮更新）

## 042-1 自定义商勾选物化回归修复（2026-11-02，0.3.2 发版后）
- **根因**：`253ca038` 仓命中分支 `arr.push(stashed); return Ok(())` 漏落盘 →
  探测模型勾选永不进 models.json → pi 不认识（对话出错）+ 详情落只读视图。
  验收未暴露：当时账本模型由旧路径写入；`run-cases.sh` CASE11 本能抓住但没再跑
- **修**：纯变换下沉 `pi_link::models_json::materialize_model`（单一 save 出口）；
  自定义商详情一律可编辑——仓草稿 `cfg.mj_draft_store_id`（追加槽 + 仓定义预填，
  保存只进仓、显式勾选才物化、移除删仓）；`mj_reconcile_custom_selection` 启动/
  设置页装载对账补物化（仅显式勾选；无仓/无 patterns 零开销，无事零写盘）
- **探测解析**：DeepSeek `/models` 实录给 `name/context_window/max_output_tokens/
  input_modalities/effort`，此前只取三键——补 maxTokens（4 个键名 + openrouter
  top_provider）/input/reasoning；仓 `merge_probed` 改字段级补缺（手调不覆盖）；
  debug 构建 `[probe]` 打首条键集
- 测试：pi-link 3 + probe 1 + store 3 单测；`test/042-1/custom-model-materialize/run.sh`
  离线 pif-ui 27 断言全绿（含启动自愈）
- **补**（同日）：删商/删模型漏清 `settings.json` `enabledModels`（用户实测留了
  `ds/*`、`my-ds/*`、`ds/glm-5.3-flash` 等死条目）——`models_config::prune_patterns`
  纯函数（删商清名下全部含 glob/:pin，删模型只清精确 ref）+ `mc_prune_patterns`
  盘上现读再写（内存副本可能落后于 pi）；接进 `mj_delete_provider` / `mj_delete_model`。
  存量死条目不自动扫（builtin/扩展商 refs 装载时序不可靠，误删风险），手动删即可
- **补**（同日）：无星标时草稿 pill 对齐 pi 默认模型——PF 不读 pi `settings.json`
  的 `defaultProvider/defaultModel`，无星标 spawn 不传 `--model`，pi 自己选
  settings 默认（mimo），而 pill 显示的是「显示名序首个」→ 进程起来后跳一下。
  现 `cfg.mc_pi_default_model` 随 `reload_model_defaults` 装载，`new_session_default`
  兜底链 = 星标 → pi 默认（scope 内 ∧ auth.json 有该商凭据，镜像 hasConfiguredAuth）
  → 显示名序首个；两份存储仍各管各的（pi-web 在用，暂不统一）。snapshot session
  加 `draft_model`（pill 同链），run.sh CASE9 两次重启断言（32/32）
- **补**（同日晚，用户真机"发送空转/模型选不中"）：根因是 models.json 残缺 cost
  （填参只给 input/output）撞 pi ModelCostSchema 四键必填 → 整份拒载 → my-glm 消失、
  `--model` 退出。修：`complete_cost` 四键补 0（填参两处 + ensure_model_defaults）、
  `validate` 四键必在、`repair`/`mj_repair_models_json` 启动自愈存量文件、pi 退出
  stderr 末行挂 status。run.sh CASE10（33/33）。详见 buglist 顶条
- **补**（同日晚，"模型列表点行不出 ✓ / 死会话选不中"）：pi 1.5.0 启动即死首次
  暴露两处老缺口——退出臂不清 `agent.session`（SetModel 写死管道、不重 spawn）、
  菜单 ✓ 只读 state.model（草稿 pending 永不出 ✓）。修：退出臂清句柄；✓ / pill /
  `draft_model` 统一 pending → state → 兜底；新 op `model.pick` + `model_current_ref`
  断言口。`test/042-1/picker-current/run.sh` 13/13

## 2026-11-04 · 034 会话区底部状态栏落地（P0–P2）

- **背景**：pi 扩展 `ctx.ui.setStatus(key,text)` 的一行短状态此前被搬进 composer
  上方（会话领口），位置/字号无设计出处，`mcp`/`usage` 等键的键名还漏进界面。
- **落位**：`session/footer_bar.rs`（模块代码 sessionStatusBar）——content-col 最底部
  28px chrome 带，`chat-wrap` 最后一个 flex 子项；可点项点击 = 执行命令（usage →
  `/usage`，与手打同漏斗 `send_command`），mcp → 设置›MCP；运行中命令类置灰并有
  tooltip。总开关在 composer 功能栏 MCP 右侧（badge-info + SW_MD，落 ui_state）。
- **数据面**：`ext_status` 从 `Chat.aux` 下沉到 `SessionRuntime`（per-session，切会话
  天然不串味），`spawn_attached` 清空旧进程快照（覆盖 `/reload` 与空闲回收重建）。
- **几何**：条 28；胶囊底距视觉 20→28（代码 `footer_gap` 可见取 0）；`PAD_BOTTOM`
  180→188；胶囊内 `pb` 12→7（= Inputpanel −5）。
- **删除**：旧 `ext_status_row` + `EXT_STATUS_ROW_VISIBLE`（一条信息只在一处渲染）。
- **验收**：`cargo check`/`cargo test -p app` 428 全绿；`test/ext-ui` 新增 C11
  （`session.status_act key=usage` → wire `/usage`），待真机跑；快照新增
  `session.status_bar`。文档 `docs/模块设计/034-会话区底部状态栏.md`。
- **改（同日，用户实测反馈）**：`mcp` 项在带子上是纯噪音（"0 servers enabled (1
  disabled)"，且 composer 已有 MCP 胶囊 `[n]`），准入改为**白名单**——只有
  `action_of` 登记的键（当前仅 `usage`）上屏，`mcp`/`mcp-auth`/`freeflow`/`goal`
  等一律不显示；只剩噪音时整条零占位。快照 `status_bar.hidden_keys` 留痕，C11
  增加「mcp 不入 items」断言。

## 2026-11-04 fix(editor)：消息内路径行内 code 划选误触发 + 目录误当文件读

- **现象**：pf_test 项目根路径出现在 agent 回复表格里，用户划选/复制该文本即弹
  「读取失败 D:/ai_workspace/pf_test: 拒绝访问。(os error 5)」，与设置页操作无关。
- **根因**：①路径形行内 code 盒挂 `on_mouse_down`（按下即触发，划选手势必误开）；
  ②`open_file_tab` 无目录守卫，Windows `fs::read` 目录 = ERROR_ACCESS_DENIED (5)。
- **修复**：行内 code 路径改 `on_click`（mouse-up + 复用 doc.rs `CLICK_MAX_DRAG`
  位移阈值，`click_within_drag` 提为 `pub(super)` 共用）；`open_file_tab` 入口
  `is_dir` → `shell_open::open_in_explorer`（zed 路径链接同型）；恢复路/竞态漏网
  的目录读失败换「这是目录，不是文件」提示（i18n `file_view.is_dir`）。
- **顺带修 HEAD 既有编译破损**（他 Session 提交遗留，挡测试）：pool.rs spawn-draft
  trace 的 `key` move 后借用（adddc556）；startup.rs 测试 `ModelInfo` 缺 `cost`
  字段（cbe86e71）。
- **验收**：`cargo check -p app` 干净；`cargo test -p app` 429 全绿。
- **改（同日晚，方案 B）**：准入改**默认全显示 + 逐键静音**——`action_of` 退回纯
  动作表（只管可点性），新增 `ui_state.ext_status_muted`（本机已写 `["mcp"]`），
  静音入口 UI 后续接（写函数已备）；多条信息用淡色 `|` 分隔（项间固定 gap 取消，
  分隔符两侧 SP2）。测试 429 全绿。
- **改（同日，内容管理定案）**：过载处理落地——可用宽 = 内容区宽度 − 20px，项
  单行化（三连）超长尾部省略、禁止折行；状态栏右缘新增 `[...]` 管理入口（lucide
  ellipsis，约对齐发送钮），点开 200×≥200 菜单：申请常驻的插件键清单（会话键 ∪
  静音键），勾选 = 上屏、取消勾选 = 隐藏（`ext_status_muted`，实时生效不关菜单）；
  全静音时条只剩 `[...]` 作找回入口。`dlg.status_mgr_menu` 槽位 + `toggle_ext_
  status_muted`；测试 429 全绿。

## 2026-11-06 refactor(market)：itlq.3 三市场页超规拆分（f31aeaab）

- **范围**：`crates/app/src/market/` 超规 6 文件全拆，全部 ≤500 行，纯移动零语义变化。
- **拆法**：pi_ext_market → mod（状态机+动作）/ render（页主体+几何+card_metrics）/
  toolbar / states；pf_market.rs、pf_installed.rs → 目录模块（mod + render + card +
  pager；mod + actions）；pi_native_market → mod（状态机）/ actions（Chat 动作链）/
  render（page+BarModel）/ card（分段壳）/ package（包卡）/ time（时间戳纯函数，
  design.rs 453 行免豁免）。
- **外部入口零改动**：三个 `::page`、`pf_installed::remove_confirm_overlay`、
  `pf_market::PfState`、`pi_native_market::thousands` 路径不变。
- **验收**：`cargo check -p app` 零警告；app 432 + pi-link 269 全绿（market 21 条，
  含 design.rs 设计稿几何钉值）。UI 快照回归待用户真机复验（bd pi-flash-itlq.3）。

## 2026-11-06 refactor(pf_plugin)：itlq.8 插件宿主域超规拆分（ab435ae9）

- **范围**：`crates/app/src/pf_plugin/` 超规 5 文件全拆，全部 ≤500 行（最大
  panel/render.rs 486），纯移动零语义变化。
- **拆法**：manifest.rs 1773 → 目录（mod 类型 / parse / val / scan / assets +
  tests、tests_scan 双测试文件）；host_actions.rs 1314 → 目录（mod 命令回环+
  分派+熔断 / wasm 桥 / popup / fn_bar / ext_mount / badge）；host_tabs.rs 669 →
  目录（mod 落位撤下重载 / tabs / ready 懒加载链）；panel/render.rs 887 →
  render / button / menu_layer / style；panel/resolve.rs 627 → resolve（类型+
  tests）/ parse（遍历）。impl Chat 块按职责落位，mod 层 re-export 保外部
  路径零改动。
- **验收**：`cargo check -p app` 零警告；app 432 + pi-link 269 全绿（pf_plugin
  40 条：清单解析/扫描/资产别名/宿主协议）。装载/面板渲染冒烟待用户真机复验
  （bd pi-flash-itlq.8）。

## 2026-11-30 fix(pf-subagents)：人工打断子代理透传 aborted 停因（656eab25）

- **现象**：面板【停止】掊掉长跑子代理 → 行显「完成 5s」、通知 `stopReason:"completed"`、
  结言=开工第一句（用户实证 sub-3）——三方都无法区分「真跑完」和「被掊」。
- **根因**：pi `session.abort()` 不让 prompt() reject（被掊 run 正常收尾），`LocalChild.result()`
  的 `#failure` 空+预算未超 → 落 completed；停因真值在 `agent_settled{aborted}` 事件里，
  `#onEvent` 只消费 `message_end`。
- **修法**：LocalChild 停因追踪——`agent_settled{aborted}` 置位（真源）/ `agent_start`
  清零（停因只描述最后一段 run）/ `interrupt()` 先置位再 abort（scripted 兑底）；
  `result()` 判定 `#failure` → `max_turns`（预算自伤优先，防被误报成用户中断）→
  `aborted` → `completed`。前后台交付路径共用 result()，一处修好两头受益；Rust 下游
  （dot_tone 橙点 / TaskStatus::Stopped / was-stopped 结言+续跑提示）本就支持 aborted，零改动。
- **验证**：`node --test test/local-provider.test.ts` 28/28 绿（新增打断报
  aborted+phase=interrupted / 会话自报 aborted / 打断续跑算完成 / max_turns 优先 4 条）；
  扩展全量 191 条中 10 条失败系他人进行中的 profile 文案（stash 验证 HEAD 同样失败）。
  真机复验清单见 `docs/buglist.md` 2026-11-30 条。

## 2026-11-30 fix(052)：主会话删除级联回收子代理子会话（73ec5e91）

- **背景**：用户问询确认现状——手动删主会话只删主文件，transcript 引用的
  子代理子会话全部残留；自动清理按 mtime 全量扫不分类型，pin 老主会话时
  子会话被先清（断链），Task 会话也被独立清。
- **根因**：委派事实不落盘（pi-flash-9eck）、子会话 marker 无爹指针——
  「子找爹」不可行，级联只能删主时从主文件反查。
- **落位**：pi-link 新增 sessions/cascade.rs（collect_subagent_session_files：
  原始 jsonl 行级扫 session_file 字段，三源去重，归一后限 root 下 .jsonl
  防注入）；pool::delete_session 先扫后删，子会话 trash 进回收站 +
  purge_session_state 摘台账；stale_session_files 收窄只选
  SessionKind::User（Sub 随主生死 / Task 归 046）；052 与手动删除台账
  清单抽 Chat::purge_session_state 同源。
- **取舍**：嵌套派发有损收集不到的孤儿 Sub 会躺盘（低频小文件）——断链
  伤害远大于孤儿垃圾；根除方向 = 子会话 marker 落父路径（需迁移存量）。
  记录于 docs/模块设计/052-会话管理.md「子代理子会话级联」节。
- **验证**：cascade 收集 + stale kind 过滤新增 3 测；pi-link 313/313、
  app 645/645 全绿，check 零新增警告。

## 2026-11-30 fix(sessions)：脚本任务日志随会话级联删除（dc469a7c）

- **问题**：异步任务两类——子代理委派（上一条已级联）与脚本任务（095-1
  pf-taskrunner）。脚本任务落盘 = 台账 `<名>.tasks.jsonl` + 输出目录
  `<名>.tasks/`，扩展 append-only 从不删，此前删会话两条路径都不碰 → 永残留；
  且 stale 自动清理把台账当超期用户会话误清（后缀尾巴也是 jsonl、头扫缺省
  User）——主会话活跃时任务历史先丢。
- **修法**：`cascade::session_artifact_files`（存在的台账+输出目录，主+子会话
  各自旁路都收）；`delete_session` 与自动清理同接线（自动清理删主前反查级联，
  防孤儿）；`stale_session_files` 经 `paths::is_agent_task_ledger` 排除台账。
- **验证**：新增 3 测（台账跳过/artifact 清单/判定），pi-link 315/315、app 651 绿，
  check 零新增警告。设计记录：052「脚本任务日志级联」节。

## 2026-11-30 test(sessions)：级联删除端到端用例（ee3e3b5c）

- **场景**：主会话（3 源引 2 子会话 + 2 个后台脚本任务：台账 5 行事件/2 个
  .out）+ 子会话自带任务 + 无关邻居 → 删除主会话后 3 会话+4 产物全清、邻居完好。
- **落位**：`CascadeTargets`/`cascade_delete_targets`（pi-link 单一真相源，
  手动删除/自动清理两消费点切换）；验收判据 `test/052-会话管理/052-级联删除-case.md`。
- **验证**：pi-link 317/317（含场景测试+无旁文件测试）、app 651 绿，check 零新增警告。

## 2026-12-07 feat(095-1)：空转刻度守卫——echo 空转复发重设（先教后拦）

- **现象**：session `01a24f51` 实录——`cargo test` 转后台后模型用 `echo wait-for-tests`、
  `echo .` 连发「等通知」，多次自称「结束本轮」后仍继续；用户英文 steer 后又 echo
  4 连发，明说「你别没事echo」才停。提示词层教学（回执出路 + background_wait 节）
  对弱模型已证不足，连呵斥都只能压一轮——必须机械反馈。
- **与 2026-12-06 删闸的三点本质区别**（删闸理由全部失效）：① running 真值 =
  bash 接管后 executor 自己的 registry（不再是启发式）；② 先教后拦（第 1–2 次注解
  零伤害，第 3 次 demonstrated abuse 才拦，`NOOP_TICK_BLOCK_AT=3`）；③ 无界枚举
  方向反转（漏判=回归现状，误判被形状限定压最低：只认无信息增益原语，ls/grep/cat
  永不判刻度，只认单条简单命令，非刻度/结算清零）。
- **落地**：新建 `extensions/pf-taskrunner/src/noop-wait.ts`（classifyNoopTick 纯函数
  + NoopTickTracker + 注解/拦截文案 + running 摘要，复用 sleep-guard 词法三件套改为
  导出）；`index.ts` tool_call 钩子扩展（记账/拦截/清零，计数**按会话文件键控**——
  同进程主/子代理互不合并互不清零，v2 当日补）+ `onSettled` 清零 +
  `annotateNoopTick` 闭包；`bash-override.ts` 预算内完成的刻度命令尾追加教学注
  （转后台路径回执已含出路不注）；`wait-protocol.ts` background_wait 节补拦截预告
  句；`constants.ts` 新增 `NOOP_TICK_BLOCK_AT`。
- **验证**：新建 `test/noop-wait.test.ts` 9 例（分类矩阵含真机形态/台账连续与封顶/
  文案断言/摘要格式）；`index.test.ts` 新增 3 集成（等待语境先教后拦含真工作清零
  与结算清零、真 SDK bash 注解含无 running 不注、主/子会话隔离计数）；全套
  `npm test` 绿。设计记录：095-1 §4.5「空转刻度守卫」节。

## 2026-12-07 chore(095-1)：删等待协议节——教学无增量，职责归一机械层

- **拍板**：用户令「已确认等待协议没有意义，删除该组件」。前序：同日已将注入
  注释掉做 A/B（真机验证 OFF 态），结论无增量——echo 空转复发与有无该节无关，
  终归要靠 noop 刻度守卫的机械反馈；强模型侧对照 FreeHand 调研（同日）：200 词
  提示词零等待教学、架构里没有托管等待即没有等待病。
- **落地**：删 `src/wait-protocol.ts`（WAIT_SECTION_TAG/TEXT/attachWaitProtocol，
  唯一注入点已死代码）+ `test/wait-protocol.test.ts`；`index.ts` 移除 import/调用
  （原挂载点留注释记录拍板依据）；`sleep-guard.ts` 头注释同步（等待治理归机械层）。
- **验证**：扩展全套 `npm test` 绿；设计记录：095-1 §4.5 第四层引导落地条后新增
  「删等待协议节」条目。

## 2026-12-07 revert(子代理)：磁盘 tail 快路径 seed 撤回（2f00306f，真机无效）

- **现象**：真机复验无改善——用户会话的三条派发在当日早段，重开时早已滚出
  tail 窗口（256KB/400 条），seed 出 0 行，面板依旧等权威装载。
- **根因**：快路径只覆盖 tail 窗内的最近派发；而「重开大会话看子代理面板」
  的目标行恰恰多在文件中部——设计时只顾「与 tail 预渲染同窗一致」，没先用
  真实大会话数据验证目标行是否在窗内。
- **结论**：对目标场景无效，整提交 revert。若日后重做，前置条件是「独立于
  消息流的磁盘级 ledger 全量 seed」——但那是 O(会话大小) 全文件读（300ms+），
  与「快是第一卖点」冲突，用户已定夺不做。

## 2026-12-05 fix(032)：消息划选根治——方向性线性选区 + 流式/思考/工具卡正文可划选（pi-flash-qr4z）

- **问题**：用户报障「agent 输出有时无法精准划选，subagent 返回更是选不中」。
  两层根因：①覆盖面——只有定稿文本块接了可划选 TextView，流式块（自研
  渲染器）、思考块、工具卡参数/结果体都是无选区实现的裸 div，agent 整轮
  运行期间末条正文不可选；②选区模型——上游把划选建成归一化矩形逐字符
  命中，`single_line = (bottom-top) <= line_height` 让跨两行且按下/松开纵向
  位置相近的拖动退化成矩形列选区（首行右段、末行左段丢失）。
- **流式一期为何没接**：TextView 文本更新是 200ms 防抖后台重解析，流式下
  永远等不到静默。
- **修法**：vendor `text/selection.rs` 方向性线性判定（锚点行取右、末行取
  左、中间整行；行尾字符右缘实测；零宽字符跟随基字符）；`text_view.rs`
  防抖改冷却节流（150ms 基准，按上次解析耗时自适应到 4×）+ 代际号：追加
  走后台、非追加当帧同步重解析，流式增长保留选区；新增 `TextView::plain`；
  `highlighter.rs` 按语言编译查询进程级缓存（码块解析最贵的一步）。app 侧
  流式块与定稿块同走 `AgentMarkdown`（稳定 id；流式期未闭合 mermaid 只显
  源码）；新增 `SelectableText` 接思考块全文、工具卡参数/结果体、告警条；
  自定义消息体/分支摘要/压缩摘要换 `AgentMarkdown`。顺带修
  `ARGS_FIELDS_CACHE` 重复 push。细节见 `docs/agents/gpui.md`。
- **验证**：`crates/app/tests/vendor_text_selection.rs` 16 项（纯函数 10 +
  真实窗口鼠标拖选 / 流式管线 6），`vendor_highlight_diff` 3、
  `vendor_tab_map` 3 全绿，app 单测 701 绿、check 零新增警告。单次解析参考数字（本机）：带 60 行 rust 码块的
  8KB 文本 104.5ms → 34.7ms（查询缓存），32KB 文本 191.7ms → 109.2ms。真机
  观感待用户验收（`test/032-会话消息面板/消息划选-case.md`）。
- **已知边界**：子代理卡仍是 044-0 定稿的紧凑行、不展示 result 正文（主会
  话无可选文本，观察窗里可选；是否恢复正文待定夺）；流式期代码块不再有
  语言栏/复制按钮（定稿后本就消失）；用户气泡、diff 视图、tooltip 不可划选。

## 2026-12-15 feat(026)：CSV/TSV/PSV/SSV 表格视图（对齐 Zed tabular_data_preview）

- **需求**：用户提出 Zed 打开 csv 是表格展示，PF 还没有；GO 后按
  「数据层逐字对齐 Zed，渲染层换 vendored gpui-component Table」落地。
- **落地**：`crates/app/src/editor/table/` 四文件——`parse.rs`（`parse_delimited`
  手写字符状态机：引号转义 `""`/引内换行/CRLF/孤立 CR/全空行跳过/短行补空/
  行号区间；纯函数 9 单测）、`engine.rs`（`TableEngine` 显示↔数据双坐标 +
  `sort_data_rows` 字符串字典序稳定排序，Zed 原样；3 单测）、`delegate.rs`
  （`TableDelegate`：行号列 fixed_left 钉左、表头排序、单元格 truncate、
  右键复制 stop_propagation、空态 i18n）、`mod.rs`（`TableView` 状态机 +
  `render_table_body` 后台解析/懒建 Table 实体 + `deliver_table_parse` 过期
  丢弃 + `table_snapshot` 断言面）。
- **接线**：`CsvKind`（name=table，default_source_mode=false → 打开即表格，
  eye/`file.view_mode` 切源码）；`FileTab.rev` 内容版本号（编辑器 Change、
  磁盘自动重载、conflict 重载、全项目替换处 +1）驱动重解析；
  `sync_gpui_tokens` 映射 table 8 token（组件默认浅色盘深色主题刺眼）；
  `file.table_sort` 自动化 op（参数 path/col 0 基数据列/dir asc|desc|none）；
  `snapshot files` → `file_tabs[].table`（cols/rows/visible_rows/headers/
  first_row/sort_col/sort_dir/parsed）。
- **验证**：`cargo test table::` 12 绿、`editor::kind::` 11 绿；UI 用例
  `test/026-表格视图/run.sh` 7 步（默认表格态、排序 asc/desc/none 首行变化、
  源码态编辑切回重解析且排序保持、引号/引内换行、tsv）。
- **二期未做**（见文档非目标）：列过滤、单元格↔源码跳转、多行单元格、
  行号列切换、键盘导航/焦点仲裁、后台排序、列宽持久化。

## 2026-12-16 fix(pf-taskrunner)：空转治理第 6 轮（回执对齐 zcode + 空转首击停机 + finishing_work 系统提示）

- **背景**：第 5 轮修完 2026-12-15 会话 01a27bd0 仍 15 次空转。复盘 zcode model-io 实录（同 GLM-5.3-Flash）：zcode 系统提示有 `# Finishing work` 节、后台回执只有短句、无 echo 闸/教学注/运行期注入，模型自己发纯文本收尾。
- **五条拍板**：① `<running_tasks>` 保留不动（非病因）；② 回执对齐 zcode；③ 空转不教学直接停止模型；④ 系统提示加回并对齐 zcode；⑤ 不做 API 通道差异对比。
- **落地**：`tools.ts` `backgroundReceipt` 改为 zcode 单句回执（id/输出路径/完成通知/`read` 路径）+ PF timeout 行 + 已产出尾巴，删 `command:` 行与长段教学；`noop-wait.ts` 删 `NoopTickTracker`/全部教学文案/`NOOP_TICK_BLOCK_AT`，`index.ts` tool_call 钩子等待语境下空转或轮询首次命中即 `{block, reason, terminate:true}`，`bash-override.ts` 删 `annotateNoopTick` 教学注入；新增 `finishing-work.ts` 经 `before_agent_start` 注入 `finishing_work` 节（zcode Finishing work 原文 + pi 挂起语义）。
- **验证**：`cd extensions/pf-taskrunner && node --test test/*.test.ts` 全绿（149 tests / 143 pass / 6 skip / 0 fail）。
- **文档**：095-1 §4.5、095-2 决策 #23、README。

## 2026-12-19 fix(pf-taskrunner)：read 盲区封堵（轮询闸补最后一洞）

- **背景**：会话 01a28b35（6h obsidian 渲染对齐）分析——bash 空转闸 8 拦全生效且拦后零对抗，但 read 读运行中任务 `.out` 泄漏 3 次（闸只拦 bash）。分析固化 `scripts/analyze-session-waits.mjs`。
- **落地**：`noop-wait.ts` 新增 `classifyRunningOutputRead`（路径含运行中 taskId 即轮询）；`index.ts` tool_call 钩子加 `read` 臂，命中即 `{block, reason, terminate:true}` 不教学直接停；任务结算后同路径放行（读完整结果合法）。附带发现 1 次 `sleep 1` 漏网属完成通知竞态（任务已退出 running() 已空），毫秒窗口不修。
- **验证**：taskrunner 全量重跑确认；095-2 决策 #24。

## 2026-12-19 fix(pf-taskrunner)：轮询闸放宽为「每 agent run 一次查看额度」

- **矛盾**：`task-extended` 唤醒要求模型判断任务卡死还是继续等、回执也写明可 read interim output，但 poll 闸把 `cat/read` 输出一律 block+terminate（会话 01a28e3a 5m 下载超时后检查输出被拦）。用户指出「超时后换了人也会去检查脚本输出」。
- **落地**：`index.ts` 增加 `peekedTasks`（`agent_start` 清空）——同一运行中任务每个 agent run 首次 bash/read 查输出放行，同 run 重复轮询才 block+terminate；`finishing-work.ts` 同步改为「看一次判断卡死可以，不要反复轮询」；测试覆盖首次放行/重复拦截/新 run 重置；095-2 决策 #25。

## 2026-12-19 fix(pf-taskrunner)：结算/延时回执直接附脚本末 50 行输出

- **动因**：用户抓到助手测试时也发 `sleep 8; tail -25` 想看后台任务输出（被轮询闸拦），追问「那为什么不改为直接把脚本输出后面 50 行回执呢？」——模型等任务时本能想看尾巴，把尾巴直接送进唤醒回执就不必轮询。
- **落地**：`constants.ts` 加 `RECEIPT_TAIL_LINES = 50` / `RECEIPT_TAIL_MAX_BYTES = 64KB`；`output.ts` 新增 `readReceiptTail`（`readTail` 截末 50 行，字节截断首行加 `…`）；`notify.ts` `completionContent` / `extensionContent` 增加可选 `tail`，结算回执 `Last 50 lines of output:`、超时延长唤醒 `Last 50 lines of output so far:`；`index.ts` 两类唤醒发送前读尾巴传入。保留 `Output: <path>`；无尾巴回退旧 `Read the output file above for the tail.`。
- **测试**：taskrunner 全量通过；095-2 决策 #26。

## 2026-12-19 fix(pf-taskrunner)：撤销首查额度，轮询首击即停

- **拍板**：用户令「那个限一次的闸门就不用开了」——#26 回执已附末 50 行输出，模型无需自己偷看。
- **落地**：`index.ts` 删 `peekedTasks`/`isRepeatedPoll`/`agent_start` 重置，运行中 bash `tail/cat` 和 `read` 输出文件首击即 `{block, reason: "Blocked: polling a running task's output is not allowed.", terminate:true}`；`finishing-work.ts` 改为「唤醒通知已带末 50 行，不要用 tail/cat/read 偷看」；测试同步（首次即停、普通文件与结算后放行）；095-2 决策 #27。

## 2026-12-19 fix(pf-taskrunner)：转后台回执去掉诱导查看文案

- **拍板**：用户追问「提示信息呢？诱导 agent 查看的文案改了嘛？」——#27 关了首查闸，但 `backgroundReceipt` 还写 `To check interim output, use the read tool on that file path.`，与轮询闸直接矛盾。
- **落地**：`tools.ts` 回执末句改为 `You will be notified when it completes, with the last 50 lines of output.`；`bash_bg_task` 描述同步「finished output (last 50 lines) is delivered in its completion notification」；测试与 README / 095-1 / 095-2 决策 #28 同步。

## 2026-12-19 fix(pf-taskrunner)：运行中查看输出改为每任务 1 分钟间隔锁

- **拍板**：一刀切不合理（用户要看/排错/长驻任务），但「只允许一次」也不接受——要杜绝反复检查进度的坏毛病；用户提议按 1 分钟间隔锁，且不告诉 agent 间隔。
- **落地**：`constants.ts` 加 `OUTPUT_VIEW_LOCK_MS = 60_000`；`index.ts` 在 `tool_call` 钩子用 `lastOutputViewAt`（Map）做每任务查看锁：首查放行，距上次不足 60s 再查 `block + terminate`（`noopStopReason("poll")` 不变、不暴露秒数），满 60s 放行并刷新；bash 轮询与 `read` 输出共用锁，任务结算清理；`finishing-work.ts` 改为「不要反复查看运行中任务输出，重复查看会被拦」。测试覆盖首查放行/1 分钟内拦/差 1ms 拦/满 1 分钟放行/放行后重新计时/bash 与 read 共用锁；文档 095-1 / 095-2 决策 #29 / README 同步。

## 2026-12-19 fix(pf-taskrunner)：轮询提示改为「do real work or just wait」

- **拍板**：用户截图指出拦截提示未改，指定改为「不要频繁查看任务输出，do real work or just wait」。
- **落地**：`noopStopReason("poll")` → `Blocked: do not check a running task's output frequently — do real work or just wait.`；`finishing_work` 同步同句；不暴露 1 分钟间隔；测试同步；095-2 决策 #30。

## 2026-12-19 fix(pf-taskrunner)：空输出不再补「读输出文件」回退句

- **拍板**：用户追问「内容为空为什么还让 agent 再读一次」——`completionContent` 的 `Read the output file above for the tail.` 回退句只会在空/缺失输出时触发，纯冗余。
- **落地**：`notify.ts` 去掉该回退，无 tail 时只保留 `Output: <path>`；`test/notify.test.ts` 改为断言无 `Read the output file` 且保留路径；095-2 决策 #31。

## 2026-12-19 fix(pf-taskrunner)：空输出明示 (no output)

- **拍板**：用户追问「输出为空为什么不告诉 agent”；采纳建议：结算回执无 tail 时补 `(no output)`，超时延长唤醒补 `(no output so far)`。
- **落地**：`notify.ts` 两个 content 的 tailBlock 在 outputPath 存在且 tail 为 null 时输出上述行；测试断言同步；095-2 决策 #32。

## 2026-12-21 fix(pf-taskrunner)：running 行归属裁决（双实例幽灵任务）

- **真机**：两个 PF 实例同开一个会话，B 侧重放了 A 侧 spawn 的 cargo check，exit 只送到 A；B 那份副本永远 running，轮首快照把 1789s 死任务列给模型，模型读输出撞闸 terminate 后无人唤醒，用户手打「继续」。
- **拍板**（用户）：PF 不阻止多实例，选 A——扩展侧重放时判 lost。
- **落地**：`owner.ts`（`processOwner()` = `pid:bootMs`，单调钟反推挡 pid 复用）；`started` 行记 `owner`；`ensureSession` 重放时 owner 非空且非本进程 → `lost` + 补 settled 行。无 owner 旧行保持 running 交 PF 探活。不探活 pid（PowerShell ~1s/行、pid 复用挡不住）。`TaskRunner` 加 `owner` 选项供测试模拟另一进程。095-2 决策 #33。
## 2026-12-20 fix(messages)：限速一轮 4 条错误卡收敛为 1 条 + 瞬时错误降档黄字

- **拍板**：用户报两问——①限速/长访问失败提示从黄色变红色（记忆里是黄字倒计时）；②一轮连回 4 条错误回复，出错回 1 条就够。
- **取证**：2026-12-20 03:11 会话（openrouter intellect-4:free）429 限速，pi 3 次自动重试全败：盘上 4 条 error 消息 + 3 条 context_edit(null)。回归链：pi 每次退避前已把失败尝试从模型投影剔除（agent-session.js `_prepareRetry→_omitRecoveryAttempt`），但 PF 活体 MessageEnd 照单全收、盘上回放丢弃 context_edit 原样渲染 raw 全量，fb2635ea（12-13，修 402 终局错误不可见）的尾随兑底循环把 4 条全画成红框；黄字倒计时（96062a72 等待行 + TTFT 黄副行）一直都在，只是被红框抢戏。
- **落地**：①pi-link `read.rs` 尾窗/叶链两遍法应用 context_edit 投影（replacement:null 剔除目标；edit 紧跟目标条目窗口内闭环；叶链拓扑注册不跳过 edit 防断链）；②app `on_event.rs` AutoRetryStart 同步摘尾部失败尝试 + 旗标回溯最后一条 assistant 重算（退避窗不挂红档）；③`model.rs` 镜像 pi-ai retry.js 加 `is_transient_error`（429/5xx/过载/上游断流，正则 .? 穷举四形、状态码词边界）+ `friendly_error_message`（抽 metadata.raw 人话），render.rs 终局错误框瞬时类降档黄字「限流或服务波动（已自动重试仍未成功）」，402/401 等不可重试保持红档（fb2635ea 原案不受影响）。测试：pi-link context_edit 投影回放用例、app ARS 摘除/终局保留用例、瞬时判定与文案瘦身用例；陷阱入 pi-rpc.md。

