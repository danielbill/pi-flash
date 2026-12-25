//! SessionRuntime (030 会话池): ONE resident agent runtime per session —
//! pi-web `__piSessions` parity. Holds the pi process (via AgentSession),
//! the full message log, live session state, and the session's own
//! inputPanel state (031: draft text, attachments, history, thinking
//! override, tools preset, model). Created on first open, destroyed only on
//! explicit delete; switching sessions NEVER touches processes — Chat just
//! moves its attention pointer.
//!
//! Events bubble to the shell via SessionEvent; Chat does UI-side effects
//! (sidebar refresh, git refresh, ext dialogs) for the active session only —
//! except the turn-end notification sound, which is this runtime's own job:
//! only it knows when its turn ended (see `settle_turn`).
//!
//! 域内分片：types（冒泡事件/队列条目）/ spawn（进程参数装配 + 挂载源
//! 过滤）/ pump（RPC 事件泵 + epoch 守卫）/ events（事件分发）/ response
//! （命令回执臂）/ stream（消息流三臂）/ send（发送路径）/ actions
//! （斜杠/模型/思考/压缩）/ bash（`!` shell 三件套）/ queue（本地队列）/
//! ingest（消息摄取）/ nav（磁盘对账 + 导航缓存）。

use std::path::{Path, PathBuf};

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Context, Entity, EventEmitter, Render, prelude::*};
use pi_link::protocol::{Command, Event, SessionState, SessionStats, SlashCommand, TreeNode};

use crate::agent_session::AgentSession;
use crate::session::chat_list::ChatList;
use crate::session::messages::Msg;

use super::*;

/// no cap for the disk-side leaf-chain rebuild: the repair must be longer
/// than the truncated RPC snapshot to win the length contest, and the RPC
/// path already renders the full (broken) chain — same render scale
const LEAF_REPAIR_MAX: usize = usize::MAX;

/// ext_queue 条目壳：入队时刻 + 请求本体（047-内存削减 P0-4）。时刻只服务
/// 于空闲退役闸的阻塞件时效（闸本体在 session/retire.rs）。
#[derive(Debug, Clone)]
pub(crate) struct ExtPending {
    pub at: std::time::Instant,
    pub req: pi_link::protocol::ExtensionUiRequest,
}

/// 自动重试退避窗快照（AutoRetryStart 装填，字段注释见
/// `SessionRuntime::retry_backoff`）。Copy：渲染帧取值进动画闭包零开销。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RetryBackoff {
    /// 退避截止时刻：倒计时 = ceil(deadline - now)，越线钳 1s 等 AgentStart
    pub deadline: std::time::Instant,
    pub attempt: u32,
    pub max: u32,
}

/// 会话浮层寄存（switch_to 换手，2026-12-18 用户报障）：ask 问卷卡 /
/// 扩展阻塞弹窗 / 计划审批弹窗的数据壳都挂 Chat 全局槽（aux/dlg），渲染
/// 点却在各会话 chat-wrap——不寄存就跟着切会话漂到新会话窗口上；且弹窗
/// 动作（`ext_send` / `mc_plan_approve` 都走 `self.rt()` = **活跃**会话）
/// 会把应答发进别人的进程（隔窗点批准 = 裁决注入错误会话）。全局槽只
/// 镜像活跃会话：切走收进出场 runtime（本结构），切回放回（恢复走
/// `ext_enqueue` 原路重布防 + 半截输入回灌，见
/// `Chat::ext_overlay_restore`）。退役/删除随实体丢弃——pi 进程已死，
/// 挂起的扩展 handler 无从等待。
pub(crate) struct SessionOverlay {
    pub ask: Option<crate::ask_card::AskCard>,
    pub ext_dialog: Option<pi_link::protocol::ExtensionUiRequest>,
    pub ext_dialog_waiting: Vec<pi_link::protocol::ExtensionUiRequest>,
    pub ext_sel_ix: usize,
    /// ext_input / ext_editor_input 的半截输入（恢复时 ext_show 有清零/
    /// prefill 覆盖语义，回灌必须在其后）
    pub ext_input: String,
    pub ext_editor_input: String,
    pub plan_approval: Option<String>,
}
use crate::i18n::tr;
use crate::services::format::status_line;

pub(crate) struct SessionRuntime {
    /// stable pool key: session file path, or "draft-N" before first prompt
    pub key: String,
    pub cwd: PathBuf,
    /// None until pi persists the draft (first prompt)
    pub file: Option<PathBuf>,
    /// 只读观察窗（044-0 子代理会话查看）：子会话由父 pi 进程独占驱动，
    /// PF 打开它只是观察同一账本文件——永不 spawn 进程（spawn 会造出第二
    /// 驱动：分叉账本/双花 token/抢占并发槽），无输入通道（composer/操作
    /// 栏隐藏），外部追加靠 3s tick（check_external_append 空闲态天然覆盖）。
    /// 置位点唯一：`open_subagent_session_window`（身份由调用意图携带，
    /// 不从文件反推——2026-11-10 挤占主会话 tab 根因）。
    pub observer: bool,
    /// 池预热模式（2026-12-10 启动预热）：置位后 [`Self::spawn`] 只走装配并
    /// 拉起共车池进程（`pool.prewarm()`），**不建会话、不挂事件泵**。只在
    /// 关联函数 [`Self::prewarm_pool`] 构造的临时 runtime 上置位，永不进池表。
    prewarm_only: bool,
    /// 046 任务派发铸造的会话（tasks/run.rs dispatch）：「新会话」复用逻辑
    /// 不许捡走它（任务 prompt 不是用户的输入页）；FileBound 也不许清用户
    /// 同 cwd 草稿。置位点：spawn_agent_turn、open_task_session
    /// （046-T 可交互任务页签，task 姿态直铸）。
    pub task_owned: bool,
    /// 分支代号（095-0-C，与进程 `epoch` 正交）：每次 fork/clone 落成后
    /// +1。事件在发生侧盖章、投递侧比对——`gen < current` 视为「父分支
    /// 的事件」，只记台账不注入（防 fork 出的分支收到父分支完成唤醒）。
    pub branch_gen: u64,
    /// 会话 type 属性（046，2026-11-22 拍板 user/sub/task）：spawn 期注入
    /// env `PF_SESSION_TYPE`，session_type.ts 扩展据此落 pf/session-type
    /// custom entry 进会话文件（显示口径的事实源在文件里）。None = user。
    /// 置位点：spawn_agent_turn（Some("task")）、build_task_rt（随文件
    /// marker，046-T）。
    pub session_type: Option<&'static str>,
    /// disk-side message count at open time — get_messages shorter than
    /// this means pi's restored leaf chain is truncated (mis-parented
    /// non-message entry) and the display rebuilds from the file instead
    pub disk_msg_count: usize,
    /// session file size at last read — an external writer (pi-web on the
    /// same session) grows the file behind our pi process's back, which
    /// never notices; the tick compares and re-reads from disk
    pub disk_file_len: u64,
    /// 外部追加观察（3s tick）的 leaf 重读在飞标记：重读是后台任务（秒开
    /// 深度优化 pi-flash-2o92），在飞期间不得重复调度
    pub leaf_watch_in_flight: bool,
    /// 最近一次 get_messages 快照的条数：磁盘计数（后台）晚到时用它补做
    /// leaf 修复对账——计数 > 快照才值得重读（对抗失败无副作用）
    pub last_rpc_msg_count: Option<usize>,
    /// pi process ownership (None while retired/lazy)
    pub agent: AgentSession,

    // ---- message log ----
    pub messages: Vec<Msg>,
    /// 定制消息面板缓存（095-2 拦截器口径）：三臂在各自滤除点之前铸条目
    /// 追加，快照重建（project_rpc_messages / leaf-repair）整表重铸——
    /// 即 leaf 链上 agent 实际收到的 custom/compaction/branch_summary 全集。
    /// 面板读这里，扫盘链路已拆除。
    pub custom_msgs: Vec<crate::session::messages::CustomMsgRec>,
    /// 子代理派发账本（内存态，见 `subagents.rs`）：点阵/状态的**唯一**数据源，
    /// 事件流增量喂——渲染层不再扫消息反推（扫消息看不见 codemode 嵌套派发）。
    pub subagents: SubagentLedger,
    /// 会话内容是否已权威就位（打开加载页的放行标记，2026-11-07 用户定夺）：
    /// 文件已绑定但内容未到第一份（尾窗空 + get_messages 投影未落）时渲染
    /// 空白页 + 「会话载入中…」，不再拿新会话欢迎页冒充加载态。tail 非空即
    /// 就位（有东西可看）；投影/失败响应落定也置位（真空会话不能永久钉在
    /// 加载页）。
    pub messages_loaded: bool,
    /// RPC 权威投影已落地（`project_rpc_messages` 置位）：打开期磁盘直出
    /// （`spawn_open_prefill`）的闸门——`messages_loaded` 分不清「尾窗预
    /// 渲染（只带末 256KB，大会话末几轮）」和「RPC 全量」，拿它当闸会把
    /// 前者误判成已就位，磁盘直出永不执行，导航条只能等 get_messages
    /// （实测 1~19s）才分段（2026-12-21 用户报障「会话都加载完了，它还是
    /// 单独一条」）。
    pub rpc_projected: bool,
    /// RPC 就绪（2026-12-10 会话打开加速）：pi 进程已建完会话并答回首份
    /// `get_state`——模型名/思考档真值、footer 状态带、容量环从这一刻起才
    /// 可信。tail 预渲染让内容「秒上屏」，但模型名/思考档/footer 此前只能
    /// 拿草稿默认值撑门面，几秒后跳成真值 = 「秒进是假象」。打开窗口内
    /// 渲染层直出加载页（`session/mod.rs` `loading_page`），本标记落定即散去。
    /// 草稿会话（file=None）不参与：无「恢复」语义，懒 spawn。
    /// 置位点：response 臂 get_state 成功。进程重绑（spawn_attached）清回。
    pub rpc_ready: bool,
    /// 打开窗口起点（`begin_open_wait` 置，只有 `Chat::open_session` 的真实
    /// 打开路径调）；`rpc_ready` 落定即清。None = 不在打开窗口（草稿 / 池内
    /// 切换 / 任务会话 / 只读观察窗——**观察窗永不 spawn，若靠「文件绑定 ∧
    /// 未就绪」推断会永久钉在加载页**，所以加载态必须显式置位）。
    pub rpc_wait_started: Option<std::time::Instant>,
    /// 3s 闸到点仍未见 `get_state`：加载页强制散去（硬上限，不许用户盯着
    /// 转圈超过 3s），状态条提示进程启动缓慢；RPC 真到达后照常覆盖。
    pub rpc_wait_timeout: bool,
    /// 滚屏状态机（chat_list.rs）：gpui 列表 + 翻页锚点 + 垫片 + splice 记账
    pub pager: ChatList,
    /// explicit open/close overrides; absent = per-state default (thinking
    /// blocks open, process group closed when the turn has a final answer)
    pub collapsed: std::collections::HashMap<(usize, usize), bool>,
    pub phase_waiting: bool,
    /// text/thinking/toolcall deltas in flight (pi-web hasStreamingContent
    /// parity): the running/waiting phase row yields while content streams
    pub streaming_content: bool,
    /// 乐观发送的用户文本队列（FIFO）：只用于把 pi 回显的同文 user 消息
    /// 就地升级（去重）。排队发送（follow_up）一次可积多条，且回显往往
    /// 晚到（下一轮 turn 边界才emit message_start），所以是列表而非单值；
    /// 匹配也不看「是不是最后一条」——排队的回显前面必然已经堆了本轮的
    /// assistant 消息（2026-10-16 修：单值 + last() 口径下 steer/排队回显
    /// 必然重复成两条气泡）。`pin` = 发送帧的钉顶决定，随条目走到回显侧
    /// （[`PendingEcho`]）：打断投递的回显同样不翻页。
    /// 与 phase_waiting 解耦 —— 回显到达 ≠ agent 已应答，等待行不能被它掐掉。
    pub pending_echoes: Vec<PendingEcho>,
    /// 乐观发送的入是斜杠命令（pi-web isSlashCommandPrompt → running_command
    /// 相位）：等待行显示「执行扩展命令中...」而非「正在等待模型...」——
    /// 命令 handler 在跑（阻塞菜单/查询都算），与模型无关（#7 体验修正）。
    /// 生命期：optimistic_send 置位；真轮 AgentStart / handled 收场 /
    /// settled / abort / 发送失败 复位。
    pub phase_command: bool,
    /// pi 侧 steering/followUp 队列镜像（`queue_update` 全量快照）：「已排
    /// 队 N 条」状态行不再本地猜。仅显示用——abort 撤回的对账真值来自
    /// `clear_queue` response（pi 权威回传），不读这里。090 后 composer 消息
    /// 不再进 pi 队列，这里只剩 pif-ui 自动化 steer/follow_up 动作的条目。
    pub queued_steering: Vec<String>,
    pub queued_followups: Vec<String>,
    /// 090：PF 本地排队（queue 模式运行中的发送 + Ctrl+Enter 显式入队 +
    /// 远程插件端）。AgentSettled 逐条 flush，见 queue.rs。
    pub queued_inputs: Vec<QueuedInput>,
    /// 在途 flush 的命令 id（Prompt{None} 发出后等 response）：success =
    /// 摘掉队首；failure = pi 忙拒绝，放回队首等下一次 settled 重试。
    /// Some 期间卡片按钮禁用（条目正被取出派发，ZCode dispatch 态 parity）。
    pub flush_in_flight: Option<FlushInFlight>,
    /// 「立即/插话」打断槽：显式插入 = abort 当前
    /// 回复 + 条目进槽，本轮 aborted 的 AgentSettled 一到就由 flush 以新
    /// prompt 发出——模型立刻看到（此前走 pi steer 通道等注入点，纯文本
    /// 长回复没有边界，54s 故事讲完才被回应）。不渲染卡片：气泡即呈现。
    pub interrupt_pending: Option<QueuedInput>,
    /// 流已切断（abort 已发出）：管道里还在飞的旧轮残包（TextDelta/TextEnd/
    /// ThinkingDelta/ToolCallStart…）到达时，最后一条消息往往已经是乐观追
    /// 加的打断气泡（User）——`last_assistant` 若照常兜底推新 assistant 壳，
    /// 残包就在**气泡后面**长出旧内容，气泡视觉上「跳到 agent 输出上方」，
    /// 要等新轮事件归一才回位。置位期间残包并入最后
    /// 一条既有 assistant（ingest.rs `last_assistant`）；新轮 assistant 消息
    /// 到达 / AgentSettled 清除。
    pub stream_cut: bool,
    pub stream_started: Option<std::time::Instant>,
    pub agent_running: bool,
    /// 自动重试退避窗（AutoRetryStart..下一跳 AgentStart）：等待行文案在此
    /// 期间切「出错，Ns 后自动重试（第 x/max 次）」——文案只写 r.status 是
    /// 无渲染死字段（send.rs 模块注），用户唯一稳定可见的就是等待行。
    /// AgentStart（重试真跑起来）/ 轮末 / abort / 进程退出清除。
    pub retry_backoff: Option<RetryBackoff>,
    /// 模型流活跃窗（assistant message_start..message_end）：流看门狗只盯
    /// 这段——工具执行期的静默是常态（bash 跑几分钟无事件），不能误杀
    /// （031 卡死修复 2026-11-30，ZCode model_stream_stalled 对齐）。
    pub model_stream_active: bool,
    /// 最近一次 wire 事件到达时刻（on_event 入口盖章）：看门狗静默计量锚
    pub last_wire_activity: Option<std::time::Instant>,
    /// 首包等待起点（2026-12-16 novels 真机：glm-5.3-flash 高峰 TTFT ~40s，
    /// 界面空白无任何提示——流看门狗只盯流内，等首包阶段不设防）。
    /// AgentStart 装填 / MessageStart（首包到，流窗开）/ AgentSettled 清除。
    /// 等待行（phase_row）按它实时刻显黄字副行，45s 巡检一次性 Toast。
    pub ttft_started_at: Option<std::time::Instant>,
    /// TTFT Toast 已发旗标：巡检 3s 一拍，不锁会连发 15 条；首包/轮末复位。
    pub ttft_toast_fired: bool,
    /// 本轮已有工具开始执行：自动重发资格闸——工具跑过=可能有副作用，
    /// 重发会重复执行，只允许纯生成轮（从未到过工具阶段）自动重发
    pub turn_tool_ran: bool,
    /// 流看门狗装填的待重发文本：fire 时装填，AgentSettled 时重发一次
    pub stall_resend: Option<String>,
    /// 本用户动作链是否已用过自动重发（stall→resend→stall 防循环：
    /// 同一条 prompt 只自动重发一次，下次手动发送时复位）
    pub stall_resend_used: bool,
    /// 流看门狗留痕装填（2026-12-16 用户令）：fire 时写入黄字提示文案
    /// （区分已重发与否），AgentSettled 时写进本轮末条 aborted assistant
    /// 消息的 `stall_notice`（渲染层黄字框）；新轮 prompt 发出时清除防串轮
    pub stall_mark: Option<String>,
    /// 最近一次实际发出的用户 prompt 文本（optimistic_send 漏斗盖章，
    /// 斜杠命令不记）：看门狗自动重发的原料
    pub last_sent_prompt: Option<String>,
    /// 本轮结局（三色通知的红档）：**最后一条 assistant 消息**
    /// stopReason=="error"（模型/接口层错误），或 prompt 发送失败。
    /// 定义 = 「用户消息起、最后一条助手消息止」——每条 assistant 消息
    /// 覆盖这两个旗标（MessageEnd）、每条用户消息归零（MessageStart），
    /// 与转写区 final_error/final_truncated 同口径。**工具调用失败不算**
    /// （toolResult.isError 是 agent 工作过程的一部分，工具报错后 agent
    /// 照常自愈并答完——2026-10-12 实测：grep 未命中被误报红点）。
    /// AgentSettled 时随 TurnSettled 冒泡给订阅方（出错红点）。
    pub turn_error: bool,
    /// 本轮结局（黄档）：最后一条 assistant 消息 stopReason = length/aborted
    /// （输出上限截断 / 中止——非外部错误也非正常完成）
    pub turn_interrupted: bool,
    /// pi 侧车退出码（合成 ProcessExited 事件携带；进程死亡轮终时进状态行）
    exit_code: Option<i64>,
    /// wire 上无法识别的事件类型（按 type 去重留痕：新 pi 版本加事件的哨兵，
    /// 不再完全静默）
    unparsed_types: std::collections::HashSet<String>,
    pub status: String,
    /// 「其他」页提示音开关的运行时副本（app_settings.json `sound` 是真值
    /// 来源）：轮末提示音是 runtime 的职责——只有它知道自己这一轮何时结
    /// 束，Chat 拿不到这个时刻。开关变更时由 Chat 广播给全池。
    pub sound_on: bool,
    /// 轮末待响旗（Cell）：settle_turn 消费「本轮在飞」闩后置位，音色分流
    /// 却要问 Chat 的统一后台查询（[`Chat::session_has_background_work`]，
    /// runtime 无 Chat 视角）——旗由 TurnSettled 订阅方
    /// （pool/runtime_link）取走：有后台任务/子代理在跑 → 短促首拍；
    /// 全停 → 完整双音。Cell 因为订阅方只能 `read`（&SessionRuntime）。
    pub turn_sound_pending: std::cell::Cell<bool>,

    // ---- live session state ----
    pub state: Option<SessionState>,
    pub stats: Option<SessionStats>,
    pub branch_tree: Option<(Vec<TreeNode>, Option<String>)>,
    pub active_user_entry_ids: Vec<String>,
    pub pending_rename: bool,
    /// 手动压缩进行中（圆环弹窗按钮防连点；compact 响应清除）
    pub compacting: bool,
    /// fork 在飞：agent 回复下的「新分支」显示「创建中…」并禁用（pi-web
    /// forking parity），同时防连点发出第二个 fork
    pub forking: bool,
    /// fork 之前捕获的「原会话标题」（state.session_name，缺省取首条用户
    /// 消息前 50 字）。分支落地后用它命名新会话：原名截取 20 字。
    pub fork_source_title: Option<String>,
    pub commands: Vec<SlashCommand>,
    /// 系统提示词 + 已加载工具声明 + 分类明细（top panel / token 分析块）。
    /// 数据来自 transcript 的 `role:"system"` 消息（pi 0.86+），由
    /// pi_link::transcript::transcript_system replay 得出 —— pi-web 的
    /// System/Tools 面板同源。`None` = 尚未加载（无进程或消息还没回来）。
    pub sys: Option<pi_link::transcript::TranscriptSystem>,
    /// 压缩完成事件的内核估算（bd pi-flash-sdja）：compact response data
    /// 的 estimatedTokensAfter（与压缩 toast 同源同数），压缩后无新 LLM
    /// 响应期间的面板/圆环兜底——内核 getContextUsage 此窗口报 null，
    /// actual 又被截停在压缩卡之前。下一轮响应 actual 有值后自然失效
    /// （口径链首位），无需清理。
    pub post_compact_tokens: Option<u64>,
    /// transcript 系统消息的增量折算态（047-内存削减 P1-4：不再整表持有
    /// 原始 system 消息——数百 run 长会话曾累积 6~30MB 常驻）。live
    /// `message_start`（pi 每个 run 都先追加一条，实测 RPC 全量携带
    /// content/sections/toolsAdded）逐条 apply；get_messages 快照到达时
    /// 折算器整表重建。`sys` 由它 finish 得出 —— 新会话第一轮即可点亮
    /// 面板，不必等下一次 get_messages。
    sys_fold: Option<pi_link::transcript::TranscriptFold>,

    // ---- inputPanel (031) per-session state ----
    pub input: String,
    pub pending_images: Vec<crate::AttachedImage>,
    pub history: Vec<String>,
    pub history_ix: Option<usize>,
    pub thinking_override: Option<String>,
    /// model picked while the draft had no process yet (pi-web
    /// newSessionModelOverrideRef parity) — applied as a `--model` spawn flag.
    /// spawn 读 clone 不清账：手选要撑到首个 get_state（pi 冷启动窗口里
    /// 标签三段链靠它顶住），首个 state 到达时由 get_state 响应臂清零
    /// （state 即真值源，见 response.rs）。
    pub pending_model: Option<(String, String)>,
    /// 042：PF 默认模型（app-settings 五角星；Chat 在默认变化/建会话时
    /// 填充）。仅**全新 draft** spawn 时落 `--model`（`file` 为空）——重绑
    /// / 恢复的会话不强行切模型。用户手选（pending_model）优先于默认。
    pub default_model: Option<(String, String)>,
    /// tools preset id (configured/chat-only/read-only/default/full) —
    /// applied at spawn via CLI flags (RPC has no live tool switching)
    pub tools_preset: String,
    /// 会话级 MCP 显式集（2026-12-01 二段式 + 会话快照，AgentSpec.mcp 镜像）：
    /// `Some(list)` = 本会话生效集（任务配方，或普通会话内 MCP 菜单勾选的
    /// 结果）——spawn 写完整开关表快照传 `--mcp-config`（能强开全局关的
    /// server），名单外 enabled server 再用 `--exclude-tools mcp__<名>__*`
    /// 反向排除。`None` = 跟随全局默认（mcp.json `enabled`，spawn 不干预）。
    /// 任务 spawn 链路（run.rs）与会话内勾选（mcp_picker.rs）赋值；
    /// 「跟随全局默认」（mcp_picker_follow_global）复位为 None。
    pub session_mcp_servers: Option<Vec<String>>,
    /// 「full+」档的会话扩展集（`entry_source()` 字符串 = `-e` 参数）。
    /// 只在本档 spawn 时使用；切别的档不清空，切回来还是上次的选择。
    pub ext_sources: Vec<String>,
    /// 040：picker 在运行中确认的清单——下一轮 send_input 空闲时重绑生效
    pub(crate) pending_ext_sources: Option<Vec<String>>,
    /// 本次 spawn 实际挂上的台账挂载源（`session-ext.json` 里本会话名下、过了
    /// 注册过滤的 `-e` 路径；所有档位统一记录）。进程不活时无意义——配合
    /// `agent.session.is_some()` 判「活着且带着这条挂载」。用途：挂载通道的
    /// 存活判定（pf_plugin `runtime_has_mounts`）——台账里有 ≠ 进程带着：
    /// 挂载时会话忙 → 台账写了但进程没重启，ext 没装上；fn_bar 点击若只看
    /// 台账就早退，出码请求写进镜像无人消费（真机 2026-11-26：未绑定会话点
    /// 绑定几十秒不出码）。
    pub(crate) spawned_mounts: Vec<String>,
    /// 043：MCP 菜单/设置页改过 mcp.json——下一轮 send_input 空闲发送前
    /// 重绑生效。**无论运行与否都必须标记**：MCP 装载只在 pi 进程启动时
    /// 读 mcp.json（扩展加载期 + session_start），空闲但活着的进程永远不会
    /// 自己重读；「空闲 spawn 本就直接读盘」只对还没 spawn 的会话成立
    /// （真机 2026-11-03：空闲取消勾选 ghzw 后下一轮照旧挂载，根因即
    /// 此处旧注释误导出的 agent_running 守卫）。运行中由 rebind_pending
    /// 推迟，flag 不清。
    pub(crate) pending_mcp_reload: bool,
    /// 044-0：设置-子代理页模块开关翻转过——工具清单（`subagent`）是 spawn 参数，活着的 pi 进程不会自己重读。闲时
    /// 重绑前生效，运行中由 `rebind_pending` 推迟到下一轮发送。
    pub(crate) pending_subagents_reload: bool,
    /// 自动压缩开关（zi2s.5 /auto-compact）：pi 的 get_state 不回显该值
    /// （rpc-types.d.ts RpcSessionState 无此字段），本地跟踪；None = 默认开。
    pub(crate) auto_compaction: Option<bool>,

    // ---- `!` shell 命令（031）----
    /// rpc bash 在飞（pi isBashRunning 的客户端镜像；期间再发 bash 会被
    /// pi 拒绝，这里提前拦）
    pub bash_running: bool,
    /// bash response 关联的乐观消息下标（执行中增量就地追加；快照重建后
    /// 失效 → finalize 时校验角色，失配就补一张完成卡）
    pending_bash: Option<usize>,

    /// last user-visible activity (idle retire)
    pub last_activity: std::time::Instant,
    /// queued ext requests while not active (G+ surfaces a badge)；条目带
    /// 入队时刻（ExtPending）——退役闸按阻塞件时效放行（047-内存削减 P0-4）
    pub ext_queue: Vec<ExtPending>,
    /// 切走时收纳的在屏浮层（[`SessionOverlay`]）；None = 无寄存
    pub overlay_stash: Option<SessionOverlay>,
    /// 已提醒过「在等你回答」的阻塞请求 id（pi-web
    /// claimExtensionAttentionNotification parity：每请求只提醒一次）
    pub notified_ext_ids: std::collections::HashSet<String>,

    /// 034 状态带数据面：本会话 pi 侧 `ctx.ui.setStatus(key, text)` 的当前快照
    /// （到达序；渲染侧按 key 字母序排）。**per-runtime 而不是 Chat 级**：pi 在
    /// `resetExtensionUI()`（换会话/重载）里清扩展状态，PF 池子里每个 pi 进程
    /// 各持一份 —— 放 Chat 上会让切会话串味（上一会话的额度行跟到新会话）。
    /// 2026-11-29 呈现时限：条目带写入时刻，`EXT_STATUS_TTL` 内可见、到点直接
    /// 消失（无渐隐；数据面不摘——ext 的下一次写入/摘除才变）。持续刷新的
    /// 键写入即续命，刷新间隔 < TTL 恒常驻；一次性通知（bac）自然老去。
    pub ext_status: Vec<(String, String, std::time::Instant)>,

    /// 034 状态项到点唤醒排程（`arm_status_expiry` 的「最近到期单 timer」
    /// 记账；只排**未来**到期——过期条目留在数据面，排程认它就是 0 延迟
    /// busy 自旋，首版事故 app 卡死，2026-11-29）。
    pub status_expiry_scheduled: Option<std::time::Instant>,

    /// 031-1 计划模式（扩展是唯一事实源，这里只是 setStatus("pf-plan") 广播
    /// 的投影）：agent 是否处于计划态。工具集不做任何切换（裁决 2）。
    pub plan_enabled: bool,
    /// 031-1：挂起审批的计划正文（present_plan 广播 pending 字段携带；
    /// pi-flash-tahr 起非活跃到达时消费点也直写同值——广播时序不保证
    /// 先于 ToolExecutionStart，切回重水合要在位）。switch_to 兑现后
    /// take 清；ToolExecutionEnd 兜底清（裁决/流产都以工具结果落地）。
    pub plan_pending: Option<String>,
    /// 031-1 裁决 7 防哑弹：/plan 类扩展命令的在途回执（id, 乐观翻转前的
    /// 值）——disposition 非 handled（-e 装载失败，pi 把命令当普通消息发
    /// 给模型）时回滚乐观位 + toast；handled 时真值以广播为准。
    pub plan_cmd_inflight: Option<(String, bool)>,
    /// 031-1 草稿意图窗口：无进程（新会话草稿）时勾选的计划意图尚未同步
    /// 给扩展——spawn 后由 spawn_attached 补发 `/plan on|off`；期间广播里
    /// 与意图相反的值被忽略（防 session_start 的 false 覆盖用户勾选）。
    pub plan_sync_pending: bool,
    /// 034 R7 防哑弹：/pf-preset 命令的在途回执（id, 乐观翻转前的档位键）
    /// ——disposition 非 handled 时回滚 + toast；handled 时真值以广播为准。
    pub preset_cmd_inflight: Option<(String, String)>,
    /// 034 R7 草稿意图窗口：无进程时切的档位尚未同步给 gate 扩展——spawn
    /// 后由 spawn_attached 补发 `/pf-preset <key>`。
    pub preset_sync_pending: bool,
    /// 模型就地切换（session/model_switch.rs）的在途对账：`set_model` 被拒
    /// （"Model not found"）后改发 `/pf-model-switch p id`，等扩展广播。
    /// 字段 = (命令回执 id, 目标 provider, 目标 id)。到齐条件：prompt 回执
    /// disposition=handled **且** 收到匹配的 `pf-model-switch` 广播。
    /// 广播先到（handler 内 setStatus 先于 prompt 回执）→ 记 `Some(outcome)`
    /// 等回执；回执非 handled（扩展没挂，pi 把命令当普通消息）→ abort +
    /// 退回原路径。超时（[`crate::session::model_switch::BROADCAST_TIMEOUT`]）
    /// 同样退回原路径。
    pub model_switch_inflight: Option<crate::session::model_switch::InflightModelSwitch>,

    /// (下标, 点亮时刻) — 复制 pill 的「已复制」反馈（032 恢复）：下标对
    /// 用户栏是 msg_ix、对 agent 轮栏是轮头 start_ix（两者互不重叠）。
    /// `spawn_flash_clear` 1.5s 后清空。渲染侧经
    /// `copy_flash.is_some_and(...elapsed < 1500ms)` 判定 copied 态。
    pub copy_flash: Option<(usize, std::time::Instant)>,

    /// 013: jump target waiting for the message snapshot to land
    pub pending_locate: Option<(Option<i64>, String)>,

    /// 033 导航数据缓存（摘要 + 总结栏统计）：渲染层每帧读、消息变化才
    /// 重算（notify_list 置脏，nav_summary() 惰性重建）——语义上「一轮
    /// 一次」，不随渲染帧反复拼前缀/数块
    nav_cache: Option<std::rc::Rc<NavData>>,
    nav_dirty: bool,

    /// notify_list 节流门（2026-11-06 流式卡死修复 A2）：列内容类拍的最小
    /// 间隔（33ms ≈ 30fps 上限）。流式快模型 100+ delta/s 时每条全窗失效
    /// 会把前台队列塞满、输入饿死——间隔未到时置 pending，由 trailing
    /// timer 补一拍（事件停了最后一拍也能落地）。
    notify_last: Option<std::time::Instant>,
    notify_pending: bool,
}

impl SessionRuntime {
    /// 逐条收臂（live/快照入口）统一入口：面板 = 活跃状态镜像——
    /// snapshot_filter 同口径（空壳=清除、非空=恒单条、名单外不收）。
    pub(crate) fn record_custom_msg(&mut self, rec: crate::session::messages::CustomMsgRec) {
        self.custom_msgs.push(rec);
        self.custom_msgs =
            crate::session::messages::snapshot_filter(std::mem::take(&mut self.custom_msgs));
    }

    /// 打开期加载态硬上限（2026-12-10 用户令：加载时长不得超过 3s）。
    pub(crate) const OPEN_RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

    /// 从持久快照还原本会话 MCP 名单（完整开关表，选中 disabled:false）。
    /// 无快照/空表 → None（回落全局口径）；排序稳定使 spawn 侧
    /// enable/disable 拆分与日志可预期。
    fn restore_session_mcp(key: &str) -> Option<Vec<String>> {
        let path = pi_link::paths::session_mcp_config_file(key)?;
        let switches = pi_link::mcp::read_session_switches(&path);
        if switches.is_empty() {
            return None;
        }
        let mut list: Vec<String> = switches
            .into_iter()
            .filter(|(_, on)| *on)
            .map(|(name, _)| name)
            .collect();
        list.sort();
        Some(list)
    }

    pub(crate) fn new(key: String, cwd: PathBuf, file: Option<PathBuf>) -> Self {
        // 先取（key 随后被 move 进 Self）：见 session_mcp_servers 字段处注释。
        let restored_mcp = Self::restore_session_mcp(&key);
        // 会话级扩展清单：**绑定会话的独立数组**（用户定稿）。全局 settings
        // 启用集只在「新会话创建」时**复制**为初始清单（之后两者互不跟随，
        // 设置页改动不影响已存在的会话）；台账里存的是该会话自选的清单，
        // 重启/复接原样恢复。菜单勾选态只对齐这一份数组。
        let mut ext_sources = pi_link::session_ext::store_path()
            .map(|p| {
                let raw = pi_link::session_ext::read_for(&p, &key);
                // 090-10 版本层自愈：台账存的是含版本目录的绝对路径，插件
                // 升级后旧版本目录被删 → spawn 把死路径当 `-e` 传给 pi，扩展
                // 加载失败会让**整个进程退出**（绑定插件后重启会话起不来，ext
                // 无处安身，收发全哑）。重解析后变动了
                // 就回写台账，下一次 spawn 不再付这份 cost。
                let (healed, changed) = pi_link::session_ext::resolve_sources(&raw);
                if changed {
                    let _ = pi_link::session_ext::write_for(&p, &key, &healed);
                }
                healed
            })
            .unwrap_or_default();
        // 台账是混合通道：scheme 源 = 用户自选；路径型条目 = PF 插件挂载通道
        // （session_ext::is_mount_path），只归 spawn 前的台账 -e 段管，不进
        // ext_sources——否则胶囊计数 ≠ 勾选面板（真机 2026-10-31：勾 2 显 [3]）。
        // 台账没有 scheme 自选（空，或只剩路径条目——历史版本 attach 整表覆写
        // npm 清单的残留）→ 回落全局启用集
        if !ext_sources
            .iter()
            .any(|s| !pi_link::session_ext::is_mount_path(s))
        {
            ext_sources = pi_link::skills::enabled_package_sources();
        }
        // 停用/卸载插件的残留挂载源失效（tc6）：创建时 store 读入的清单只增
        // 不减，spawn 前按注册状态过滤（PF 扩展源不过问）
        {
            let ledger = pi_link::pf_plugins::load_ledger();
            ext_sources.retain(|src| spawn::ext_source_allowed(src, &ledger));
        }
        Self {
            key,
            cwd,
            file: file.clone(),
            disk_msg_count: 0,
            leaf_watch_in_flight: false,
            last_rpc_msg_count: None,
            disk_file_len: file
                .as_deref()
                .and_then(|f| std::fs::metadata(f).ok())
                .map(|m| m.len())
                .unwrap_or(0),
            agent: AgentSession::new(1),
            messages: Vec::new(),
            custom_msgs: Vec::new(),
            subagents: SubagentLedger::default(),
            messages_loaded: false,
            rpc_projected: false,
            rpc_ready: false,
            rpc_wait_started: None,
            rpc_wait_timeout: false,
            pager: ChatList::new(),
            collapsed: std::collections::HashMap::new(),
            observer: false,
            prewarm_only: false,
            branch_gen: 0,
            task_owned: false,
            session_type: None,
            phase_waiting: false,
            streaming_content: false,
            pending_echoes: Vec::new(),
            phase_command: false,
            queued_steering: Vec::new(),
            queued_followups: Vec::new(),
            queued_inputs: Vec::new(),
            flush_in_flight: None,
            interrupt_pending: None,
            stream_cut: false,
            stream_started: None,
            retry_backoff: None,
            agent_running: false,
            model_stream_active: false,
            last_wire_activity: None,
            ttft_started_at: None,
            ttft_toast_fired: false,
            turn_tool_ran: false,
            stall_resend: None,
            stall_resend_used: false,
            stall_mark: None,
            last_sent_prompt: None,
            turn_error: false,
            turn_interrupted: false,
            exit_code: None,
            unparsed_types: std::collections::HashSet::new(),
            status: String::new(),
            sound_on: crate::services::workspace::load_sound_pref(),
            turn_sound_pending: std::cell::Cell::new(false),
            state: None,
            stats: None,
            branch_tree: None,
            active_user_entry_ids: Vec::new(),
            pending_rename: false,
            compacting: false,
            forking: false,
            fork_source_title: None,
            commands: Vec::new(),
            sys: None,
            post_compact_tokens: None,
            sys_fold: None,
            input: String::new(),
            pending_images: Vec::new(),
            history: Vec::new(),
            history_ix: None,
            thinking_override: None,
            pending_model: None,
            default_model: None,
            // 默认档 = full+（full 内置 + 会话扩展清单）；旧 pi-web 的
            // "configured"（什么都不发、让 pi 自己算）已按 034 决定移除
            tools_preset: "custom".into(),
            // 快照恢复（pi-flash-8krp 后续）：镜像是内存态，PF 重启清零后
            // resume 会话 spawn 不带 --mcp-config，MCP 挂载与胶囊计数双丢
            // （真机：picker 勾态读持久快照显示 1/2，胶囊回落全局计数 [0]）。
            // 快照自描述（选中/未选中全列），直接还原名单；草稿/任务会话
            // 无快照 → None（任务配方在 tasks/run.rs 覆盖）。
            session_mcp_servers: restored_mcp,
            ext_sources,
            pending_ext_sources: None,
            spawned_mounts: Vec::new(),
            pending_mcp_reload: false,
            pending_subagents_reload: false,
            auto_compaction: None,
            bash_running: false,
            pending_bash: None,
            last_activity: std::time::Instant::now(),
            ext_queue: Vec::new(),
            overlay_stash: None,
            notified_ext_ids: std::collections::HashSet::new(),
            ext_status: Vec::new(),
            status_expiry_scheduled: None,
            plan_enabled: false,
            plan_pending: None,
            plan_cmd_inflight: None,
            plan_sync_pending: false,
            preset_cmd_inflight: None,
            preset_sync_pending: false,
            model_switch_inflight: None,

            pending_locate: None,

            nav_cache: None,
            nav_dirty: true,
            copy_flash: None,
            notify_last: None,
            notify_pending: false,
        }
    }

    /// Kill the process but keep everything else (idle retire / soft drop).
    pub(crate) fn shutdown_process(&mut self) {
        // 048 P3 retire 平移：共车会话退役 = dispose 会话实例（进程留给
        // 同车其他会话；N=0 不杀进程）。Solo 路径 session=None 的 Drop kill
        // 语义不变；再激活走 spawn 分叉重建（--session 复接恢复上下文，
        // 与现状 retire→respawn 等价）。close 是 fire-and-forget：表摘除
        // 由 demux SessionClosed 回执驱动；紧随的 respawn 同 sid 建连在
        // 池层幂等重建里等表摘除。
        if pi_link::dev_flags::enabled("multiplex_pool")
            && let Some(s) = self.agent.session.take()
        {
            if let Err(e) = s.session_close_pooled() {
                pi_link::client::ext_trace(&format!("[multiplex-pool] retire close sid err: {e}"));
            }
        }
        self.agent.session = None;
        self.spawned_mounts.clear();
        // 进程即刻不在：跑动标志就地复位。pump 退出事件可能永不到达（渠道
        // 已死 / 事件泵先被回收），留着 true 会让状态槽的旋转圈常亮。
        self.agent_running = false;
        self.phase_waiting = false;
        self.phase_command = false;
        self.stream_started = None;
        self.model_stream_active = false;
        self.ttft_started_at = None;
        self.ttft_toast_fired = false;
        self.stall_resend = None;
        if let Some(s) = self.state.as_mut() {
            s.is_streaming = false;
        }
    }

    pub(crate) fn model_label_text(&self) -> String {
        self.state
            .as_ref()
            .and_then(|s| s.model_label())
            .unwrap_or_else(|| "pi".to_string())
    }

    pub(crate) fn touch(&mut self) {
        self.last_activity = std::time::Instant::now();
    }

    /// RPC 就绪落定（response 臂 get_state 成功 / 3s 闸）：加载态散去。
    /// 幂等；计时起点清零。
    pub(crate) fn mark_rpc_ready(&mut self, cx: &mut Context<Self>) {
        if self.rpc_ready && self.rpc_wait_started.is_none() {
            return;
        }
        self.rpc_ready = true;
        self.rpc_wait_started = None;
        cx.emit(SessionEvent::Changed);
    }

    /// 打开期加载态是否应散去：RPC 就绪，或 3s 硬闸到点。
    pub(crate) fn open_settled(&self) -> bool {
        self.rpc_ready || self.rpc_wait_timeout
    }

    /// 进入打开窗口（`open_session` 建 runtime 时调）：加载页从这一刻直出，
    /// 直到 RPC 就绪或 3s 硬闸。
    pub(crate) fn begin_open_wait(&mut self) {
        self.rpc_wait_started = Some(std::time::Instant::now());
    }

    /// 打开窗口是否可见（加载页据此直出，2026-12-10 用户令「会话打开直接给
    /// 加载动画，但加载时长不得超过 3s」）：显式置位 + 未散去 + 未过硬上限。
    /// 上限写进判据——即便 3s 闸的 timer 没赶上，任何一次重绘都会散去。
    pub(crate) fn open_loading(&self) -> bool {
        match self.rpc_wait_started {
            Some(t0) => !self.open_settled() && t0.elapsed() < Self::OPEN_RPC_TIMEOUT,
            None => false,
        }
    }

    /// 探针（automation snapshot）：（消息条数，system 折算态有/无 0|1）——
    /// 退役回收的前后对照用。
    pub(crate) fn mem_probe(&self) -> (usize, usize) {
        (self.messages.len(), usize::from(self.sys_fold.is_some()))
    }

    pub(crate) fn refresh_state(&self) {
        if let Some(session) = &self.agent.session {
            let _ = session.send(&Command::GetState);
            let _ = session.send(&Command::GetSessionStats);
            let _ = session.send(&Command::GetCommands);
            let _ = session.send(&Command::GetAvailableModels);
        }
    }

    /// Attach the event pump for a freshly spawned receiver. Callers pass
    /// the epoch they just created — reading the entity here would be a
    /// re-entrant borrow (we are typically inside `rt.update`).
    pub(crate) fn attach_pump(
        _this: &Entity<Self>,
        rx: UnboundedReceiver<Event>,
        epoch: u64,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |weak, cx| {
            pump::consume_runtime_events(weak, cx, rx, epoch).await;
        })
        .detach();
    }

    /// spawn pi 进程并挂事件泵；失败写 `status` 并 notify，返回 false。
    /// 「工具预设/MCP 重绑」与「草稿懒 spawn」共用此内核。
    fn spawn_attached(&mut self, cx: &mut Context<Self>) -> bool {
        let this = cx.entity();
        match self.spawn() {
            Some(rx) => {
                // 新进程队列必为空：换绑/重 spawn 后镜像不得残留旧进程的
                // 队列快照（queue_update 只在变动时发，残留会一直错下去）
                self.queued_steering.clear();
                self.queued_followups.clear();
                // 034：扩展状态同理——旧 pi 进程的 setStatus 快照随进程作废，
                // 新进程重新发（否则 /reload、空闲回收重建后带子上挂旧文案）
                self.ext_status.clear();
                self.status_expiry_scheduled = None; // 快照随进程作废，到点唤醒一并歇
                // 打开期加载态（2026-12-10）：重绑后旧 state 仍是可用真值，
                // **不清** rpc_ready——否则换模型/切档会让转圈重现。只有从未
                // 拿到过 state（首次 spawn 失败后重试）才保持未就绪
                if self.state.is_none() {
                    self.rpc_ready = false;
                }
                // 031-1：计划态投影——plan_enabled **不清**：草稿期它是用户
                // 勾选的意图（spawn 后由此同步扩展），活会话它是投影（新进
                // 程 session_start 广播会立刻校正）；挂起裁决正文与在途回执
                // 属于旧进程，照旧作废。
                self.plan_pending = None;
                self.plan_cmd_inflight = None;
                // 031-1：草稿期勾选的意图在此兑现——同步命令**先于**用户首
                // 条消息入 pi stdin（spawn 返回后才发 prompt），闸门从第一
                // 轮就生效；真值由同步命令的广播回填（plan_sync_pending 清零）。
                if self.plan_enabled && self.plan_sync_pending {
                    let _ = self.rpc(&pi_link::protocol::Command::Prompt {
                        message: if self.plan_enabled {
                            "/plan on"
                        } else {
                            "/plan off"
                        }
                        .into(),
                        images: Vec::new(),
                        streaming_behavior: None,
                    });
                    self.plan_sync_pending = false;
                }
                // 034 R7：草稿期切的档位在此兑现——同理先于用户首条消息。
                // 活会话（非草稿）不走这里：gate 的 session_start 从 custom
                // entry 恢复档位并广播，PF 的 tools_preset 以广播为准
                // （重启后 runtime 默认 custom，会话里存的可能是只读）。
                self.preset_cmd_inflight = None;
                // 模型切换在途对账随进程作废：新进程按 --model/pending_model 兑现
                self.model_switch_inflight = None;
                if self.preset_sync_pending {
                    let key = self.tools_preset.clone();
                    let _ = self.rpc(&pi_link::protocol::Command::Prompt {
                        message: format!("/pf-preset {key}"),
                        images: Vec::new(),
                        streaming_behavior: None,
                    });
                    self.preset_sync_pending = false;
                }
                let epoch = self.agent.epoch;
                Self::attach_pump(&this, rx, epoch, cx);
                true
            }
            None => {
                self.status = tr("status.disconnected").into();
                cx.notify();
                false
            }
        }
    }

    /// 草稿懒 spawn（pi-web ensureNewSession parity）：还没有 pi 进程时
    /// spawn + attach_pump + 拉初始状态。失败返回 false（调用方提前 return）。
    pub(crate) fn ensure_spawned(&mut self, cx: &mut Context<Self>) -> bool {
        // 观察窗无输入通道，发送链不会走到这；防御性拦截（never spawn）
        if self.observer {
            return false;
        }
        if self.agent.session.is_some() {
            return true;
        }
        if !self.spawn_attached(cx) {
            return false;
        }
        // state/stats/commands/models；文件绑定的 ping 由 AgentEnd 的
        // refresh_state 补（首轮之前会话文件还不存在）
        self.refresh_state();
        true
    }

    /// 启动期预热共车池（2026-12-10）：按「当前 cwd 的新草稿」走一遍
    /// [`Self::spawn`] 的**完整装配**（工具预设配方 + all-sessions 挂载 +
    /// 计划/会话类型/任务扩展 + 宿主托管扩展 + env 注入），算出的池键与
    /// 首个真实草稿会话**完全一致**（同一段代码 = 不会漂移），然后拉起
    /// 池进程并**深度预热**（mux 侧同清单跑一次 ModelRuntime 首建 + 扩展
    /// 装载，不建会话、不跑 session_start）。调用方放后台线程（装配读盘 +
    /// 首次扩展装载 2.5~2.8s 都是重活，禁上主线程——铁律）。
    ///
    /// 门：dev-flag `pool_prewarm`（默认开）∧ `multiplex_pool`（预热对 solo
    /// 路径无意义）。幂等：进程已就绪时 `ensure_ready` 立即返回；已暖过的
    /// 池再预热只付稳态价（同清单第二次 ~0.1s）。
    pub(crate) fn prewarm_pool(cwd: &Path) {
        if !pi_link::dev_flags::enabled("multiplex_pool")
            || !pi_link::dev_flags::enabled("pool_prewarm")
        {
            return;
        }
        let mut rt = Self::new("prewarm".into(), cwd.to_path_buf(), None);
        rt.prewarm_only = true;
        let _ = rt.spawn();
    }
}

impl EventEmitter<SessionEvent> for SessionRuntime {}

// placeholder Render so the entity can exist before the view wires up
impl Render for SessionRuntime {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
    }
}

// ---------------------------------------------------------------------------
// migrated from Chat (main.rs) — session-local behavior
// ---------------------------------------------------------------------------

mod actions;
mod bash;
mod events;
mod ingest;
mod nav;
mod pump;
mod queue;
mod response;
mod send;
mod spawn;
mod stall;
mod stream;
mod subagents;
mod types;

pub(crate) use stall::MODEL_TTFT_STALL_MS;
pub(crate) use subagents::{
    ChildStatus, SubagentCall, SubagentLedger, classify_block, dispatch_labels, is_subagent_tool,
};
pub(crate) use types::{
    FlushInFlight, NavData, PendingEcho, QueuedInput, SessionEvent, TurnSummary,
};

/// 034 状态带可见项（纯函数便于测试）：非空 + 窗内（`now` − 写入时刻 < `ttl`）。
/// 渲染（`footer_bar::bar`）与自动化快照（`automation/snapshot/runtime.rs`）
/// 共用同一口径；保到达序（排序是各消费侧自己的事）。
pub(crate) fn ext_status_visible(
    items: &[(String, String, std::time::Instant)],
    now: std::time::Instant,
    ttl: std::time::Duration,
) -> Vec<(String, String)> {
    items
        .iter()
        .filter(|(_, text, at)| !text.is_empty() && now.duration_since(*at) < ttl)
        .map(|(key, text, _)| (key.clone(), text.clone()))
        .collect()
}

/// 034 到点唤醒的下一次排程时刻（纯函数）：只认**未到期**条目的最早
/// `写入 + ttl`。过期条目留在数据面（ext 摘除才走），不滤掉会让 min(at+ttl)
/// 永远落在过去 → 0 延迟 timer → 醒来→notify→重排→……busy 自旋（首版
/// 事故：app 卡死，2026-11-29）。返回 None = 无未来到期，不排程。
pub(crate) fn next_status_expiry(
    items: &[(String, String, std::time::Instant)],
    now: std::time::Instant,
    ttl: std::time::Duration,
) -> Option<std::time::Instant> {
    items
        .iter()
        .filter(|(_, _, at)| *at + ttl > now)
        .map(|(_, _, at)| *at + ttl)
        .min()
}

#[cfg(test)]
mod all_sessions_mounts_tests;
#[cfg(test)]
mod binding_guard_tests;
#[cfg(test)]
mod custom_msg_tests;
#[cfg(test)]
mod ext_queue_ttl_tests;
#[cfg(test)]
mod ext_source_registered_tests;
#[cfg(test)]
mod ext_status_ttl_tests;
#[cfg(test)]
mod leaf_repair_tests;
#[cfg(test)]
mod model_switch_tests;
#[cfg(test)]
mod open_loading_tests;
#[cfg(test)]
mod pending_model_tests;
#[cfg(test)]
mod pin_regression_tests;
#[cfg(test)]
mod retire_touch_tests;
#[cfg(test)]
mod turn_outcome_tests;
