# Pi-Flash（PF）

以 PI-WEB 为功能原型、ZED 为性能原型，用 Rust+GPUI 编写极速 Pi Windows 桌面端。

# Quick Start

```bash
cd vendor/pi && npm ci && cd ../..              # 首次；node_modules 不入库
cargo run -p app                                # 运行（bin: pi-flash；仓库钉 rustc 1.95）
cargo test -p pi-link                           # 协议/路径测试都在 pi-link（deep_tree 用例自抬 32MB 栈，无需配 env）
```

- 环境变量：`PI_FLASH_VENDOR_DIR` 覆盖内置 pi（换整个 vendor 形状目录：node_modules/pi + node 运行时）；`PI_FLASH_NODE` 单换 node 运行时；`PI_FLASH_THEME` 切主题（内置十套主题名，如 mist/rose/one-dark/noctis/monokai-pro，见 `appearance/theme.rs` 的 `ALL`；pine 已隐藏）；`PI_FLASH_RPC_LOG` 开 RPC 线缆日志；`PI_FLASH_DIR` 数据目录显式指定永远优先（未设时 debug/test 落 `./pi-flash-dev`、release 落 `~/.pi-flash`）；dev-flags 开发旗标（键表 = pi-link `dev_flags::KNOWN`，env `PI_FLASH_<键大写>=1/0` 最高优先）——机制详见 `docs/agents/engineering.md`「dev-flags」节
- UI 测试：agent 调试 UI 一律走 pif-ui 自动化链路（`.agents/skills/pi-flash-ui-test/SKILL.md`），禁抢真实屏幕/鼠标/键盘，禁 OS 截图

# 铁律
- 禁用worktree
- **快是第一卖点**：启动/首帧/输入/渲染热路径**禁止同步重活**，一律后台线程 + 过揭幕，能沉成缓存的必经缓存（自校验、失配自动回退）；改热路径要带实测数字（`Instant`/`[perf]` 计时进日志）
- **内置pi**：vendored `@earendil-works/pi-coding-agent`，**不读 PATH/系统 pi**；升级 = bump `vendor/pi/package.json` + VERSION + 跑 pi-link 符合性测试（wire 陷阱与升级复核点见 `docs/agents/pi-rpc.md`）；开发期 `PI_FLASH_VENDOR_DIR`（换整个 vendor 形状目录）/ `PI_FLASH_NODE`（换 node 运行时）可覆盖
- 完成任务保证编译通过后提交git并push，验收交给用户，禁非授权UI测试
- 复杂需求编写testcase，存 `test/` 目录，按功能模块编号分目录存放
- **GitHub 推送**：origin 已直连 SSH，`git push`/`git fetch` 直接推拉即可；勿走 HTTPS 远端、勿手拼 GIT_SSH_COMMAND
- UI绘制遵循 docs\UI设计\UI组件规范.md，禁手写参数造新组件
- **插件唯一开发载体 = Rust→wasm**：禁止先写 `main.js` 再移植 wasm，新能力先落 WIT；提交前 L1（编译+契约）+L2（wasm 逻辑）+L3（pif-ui 接线）全绿（`docs/模块设计/090-插件系统/90-8-插件开发闭环.md`）
- 构建产物只留在 `target/`（安装版 exe 有 pre-push sha256 守卫）
- 排版全自动：pre-commit 对暂存 crates/**.rs 跑 rustfmt 并自动回暂存（机制见 `docs/agents/engineering.md`「格式化」）
- 冻结区（钩子拦截，红灯自明）：Settings 模块、CHANGELOG（发版驱动，发版走 `docs/RELEASE.md`）
- **models.json / auth.json 是 pi 的文件，但 042-1 起 PF 会写**：整份草稿保存、**不可读拒写**、proper-lockfile 同款锁（`fs_lock.rs`）；用户手写的明文/oauth 条目一律只读不改；apikey 只进系统钥匙库。042-3 起 settings.json 的 `defaultProvider`/`defaultModel`（默认模型星标，`write_default_model`）也由 PF 写

# 路径
- vendored pi：`vendor/pi`（package.json+lock 入库；node_modules 走 `npm ci` 不入库）
- 架构设计：`docs/ARCHITECTURE.md`；模块设计：`docs/模块设计/`（编号即模块）；领域笔记：`docs/agents/`
- 调研笔记：本地 `docs/调研/`（不入库）
- 软件分发：`docs/模块设计/080-软件分发/`（分发 / 自动更新 / 模块化载荷更新三篇）；发版唯一路径：`docs/RELEASE.md`
- bug 追踪：`docs/buglist.md`；进度：`docs/progress.md`；测试用例：`test/`；临时文件入 `tmp/`

# 架构
- workspace：`crates/pi-link`（钉版 pi RPC 协议层，测试在此）+ `crates/app`（GPUI 界面）+ `crates/pf-context`（001 会话上下文基座）+ `crates/pf-plugin-host`（090-4 wasm 插件宿主）；分层与状态所有权详见 `docs/ARCHITECTURE.md`
- gpui 0.2.2 / gpui-component **vendored**（`[patch.crates-io]` → `vendor/`，workspace exclude）——渲染陷阱见 `docs/agents/gpui.md`

# File Map

```
crates/pi-link/src/     钉版 pi RPC 协议层（typed bridge，测试在此）
  protocol/               typed pi RPC：command/blocks/events/session/wire + tests/
                          （mod 全量 re-export 保公 API 路径）
  client.rs json.rs       pi 侧车进程所有权与 JSONL 管线 / pi JSON 解析入口
  multiplex.rs multiplex/ multiplex_pool.rs multiplex_pool/  048 会话共享 node：P1 多路复用 / P2 进程级共车池（pool_prewarm 预热）
  taskrunner.rs proc_alive.rs  内置异步任务扩展 pf-taskrunner 定位（095-1）/ 进程存活探查
  transcript.rs catalog.rs  transcript 系统提示词重放 / 启动期目录直读
  vendor.rs               vendored pi 运行时定位
  sessions/ recents.rs    会话发现（info/scan/read/search）/ 最近活动会话列表（003）
  config.rs               pi 配置文件访问（Models 面板）
  models_json.rs auth_json.rs  models.json + auth.json 的 PF 写入视图（042-1）
  register_to_sys.rs      向系统注册：pif-secret + 全局 pi shim（051/081）
  fs_lock.rs migrate_0421.rs migrate_default_model.rs  文件锁 / 042-1 / 042-3 默认模型 一次性迁移
  registry.rs credentials.rs probe.rs  Provider 注册表（弹窗元数据）/ OS 凭据库 keyring / 通路探查
  projects.rs estimate.rs mcp.rs skills.rs  项目注册表（004）/ token 估算 / mcp.json（043）/ 技能发现
  extensions.rs session_ext.rs  扩展发现 / 会话级插件清单（031/034）
  agents.rs agents/ subagents.rs  Agent profile + 内置子代理 builtin/模块配置（044）/ 内置子代理扩展定位（044-3）
  agents/ pf_plugins/     内置子代理实现 + 模块配置（044）/ PF 插件目录扫描、安装/迁移/卸载（090-4）
  drafts.rs hidden_sessions.rs session_names.rs  输入草稿持久化 / 隐藏会话 / 会话名台账（session-names.json）
  model_ref.rs model_test.rs model_price/  模型引用 / 连通性测试 / 价格目录 models.dev
  pfctx_manager.rs service_ext.rs  pf-context 守护客户端（001）/ 服务端扩展清单
  dev_flags.rs paths.rs   dev-flags 开发旗标 / PF 自有文件路径（010）
  market/ automation.rs   扩展市场 pi-link 侧（040-1 npm 数据面 / PF 插件扫描 090-4）/ pif-ui 自动化协议
  bin/                    附属可执行（pif-ui CLI、pif-secret 取 key、pi 全局前置 shim、token-count/probe-sample 统计探查）

crates/app/src/         GPUI 界面（组织方式：Chat = 全应用状态实体，直属字段 = 8 簇
                        子结构 pool/composer/layout/psp/ws/dlg/cfg/aux + 直属域字段
                        plugins/tasks/agent_tasks（095-1）/subagent_list（044）/registry·bus（095-0）；域方法以 impl Chat
                        块形式住在各领域文件——本仓核心组织方式，详见 ARCHITECTURE.md §3）
  shell/ startup.rs startup/  应用壳（types/chat/render）/ 启动唯一入口（globals/pumps/restore）（010）
  agent_session.rs content.rs  RPC 进程所有权、事件泵、状态机 / 内容区状态机 chat/term/md
  dialogs/                弹窗域（090）：provider/project picker、ask_card、ext_ui
  terminal/               内置终端（alacritty+ConPTY）
  appearance/ i18n/ i18n_audit.rs  界面域：主题色板+字体槽位（006/007）/ 三语分表 i18n/table/（zh-CN 为源）+ 审计
  automation/ assets.rs status_bar.rs titlebar/ top_panels/  pif-ui 服务 / 图标编入 / 状态栏 / topbar / 系统提示词面板
  editor/                 文件编辑器域：kind 注册表 + view/tabs + markdown（023/024/025）+
                          table（026 表格视图：parse/engine/delegate）
  function_panel/         左 dock 域：psp/file_tree 面板（015/020/021/022；git 面板 038-2 已废除，提交域收敛进文件树「只看变更」视图 = git_panel.rs）
  git_diff/               未提交变更整页 diff（GitDiff 页：unified diff + Stage/Commit；入口唯一 = 文件树「只看变更」条目）
  search/                 全局搜索域（083 Zed ProjectSearch 复刻）：actions/engine/nav/
                          panel/query/replace/results/sessions
  mode/                   计划模式（031）：dialog/state + plan_mode.ts
  market/                 扩展市场页面 + 三市场分段外壳（040-1/090-4）
  pf_plugin/              PF 插件宿主（090-4；02 契约）
  tasks/                  任务域（task 与 session 平级）：046 自动任务（store/view/form/popup/run/sched）+
                          095-0-B 跨源聚合视图（registry.rs）+ 095-1 会话后台任务视图（agent/：ledger/orphan/panel/index——index 是 PF 侧唯一台账投影）
  services/               无 UI 助手（pi-web lib/ parity）：updater（081）/workspace/models_config/
                          file_icons/at_file/file_index/file_tree/format/git/paths_sort/sound/
                          token_probe/watcher/shell_open/asset_evict/pi_extension_updates（082）/session_clean（052）/
                          custom_models_store/mj_doc_cache/pf_state/pfctx_ops（001）/script_exec/win_pin/
                          scheduler（046 定时调度）/eventbus（095-0-A 事件总线）/task_endpoint（046 计划任务工具回调端点）/system_msgs
  session/                会话域：retire（047 空闲退役双窗 600s/30s，参数内定）/runtime（030）/messages（032）/input（031）/nav_panel（033）/
                          pool/chat_list/footer_bar·fn_bar（034）/menu+menu_rows/attachments/fork/diff/
                          model·mcp·pi_extension picker/new_session（012）/tools_recipe（034）/
                          subagent_panel（044-3）/template/actions_bar
  settings/               设置面板（通用/模型/自定义模型/配置文件/Agent/技能/Pi 扩展/MCP/快捷键/其他/关于）；公共件全部转发 ui/kit
  ui/  ui/kit/            通用件（tokens = UI组件规范唯一代码落点）/ 页面级组件库（新页面从这里取控件，禁手搓）
```

# 领域笔记（docs/agents/）

**改哪片代码，先读相关笔记；新陷阱写进所属笔记，不堆回本文件。**

- [pi-rpc.md](docs/agents/pi-rpc.md)：pi RPC wire 陷阱 + vendor 升级复核点。覆盖 `crates/pi-link/**` 与 app 侧消费方（agent_session、session/runtime、messages、ext_ui）。
- [gpui.md](docs/agents/gpui.md)：gpui 0.2.2（vendored）/ gpui-component 渲染与交互陷阱。覆盖 `crates/app/src/**`。
- [engineering.md](docs/agents/engineering.md)：Rust/工具链工程杂项（补丁方式、CRLF、Windows 路径、测试栈、真实按键链、dev-flags）。
- [market.md](docs/agents/market.md)：040-1 Pi 扩展市场（页状态机、磁盘快照、布局踩点）。覆盖 `crates/app/src/market/**` + `crates/pi-link/src/market/**`。

任务跟踪用 bd（beads），勿用 TodoWrite/markdown TODO 清单；协议跑 `bd prime`。
