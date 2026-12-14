# Pi-Flash（PF）

以 PI-WEB 为功能原型、ZED 为性能原型，用 Rust+GPUI 编写极速 Pi Windows 桌面端。

# Quick Start

```bash
cd vendor/pi && npm ci && cd ../..              # 首次；node_modules 不入库
cargo run -p app                                # 运行（bin: pi-flash）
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
- 构建产物只留在 `target/`，禁替换本机安装的 `D:\softwares\...\payload\pi-flash.exe`
- CHANGELOG 发版驱动，勿碰！
- 禁止排版！pre-commit 自动对暂存的 crates/**.rs 跑 rustfmt；**提交后必须全量 `git status --porcelain` 验净**（查工作区 ` M` 行，不能只看暂存区——rustfmt 差异遗留过三次），机制见 `docs/agents/engineering.md`「格式化」
- 勿修改“Settings”模块
- **models.json / auth.json 是 pi 的文件，但 042-1 起 PF 会写**：整份草稿保存、**不可读拒写**、proper-lockfile 同款锁（`fs_lock.rs`）；用户手写的明文/oauth 条目一律只读不改；apikey 只进系统钥匙库——规则详见 `docs/模块设计/042-1-模型管理理清对齐.md`

# 路径
- vendored pi：`vendor/pi`（package.json+lock 入库；node_modules 走 `npm ci` 不入库）
- 架构设计：`docs/ARCHITECTURE.md`；模块设计：`docs/模块设计/`（编号即模块）；领域笔记：`docs/agents/`
- 调研笔记：本地 `docs/调研/`（ignore 不入库，正文勿引用）
- 软件分发：`docs/模块设计/080-软件分发.md`；发版唯一路径：`docs/RELEASE.md`
- bug 追踪：`docs/buglist.md`；进度：`docs/progress.md`；测试用例：`test/`；临时文件入 `tmp/`

# 架构
- workspace：`crates/pi-link`（钉版 pi RPC 协议层，测试在此）+ `crates/app`（GPUI 界面）+ `crates/pf-context`（001 会话上下文基座）+ `crates/pf-plugin-host`（090-4 wasm 插件宿主）；分层与状态所有权详见 `docs/ARCHITECTURE.md`
- gpui 0.2.2 / gpui-component **vendored**（`[patch.crates-io]` → `vendor/`，workspace exclude）——渲染陷阱见 `docs/agents/gpui.md`

# File Map
`crates/*/src` 结构全图由脚本生成：docs/agents/filemap.md（`node scripts/filemap.mjs` 再生成；说明表 `scripts/filemap-notes.json`——改结构后给新目录补一行说明，孤儿键 `--check` 会拦；手工版已迁入该表）。

# 领域笔记（docs/agents/）

**改哪片代码，先读相关笔记；新陷阱写进所属笔记，不堆回本文件。**

- [pi-rpc.md](docs/agents/pi-rpc.md)：pi RPC wire 陷阱 + vendor 升级复核点。覆盖 `crates/pi-link/**` 与 app 侧消费方（agent_session、session/runtime、messages、ext_ui）。
- [gpui.md](docs/agents/gpui.md)：gpui 0.2.2（vendored）/ gpui-component 渲染与交互陷阱。覆盖 `crates/app/src/**`。
- [engineering.md](docs/agents/engineering.md)：Rust/工具链工程杂项（补丁方式、CRLF、Windows 路径、测试栈、真实按键链、dev-flags）。
- [market.md](docs/agents/market.md)：040-1 Pi 扩展市场（页状态机、磁盘快照、布局踩点）。覆盖 `crates/app/src/market/**` + `crates/pi-link/src/market/**`。

任务跟踪用 bd（beads），勿用 TodoWrite/markdown TODO 清单；协议跑 `bd prime`。
