# File Map（脚本生成，勿手改）

结构来自磁盘，说明来自 `scripts/filemap-notes.json`。重新生成：`node scripts/filemap.mjs`；
结构守卫：`node scripts/filemap.mjs --check`（说明键成孤儿/输出过期 → 非零）。


## crates/pi-link/src/ — 钉版 pi RPC 协议层（typed bridge，测试在此）
  agents/ — 内置子代理实现 + 模块配置（044）
  auth_json/ — auth.json 的 PF 写入视图（042-1）
  automation/ — pif-ui 自动化协议
  bin/ — 附属可执行（pif-ui CLI、pif-secret 取 key、pi 全局前置 shim、token-count/probe-sample 统计探查）
    pif-ui/
  client/ — pi 侧车进程所有权与 JSONL 管线
  config/ — pi 配置文件访问（Models 面板）
  fixtures/ — 测试夹具
  market/ — 扩展市场 pi-link 侧（040-1 npm 数据面 / PF 插件扫描 090-4）
    pi_ext_market/
  mcp/ — mcp.json（043）
  model_price/ — 价格目录 models.dev
  models_json/ — models.json 的 PF 写入视图（042-1）
  multiplex/ — 048 会话共享 node：P1 多路复用
  multiplex_pool/ — 048 P2 进程级共车池（pool_prewarm 预热）
  pf_plugins/ — PF 插件目录扫描、安装/迁移/卸载（090-4）
  probe/ — 通路探查
  protocol/ — typed pi RPC：command/blocks/events/session/wire + tests/（mod 全量 re-export 保公 API 路径）
    tests/
  registry/ — Provider 注册表（弹窗元数据）
  session_ext/ — 会话级插件清单（031/034）
  sessions/ — 会话发现（info/scan/read/search）
    read/
    scan/
  skills/ — 技能发现
  transcript/ — transcript 系统提示词重放
  agents.rs — Agent profile + 内置子代理 builtin/模块配置（044）
  auth_json.rs — auth.json 的 PF 写入视图（042-1）
  automation.rs — pif-ui 自动化协议
  catalog.rs — 启动期目录直读
  client.rs — pi 侧车进程所有权与 JSONL 管线
  config.rs — pi 配置文件访问（Models 面板）
  credentials.rs — OS 凭据库 keyring
  dev_flags.rs — dev-flags 开发旗标
  drafts.rs — 输入草稿持久化
  estimate.rs — token 估算
  extensions.rs — 扩展发现
  fs_lock.rs — 文件锁
  hidden_sessions.rs — 隐藏会话
  json.rs — pi JSON 解析入口
  lib.rs — crate 入口（模块声明）
  mcp.rs — mcp.json（043）
  migrate_0421.rs — 042-1 一次性迁移
  model_price.rs — 价格目录 models.dev
  model_ref.rs — 模型引用
  model_test.rs — 连通性测试
  models_json.rs — models.json 的 PF 写入视图（042-1）
  multiplex_pool.rs — 048 P2 进程级共车池（pool_prewarm 预热）
  multiplex.rs — 048 会话共享 node：P1 多路复用
  paths.rs — PF 自有文件路径（010）
  pfctx_manager.rs — pf-context 守护客户端（001）
  probe.rs — 通路探查
  proc_alive.rs — 进程存活探查
  projects.rs — 项目注册表（004）
  recents.rs — 最近活动会话列表（003）
  register_to_sys.rs — 向系统注册：pif-secret + 全局 pi shim（051/081）
  registry.rs — Provider 注册表（弹窗元数据）
  service_ext.rs — 服务端扩展清单
  session_ext.rs — 会话级插件清单（031/034）
  session_names.rs — 会话名台账（session-names.json）
  skills.rs — 技能发现
  subagents.rs — 内置子代理扩展定位（044-3）
  taskrunner.rs — 内置异步任务扩展 pf-taskrunner 定位（095-1）
  test_support.rs — 测试支撑（共享 helper）
  transcript.rs — transcript 系统提示词重放
  vendor.rs — vendored pi 运行时定位

## crates/app/src/ — GPUI 界面（组织方式：Chat = 全应用状态实体，直属字段 = 8 簇子结构 pool/composer/layout/psp/ws/dlg/cfg/aux + 直属域字段 plugins/tasks/agent_tasks（095-1）/subagent_list（044）/registry·bus（095-0）；域方法以 impl Chat 块形式住在各领域文件——本仓核心组织方式，详见 ARCHITECTURE.md §3）
  appearance/ — 界面域：主题色板+字体槽位（006/007）
  automation/ — pif-ui 服务
    handlers/
    snapshot/
  dialogs/ — 弹窗域（090）：provider/project picker、ask_card、ext_ui
    ask_card/
    ext_ui/
  editor/ — 文件编辑器域：kind 注册表 + view/tabs + markdown（023/024/025）
    kind/
    markdown/
      blocks/
      doc/
      parse/
      render/
        html/
      wysiwyg/
        parse/
    tabs/
    view/
  function_panel/ — 左 dock 域：psp/file_tree 面板（015/020/021/022；git 面板 038-2 已废除，提交域收敛进文件树「只看变更」视图 = git_panel.rs）
    file_tree/
  git_diff/ — git diff 解析与渲染（parse/render，pi-web parity）
  i18n/ — 三语分表 i18n/table/（zh-CN 为源）
    table/
  market/ — 扩展市场页面 + 三市场分段外壳（040-1/090-4）
    pf_installed/
    pf_market/
    pi_native_market/
  mode/ — 计划模式（031）：dialog/state + plan_mode.ts
  pf_plugin/ — PF 插件宿主 UI（090-4；02 契约）
    host_actions/
    host_tabs/
    manifest/
    panel/
  search/ — 全局搜索域（083 Zed ProjectSearch 复刻）：actions/engine/nav/panel/query/replace/results/sessions
    query/
    results/
    sessions/
  services/ — 无 UI 助手（pi-web lib/ parity）：updater（081）/workspace/models_config/file_icons/at_file/file_index/file_tree/format/git/paths_sort/sound/token_probe/watcher/shell_open/asset_evict/pi_extension_updates（082）/session_clean（052）/custom_models_store/mj_doc_cache/pf_state/pfctx_ops（001）/script_exec/win_pin/scheduler（046 定时调度）/eventbus（095-0-A 事件总线）/task_endpoint（046 计划任务工具回调端点）
    eventbus/
      sources/
    file_icons/
    file_tree/
    models_config/
    paths_sort/
    pi_extension_updates/
    updater/
      modules/
      payload/
    workspace/
      app_settings/
      ws_state/
  session/ — 会话域：retire（047 空闲退役双窗 600s/30s，参数内定）/runtime（030）/messages（032）/input（031）/nav_panel（033）/pool/chat_list/footer_bar·fn_bar（034）/menu+menu_rows/attachments/fork/diff/model·mcp·pi_extension picker/new_session（012）/tools_recipe（034）/subagent_panel（044-3）/template/actions_bar
    chat_list/
    diff/
    fn_bar/
    input/
      area/
      bar/
      ctx_tip/
    messages/
      model/
      tool_card/
      turn/
      user_row/
    model_picker/
    nav_panel/
    pool/
    runtime/
      events/
    subagent_panel/
  settings/ — 设置面板十页（通用/模型/自定义模型/代理/技能/Pi 扩展/MCP/快捷键/其他/关于）；公共件全部转发 ui/kit
    agents/
    custom_models/
    general/
    misc/
    models/
    pi_extensions/
  shell/ — 应用壳（types/chat/render）
    chat/
    render/
  startup/ — 启动唯一入口（globals/pumps/restore）（010）
  tasks/ — 任务域（task 与 session 平级）：046 自动任务（store/view/form/popup/run/sched）+ 095-0-B 跨源聚合视图（registry.rs）+ 095-1 会话后台任务视图（agent/：ledger/orphan/panel/index——index 是 PF 侧唯一台账投影）
    agent/
  terminal/ — 内置终端（alacritty+ConPTY）
    element/
  titlebar/ — topbar
  top_panels/ — 系统提示词面板
  ui/ — 通用件（tokens = UI组件规范唯一代码落点）
    kit/ — 页面级组件库（新页面从这里取控件，禁手搓）
    text_input/
  agent_session.rs — RPC 进程所有权、事件泵、状态机
  assets.rs — 图标编入
  content.rs — 内容区状态机 chat/term/md
  i18n_audit.rs — i18n 审计（按行解析分表，折行即 panic）
  i18n.rs — 三语分表 i18n/table/（zh-CN 为源）
  main.rs — bin 入口（pi-flash 可执行）
  startup.rs — 启动唯一入口（globals/pumps/restore）（010）
  status_bar.rs — 状态栏
  titlebar.rs — topbar
  top_panels.rs — 系统提示词面板

## crates/pf-context/src/ — 001 会话上下文基座
  domain/ — 001 domain：发生过的事（上下文领域模型）
  settings/ — 001 settings：人许的愿（上下文设置分区）
    sections/
  state/ — 001 state：此刻的样子（上下文状态）
  lib.rs — 001 PFContext crate 入口（settings/state/domain 三子集）
  log.rs — 日志
  tests_support.rs — 测试支撑

## crates/pf-plugin-host/src/ — 090-4 wasm 插件宿主
  bin/ — 附属可执行
  js/ — 宿主侧 JS API（插件可调用的宿主函数面）
  compile_single_flight_tests.rs — 编译期单飞测试
  ctx_data_dir_tests.rs — ctx 数据目录测试
  hook_tests.rs — 钩子契约测试（L1）
  instance.rs — wasmtime 插件实例加载/生命周期
  lib.rs — 090-4 crate 入口（wasmtime 加载自绘面板型插件）
  meta.rs — 插件元数据
  tests.rs — wasm 逻辑测试（L2）
