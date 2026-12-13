![pi-flash 封面](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/pf-cover.png)

Pi Flash ： Pi在Windows上的极速 Shell。
界面简洁大方操作流畅，轻量化的文件管理和编辑，自定义子代理，异步任务、定时任务执行，以及完善的插件管理

需要 Node.js ≥ 22.19
> 平台范围：**仅 Windows x64**

## 演示

![pi-flash 演示动画](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/pf-intro.gif)


## 功能特性

**Agent 会话**
- **会话管理**：会话按项目分组管理，可恢复、重命名、置顶、删除，逾期自动清理；上下文用量与费用、自动/手动压缩上下文；支持跨项目的全量会话搜索；后台会话等你回答时橙点 + toast 提醒。
- **消息级分支**：在任意一条回复上点「新分支」，即从该处复制出一份独立的会话文件继续对话，原会话保持不动。
- **计划模式**：`/plan` 进入规划态，模型先出计划提案卡，一键批准 / 拒绝后再动工。
- **运行中排队 / 插话**：Agent 忙时继续发言默认进入队列、本轮结束自动发出，也可「插话」立即打断、带着上文重新下令。

**异步任务**
- **异步派发子代理**：子任务异步派发给子代理并发执行，子代理可随意定制，Agent可以更高效完成任务。
- **异步执行耗时任务**：耗时命令转入后台执行，结束自动通知Agent，Agent不再sleep等待阻塞会话。

**定时任务**
![定时任务](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/%E5%AE%9A%E6%97%B6%E4%BB%BB%E5%8A%A1.png)

定时执行脚本任务 / Agent 任务，五档周期 + 错过补跑，运行日志留痕；Agent任务会话可打开，用户随时介入指导。

**模型与扩展生态**

- **模型管理**：对接Pi内置数百个模型，轻松完成 provider 登录与 API key 管理（OS 凭据库加密保存）、自定义 Provider 与模型、模型白名单与通路测试；价格自动拉取 models.dev 官方价、可手动覆盖。

![设置](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/settings.png)
- **技能 / 扩展 /子代理/MCP**：技能管理、Pi原生扩展装载与管理、子代理定制、MCP 服务器配置，一应俱全。

-**Pi 插件**：内置Pi Dev社区，直接安装
![Pi Dev](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/pi.dev.png)

- **PF 插件**：Pi-Flash的内部插件市场——浏览、安装、更新、启停、卸载，插件可自带设置面板。
![Pi Dev](https://raw.githubusercontent.com/danielbill/pi-flash/v0.10.0/docs/images/pf-%E6%8F%92%E4%BB%B6.png)


**工程工具**
- **项目文件工具**：文件树多选 / 拖拽移动 / Pin 收藏夹、文件名 + 全文搜索替换、一键在内置终端运行脚本（exe/bat/ps1/js/py/sh）、Git 状态暂存与 diff 查看。
- **内置终端**：多标签页终端（alacritty + ConPTY），默认 PowerShell（命令历史跨会话持久，↑ 键召回），可切回 Cmd；与文件树、会话同窗协作。
- **文件编辑与预览**：对齐 Zed 的源码编辑——代码折叠、括号引号自动闭合、列表/注释续行、语法感知缩进；Markdown Preview，支持图片等常见格式预览。

**更优体验**
- **界面**：十套内置主题（暗色 / 浅色俱全），简中 / 繁中 / English 三语，功能面板左右换位；
- **工作区持久化**：支持APP关闭重启所有打开标签复原——文件 / 终端页签、输入草稿不丢。
- **会话自动清理**：支持逾期自动清理会话文件，再也不用手动删除了。



## 快速开始

Pi Flash 仅支持 **Windows x64**。

方式一：npm 安装（需要 Node.js ≥ 22.19，用 `node --version` 检查版本）：

```bash
npm install -g pi-flash@latest   # 首次安装与更新同命令
pi-flash
```

> npm 11.6+ 安装时若见 `install scripts` 警告属正常（npm 供应链防护，默认不跑安装脚本），首次运行 `pi-flash` 会自动补齐载荷后启动。

方式二：绿色包，无需 Node——从 [GitHub Releases](https://github.com/danielbill/pi-flash/releases) 下载 `pi-flash-<版本>-win32-x64.zip`，解压后双击 `pi-flash.exe` 即用。

## 首次启动
如果还未配置过模型 provider，请打开「设置 → 模型」面板，点击「添加 Provider」添加 API key或登录。


## 许可证
本项目以 **GPL-3.0-or-later** 许可证发布（见 [LICENSE](https://github.com/danielbill/pi-flash/blob/v0.10.0/LICENSE)），继承自Zed项目。
你可以自由使用、修改、分发本软件，但任何基于本软件的衍生作品**必须**以GPL-3.0-or-later 开源。
不接受未经 Copyright Holder 同意的闭源分发。

第三方组件的版权与许可证声明见[THIRD-PARTY-NOTICES.md](https://github.com/danielbill/pi-flash/blob/v0.10.0/THIRD-PARTY-NOTICES.md)。


## 商标与名称
「Pi-Flash」名称、logo 与官方更新源是本项目所有者的标识。
你可以依据GPL-3.0-or-later 自由使用、修改和再分发本软件，但再分发时：

- **不得以 "Pi-Flash" 名义进行**：fork 须更名为可区分的名称，并在显著位置标注「基于 Pi-Flash 的非官方 fork」；
- **不得保留或指向官方更新通道**（自动更新源/插件市场），避免劫持官方用户的更新流；
- **不得使用官方 logo** 或做让用户混淆官方与 fork 的视觉标识。

本声明不限制 GPL-3.0-or-later 授予的代码自由，仅约束名称与标识的使用。

---

## npm 包说明

本包是 **npm 薄壳**：安装时从 GitHub Releases 按平台下载载荷（exe / node / 钉版 pi），SHA-256 校验后落位；仓库与设计见 <https://github.com/danielbill/pi-flash>。载荷落在本包目录 `payload/` 内，`npm uninstall` 一并清除。

### 卸载 / 回滚 / 免安装运行

```bash
npm uninstall -g pi-flash
npm install -g pi-flash@<旧版本>   # 回滚
npx pi-flash@latest                # 不常驻安装直接跑
```

### npm 11.6+ / 12 用户注意

npm 默认不再执行第三方包的 install 脚本（供应链防护）。安装时若见 `install scripts not yet covered by allowScripts` 警告属**预期行为**——载荷会在首次运行 `pi-flash` 时自动补齐（带下载进度与 SHA-256 校验），完成后正常启动。

### 环境变量

| 变量 | 作用 |
|---|---|
| `PI_FLASH_MIRROR` | 覆盖下载源（默认 `https://github.com/danielbill/pi-flash/releases/download`）。镜像须保持同构布局：`<base>/v<版本>/<资产名>` |

### 常见问题

- **安装时提示下载失败 / 校验不过**：重跑 `npm rebuild pi-flash`；或到 [Releases](https://github.com/danielbill/pi-flash/releases) 手动核对后重试。
- **更新时提示"载荷目录被占用"**：先退出正在运行的 pi-flash，再执行安装命令。
- **postinstall 被 `--ignore-scripts` 或 npm 的 `allowScripts` 门控禁用**：不影响——`pi-flash` 首次启动会自愈补齐载荷（会先打印「载荷缺失或版本不符，正在补齐…」并下载，约一两分钟）。
- **macOS 上安装报错**：macOS 不在支持范围（暂不发布 darwin 资产），请在 Windows x64 上使用。
- **非 win32-x64 平台**（Linux / 32 位 Windows 等）：同理暂无发布资产。
