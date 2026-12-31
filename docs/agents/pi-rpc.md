# pi RPC wire 陷阱

改动会碰到的文件（先读完本文再动）：
- `crates/pi-link/**`：协议层本体——`protocol/` 目录（itlq.6 起，mod 全量 re-export：command/blocks/events/session/wire + tests/）、`client.rs` 侧车进程、`json.rs` 解析、`transcript.rs` 重放、`catalog.rs` 启动目录、`vendor.rs` 定位
- `crates/app/src/agent_session.rs`、`crates/app/src/session/runtime/`、`crates/app/src/session/messages/`、`crates/app/src/dialogs/ext_ui.rs`：app 侧主要消费方

随踩随补。vendor 升级（bump `vendor/pi/package.json` + VERSION）必跑 pi-link 符合性测试，并复核下方标了版本号的条目。

## wire 字段与形态

- 内容块类型 camelCase `toolCall`；流式 args 起始走 `partialJson`。
- 工具结果 `role:"toolResult"` 独立回灌，按 toolCallId 挂回工具卡。
- `set_model` 字段是 `modelId`，且**异步**：立刻 `get_state` 拿旧值，响应 data 里才有切换后的完整模型对象。
- client 不得硬编码 `--no-session`（会压掉 `--session`）。
- `get_messages` 快照携带 bashExecution——与乐观卡并轨会出双卡。
- **`agent_end{willRetry:true}` 不是轮末**（pi-flash-7ep）：可重试错误（429/5xx/网络断，默认 maxRetries=3、退避 2s/4s/8s 上限 60s）后 pi 在**同一轮内**退避并重发 `agent_start`。轮的真正终点是 `agent_end{willRetry:false}` + `agent_settled`；pi 语义 `isStreaming=_isAgentRunActive` 持续到 settled（`isIdle` 明列 retry 不算 idle）。伴随事件 `auto_retry_start{attempt,maxAttempts,delayMs,errorMessage}` / `auto_retry_end{success,attempt,finalError?}`（success=true 不带 finalError）。注意 `FreeUsageLimitError` 类账号限额在 pi 的 NON-RETRYABLE 名单里，不会重试（`@earendil-works/pi-ai` utils/retry.js）。1.3.0 起可重试名单扩大：gateway `Unable to forward upstream stream`、`The service is temporarily unavailable` 也会走重试。
- **重试剔除经 `context_edit(replacement:null)`，只剔模型上下文；屏幕上不摘**（2026-12-20 立案 / 2026-12-31 改口径）：pi `_prepareRetry` 在退避前把这次失败尝试 `appendContextEdit(targetId, null)` 从**模型投影**永久剔除（原文留 raw 历史）；耗尽后的最后一条不剔除。因此：①**活体 `auto_retry_start` 到达时 runtime 不得 pop 尾部失败尝试**——pi 自己的 TUI 在 `message_end` 把失败回复留在聊天区、`auto_retry_start` 只挂倒计时条（interactive-mode.js），重开会话走的 `renderSessionEntries(buildContextEntries())` 也不做投影，中间失败尝试照样显示。此前 PF「对齐投影」在屏幕上也 pop，是多余的：摘掉长过一屏的失败回复会让列表骤缩到不足一屏，而运行态拦住「跟尾→钉顶」回翻，贴底胶水把整块内容拽到屏底、等待行被推出屏幕（2026-12-31 用户报障，定夺：屏幕不摘、不重钉顶）；②磁盘回放读路径（read_tail/read_leaf）目前仍应用该投影（edit 实务上紧跟目标条目，窗口内两遍扫；叶链拓扑注册不可跳过 edit）——与 pi TUI 重开会话的口径不一致（PF 重开后中间失败尝试不显示），暂留、未定夺；③`get_messages` 快照天然已投影，勿再过滤。瞬时类（retry.js 可重试名单）错误框降档黄字，不可重试保持红档。
- **排队发送恒走 `prompt` + `streamingBehavior`，禁用裸 `follow_up`/`steer`**（2026-10-17 真机 bug：排队内容几分钟后「重复发送」）。根因：RPC `follow_up` → `session.followUp()` → `_queueUserInput` **不校验 isStreaming**，且入队前还要 `await _runInputHandlers`（扩展 handler 有 latency）——客户端猜「在跑」而 pi 恰好收尾时，消息入到**空闲 agent 的 followUpQueue**，无人消费；下一轮 `prompt` 跑完时 agent-loop 在「would stop」处 drain 队列，陈旧消息被当新轮冲出来（实证：滞留消息的落盘时间 = 下一轮 assistant 终条同一秒）。`prompt(text, {streamingBehavior:"followUp"|"steer"})` 由 pi 以自身 isStreaming **原子**判定：在跑→入队，空闲→立即开跑（失败方向安全）。pi-web parity：rpc-manager.ts 恒带 `streamingBehavior`，从不发裸 `follow_up`。
- **prompt 成功 response 带 `disposition`，`handled` = 不开 run**（2026-11-03，#7 真机 bug：装 /usage 类扩展发命令，等待行永久转圈「正在等待模型...」）。pi `agent-session.js prompt()` 对以 `/` 开头的输入先走 `_tryExecuteExtensionCommand`，命中即 return（在 `_startRun` 之前）；输入 handler 返回 handled 同理——这类 prompt **没有 agent_start/同文回显/agent_settled**，wire 上只有命令自己的 UI 事件（extension_ui_request 火后即忘 / extension_error）+ `response:prompt(success=true,{disposition:"handled"})`（从 preflight 回调发，命令 handler **跑完后**才到）。`handled`/`queued`/`started` 三值由 preflightResult 给出（agent-session.js:1662/1672/1693/1711）；queued/started 沿用轮事件族自理，`handled` 必须自己收场：`phase_waiting` 无事件可清会永久转圈、乐观气泡永远等不到回显（纯 UI 命令不落盘）。app 臂见 `events.rs` handled 分支 + `retire_stale_echo`；**排队的斜杠命令走 flush 回执分支（`flush_in_flight.id` 匹配）——该分支必须自己消费 handled 语义，否则扩展命令的回执被当成普通 flush 回执吞掉，等待行永久「执行扩展命令中」（2026-11-03 真机：agent 跑着时发 /usage、关弹窗不收场）**；wire 复现脚本在 `test/issue7-ext-command/`。命令在途时等待行文案用 `status.running_command`「执行扩展命令中...」（`phase_command` 相位，pi-web running_command parity）——handler 在跑（阻塞菜单/查询都算）与模型无关，不能谎报「正在等待模型」。

- **扩展阻塞 UI 请求按 id 排队，禁单槽位覆盖**（2026-11-03，#7 相位永久挂起的第二根因）。pi 侧对每个阻塞请求都持有到应答为止（rpc-mode `pendingExtensionRequests`），并行工具可各自门出一个请求——单槽位会让后来的请求遮住先来的，先来的 handler 永远阻塞，它的 prompt 回执永远不来（pi-web extension-ui-queue.ts 顶部注释原话）。PF 对齐：`AuxUi.ext_dialog`（队头在屏）+ `ext_dialog_waiting`（尾随队列），应答只对队头、答完晋升下一个，队列尾随数入屏（「还有 N 个阻塞请求在排队」）；同 id 重发原位替换（SSE 重放语义）。测试操作：`automation` `dialog.ext_respond {value?}`（不带 value=取消）+ `dialogs` 快照面 `ext_dialog/ext_dialog_waiting`。
- **命令相位收场：只认 handled 回执，界面按磁盘真相**（2026-11-03，#7 收尾）：`handled` 是 pi 在 `await command.handler()` **之后**才发的（实测 `/usage` 点 Close → 回执 2ms），语义等价 pi-web 的 `prompt_done`（wrapper 在 `inner.prompt()` resolve 后 emit）。因此**不要**再造「静默 N 秒当收场」的看门狗：pi-web 的兜底是轮询 `isPromptRunning` 真实在途标志（`rpc-manager get_state` 的 `pendingPromptCount`，pi RPC 的 `get_state` 没有这个字段），静默计时与该状态无关——只会让弹窗关闭后多挂几秒、或误杀后台 handler。收场后的消息处置对齐 pi-web `prompt_done → loadSession(sid)`：会话**已落盘** → 盘上没有这条命令消息（纯 UI 命令不落盘），摘乐观气泡；**未落盘** → pi-web 的 `loadSession` 走 404 分支**不动消息列表**、transient 会话行保留，PF 同样保留气泡与伪标签（真机回归：/usage 一关，屏幕和侧栏都像没执行过）。Stop 时先取消在途扩展 UI（`Chat::ext_cancel_all` 逐个回 `cancelled`，pi-web `extensionUiAbortController.abort()` parity），否则 handler 永久阻塞在 `ctx.ui.select` 上、handled 永远不来。注意 handler 自己 `sendMessage` 开跑时 AgentStart 先于本 response 到达（同管道序），此时不动等待行让给真轮。
- **abort 必须配对 `clear_queue`**（2026-10-20 第二轮真机 bug：停止后排队消息又自己执行）。pi 的 `Abort` 只掐当前 run **不清 followUp/steering 队列**（`_handlePostAgentRun` 因 `_agentRunAbortRequested` return false 绝不消费队列）——运行中入队的消息按停止后滞留队列，下一条消息跑完时被 would-stop drain 冲出来当新轮执行。`clear_queue`（`session.clearQueue()`，设计语义即 "restoring to editor when user aborts"）清双队列并回传被撤原文 `{steering:[text..], followUp:[text..]}`；PF 的 abort_stream / 微信远程 `/停止` 都配对发送，response 臂删乐观气泡 + 摘 pending_echoes + 文本回填输入框。prompt 被拒仍**不清 pending_echoes**（pi 侧队列原封不动，滞留回显靠它去重）。
- **`queue_update` 已消费（2026-10-20）**：`{steering:[text..], followUp:[text..]}` 全量快照，入队/投递/清空都发；typed `Event::QueueUpdate`，runtime 持镜像（spawn 时清）供「已排队 N 条」状态行。
- **`thinking_level_changed` 已消费（2026-10-20，真机 bug「思考强度怎么换都是 high」）**：`{level}` 携带的是 pi **截断后的真值**——`setThinkingLevel` 按 `getSupportedThinkingLevels(model)` 收敛（deepseek-flash 只有 `off/low/high/max`，请求 `minimal` 实际落 `low`、`medium` 落 `high`；无 `reasoning` 的模型一律 `off`），且**只有真变了才广播**（请求档恰好落在当前档时一声不响）。`set_thinking_level` 的 response **不带** level，`get_state` 又只在轮末/换模型时才问一次——所以标签与菜单打勾必须同时吃这份事件：runtime 收到即回填 `state.thinking_level` 并把 `thinking_override` 归一到真值（override 还是 respawn 的 `--thinking` 入参，留着没被支持的档会原样写回去），`set_thinking_level` 回执再补一次 `get_state` 兜「无变化」那一支。另一个坑：「使用 pi 默认设置」在 pi 端**没有对应档位**，只清本地 override = 点了没反应，必须把设置里解出的默认档（`defaultThinkingLevel` → per-model → `PI_DEFAULT_THINKING_LEVEL`）显式下发。
- 剩余不消费的杂项仍在 WireEvent 忽略臂（tool_execution_* / entry_appended / session_info_changed）。

## 方法存在性（1.0.0 / 1.1.0 / 1.2.0 / 1.3.0 实测，vendor 升级时复核）

- 无 `navigate_tree` / `systemPrompt` / `get_tools`（`get_tools` 是 pi-web 进程内 SDK 专属）。
- `get_commands` 只回扩展 + skill 命令，**无内置**——升级时复核 `catalog.rs`。
- RPC 模式不支持 custom 扩展 UI；`extension_ui_response` 的 id 必须是请求 id（pi 在 raw-line 层按 id 关联）。
- 1.2.0 起 `getAllTools` 输出多可选键 `namespace` / `reachesTools`（codemode/tool_search 声明用）；pi-link 无 `deny_unknown_fields`，直接容忍。
- **模型就地切换扩展依赖面（1.11.0，2026-12-25；升级后跑 `node scripts/smoke-model-switch.mjs`）**：`ExtensionAPI.setModel`（根对象，非 `ctx`）、`ExtensionContext.modelRegistry.refresh({allowNetwork})`、扩展命令在 `agent-session.prompt()` 的 isStreaming 检查之前执行且回执 `disposition:"handled"`、`setStatus` 广播先于 prompt 回执到达、rpc-mode `"Model not found: "` 前缀串（PF 拒绝臂识别）。任一变了就地切换失效，退回重绑（杀后台任务的那条老路）。

## 1.3.0 升级复核（2026-10-16，实测 + dist diff）

- **wire 三件套逐字节一致**：`dist/modes/rpc/{rpc-mode,rpc-types,jsonl,rpc-client}.js` 与 1.2.0 完全相同；`agent-session.js` 字符串集（事件名/工具名/键）零增删。protocol.rs 无需动。
- 内置工具名仍 8 个（bash/read/write/edit/find/grep/ls/powershell）；`get_commands` 仍只回扩展+skill。
- 行为变化（不破 wire，但 app 可见）：模型切换丢弃他模型的 thinking 块（旧模型思考不再以纯文本漏给新模型）；resume 保留会话激活的工具（`--tools +name/-name` 在其上叠加）；工具参数含非法 `\u` 转义不再丢字段；尾参 malformed JSON 不再静默半跑而是校验失败回给模型（用户会看到以前「能跑」的工具报错）。
- pi 侧新 settings 键 `sessionShareDestination`（auto/gist/radius，/share 用）——PF 设置页不消费，无需动。
- `kimi-coding` provider 改走 Chat Completions，`models.json` 里它的 baseUrl 覆盖**必须带 `/v1`**（PF 只读透传该文件，用户自己改）。

## 1.4.0 升级复核（2026-10-24，npm tarball dist diff）

- **wire 层零变化**：RPC 三件套 + `jsonl.js` 与 1.3.0 **逐字节一致**；`agent-session.js` 字符串集零增删；`AgentSessionEvent` 联合类型无新事件（pi-rpc 上述口径全部沿用）；内置工具名仍 8 个；`formatDimensionNote` 未变（image-resize.js 逐字节一致，PF 剥除照旧）。protocol.rs / catalog.rs 未动。
- 行为变化（不破 wire，app 可见）：压缩/分支摘要改用模型输出上限，"generation hit the token cap" 失败消除；输出上限截断后恢复的会话不再因孤儿 toolResult 被 provider 拒；resume/分支导航的扩展工具不再失活（`#11062`）；grep 工具改跑 `rg --no-config`（不再吃 `RIPGREP_CONFIG_PATH`）。
- Windows 相关修复利好本仓用户：shell 检测接受 MS Store 别名 + 非 `C:\Windows` 安装下找 PowerShell/WSL（`#9504`/`#9501`）；`mcp.json` 带 UTF-8 BOM 可解析（`#11191`）。
- pi 侧新键（PF 只读透传，无需动）：classifier `images` 输入、provider `compat.imageInput`/`sendImageOptInHeader`、`MiniMax-M3.1-Flash`、`PI_CODEMODE_MAX_WORKERS`；Copilot 默认模型 `gpt-5.4`→`gpt-6.1-sol`。

## 1.5.0 升级复核（2026-11-02，npm tarball dist diff）

- **wire 层零变化**：RPC 三件套 + `jsonl.js` 与 1.4.0 **逐字节一致**（`get_commands` 行为因此不变，catalog.rs 未动）；`agent-session.js` 事件字符串集零增删；`AgentSessionEvent` 联合类型无新事件；内置工具名仍 8 个；`formatDimensionNote` 未变（image-resize.js 逐字节一致，PF 剥除照旧）；`core/auth-storage.js` 仍导出 `ReadOnlyAuthStorage`（registry dump 只读闸照旧）。protocol.rs 未动。pi-link 253 测试全绿。
- `agent-session.js` 两处实现变化（不破 wire）：压缩/分支摘要经 `markRuntimeStreamFunction` 标记的 streamFn 不再预解析凭据（#11520，OAuth 令牌不再被误当 API key 传）；工具开关重排保序（#11495，active tools 是集合，在留工具保序、新增追加）。
- **工具参数验证改 `@earendil-works/pi-schema`**（上游破坏性变更）：TypeBox 特有特性（`Type.Refine()`/`Type.BigInt()`/codecs 等）不再适用于工具参数；验证失败消息改 pi-schema 风格（`- path: missing`）。PF 把 toolResult is_error 当不透明文本透传，不受影响；自研扩展若靠错误文案匹配需注意。
- 模型目录更新至 models.dev v2，默认 OpenAI 模型 `gpt-5.5`→`gpt-6.1-sol`，纯图像模型不再作为聊天模型；GPT-6.1 Terra 新增（Codex 通道 500K 上下文）。registry.rs 测试夹具里的 "1.4.0" 是哑字符串，无需跟版本。
- Windows/WSL 修复利好本仓用户：大小写路径差异导致技能重复加载、信任重复询问（#10488）；WSL 深目录图片粘贴/浏览器打开静默失败（#11592）。tool_search 排序支持中日泰等非 ASCII 查询（#11331）。

## 1.5.2 升级复核（2026-11-15，npm tarball dist diff，跨 1.5.1/1.5.2）

- **wire 层零变化**：`rpc-types.js`/`jsonl.js`/`rpc-client.js` 与 1.5.0 逐字节一致；`rpc-mode.js` 仅 1.5.1 关闭语义修复（#11599，见下）；`agent-session.js` 事件字符串集仅 +`"thinking_level_change"`——那是 **transcript 分支条目类型**（`_recordThinkingLevel` #11451：切分支/选模型时把 clamp 后的思考档记入 transcript，resume 恢复记录值），不是 wire 事件；`thinking_level_changed` 事件原样，PF typed 臂照旧。`AgentSessionEvent` 联合类型无新事件。protocol.rs 未动。
- 内置工具名仍 8 个；`get_commands` 实现在 rpc-mode 中未被触碰，catalog.rs 不用动；`dist/index.js` 逐字节一致（`readStoredCredential` 导出不变）；`core/auth-storage.js` 仍导出 `ReadOnlyAuthStorage` 且构造默认 authPath 同源（改的只是 lockfile realpath，#11655 symlink 共锁）；`model-runtime.js` 只新增 `settleCredentialWrites()`，`create` 签名不变（registry dump 兼容）；`formatDimensionNote` 未变（image-resize.js 只有 worker terminate 时序修复 #10695，PF 剥除照旧）；session-manager.js 零差异。
- **rpc-mode.js 关闭语义（1.5.1 #11599，PF 停进程路径相关）**：空闲时扩展 `ctx.shutdown()` 立即退出（此前挂着等下一命令）；扩展命令请求的 shutdown 等 prompt 响应写出后才退；shutdown 清理期间 stdin EOF 或单个信号不再打断（第二个信号才强杀）。PF 关 stdin 停 pi 的常规路径不变；graceful 清理（MCP token 刷新等）更稳。配套 #11692：退出时等在途 OAuth 令牌轮换保存完——「RPC client 启动后即停 pi 丢 refresh token」修复，PF 频繁 spawn/stop 直接受益。
- **`cacheWarming` 默认 `"streaming"→"idle"`（1.5.1）与 PF 无关**：CacheWarmer 只在 sdk.js 进程内 SDK 路径注入（`createAgentSession`），RPC 侧车路径（main.js → createAgentSessionRuntime → agent-session-services）不注入——PF 会话闲置不会后台保温发请求。
- 1.5.1 两处破坏性（PF 均无感）：grep context 行改由 rg 提供、不再自读匹配文件（PF 不覆写 GrepOperations）；OpenAI 兼容不再发 `"tools": []`，新 compat 键 `requiresToolsWithToolHistory` 供需要的老网关（models.json 只读透传）。
- 行为变化（不破 wire，app 可见）：steer/followUp 排队消息的图片现在会缩放归一（`_normalizeQueuedMessageImages` #11738，与空闲 prompt 一致）；bash 超时错误附带 shell 退出码；find/grep/ls `limit<1` 收敛为 1；find Windows 路径模式跨 fd 版本一致（`src\**\*.ts` 可用，利好本仓 Windows 用户）；read 工具流式读大文件（内存利好）；Anthropic 官方端点默认 message threads（只发增量消息，上游请求形态变化，PF 透明）。
- pi 侧新键（PF 只读透传，无需动）：`compat.promptCacheKeyMode`/`requiresNonNullAssistantContent`/`supportsMessageThreads`、`qwen-token-plan-individual-cn` provider、Copilot classifier、模型目录默认值更新（anthropic 默认 `claude-opus-5-5` 等）。pi-link 298 测试全绿；`PI_VENDOR_VERSION`（lib.rs）已同步 1.5.2。

## 1.6.0 升级复核（2026-11-22，npm tarball dist diff）

- **wire 层零变化**：`rpc-types.js`/`jsonl.js`/`rpc-client.js` 与 1.5.2 **逐字节一致**；`rpc-mode.js` 仅三处——启动诊断改写 stderr（新 `diagnostics-stderr.js`）、事件订阅前移到 bind 之前、`rebindSession` 调用点内移，方法/事件面零增删；`agent-session.js` 事件字符串集零增删；`AgentSessionEvent` 联合类型无新事件；内置工具名仍 8 个；`get_commands` 实现未触碰（catalog.rs 不动）；`image-resize.js`/`core/auth-storage.js`/`index.js`/`model-runtime.js` 全 SAME（坐标标注剥除、ReadOnlyAuthStorage 只读闸、registry dump 照旧）；`session-manager.js` 只有 #11956 abort 修复（PF catalog.rs 直读不受影响）；pi-ai `utils/transcript.js` SAME（transcript.rs 照旧）；`"Model not found: "` 文案原样（rpc-mode.js:392，set_model 兜底安全）。protocol.rs 未动。pi-link 300 测试全绿；`PI_VENDOR_VERSION`（lib.rs）已同步 1.6.0。
- **RPC 行为变化（#10470）**：`new_session`/`switch_session`/`fork` 的扩展 `session_start`/`resources_discover` **不再跑两次**；且 session_start 期间产生的事件（`entry_appended` 等）现在转发给 RPC 客户端（订阅前移）——PF 忽略臂已覆盖；full_activate 免双跑，纯利好。
- **启动诊断进 stderr**（`takeUnreportedDiagnostics`）：`Could not restore model <p>/<m>. Using <fallback>`、`enabledModels` 警告等 RPC 模式现在也写 stderr——PF 只在进程死亡时展示 stderr tail，诊断增益，无需处理。
- **`get_last_assistant_text` skip 语义扩展（#12119）**：aborted/failed/纯工具调用轮不再算「最后回答」，回退上一正常回答——PF 消费方 `session/runtime/actions.rs`，行为利好，无需改代码。
- **可重试名单扩大（pi-ai retry.js）**：`Connection closed.`（#12064）+ 裸 socket 错误码 `ECONNRESET`/`EPIPE`/`ETIMEDOUT` 等（#12128）也走自动重试——auto_retry 泛化消费照旧，NON-RETRYABLE 限额名单未变。
- **find 工具路径模式改相对搜索目录（#12066，用户可见）**：`src/*.ts` 不再匹配 `pkg/src/a.ts`，跨上层目录匹配 bug 同修；无 `/` 的模式仍按文件名任意深度匹配。Esc 批量工具调用未启动者补 `Operation aborted` 结果（#9986，悬空工具卡更少）。
- **模型目录（只读透传）**：GPT-6.2 Astra/Sol 上架 openai/azure/openai-codex 且 Sol 成默认；GPT-6.2 系拒 `off`/`minimal` 思考档（thinking clamp 泛化已覆盖）；Qwen Token Plan 网关切换 + `deepseek-v4.1-flash`/`qwen4-max-preview` 上架 + `deepseek-v3.2`/`deepseek-v4-flash` 移除；Anthropic message threads 扩大到所有 api.anthropic.com baseUrl；OpenAI 兼容商（非 OpenAI）收 `system` 角色消息（#10741）——请求形态变化，PF 透明。
- **唯一上游 breaking：扩展组件 `render()` 返回 `readonly string[]`（#9549）**——PF 自有扩展 full_activate.ts 无 UI 组件不碰；市场里写 UI 组件的第三方扩展需各自跟进（PF 宿主侧无感）。undici 安全升 8.12.4；兄弟包 pi-ai/pi-agent-core/pi-mcp/pi-tui/pi-codemode 锁步 1.6.0。

## 1.6.1 升级复核（2026-11-25，npm tarball dist diff）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js` 与 1.6.0 **逐字节一致**；`rpc-mode.js` 仅两处——SIGHUP 信号 Windows 也处理（#12164 系列的 Windows 控制台关闭修复，现在会走 `session_shutdown` + 等 `taskkill` 完成再退，PF 停进程路径更稳）、shutdown 尾部补 `killTrackedDetachedChildren()`；`jsonl.js` 是 #12224 行扫描性能修复（只扫新增文本，大行不再平方级重扫，PF JSONL 管线直接受益）；`agent-session.js` 事件字符串集零增删；`AgentSessionEvent` 联合类型无新事件；内置工具名仍 8 个；`get_commands` 未触碰（catalog.rs 不动）；`image-resize.js`/`index.js`/pi-ai `utils/transcript.js` 全 SAME（坐标标注剥除、readStoredCredential、transcript 重放照旧）；`"Model not found: "` 文案原样（rpc-mode.js:389，行号因 SIGHUP 改动 392→389，set_model 兜底安全）。protocol.rs 未动。pi-link 300 测试全绿；`PI_VENDOR_VERSION`（lib.rs）已同步 1.6.1。
- **上游唯一 breaking：`showCacheMissNotices` → `notices.{cacheMisses,cacheWarming,compactionCosts,reasoningDrops}` 四键**（`SettingsManager.getShowCacheMissNotices()`/`setShowCacheMissNotices()` 删除，改 `getNotices()`/`setNotice()`；旧值自动迁移）——PF 全仓 grep 零引用，设置面板不消费该键，无感。
- `auth-storage.js`：保存 `!command` key 时清 resolve 缓存（同 key 重存重跑命令，#12164 `/login` stored key did not resolve 修复）；`ReadOnlyAuthStorage` 仍导出（registry dump 只读闸照旧）。`model-runtime.js`：`getProviderAuthStatus` 对 stored 凭据改回 `configured: resolved?`（source 仍 "stored"）——PF 不调此 API，无感。
- `session-manager.js`：120k+ 条目后建上下文的递归栈溢出修复（#12154，改循环）+ 同款 #12224 行扫描修复——PF catalog.rs 直读不受影响。
- **可重试名单再扩大（pi-ai retry.js，纯新增）**：Cloudflare 525（TLS 握手失败）、"provider temporarily unavailable"、Anthropic 流中 `api_error` 事件、OpenRouter 空响应/`finish_reason:"error"`/"stopped before completing"、"rate increased too quickly"（#12206/#12227/#12240/#12407）；`request_too_large` 子串误判修复（#12343，`plugin_request_too_large` 不再触发压缩重试）。auto_retry 泛化消费照旧，NON-RETRYABLE 限额名单语义未变。
- **模型目录（只读透传）**：GLM-5.4 上架 `zai`/`zai-coding-cn`（1M 上下文、图片输入、zai thinking，价格未录）；Mistral 默认 `devstral-medium-latest`→`mistral-medium-latest`（Devstral 退役）；Gemini 3+ 带前缀 ID 正确识别（#12321）；下架模型移除（`gpt-5-chat-latest` 等）；`compat.supportsStrictMode` 用于 Gemini（Google 系）；Copilot 决策模型 `gpt-6-luna-decisions` + Radius 决策模型进 codemode `models.classify()`（结果新增 `responseId`）。
- Windows/WSL 修复利好本仓用户：bash 工具经 `git var GIT_SHELL_PATH`（Git 2.47+）定位 Git Bash，不再误走 WSL `System32\bash.exe`（#12408）；`pi update` 跨 WSL/Windows 误装拦截（#12172）；Wayland 复制 MIME（#12446）；Tabby 右键双粘贴（#12406）。
- 行为变化（不破 wire，app 可见）：bash 工具全量输出写临时文件失败不再崩、结构化 `full_output_error` 说明原因（#10585）；超长行输出（>50KB 尾随空行）显示行尾不显示 `(no output)`（#12350）；`after_provider_response` 扩展事件也覆盖 HTTP 4xx/5xx 与重试尝试（#12376）；`ctx.ui.select/confirm/input` 新增 `blockedKind`（OSC 7501，PF ext-ui 不消费）；首次安装默认跟随系统主题。

## MCP 装载与 enable 的作用域（2026-12-01 实测）

- pi 装载期（`loadMcpConfig`，bundle `chunk-4RDFYA35.js`）只读两处：
  `<agentDir>/mcp.json`（global）+ **`<cwd>/.pi/mcp.json`（project）**；
  `projectTrusted` 默认 `true`，非交互/RPC 方式起进程**没有 trust 门**，
  不需要任何授权动作。`enabled:false` 的条目在连接前就跳过。
- **pi 本体没有任何 `--mcp*` 开关**：`--exclude-tools mcp__<名>__*` 只能
  屏蔽已连上服务器的工具，**不能强开一个 disabled server**（adapter 自己的
  `--mcp-config` 例外，见下一节）。
- project 条目不带 `command`/`url`/`type` 时是**覆盖**：只改同名 global
  条目的 `enabled`/`exposure`/`toolExposure`，其它字段（env/headers/auth）
  全部继承。实测：项目 `.pi/mcp.json` 写
  `{"mcpServers":{"ghzw":{"enabled":true}}}` → `pi mcp list` 输出
  `ghzw: connected, 3 tools (codemode, global)` + `project override: …`。
- 扩展 `pi.registerMcpServer()` 救不了同名场景：**文件配置优先**，disabled
  的文件条目照样压掉运行时注册。
- **会话级开关的落点：`--mcp-config <文件>`**（pi-mcp-adapter 文档化开关，
  `docs/configuration.md`）。它只把「Pi 全局 mcp.json」这一读取源换成给定
  文件（`getPiGlobalConfigPath(overridePath)`）；真正的 `~/.pi/agent/mcp.json`
  仍作定义导入、项目 `.pi/mcp.json` 仍叠加，合并是**按字段后写者胜**。
  pi 本体对它无感：`parseArgs` 把未知长选项存进 `unknownFlags`（`--` 开头
  的未知项不报错，只有单横线未知项才 error 退出）。
  - 陷阱：快照里写 `enabled:true` **无效**。adapter 的开关位叫 `disabled`
    （`isServerDisabled = definition.disabled === true`），pi 文件的
    `enabled:false` 在导入时被译成 `disabled:true`。要开就写
    `{"<名>":{"disabled":false}}`。
  - 项目 `.pi/mcp.json` 里写 `enabled:true` 也能开（pi 自己的口径），但那是
    **项目永久改动**——任务/会话范围只想影响本次就别用。
  - PF 用法：会话显式集 `Some(list)`（任务配方，或普通会话内 MCP 菜单勾选
    ——2026-12-01 起**普通会话与任务会话同口径**，勾选不再改全局文件）
    → spawn 前 `pi_link::mcp::write_session_mcp_config`
    写 `<数据目录>/tmp/mcp/<会话 key>.json`（选中 `disabled:false`、其余
    `disabled:true`），argv 加 `--mcp-config <该文件>`：一会话一份、不落
    用户项目；`/reload` 会重读同一路径 ⇒ 「改文件 + reload」即 turn 级切换。
    PF 的会话区 MCP 菜单与胶囊 `[n]` 也读这张表（`read_session_switches`），
    所以菜单显示的是**本会话生效态**，不是全局 `enabled`。快照路径**终身稳定**：
    晋级严禁 rename——argv 持有原路径，rename 会让 adapter 迟读悬空、回落全局
    默认（真机 2026-12-02 scheduled run 三连测：07:25/07:26 双 disabled，
    07:28 读得早才碰上）；孤儿 draft-N.json 由清扫回收。菜单底部
    「↺ 跟随全局默认」（仅普通会话）置 `None` + 删快照 + 标重绑，撤销
    会话显式集；`~/.pi/agent/mcp.json` 从此只有设置页能写。清扫入口见
    052 会话管理（启动清扫：会话键 7 天 / draft 键 120h 双窗）。
  - 实测（2026-12-01，`loadMcpConfigWithSources` + 真 `~/.pi/agent/mcp.json`）：
    快照 `{"ghzw":{"disabled":false}}` → ghzw `disabled:false` 且 command
    从全局继承；`{"ghzw":{"enabled":true}}` → disabled 仍为 true（选不
    开的陷阱）。adapter 未启用时该旗标被 pi 当未知选项忽略，内置 MCP 仍只读
    全局 `enabled`。
  - **池化 wire 陷阱（2026-12-03 真机回归，共车默认开后会话勾选静默失效）**：
    solo 路径 `--mcp-config <文件>` 走 CLI parseArgs：名字去 `--` 存 Map，
    `applyExtensionFlagValues` 对 `extensionFlagValues` **逐对解构**
    `for (const [name, value] of …)` 后按 registerFlag 注册键（不带 `--`，
    即 `"mcp-config"`）命中。共车路径不走 CLI，spawn_params 手造
    `params.unknownFlags`——必须同形状：`[["mcp-config", 路径]]`（成对
    数组 + 名字无连字符）。曾发扁平 `["--mcp-config", 路径]`：for-of 解构
    字符串出 `"-"`/首字符当名字，双双 miss 注册表落 unknown（诊断
    `Unknown options: --, --C`），旗标静默丢弃 → adapter 回落全局
    mcp.json（全 disabled）→ 会话勾选的 server 连不上而菜单态照常显示。
    回归测试：spawn.rs `mcp_config_flag_maps_to_pair_shape_without_dashes`。
  - **项目 server 信任门陷阱（2026-12-04 真机回归，ghzw 被 `approval-required` 封禁）**：
    adapter ≥7.0 的 `applyProjectServerTrust`（`dist/project-server-trust.js`）在
    项目文件（`.mcp.json`/`.pi/mcp.json`）定义的 server 上加一道哈希门：按
    **合并后定义**（全局+快照+项目按字段叠加的最终形状）算 sha256，与
    `~/.pi/agent/mcp-project-approvals.json` 的批准记录比对。快照把开关位
    `disabled:false` 合进定义 ⇒ 哈希必与「裸定义」时代的历史批准失配；而
    RPC 会话 `ctx.mode !== "tui"` ⇒ `interactive=false`，审批框永远弹不出，
    可信项目下一律落 `"approval-required"` 分支封禁（`"untrusted"` = 项目
    本身不受信，另一回事）。旧批准记录不是没生效，是哈希对不上且无法交互
    补批。修复：快照落盘成功即同传 `--mcp-project-servers allow`
    （adapter 原生旗标，`registerFlag("mcp-project-servers")`，仅本进程；
    `allowUnapproved` 仍要求 `projectTrusted`，不受信项目照样封，信任边界
    不变）——用户在 PF 会话菜单勾选即知情同意。wire 陷阱同池化口径：
    spawn_params 需把该旗标也译成 unknownFlags 成对数组。旧批准文件 PF
    **勿手写**：哈希键是 adapter 私有合并形状，手补必失配。

## 1.7.0 升级复核（2026-11-30，npm tarball dist diff）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.6.1 **逐字节一致**；`agent-session.js` + `agent-session.d.ts` 逐字节一致（事件字符串集零增删，`AgentSessionEvent` 无新事件）；内置工具名仍 8 个；`get_commands` 未触碰（catalog.rs 不动）；`auth-storage.js`/`model-runtime.js`/`session-manager.js`/`image-resize.js`/`index.js` 全 SAME（ReadOnlyAuthStorage 只读闸、registry dump、坐标标注剥除、readStoredCredential 照旧）；pi-ai `utils/transcript.js`/`utils/retry.js` 全 SAME（transcript.rs 与 auto_retry 泛化消费照旧）；`"Model not found: "` 文案原样（rpc-mode.js:389，set_model 兜底安全）。protocol.rs 未动。pi-link 317 单测 + 3 集成测试全绿；`PI_VENDOR_VERSION`（lib.rs）已同步 1.7.0。
- **唯一 dist 差异：`core/agent-session-services.js`** 新增 `models.json` 解析错误作为 `diagnostics` warning（`createAgentSessionServices()` 把 `modelRuntime.getError()` 回报给所有模式，#12523）。此前无效 `models.json`（如 `"contextWindow": "32000"`）在 print/JSON/RPC 模式只表现成 `Model not found` / `No API key`，现在起进程即有 warning 进 stderr——PF 从 042-1 起会写 models.json，诊断利好，无需改代码。
- **唯一 breaking：移除安装遥测**——`/api/report-install`、`enableInstallTelemetry` 设置（`SettingsManager.getEnableInstallTelemetry()`/`setEnableInstallTelemetry()`）、`PI_TELEMETRY` 全删。PF 全仓无 API 引用（只 `extensions/pf-subagents/package-lock.json` 有一条 pi-telemetry 1.5.0 锁记录，非代码依赖），无感。1.6.1 依赖里其实也已无该包。
- **codemode 图片生成不是 1.7.0 新增**：1.6.1 的 `dist/extensions/codemode/execute.js` 已有 `models.generateImages` 派发（走 `openrouter-images`）；1.7.0 增量只有两处——`models.generateImages(model, context, options)` 新增第三参 `{ aspectRatio?, size? }`（`checkImagesOptions` 校验非空字符串），以及 Radius 图片模型（`pi-image` API）进内置目录 + provider 发现。旧版传第三参会被忽略（1.6.1 实现只读两参），不传照旧。PF 默认加载 `builtin:codemode`（`-ne` 档按 settings 逐条 `-e` 加回，`full_activate.ts` 不动 model-only 工具的默认非激活态），所以 agent 经 codemode 脚本调 `models.*` 这条路径两版都在，跟 wire 无关。
- pi-ai 新增 `Usage.imageOutput`/`cost.imageOutput`（图片输出 token 单独计价）、`compat.supportsReasoningReplay`、`ImagesOptions.aspectRatio/size`、`pi-image` API；PF 价格走自己 `model_price.rs`（只读 `cost.input/output`），不受影响。模型目录（只读透传）：Cloudflare Workers AI / AI Gateway 默认 `@cf/zai-org/glm-5.3`；ant-ling 默认 `Ling-3.1-flash`（`thinkingFormat:"ant-ling"` 保留为 `"deepseek"` 弃用别名）；`qwen4-max-preview` → `qwen4-max`；Radius 图片/分类器上架。
- Windows 利好：控制台 Ctrl+Break 现在走正常 shutdown、不再把 shell 卡在备用屏幕（#12133）；叠加 1.6.1 的 SIGHUP 修复，PF 停进程路径更稳。Copilot Claude 5.x / GPT-6 prompt 缓存在切思考档/工具变化时保留；`!!` 输出不再计入上下文估算（early compaction 减少）；Bedrock Kimi K3.1 / GLM 5.3 的 thinking 档位修复。兄弟包 pi-ai/pi-agent-core/pi-codemode/pi-mcp/pi-tui 锁步 1.7.0。

## 1.8.0 升级复核（2026-12-04，快照 + npm tarball dist diff）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.7.0 **逐字节一致**（multiplex 两镜像源锚点全安，`script_carries_envelope_entrypoints` 照绿）；`main.js`、`auth-storage.js`、`image-resize.js`、`model-runtime.js`、pi-ai `utils/transcript.js`、`agent-session-services.js`（对 1.7.0）全 SAME——ReadOnlyAuthStorage 只读闸、registry dump、坐标标注剥除、`"Model not found: "` 锡串（rpc-mode SAME 即原样）全部照旧。`agent-session.js`/`.d.ts` 事件字符串集**零增删**（`AgentSessionEvent` 无新事件）；内置工具名仍 8 个；`get_commands` 未触碰。pi-link 336 单测 + 3 集成全绿；`PI_VENDOR_VERSION` 已同步 1.8.0。
- agent-session 增量三处（皆非 wire）：#12186 同 tick 双 `prompt()` 第二问排队进首个 run（重构出 `_preparePrompt`/`_queuePrompt`/`_validateModelAndAuth`；仍无 `streamingBehavior` 时报 `Agent is already processing`，共车场景利好）；`/tree` 选中叶位用户消息改走新导出 `resolveTreeNavigationTarget`；扩展 ctx 新增 `appendUsage()`（发的是已有 typed `entry_appended`）。extensions loader/runner 仅挂新方法，纯增量。
- pi-ai 1.8.0：`utils/retry.js` **纯增量 3 条自动重试 pattern**（`^throttling error:` Bedrock 限流、`upstream.?sse.?stream.?failed`、`provider stopped with: malformed_response` Google 瞬断）——auto_retry 事件形状未变，PF 泛化消费照旧。pi-agent-core dist 零差异；pi-tui 锁步 1.8.0（interactive-only，PF 无关）；新增直依赖 `@earendil-works/pi-schema`（mcp.json schema）；cross-spawn 7.0.6→7.1.2、minimatch 11.0.3→11.0.9（均安全升级）。providers 目录 json 全换（模型目录只读透传，PF 价格走自己 model_price.rs）；model-resolver 仅 opencode 默认 `kimi-k2.7-code`→`kimi-k3.1-pro`。
- **三个 breaking 均无感**（逐条核实）：① Git Bash on Windows `getShellConfig()` 改 `commandTransport:"env"`（命令走 `PI_BASH_COMMAND` 环境变量，修 >8KB 命令被 Cygwin 运行时截断跑一半还返回 0）——PF 全仓**零** `getShellConfig` 使用点，pi bash 工具内部自适配，纯利好；② `SessionManager.open()` 不再从文件父目录派生新会话目录，`/new`/`/fork`/`/clone` 落 cwd 默认目录、目录改**首写懒创建**（`agent-session-runtime.js` 的 fork/clone 随之改传 `getCustomSessionDir()`）——PF fork 走 RPC `fork`（仅 entryId），无 sessionDir 依赖，sessions 发现全盘扫描不受影响；③ `openrouter-images` 改名 `openrouter-chat-images`（前者让位真 `POST /images`）——PF 全仓不产出该 `api` 值。
- MCP 2026-07-28：auto 语义仍**先 `initialize`**，仅 server 拒绝时才降级无状态协议（stdio 拒后重启一次 + `subscriptions/listen` 跟工具变化）；PF mcp.json 形状无感，新增 `$schema` 可选。cross-spawn 安全升级副作用：Windows 下 MCP `command` 内嵌参数（`"npx -y foo"`）现在整体当一个命令并报错——PF 043 写 command/args 分离，不产出该形状。multiplex.mjs 装载的 15 个 pi 内部件 1.8.0 全部在位、签名兼容。

## 1.9.0 升级复核（2026-12-10，node_modules 实装 + npm tarball dist diff，跨 1.8.0 直升）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.8.0 **逐字节一致**（multiplex 两镜像源锚点全安，`script_carries_envelope_entrypoints` 照绿）；`main.js`/`index.js`/`auth-storage.js`/`session-manager.js`/`agent-session-services.js`/`image-resize.js` 全 SAME（ReadOnlyAuthStorage 只读闸、registry dump、坐标标注剥除照旧）；`agent-session.js`/`.d.ts` 唯一增量 = `getAllTools` 结果多可选键 `outputSchema`（1.2.0 namespace/reachesTools 同款，pi-link 无 deny_unknown_fields 直接容忍），事件字符串集零增删；内置工具名仍 8 个；`get_commands` 未触碰；`"Model not found: "` 锡串原样。protocol.rs 未动。
- pi-ai 1.9.0：`utils/retry.js` 纯增 3 条 **NON_RETRYABLE** pattern（Google AI Ultra 月度限额 429 文案，限额语义未变，auto_retry 泛化消费照旧）；`utils/transcript.js` **SAME**（transcript.rs 照旧）；`bedrock-converse-stream.js` 加 custom-fetch 守卫（PF 不传 custom fetch）；其余全是新增 google-interactions API 文件（Google AI Ultra 专属，additive）。pi-agent-core dist 零差异。
- `model-runtime.js`：目录并上 Google AI Ultra provider（`googleAiUltraProvider` + 新 `core/client-identity.js`）；`ModelRuntime.create` 签名未变（registry dump / 预热对账照旧）。模型 `label`/`rank` 新可选字段（`/model` 排序用，扩展 provider 可设）——PF 菜单快照容忍未知字段，无感。
- **codemode 大改（非 wire）**：描述缩短约 1/3 且全会话同形；可调工具清单移进新 `codemode` 系统提示词 section（含 deferred 命名空间一行一条；MCP server 从 `mcp_servers` section 挪入该 section，带 summary）；脚本新增 `api()` 按名/按命名空间/按查询查找工具（`searchTools` 按命名空间自身描述污染排序的 bug 同修）；`codemode.inlineBudget` 默认 3000→0（settings-defaults 唯一变化）。system prompt 面板/重放按 sections 走且 transcript.js SAME，无需动；PF 默认加载 `builtin:codemode`，agent 走 codemode 脚本路径直接受益。
- MCP 两修利好：stdio server 自退出后 wrapper/helper 子进程不再残留（#12714 同源）；OAuth 回调对非 URL request target 回 400 不再抛。`ProviderModelConfig` 类型补齐（`samplingParamsByThinkingLevel`/classifier `compat`，`pi.registerProvider()` 早已生效）——PF 无扩展 provider 生产者，无感。
- 其余交互层（`/login google-ai-ultra`、keybindings.json 损坏启动警告、`pi update` autoload 修复）PF 不消费。

## 1.9.1 升级复核（2026-12-11，npm tarball dist diff，跨 1.9.0 直升）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.9.0 **逐字节一致**（multiplex 两镜像源锚点全安，`script_carries_envelope_entrypoints` 照绿）；`main.js`/`index.js`/`auth-storage.js`/`model-runtime.js`/`agent-session-services.js`/`session-manager.js`/`image-resize.js` 全 SAME；`agent-session.d.ts` 唯一增量 = 私有 `_promptModel`（事件字符串集零增删，`AgentSessionEvent` 无新事件）；`extensions/index.js` 运行时未变，`types.d.ts` 纯增导出类型 `SystemPromptModel`；内置工具名仍 8 个；`get_commands` 未触碰；`"Model not found: "` 锡串原样（rpc-mode SAME 即原样）。protocol.rs 未动。
- **系统提示词新内置 `model` 节（1.9.1 主变更）**：`agent-session.js` 把 `{id, name, provider}`（`agent.state.model`，恒 = 下一请求真正打到的模型）注入 `BuildSystemPromptOptions.model`，每次 run 前重算（setModel/cycleModel/扩展换模型后下轮即跟）；`system-prompt.js` 新 `renderModel` 渲染 `You are powered by the model <name> (...)`，括号内 name===id 时为 `provider: <p>`，否则 `id: <id>, provider: <p>`。。**节序**：skills 之后、cwd 之前（`...skills → model → cwd → <custom...>`）；sections patch 机制未变，模型切换时以普通 sections patch 进 transcript。PF 侧 `transcript.rs segments()` 原会落到 `_ => Plugins` 兜底臂（分类错），已加 `"model" | "cwd" => Other` 臂。复现器：Qwen4 35B A3B 不点名时约半数 agent 轮跳过推理——PF 走 OSS 模型直接受益。
- **pi-mcp stdio 双修（#12749，PF 停进程路径直接利好）**：① Windows 非 process-group 退出钩改 `spawnSync taskkill /F /T`（2s 超时，windowsHide）——`cmd /c`/`npx` 包裹启动的孤儿树不再残留（旧逻辑 `process.kill(-pid)` 对已退 leader 无效）；② 关闭等待超时（grace + closeTimeoutMs）时 `stdout/stderr destroy()`——启动器退出但进程攥着输出管的场景不再永久挂死（对应 changelog「pi 退出/reload/禁用 MCP 挂死」）。
- **Radius 目录（只读透传）**：默认模型 `balanced`→`deepseek-v4.1-flash`（model-resolver.js 唯一一行）；模型目录 json 全换（radius/baseten/fireworks/copilot 等 12 家）；membership 是 Radius 商业化，PF 不消费。settings 新键 `radiusIntroShown`（Pi→Radius 开场动画已播标记）——PF 设置面板不消费，无感。
- 兄弟包 pi-ai/pi-agent-core/pi-mcp/pi-codemode/pi-tui/pi-schema 锁步 1.9.1；pi-ai 仅 provider 目录 json + `version.js` 变，`utils/transcript.js`/`utils/retry.js` 全 SAME（transcript.rs 与 auto_retry 泛化消费照旧）。interactive 侧修复（长 transcript 非 ASCII 重绘卡顿、easter-egg-radius、/export 统计口径、pi update Bun shebang）PF 均不消费（无 TUI/不走 pi update）。bundle `cli-runtime.js`/`rpc-entry.js`/`index.js` 纯 chunk 哈希重排，setup 语义一致。

## 1.10.0 升级复核（2026-12-14，npm tarball dist diff + node_modules 实装，跨 1.9.1 直升）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.9.1 **逐字节一致**（multiplex 两镜像源锚点全安）；`main.js`/`index.js`/`auth-storage.js`/`model-runtime.js`/`agent-session-services.js`/`session-manager.js`/`system-prompt.js`（节名集合不变，transcript.rs 分类照旧）全 SAME。`agent-session.js` 唯一增量 = 新私有 `_currentBaseSystemPromptOptions()`（事件字符串集零增删，`AgentSessionEvent` 无新事件）；内置工具名仍 8 个；`get_commands` 未触碰；`"Model not found: "` 锡串原样。protocol.rs 未动。pi-link 353 单测全绿；`PI_VENDOR_VERSION`（lib.rs）已同步 1.10.0。
- **model 节时效修复（1.10.0 主变更，修 1.9.1 遗留）**：切模型后 `before_agent_start`（`event.systemPrompt`/`systemPromptOptions`）与扩展 `ctx.getSystemPromptOptions()` 报的是上次重建的旧模型——现在 `_baseSystemPromptOptions.model` 每次访问即刷为 `_promptModel()`（下一请求真打到的模型），扩展据此返回的 systemPrompt 不再携旧模型名发给新模型。PF 侧：pf-taskrunner 的 before_agent_start 忽略 event（只拿 ctx 评任务行）、pf-subagents 不读 systemPromptOptions——无感，纯利好。
- **codemode pending namespace（唯一 breaking，PF 无感）**：`reachesTools` 不再返回工具（codemode 脚本会等 pending namespace），改用新 API `pi.registerPendingNamespace(namespace, ready)`/`pi.getPendingNamespaces()`——PF 全仓 grep 零引用；市场里用 reachesTools 的第三方扩展需各自跟进。连带：MCP server 带 codemode/deferred 工具时连接期成为 pending namespace（脚本只等点名的 server，慢启动不再拖全部脚本）；`codemode-worker.js`/`pi-codemode@1.10.0 dist/index.js` 的 `api()` 查找改按 `__` 段可比较名匹配（大小写/标点不敏感，1.9.0 行为同款强化）。PF 默认加载 `builtin:codemode`，脚本路径直接受益。
- **兄弟包**：锁步 1.10.0；pi-ai `utils/transcript.js`/`utils/retry.js` **SAME**（transcript.rs 与 auto_retry 泛化消费照旧）；pi-agent-core/pi-schema/pi-mcp dist index SAME。bedrock bundle chunk 仅 `PI_AI_VERSION` 版本串 bump。
- **其余 changelog（不碰 wire）**：GPT-6.3 Astra 上架 openai/openai-codex 且拒 `off`/`minimal` 思考档（thinking clamp 泛化已覆盖）；llama.cpp thinking 档自 chat template 推导 + Qwen Token Plan thinking toggle 修复（qwen3.8 等不再把 off 压成 low，利好本仓 OSS 模型用户）；Windows 大小写/symlink 致 AGENTS.md 重复入 system prompt 修复 + 同名不同 casing 新文件编辑共享队列（#13004/#12534，利好 Windows）；TUI 长 transcript 渲染提速（interactive 专属，PF 无关）；cache miss notice 误判修复（PF 不消费 notices）。模型目录（只读透传）仅 GPT-6.3 Astra 增量。

## 1.11.0 升级复核（2026-12-22，npm tarball dist diff + node_modules 实装，跨 1.10.0 直升）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.10.0 **逐字节一致**（multiplex 镜像源 #1 全安；`"Model not found: "` 锡串原样 rpc-mode.js:389）；`index.js`/`auth-storage.js`/`agent-session-services.js`/`system-prompt.js`/`image-resize.js` 全 SAME（ReadOnlyAuthStorage 只读闸、坐标标注剥除、transcript.rs 分类照旧）。`agent-session.d.ts` 仅多两个私有成员（`_directCallError`/`_toolLoadout`，事件字符串集零增删，`AgentSessionEvent` 无新事件）；内置工具名仍 8 个；`get_commands` 未触碰。protocol.rs 未动。pi-link 364 单测 + 3 集成全绿；`live_multiplex_probe` 双会话真进程冒烟过（ready→ping→双 session_new→竞态 get_state）；`PI_VENDOR_VERSION`（lib.rs）已同步 1.11.0。
- **multiplex 镜像源 #2 `main.js`（41 行）**：改动全在 CLI 路径——`--help`/`--list-models` 前移进 createRuntime、代理链（`applyHttpProxySettings`/`configureHttpDispatcher`/`setCapabilityOverrides`）挪进 `isInitialRuntime` 块、无模型报错带 Radius `modelFallbackMessage`。multiplex 自带代理链（L510/550）+ 自组装 services，不受影响；multiplex 装载的 15 个 pi 内部模块 1.11.0 全在位。
- **`createAgentSessionRuntime` 重绑退役旧 modelRuntime（修 #11692 OAuth 登录丢失）**：factory 返回**不同** `services.modelRuntime` 时对旧的调新 `ModelRuntime.dispose()`（停目录刷新/auth 解析、等凭据写完），进程退出一并等 `retiredCredentialWrites`。multiplex 的 `createRuntime` 闭包每次重绑都走 `createAgentSessionServices` 产新 runtime、无旧引用残留——自动受益，无需改。`ModelRuntime.create` 签名未变（registry dump / 预热对账照旧）。
- **文件工具路径语义变更（#12758，PF 发送时剥 `@` 已跟进）**：`normalizePath`/`resolvePath` 去掉 `normalizeUnicodeSpaces` 与 `stripAtPrefix` 选项——read/edit/ls/grep/find **按原样**用路径（`@types/global.d.ts`、全角空格文件名终于能读写），不再剥开头 `@`。pi TUI 同版把自家 `@` 补全改成插**纯路径**（编辑器 insertCompletion 抠掉触发符 + `removedTrigger` 虚拟 token 维持目录钻取）。PF **不跟补全形态**（菜单是 pi-web 式扫真实文本找 `@`，造虚拟触发符会与切 tab 改写 `tr.start`/引号钻取打架），改在**发送前**调 `at_file::strip_at_mentions` 把 `@path` 剥成 `path`——composer 共三条咽喉（grep `self.input.trim()` 即清单）：`send_input`（放 `!` bash 分支之后，`@` 是 shell 语义）、`follow_up_input`、`queue.rs interrupt_from_composer`（后两条无 bash 分支，紧接 trim）；token 边界同 `extract_trigger_query`，**只剥磁盘上存在的路径**（带 `@` 整体先查，`@types/x.d.ts` 这类真路径保留；`@scope/pkg`/`@某人` 不动），引号形态留引号；放 `!` bash 分支之后（`@` 是 shell 语义）。PF 全仓零引用 `normalizeUnicodeSpaces`。
- **codemode `directCallError`（PF 无感）**：模型直接调 codemode-only 工具，报错从 `Tool X not found` 改为 `Tool X is not available as a direct tool call: call it from a codemode script, as await tools.X(args)`（`ToolDefinition.directCallError?` 新可选钩子，`agent.missingToolError` 接管）。PF 侧不匹配 "not found" 串；`extension_error` 事件新 `event: "direct_call_error"` 值走既有 typed 臂。
- **models.json 新 `type: "classifier"|"image"`（042-1 写入视图兼容）**：条目可声明非 chat 类型 + 各自 `api`，provider 级 `classifierModelOverrides`/`imageModelOverrides`；旧版 pi 忽略 `type` 当 chat 加。pi schema 全 `additionalProperties: true`——PF `models_json.rs` Value 树整份回写保未知字段，`ensure_model_defaults` 补的 `reasoning` 对 image/classifier 条目只是被忽略、`input`/`cost` 是全类型共有字段，不会炸整份文件；`validate_model_at` 不拒 `type`。PF 模型目录 = 聊天模型目录（三条来源各滤一道，2026-12-22 收）：① 账本 models.json → `settings/models/listing.rs provider_models_for_list` 列表层 `models_json::is_chat_model_entry`（type 缺省/chat），**底层 `provider_models` 不滤**（materialize 判重 / 按 id 定位更新要全量，滤了会重复添加）；② 磁盘目录 `catalog.rs parse_store`/`parse_models_json` 只收 chat（**classifier 的真实落脚点是 `~/.pi/agent/models-store.json`**——pi 持久化远端目录，TypeSafe/jev-latest 在那里带 `type: classifier`，models.json 里根本没有；PF 只读不写它）；③ `catalog-cache.json` 旧缓存条目不带 type，`startup/globals.rs load_globals` 用 `catalog::disk_non_chat_keys()`（两磁盘文件的非 chat 键集）对名单剔——早期 PF 直探各商 `/models` 写进缓存的 jev 残留靠这一步清；会话底栏切模型读 pi RPC 列表，pi-ai `ModelRegistry.getModels()` 本就只给 chat，无需改；classifier 条目 pi 要求 `contextWindow` 必填，PF 不校验也不补（用户手写责任）。
- **兄弟包**：锁步 1.11.0；pi-ai `utils/transcript.js` **SAME**（transcript.rs 照旧）、`utils/retry.js` 纯增一条可重试 pattern `schema_enforcement_failed`（Claude 5.6 strict schema 失败重试，auto_retry 事件形状未变，泛化消费照旧）；pi-agent-core/pi-mcp/pi-schema/pi-codemode dist index SAME。
- **其余 changelog（不碰 wire）**：Windows 专项——`powershell`/`bash` 工具不再每条命令 `where.exe` 找 shell（缓存到文件消失为止，pwsh 456→331ms）+ 自动设 `POWERSHELL_TELEMETRY_OPTOUT=1`，本仓 Windows 主场直接受益；Claude Opus/Sonnet 5.6（effort low~max）、Gemini Helium（AI Ultra 默认）、Cloudflare Clef 2 上架（模型目录只读透传）；Radius 自选默认模型 + footer `(sub)`/`(payg)` 计费标签（PF 不消费 footer）；`markdown.showLinkUrls` 新设置（settings-defaults 唯一变化，TUI 专属）；`package-manager` git/ssh 非交互 env（#8417 ssh 口令不再糊屏）；thinking 档选择器去 token 数、compaction 后顶部提示框、Markdown 文件链接可点、TUI 渲染提速（均 interactive 专属）。

## 1.12.0 升级复核（2026-12-26，npm tarball dist diff + node_modules 实装，跨 1.11.0 直升）

- **wire 层零变化**：`rpc-types.js`/`rpc-client.js`/`rpc-mode.js`/`jsonl.js` 与 1.11.0 **逐字节一致**（multiplex 两镜像源 `main.js`+`rpc-mode.js` 全安，装载的 17 个 pi 内部模块全在位；`"Model not found: "` 锡串原样 rpc-mode.js:389）；`index.js`/`auth-storage.js`/`agent-session-services.js`/`system-prompt.js`/`image-resize.js`/`agent-session.js`+`.d.ts`/`model-runtime.js`/`session-manager.js`/`tools/index.js`/`extensions/types.js` 全 SAME（ReadOnlyAuthStorage 只读闸、坐标标注剥除、transcript.rs 分类、事件字符串集全照旧，`AgentSessionEvent` 无新事件）。protocol.rs 未动。pi-link 375 单测 + 3 集成全绿；live probe 全集顺序跑全绿（multiplex 双会话/三会话共车/深度预热 + pfctx_manager + rpc 握手；`smoke-model-switch` 3/3）；`PI_VENDOR_VERSION`（lib.rs）已同步 1.12.0。
- **顺手修 probe 顺序依赖（旧问题，非 1.12.0 回归）**：`multiplex_pool::pool_for` 走进程级 `OnceLock` 单例表，`shutdown()` 只杀进程、`PoolState::Ready(死会话)` 仍留表；`live_multiplex_probe` 字母序 prewarm（12-09 加）先跑并 shutdown，三会话 probe 同键拿到僵尸池 → 第一步 `session_new not done`。之前复核都按名过滤单跑才没撞上。修法：两池探针 `pool_for` 各传一个独占 `PF_SESSION_TYPE` 探针值分键（key_envs 只进哈希、不存不转 mux，零副作用）。生产侧 `shutdown()` 留僵尸是退出路径专用语义，未动。
- **`bash` 工具超时计时修复（#11613，PF 直接受益）**：`startedAt = performance.now()` 从 spawn 后的 setup 之后**前移到 `spawn()` 返回处**，kill 定时器改为 `timeoutMs - (performance.now() - startedAt)`——setup 耗时计入 deadline，慢 setup 下 `sleep 0.2` 不再报 "exited with code 3 after 0 seconds"。`dist/core/tools/bash.js` 三行改动，工具名/参数面不变。
- **`core/preferred-providers.js` 删除**：搬去 pi-ai 新子路径 `@earendil-works/pi-ai/providers/preferred`（`isPreferredProvider`/`compareProviders`，Radius/openrouter 排前），消费方只有 TUI 的 `oauth-selector.js`/`interactive-mode.js`。PF 全仓零引用，无感。
- **Google AI Ultra 登录（PF 无感）**：`google-ai-ultra.js` chunk 把回调地址解析抽成 `authorizationCodeFromRedirect()`，过期/失败文案 "Run /login to sign in again" → "Please sign in again"（PF 不消费该文案）；`client-identity.js` 仅注释改动（Pi Roam 共用 OAuth client 说明）。MCP 配置提示文案（`auth-login.js`/`interactive-mode.js`）均 interactive/CLI 专属。
- **兄弟包**：锁步 1.12.0；pi-ai `utils/transcript.js`/`utils/retry.js`/`index.js`+`.d.ts` **SAME**（transcript.rs 与 auto_retry 泛化消费照旧），其余改动 = Radius device-code notify 新增可选 `verificationUriComplete`（二维码/直链用，`auth/types.d.ts` 纯增量可选字段）、Google AI Ultra 文案同上、其余仅注释措辞（Chord → a worker bundle）；pi-agent-core/pi-codemode dist **SAME**，pi-mcp/pi-schema 只动 CHANGELOG。模型目录增量 = Copilot 新增 `claude-opus-5.6`/`claude-sonnet-5.6`（只读透传）；bedrock chunk 仅 `PI_AI_VERSION` 版本串 bump。`semver` 7.8.5→7.8.6（GHSA-rfgr-cjwv-66j6 ReDoS，安全升级，lock 里嵌套那份合并到顶层）。`examples/tsconfig.json` 删 chord 路径映射（PF 无引用）。

## 共享 node 子进程（048 P1，2026-12-03 起）

PF 多会话共车入口 `crates/pi-link/assets/multiplex.mjs`（信封协议见
`crates/pi-link/src/protocol/envelope.rs`；spawn/管线见 `src/multiplex.rs`）。
它是 vendored pi 两份文件的 **1:1 参数化镜像**，vendor 升级时必 diff：

1. **`dist/modes/rpc/rpc-mode.js`** —— handleCommand 全 case / extension UI
   context / bindExtensions / prompt preflight（`handled` disposition）/ 退出
   语义。multiplex.mjs 的 `Controller` 类是其镜像（output→按 sid 信封，
   session→`controller.runtime.session`）。复核点：case 增删（对账
   `Command::kind()` 全集）、extension_ui_request 方法集、`"Model not
   found: "` 锡串（app 侧 stale_model 兕底依赖）、preflightResult 形状。
   pi-link 单测 `script_carries_envelope_entrypoints` 钉住关键锚串。
2. **`dist/main.js` createRuntime 工厂（~L545-790）** —— services + session
   组装。镜像段：bootstrap 代理链（applyHttpProxySettings/configure
   HttpDispatcher，丢了设置页代理失效）、projectTrusted 非 RPC 交互口径、
   resourceLoaderOptions（extensionFactories=[builtInExtensions] 不传则
   内置扩展 codemode 等全哑）、scopedModels 同源（set_model 快照域）。
3. 镜像行为语义：EOF（stdin end）= 优雅收车；SIGTERM/SIGHUP 首个优雅退
   重复强杀；扩展 ctx.shutdown() 降级为「关本会话」（共车不整体退）。

已知的进程级共享（共车可接受，不串数据）：codemode worker 池 2 槽配额、
pi-mcp-adapter OAuth 回调单例端口与 ui-server 20 端口池、rpiv inline 槽
降级。**plan_mode.ts 有模块级状态（唯一真串源），P2 前必改进 factory
闭包**；session_type/schedule_task/pf-subagents 的 env 与 process.cwd()
依赖需 per-session 化（审计结论见 048 §4）。

### ⚠ spawn 侧陷阱：禁用 block_on(select_biased+Delay) 等待形态

048 P1 定位 2h 的实录：`live_multiplex_probe` 用
`block_on(select_biased!{ rx.next(), futures_timer::Delay })` 等待 ready
时，子进程 stdout 写端会以未知机理提前关闭（node 活着、stderr 正常、
退出钩子不触发、reader 假 EOF）——同函数内 A/B 对照：同管线裸 spawn 活、
spawn+select 必死；等待端换 `try_next()` + `thread::sleep(100ms)` 轮询
即全绿。已排除 argv/cwd/env/CREATE_NO_WINDOW/rpc_log/线程结构/futures
channel 等全部表面差异（bisect 到字面量仍死）。机理未明（疑
futures-timer Windows 实现与管道句柄交互）。**后继在本仓等待 pi 侧车
事件时一律轮询形态，勿引入 block_on+select**；若复发，先退回轮询。

### ⚠ 同 sid 重绑：关闭回执必须在 demux 摘表（2026-12-07，切工具档卡 2s）

- **前提已变**：2026-12-07 晚架构重做后**切工具档不再走 spawn**（档位 = 会话
  entry，gate 扩展运行期 `setActiveTools`，见 031「工具预设档位」）。本节
  仍适用于换模型 / MCP 重绑 / 会话插件清单变更等同 sid 重绑路径。
- 场景：换模型 / MCP 重绑都走 `spawn`，池路径同 `sid` 重入
  `PoolHandle::session_new`。mux 收到 `session_new` 时若 `sessions.has(sid)`
  立即回 `already exists`，所以池侧必须「先 close、等旧实例从表里消失、
  再 new」。
- 陷阱：demux 曾在收到 `SessionClosed` 时**只转发不摘表**，表项只有
  「消费端弃连」才摘——于是每次同 sid 重绑都白等满 2s 超时（`ext-ui.log`
  实测 `params→spawn ok` 连续 5 次 2005ms，用户在切档手势上感知为明显
  卡顿）。
- 口径：`session_closed` 回执 = mux 侧 `closeSession` 已 `sessions.delete`
  再 dispose，见回执即摘表。摘除按 `SessionSlot.generation` 比对，只摘
  「发出 close 的那一代」（retire 后再开同会话时，迟到回执不得误摘新注册）。
- 实测（2026-12-07）：`live_multiplex_probe` same-sid rebind 步骤
  2005ms → 22ms。随时复核：日志 `[perf] pool session_new ... close-wait`
  与 `[perf] preset rebind`。

### ⚠ 首个 session_new 慢的不是 node 启动，是进程内首次扩展装载（2026-12-10）

- 假象：池进程就绪（`ready`）≠ 暖好。实录：prewarm 把 node 拉起后 45s，首个
  `session_new` 的 `spawn ok → ext-loader` 仍 3.3s；近 22 次样本里**热池**
  （同进程非首个会话）+0.20~0.86s，**冷池首个** +3.3~9.0s。
- 分段实测（vendored node + 真实 11 路径扩展，两个全新进程）：mux 同款静态
  装载 1.4~1.7s（进程启动期已付）；`ModelRuntime.create` 首次 0.33s →
  第二次 0.03s；**`DefaultResourceLoader.reload` 首次 2.46~2.83s → 同清单
  第二次 0.08s**（转译 + 模块图求值是进程级一次性成本）；
  `createAgentSessionServices` 稳态 0.16~0.19s。会话文件大小不是主因
  （53MB/1849 条 `SessionManager.open` 仅 0.2s）。
- 口径：启动期**深度预热**——`EnvelopeOut::Prewarm { params }` → mux
  `handlePrewarm`（`ModelRuntime.create` 一次 + 同清单 `reload()` 一次，**不建
  会话**：不跑 session_start、不连 MCP、不读会话文件，产物即弃）→
  `prewarm_done { ok, ms }` 经 demux `PoolInner::on_prewarm_done` 投给
  `PoolHandle::prewarm_deep_wait`。日志 `[perf] pool prewarm deep ok
  pid= mux_ms=`。params 必须与真实会话同 cwd/extensions/noExtensions
  （同清单才暖到同一批模块）——所以预热走 `SessionRuntime::prewarm_pool`
  → `spawn()` 同一段装配，池键不漂移。
- 升级复核：`ModelRuntime.create` 入参（authPath/modelsPath/signal）与
  `createAgentSessionServices` 对账；`DefaultResourceLoader` 构造项对账
  `resourceLoaderOptions`。若 pi 把扩展装载改成进程级缓存，预热可退回只
  拉进程。

## transcript 重放

- 系统提示词与工具声明在 transcript 的 `role:"system"` 消息里（content 追加 + sections 补丁 + toolsAdded/Removed），重放对齐 pi-ai `utils/transcript.js`。
- serde_json 开 `preserve_order` 保 sections 顺序。
- turn_start 后的 system message 全量携带 transcript 补丁（app 靠它 live 重放）；1.1.0 起多 `toolsAdded` 键、`agent_settled` 多 `aborted` 字段。

## 工具账本与重挂（resume 陷阱，2026-11-03，pi-flash-3x95）

- pi≥0.86 的 transcript 工具账本：每轮 system 消息记录 `toolsAdded`/`toolsRemoved`；resume 且未发 `--tools` 时跑 `_restoreToolsFromTranscript`——`active := 全分支 add/remove 回放后的当前集 ∪ 「从未在 transcript 出现过且注册即激活」的新工具`。
- **重绑中途卸载过的扩展 = 工具回不来**：卸载轮把其工具记入 `toolsRemoved`，重挂进程里既不在当前集、又因「出现过」不算新工具 → **注册但永不激活**（getAllTools 有、active 无，模型看不到，用户视角「挂不上」）。扩展侧无法自救：adapter 指纹未变跳过重注册（pi 对已知工具重注册也不激活）、proxy 只补自己 deactivate 过的工具、web-access 设计性遵从 transcript 声明集。凡注册工具的扩展都中招（freeflow 无工具故「看起来正常」）。
- PF 解法在 `crates/app/assets/full_activate.ts`（`session/tools_recipe.rs`
  include_str! 装载；custom 档恒最后挂载）：session_start 并回「transcript 声明过（toolsAdded 出现过）+ 本进程已注册 + exposure==="direct" + 尚未激活」的工具——即 pi 本会给的默认态。deferred/hidden/model-only 不动；首挂（无 system 消息）天然 no-op。改这个脚本先读它的头注释（含收敛性清单与 dynamic 模式不误伤的论证），三步复现见 `test/041/重挂工具恢复/`。
- 判别口诀：「扩展挂了工具不在」先分两层——getAllTools 无 = 装载/allowlist 问题（031 的 `--tools` 注册级硬闸）；getAllTools 有而 active 无 = 本节账本问题。

## fork 与深树

- `get_tree` 深树双炸：客户端 serde_json 默认 128 层递归上限（→ `parse_value` disable_recursion_limit + reader 线程 16MB 栈）；pi 侧超长会话自己 `Maximum call stack`。
- fork 锚点正解 = `get_entries` 扁平列表走 parentId，不用 `get_tree`。

## spawn 开关

- `-ne` 只关扩展，个人 skills 照旧（全关要 `-ns`/`-np`/`--no-themes`）；`--tools` 是注册级硬 allowlist（连 getAllTools 都挡）；重复 `-ne` 无害。

## 进程死亡与轮终语义（EOF 三件套，2026-10-19）

- pi 进程死亡不发任何「轮终」事件——只有 stdout EOF。app 侧 pump 尾部（`runtime/pump.rs` 的 `consume_runtime_events` 通道关闭分支）统一收尾：轮中死亡 ⇒ `turn_error=true` + `fail_dangling_tool_calls()`（悬空工具卡就地落红）+ `settle_turn()`（响铃）+ `TurnSettled`（标签栏红点）；空闲死亡只复位不冒泡。此前这里只留一条静默的 "pi exited"——标签栏三色点只认 TurnSettled，用户看到的就是「跑一半悄无声息停了」。
- pi-link 合成 [`Event::ProcessExited`]：exit-waiter 线程 300ms 轮询 `try_wait` reap 退出码（std 无法跨线程 wait，child 住 `Arc<Mutex<Option<Child>>>`，Drop take 走后 waiter 见 None 即退）。stderr 恒 piped + 16KB 尾缓冲（`PiSession::stderr_tail`，`STDERR_TAIL_CAP`）——node OOM / unhandled rejection / 扩展 fatal 只出现在 stderr，死亡时 eprintln 留痕。
- 排查「跑一半停了」：先看 wire log 尾部有无 `=== stdout EOF`——有 = 进程死（本节语义收尾，状态行带退出码）；无 EOF 也无 agent_end = 流挂起（另一类问题）。

## 会话事件解析口径（1.3.0 实测，升级复核点）

`AgentSessionEvent`（`dist/core/agent-session.d.ts`）全量对齐：除轮终三件套（`agent_end`/`agent_settled`/`auto_retry_*`）外，`compaction_start/end`（end 带 `errorMessage`/`willRetry`）、`summarization_retry_scheduled/attempt_start/finished`（与 auto_retry 同构的退避窗口，轮未结束）、`extension_error`（rpc-mode 对扩展错误的输出）、`tool_execution_*`/`queue_update`/`entry_appended`/`session_info_changed`/`thinking_level_changed`（前两者之外归 `Event::WireEvent`，app 暂不消费；`queue_update`/`thinking_level_changed` 已有 typed 臂）均已 typed。真正未知 type 落 `Event::Unparsed`：按 type 去重 eprintln 留痕，不再完全静默。升级 pi 时 grep 新版 agent-session.d.ts 的 `AgentSessionEvent` 核对增量。

## 图片坐标标注（formatDimensionNote，升级复核点）

图片超限缩放展示时，pi 把 `[Image: original WxH, displayed at WxH. Multiply coordinates by N to map to original image.]` **无开关**拼进消息 text 块尾（生成于 `dist/utils/image-resize.js formatDimensionNote`；user 附件拼 `\n\n` + 标注、read 工具图结果拼 `Read image file [mime]\n` + 标注，多图多条连排）。会话 jsonl 存的就是带标注的最终文本，RPC 回显同文。这是给模型的元数据、非消息原文：PF 在 wire 解码出口统一剥除（`protocol/blocks.rs content_blocks → strip_image_dimension_note`，尾部连续标注、形状严格校验）。升级 pi 若改了该格式，剥除静默失效（不误剥），以新版 image-resize.js 为准复核。

## registry dump 凭据只读闸（auth.json 锁陷阱，升级复核点）

`registry.rs` DUMP_SCRIPT 给 `ModelRuntime.create` 传 `credentials: new ReadOnlyAuthStorage()`——类**按文件路径**从 `<entry>/../core/auth-storage.js` import（`dist/index.js` 只导出 `readStoredCredential`，不走包名 import 是同一绕过手法）。不能省：默认 `AuthStorage` 的 `listCredentials` 走 proper-lockfile 等 `~/.pi/agent/auth.json` 锁，等待死线 30s（auth-storage.js `staleMs = 30_000`）；孤儿锁目录（持锁 pi 进程被杀、Windows unlock EPERM 被静默吞）会让 dump 挂满 30s 才按 stale 砸锁（2026-10-26 实测 30.8s，只读版 2.1s）。dump 只消费 providerId→type 元数据，只读裸读零锁语义刚好。升级复核：`core/auth-storage.js` 仍导出 `ReadOnlyAuthStorage` 且构造默认 authPath 同源；若 SDK 改名/搬家，弹窗退回 30s 挂起（非报错，不易察觉）。

## 扩展 UI 请求的阻塞口径（is_blocking，2026-11-05 黄点事故）

`extension_ui_request` 分两类：**阻塞件**（select/confirm/input/editor——handler promise 挂住，pi 停在原地等答案）与 **fire-and-forget**（notify/setStatus/setWidget/setTitle/set_editor_text/unknown——发出方不等回执）。判定唯一落点 = `pi_link::protocol::ExtUiMethod::is_blocking()`，三处消费方必须同口径：

1. **parked 入队**（`session/pool/runtime_link.rs` ExtUi 臂）：阻塞件才叫人（toast + 侧栏橙点）；fire-and-forget 只入队等切回时重放，不亮点。
2. **侧栏橙点**（`psp_row_views.rs` awaiting）：只数队列里的阻塞件。真机事故：微信桥/监控类服务会话 park 期间猛发 setStatus，旧口径整个队列非空就点亮，徽标常亮且切回不清（切回 flush 只兑现队首、其余无差别回队 → 永远非空）。
3. **空闲退役闸**（session/retire.rs spawn_idle_retire）：只拦未兑现阻塞件；fire-and-forget 队尾残留不拦（退役即丢，发出方语义本就不保证送达）。

切回 flush 两段式（`switch_to`）：fire-and-forget 全部立即兑现（此刻 active_key 已切到本会话，on_ext_ui 写的 self.rt() 就是本 runtime）；阻塞件只浮队首供作答，其余回队。新增 ExtUiMethod 变体时同步复核 is_blocking 归类。

## set_model 拒绝与目录快照时效（2026-11-20，pi-flash 切模型「点了没反应」）

`rpc set_model` 的模型查找域 = **本进程可用快照**（rpc-mode.js `session.modelRuntime.getAvailableSnapshot()`，provider+id 精确匹配），查无即回错 `"Model not found: p/id"`；`session.setModel` 还会 `checkAuth` 失败抛 `"No API key for p/i"`（rpc-mode 兜底捕获转 error 回执）。两个陷阱：

- **活进程目录快照永不刷新**：pi 只在 spawn 时读一次 models.dev 目录缓存（`models-store.json`，TTL 过期才在新 spawn 重取），长驻进程的新 spawn 之后上架的模型**永远不存在**于其快照——而 PF 菜单目录来自 `models_by_cwd`（同 cwd 后写进程覆盖）与 PF 自有缓存（启动即刷），可能比目标进程的新。于是菜单里有、点击被 pi 拒、旧版 PF 只落 catch-all 状态行（`set_model failed: …`，用户感知即「点了没反应」）。PF 兜底（response.rs set_model 错误臂）：识别 `Model not found` 串 → **第一选择就地切换**（见下节）→ 不可用/失败才退回重绑：空闲（`!agent_running && !compacting`）时记 `pending_model` + `spawn_attached` 重绑（spawn 重读磁盘目录，`--model` 必可解析；`--session` 复接不丢消息）；运行中只 toast。**升级复核点**：`"Model not found: "` 前缀串变了兜底就退化成只报错（无害），在 rpc-mode.js `case "set_model"` 处复核文案。
- **错误串解析唯一落点** = response.rs `stale_model_from_error`（商 id 不含 `/`，模型 id 可含——openrouter `thinkingmachines/inkling-2-small`，`split_once` 取商）。

### 就地切换扩展 `/pf-model-switch`（2026-12-25，会话 01a2a7fe 事故）

**为什么不能再默认重绑**：重绑 = `session_close` 旧实例 → pi 发 `session_shutdown(reason=quit)` → pf-taskrunner `stopAll()` 杀掉在跑的后台任务**且按设计不发完成通知**（index.ts「退出全杀不该再往正在关闭的会话发通知」）→ 新实例重放台账只认 running 行、终态行静默跳过 → agent 刚说完「等编译结果」就永远等不到唤醒（实测死等 13 分钟）。用户正常切模型即触发，非测试环境特例。

**做法**（`crates/app/src/session/model_switch.rs` + `.ts`）：`set_model` 被拒 → 发扩展命令 `/pf-model-switch <provider> <modelId>` → 扩展 `await ctx.modelRegistry.refresh({ allowNetwork: false })`（只重读本地 models.json / models-store.json，`ModelRuntime.refresh` 是 pi 自己 registerNativeProvider 时也走的轻量路径）→ `findModel` → `ctx.setModel(target)` → `ctx.ui.setStatus("pf-model-switch", JSON)` 广播结果 `{v:1, ok, provider, model, reason?: "not-found"|"no-auth"|"error", detail?}`。

**pi 侧能力事实（vendor 1.11.0，升级复核）**：RPC 无「刷新目录」命令、无命令拦截钩子；`ExtensionContext.setModel` 返回 false = 该商无凭据；`ExtensionCommandContext extends ExtensionContext`（handler 内能拿到 `modelRegistry`）；扩展命令经 RPC `prompt("/cmd args")` 触发，`agent-session.js` `_tryExecuteExtensionCommand` 在 isStreaming 检查**之前**执行（流式期间照常），回执带 `disposition: "handled"`、不进转录、不起 turn；**找不到命令返回 false → 文本被当普通消息发给模型**（PF 侧必须对账 disposition，非 handled 立即 Abort）。广播（`setStatus`）先于 prompt 回执到达。

**PF 侧对账**（`InflightModelSwitch`）：各自记回执（`note_receipt`）/ 广播（`note_outcome`）/ 超时（`note_timeout`），内部 `judge` 两件到齐才出结果。回执 `handled` + 广播 `ok` → `refresh_state()`；回执非 handled → Abort + 退回原路径；广播 `ok:false` / 3s 超时 → 退回原路径（`select_model_fallback`：空闲重绑 / 运行中 toast，toast 带扩展给的原因）。`spawn_attached` 时清在途；广播只投影给 provider+model 都匹配的那一次。

**两个只有真跑才能抓到的坑（2026-12-25，都写进了单测）**：① `setModel` 在扩展 API **根对象 `pi`** 上（`ExtensionActions`），不在 handler 的 `ctx`（`ExtensionContextActions`）上——`ctx.setModel` 报 `is not a function`，单测字符串契约测不出，靠 `scripts/smoke-model-switch.mjs` 真 pi 进程冒烟抓到；② 对账必须**记住回执已到**——首版把回执当参数传进 `settle`，广播后到的顺序永远等不齐直到超时，靠 GPUI 接线测试（`runtime/model_switch_tests.rs`）抓到。升级 vendor/pi 或改 `.ts` 后重跑冒烟脚本。

**硬约束**：`-e` 清单进共车池键（`multiplex_pool.rs` `PoolKey.extensions_fp`）→ 本扩展**全档位恒挂**（`spawn.rs` `mount_args()`），条件挂载会让池键漂移。副作用：`/pf-model-switch` 会出现在 pi `/` 命令列表，用户手打触发一次广播，无在途时 PF 按匹配忽略，无害。

## 扩展能力边界（095-1-T0 spike 实测，2026-11-29）

`extensions/pf-taskrunner` 的异步任务系统压在六项能力上，逐项实测结论如下（探针 `test/095-1-异步任务/probe-ext.ts`，复跑方式见同目录 `spike.md`）。**六项全部成立，无需走降级路径**；两条结论（2、4）附带 T1 必须落实的注意点。

| # | 能力 | 结论 | 证据锚点 |
|---|---|---|---|
| 1 | 工具立即返回、事后再唤醒模型 | ✔ 041 机制已被生产验证 | `extensions/pf-subagents/src/index.ts:842-844`：`pi.sendMessage(msg, ctx.isIdle() ? { triggerTurn: true } : { deliverAs: "steer" })`；`execute` 一旦 resolve，tool result 立即落 transcript，后台工作继续在扩展进程内跑 |
| 2 | `child_process` / detached spawn | ✔ node 内建模块可用 | 实测探针输出 `load: spawn=function`（`-e` 载入的 TS 里 `import { spawn } from "node:child_process"`）；本仓 `pf-subagents` 已用 `node:fs/os/path`；pi 官方例 `examples/extensions/interactive-shell.ts:23` 同款 |
| 3 | 当前会话文件路径 / cwd | ✔ `ctx.sessionManager` 直给 | 实测 `session_start reason=startup` 时 `getSessionFile()=…\sessions\--D--…--\2026-11-29T…_<uuid>.jsonl`、`getSessionDir()`、`getCwd()=D:\ai_workspace\pi-flash`、`getSessionId()` 全部有值（docs/extensions.md `ctx.sessionManager` 节） |
| 4 | 退出收尾钩子 | ✔ 优雅退出有，崩溃没有 | 实测 SIGTERM 与 stdin EOF 都触发 `session_shutdown reason=quit`；docs: `reason ∈ quit/reload/new/resume/fork`，退出覆盖 Ctrl+C、Ctrl+D、SIGHUP、SIGTERM（extensions.md:393）；`ctx.shutdown()` 亦先发事件再退 |
| 5 | 工具结果进会话 transcript | ✔ 标准 toolResult | 实测会话 jsonl：`{"role":"toolResult","toolCallId":…,"toolName":"bash","content":[…],"isError":false}` —— 后台化返回的「已派发 task id」因此语境完整、resume 后仍在 |
| 6 | 加载 / 分发改扩展 | ✔ 与 051/044-3 同一条路 | `pi --help` 实测 `--extension, -e <path>`（可多次，`--no-extensions/-ne` 下显式 `-e` 仍生效）；PF 侧四步定位照抄 `crates/pi-link/src/subagents.rs:17`（`REL = "extensions/pf-subagents/src/index.ts"`）+ `client.rs:230` 挂 `-e` |

T1 必须落实的两点：

1. **子进程归属（第 2 项的下半段）**：`spawn` 出来的 bash 是 **pi 进程的子进程**，父进程被 SIGKILL 时不随之收尾（Windows 无进程组级联），所以 `detached: true` + 自己的 pid 台账（`tasks.jsonl`）+ PF 侧探活三件缺一不可 —— 这正是 095-1 退出三档里「崩溃孤儿保留 + 裁决」的物理前提。
2. **崩溃路径没有钩子（第 4 项的自限）**：SIGKILL / 断电 / 宿主 OOM 时不发 `session_shutdown`，扩展来不及收尾；此时台账里的 `running` 条目只能靠 PF 侧 reload 时 pid 探活判定 `lost`。别把「退出必收尾」当不变量写进 T1 代码。

另：`pi_extension_updates`（082）管的是 npm 扩展的升级，**不适用**本仓内置扩展；pf-taskrunner 的分发 = 随包分发 + `scripts/release.sh` 的 `SHIP_EXTS` 登记（漏登记 = 静默缺席，0.5.0 实录）。

**`-e` 路径陷阱（2026-11-29 实测）**：`-e` 传「相对路径 + 中文目录」时 pi **静默不加载**该扩展（无报错无日志，和没传一样）；同一文件传绝对路径正常。PF 挂扩展一律用绝对路径（`client.rs:230`），不受影响；手工调试/测试脚本必须 `$(pwd)/…`。

**输出编码陷阱（2026-12-12 实测，GBK 乱码修复，bd `pi-flash-8tfb`）**：中文 Windows 的控制台工具（tasklist / reg / powershell…）和 GBK 旧文件输出的是系统代码页字节，而输出文件的三处消费（前台回灌 `StringDecoder`、台账 `readTail`、模型事后 `read`）都按 UTF-8 解 → 替换字符（本机基线 0.84% 的 bash 结果）。修法 = 落盘前转码（`extensions/pf-taskrunner/src/decode.ts`，按行判定编码）。三个实测事实：

1. **Node 取不到系统代码页**（无 Win32 绑定；`chcp.com` 能问但要多起一个进程）：只能按 `Intl.DateTimeFormat().resolvedOptions().locale` 推断，`PF_TASKRUNNER_FALLBACK_ENCODING` 覆写。只对有把握的区域回退（zh/ja/ko），表外不猜。
2. **管道中间插 Transform 后，收口必须听下游**：听源管道的 close 会先 `sink.end()`，解码器攒着的最后一行写不进去。且源管道被 destroy（不走 end，spawn 失败即此路）时下游**不会自己收口**——要替它 `end()`，否则 sink 永远关不掉（实测 `Readable.pipe` 不会代劳）。`ShellHandle.closed` 就是这个「文件已写完关闭」的信号。
3. `isUtf8` 是 `node:buffer` 的模块导出，**不是** `Buffer.isUtf8`；另外 `node --test` 的超时拦不住同步死循环（这次硬上限分支漏置标志，测试进程空转到手杀）——带循环的纯函数先用带进度日志的脚本单跑。

## 系统提示词动态节与 custom 消息通道（095-2-T0 源码复核，2026-12-10；2026-12-12 迁移补充）

> **2026-12-12 迁移**：`<running_tasks>` 已从本节的 sections 机制迁到
> `role:"custom"` 状态消息（095-2 决策 #14，变更驱动；详见 095-2 文档顶部
> 变更记录）。迁移动机：**探针实测**（`tmp/probe-context/`，包
> `agent.transformContext` 截获请求）证实节 patch 折进系统提示词区域被模型
> 当环境背景（注意力低位），custom 消息落请求尾部紧贴用户消息；且
> plan_mode 的 context 钩子曾把当轮提醒也滤掉（致盲），感知全靠工具闸门。
> 下述 §1–§6 对 sections 机制本身仍然成立（保留供其它动态节参考）；custom
> 消息通道的机制事实见 §7。

扩展经 `before_agent_start` 向 `event.systemPromptOptions.sections` 写动态节。源码级结论：

1. **合并与落点**：`buildSystemPromptSections` 把 custom sections 在 `cwd` 之后按 key 插入序追加——自定义节天然落在系统提示词**最末尾**（`<cwd>` 段同级、其下）。每节由 pi 自动包外壳 `<name>\n…\n</name>`，扩展只写**内层内容**，不写标签本身。
2. **空串节被丢弃**：`if (content)` 过滤——「节恒存在」必须用非空恒定文本占位（空态 `(none)`），否则删空态 = 节增删 = 额外 patch。
3. **变更合并是共享对象原地改**：`emitBeforeAgentStart` 一次 normalize 后把同一个 `systemPromptOptions` 传给每个 handler，handler 内直接改 `sections[key]` 即生效（pf-taskrunner `wait-protocol` 先例同款）；handler 返回值里的 `systemPrompt` 会整体顶替（`forceSystemPrompt`），与 sections 互斥。
4. **diff 粒度 = 节**：`diffSystemPromptSections` 按 key 逐节文本比对，只把变化节生成一条 `{role:"system", sections}` patch 消息持久进 transcript；同值写 = 零 patch（幂等），删 key = patch 里 `null`。零 churn 的唯一代价是纪律：节内不放 per-turn 变化字段（elapsed）。
5. **节名白名单**：`/^[a-z][a-z0-9_-]*$/` 且禁 `preamble`，非法名在 build 时 **throw**——任意扩展写了非法节名会并坏整个轮启动，是跨扩展纪律（唯一写手约定）而非运行时防护。
6. **provider 序列化形态**（`pi-ai/dist/api/`）：Anthropic——首条 system 进 `params.system`（缓存打点处），**轮中 system 消息折叠进下一轮 user 内容**（不折头部，前缀缓存无损）；OpenAI 兼容端——轮中 system 按序保留为 system/developer 角色。真机 wire 复核待验收，源码形态无「折叠破缓存」风险。
7. **custom 消息通道（before_agent_start 返回 `message` / `pi.sendMessage`）**（探针 + 源码实证，2026-12-12）：
   - `role:"custom"` 在 `convertToLlm` 转成 **`role:"user"`**——模型视角是一条用户消息，`display:false` 只影响 UI 渲染不影响可见性；请求尾部紧贴用户消息 = 注意力高位。
   - **上下文钩子直接影响真实请求**：`context` handler 的返回列表经 `restoreSystemMessages` 整体替换可见消息（system 重放后前置），再进 `transformContext` → `convertToLlm`。过滤写错 = 模型真看不到（plan_mode 教训）；handler 抛错被吞（保持未过滤列表）。
   - **system prompt 是逐请求重建、逐 tool call 重放**：模型上下文里系统提示在每次 API 请求都从 transcript 重放生成（sections patch 持久化后参与重放）；扩展钩子只该依赖轮首求值点（`_prepareRun`），不要假设「run 中途 sections 会重估」。
   - `sendCustomMessage` 四路投递（`agent-session.js:1989`）：`deliverAs:"nextTurn"` 等下次用户 prompt；流式中 steer/followUp 在 run 内下次 LLM 调用边界注入；非流式 + triggerTurn 新开 run；非流式无 trigger 立即 append。流式中 `triggerTurn=false` 的 custom 消息在 `turn_end`（tool results 落账后）flush——插入点永远避开 tool_use/tool_result 中间（provider 顺序校验）。
8. **扩展间变化点通道 = `pi.events`**（2026-12-13 实测，bd `pi-flash-lzj8`，探针 `test/095-2-运行中任务/probe-running-tasks.mjs`）：
   - 总线**按会话隔离**：每个 `DefaultResourceLoader` 各持一份（`resource-loader.js:262`），子代理会话不串；订阅由 `trackEventBusSubscription` 跟踪，运行时拆除自动退订。
   - `emit` 带**活跃断言**（`assertActive()`）：扩展卸载中（`session_shutdown` 里 await 之后）emit 会抛——通知必须 try/catch 包住，且「通知可丢」要有兜底求值点（轮首 / 开机对账）。
   - **两扩展内存不共享**：`taskrunnerDiagnostics` 这类模块级状态是进程级的，会被后加载的实例覆盖，别拿它当跨扩展/跨会话通道。共享事实只走文件（台账）+ 总线「戳一下」（载荷不带状态，订阅方重读事实源）。
   - **去重哨兵的真相在转录尾部而非内存**：面板条目来自转录，上个进程留下的快照这个进程一开机就「在册」。`ctx.sessionManager.getBranch()` 条目里 custom 消息是 `{type:"custom_message", customType, content, display}`；`session_start` 期间 `pi.sendMessage` 可直接落盘并照常发 `message_start`；`before_agent_start` 返回的 `message`（含空 content）走真实轮启动管线，同样落盘 + 广播。
   - 探针写法陷阱：`SessionManager.dispose()` 会删掉**没有消息**的空会话文件；SDK 没有 `flush`（`_persist` 写穿）；`extensionRunner.emitContext(messages)` 入参是数组不是 `{messages}`（传错 = handler 抛错被吞、原样返回）；`AgentSession.dispose()` 同步返回 void。

## 调试

- `PI_FLASH_RPC_LOG` 开线缆日志。
