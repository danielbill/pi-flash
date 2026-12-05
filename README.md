![pi-flash 封面](docs/images/pf-cover.png)

Pi Flash ： Pi在Windows上的极速 Shell ！
界面简洁大方操作流畅，轻量化的文件管理编辑，自定义的子代理，异步任务、定时任务执行，以及完善的插件管理。

需要 Node.js ≥ 22.19
> 平台范围：**仅 Windows x64**


## 演示

![pi-flash 演示动画](docs/images/pf-intro.gif)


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
![定时任务](docs/images/定时任务.png)

定时执行脚本任务 / Agent 任务，五档周期 + 错过补跑，运行日志留痕；Agent任务会话可打开，用户随时介入指导。

**模型与扩展生态**

- **模型管理**：对接Pi内置数百个模型，轻松完成 provider 登录与 API key 管理（OS 凭据库加密保存）、自定义 Provider 与模型、模型白名单与通路测试；价格自动拉取 models.dev 官方价、可手动覆盖。

![设置](docs/images/settings.png)
- **技能 / 扩展 /子代理/MCP**：技能管理、Pi原生扩展装载与管理、子代理定制、MCP 服务器配置，一应俱全。

-**Pi 插件**：内置Pi Dev社区，直接安装
![Pi Dev](docs/images/pi.dev.png)

- **PF 插件**：Pi-Flash的内部插件市场——浏览、安装、更新、启停、卸载，插件可自带设置面板。
![Pi Dev](docs/images/pf-插件.png)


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
本项目以 **GPL-3.0-or-later** 许可证发布（见 [LICENSE](LICENSE)），继承自Zed项目。
你可以自由使用、修改、分发本软件，但任何基于本软件的衍生作品**必须**以GPL-3.0-or-later 开源。
不接受未经 Copyright Holder 同意的闭源分发。

第三方组件的版权与许可证声明见[THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md)。


## 商标与名称
「Pi-Flash」名称、logo 与官方更新源是本项目所有者的标识。
你可以依据GPL-3.0-or-later 自由使用、修改和再分发本软件，但再分发时：

- **不得以 "Pi-Flash" 名义进行**：fork 须更名为可区分的名称，并在显著位置标注「基于 Pi-Flash 的非官方 fork」；
- **不得保留或指向官方更新通道**（自动更新源/插件市场），避免劫持官方用户的更新流；
- **不得使用官方 logo** 或做让用户混淆官方与 fork 的视觉标识。

本声明不限制 GPL-3.0-or-later 授予的代码自由，仅约束名称与标识的使用。
