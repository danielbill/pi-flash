/**
 * pf-taskrunner 常量。**所有跨文件共享的数字只在这里写一次**。
 *
 * `FOREGROUND_SLEEP_MIN_SECONDS` 是本文件里唯一带「教训」的常量：095-1 §4.5
 * 层④（zcode 实证）——拦截阈值与 `run_async` 描述必须读同一个常量，否则模型
 * 看到的引导和实际拦截会漂移（zcode 为此专门把 `bash-prompt.ts` 与
 * `bash-semantics.ts` 绑到 `FOREGROUND_SLEEP_MIN_SECONDS` 上）。
 */

/** 台账文件名后缀：`<session 主名>.tasks.jsonl`（与 pi-link `paths` 侧同规则）。 */
export const LEDGER_SUFFIX = ".tasks.jsonl";

/** 输出目录后缀：`<session 主名>.tasks/`（每个任务一个 `<taskId>.out`）。 */
export const OUTPUT_DIR_SUFFIX = ".tasks";

/** 读输出尾巴的硬上限：内部 tail 摘要单次最多读的字节（大产出走文件，不进上下文）。 */
export const OUTPUT_TAIL_MAX_BYTES = 256 * 1024;

/** 结算/延长唤醒消息附带的输出尾巴行数与字节上限（2026-12-19：直接回 50 行，
 * 模型不用再发起 sleep+tail / read 轮询，超时唤醒也能凭尾巴判断卡死还是继续等）。 */
export const RECEIPT_TAIL_LINES = 50;
export const RECEIPT_TAIL_MAX_BYTES = 64 * 1024;

/** 运行中任务输出查看间隔锁（2026-12-19 用户拍板）：同一任务首次查看放行，
 * 之后每隔 1 分钟才再放行一次；间隔不外露给模型（禁止文案不写秒数）。 */
export const OUTPUT_VIEW_LOCK_MS = 60_000;

/** 运行中 `updated` 行的最小落盘间隔（签名去重之上再压一层，台账恒 KB 级）。 */
export const UPDATED_MIN_INTERVAL_MS = 2000;

/** 软预估到点的**防抖宽限**（2026-12-13 会话 01a26fa9 实测拍板：3s）。
 *
 *  病根：`sleep 15` 实跑 15.1s、until 循环实跑 26.2s——退出开销（定时器精度
 *  ~16ms + 进程退出/事件传递几百 ms）让任务几乎总在预估过期**之后**零点几秒
 *  才结算，延长唤醒变成了纯噪音（各浪费一轮唤醒 + 一条「auto-extended」提示）。
 *
 *  规则：预估到点先静默宽限 3s，期间 exit → 按正常完成结算（只发完成通知，
 *  无延长唤醒）；宽限结束仍活着 → 才走「延长 + 唤醒」。防抖只覆盖退出开销
 *  （常数级 ~1s），**不覆盖预估烂**（循环累积误差等，仍会收到提醒去修正）。
 *  防抖不按比例放大的理由：预估差 4s 的任务也被静默放行等于奖励懒估算。
 *  代价：真卡死的发现晚 3s，可忽略。硬杀路径（hard == soft）不宽限——「到点
 *  必须死」语义不变。测试经构造器 `extensionGraceMs` 注入 0 缩短等待。 */
export const EXTENSION_GRACE_MS = 3000;

/** settled 行超过此数就轮转（未终态行搬运到新文件头）。 */
export const SETTLED_ROTATE_CAP = 200;

/** `bash_bg_task` list 单次最多回多少行（防模型一次拉爆上下文；只回最近 N 条）。 */
export const MAX_QUERY_ROWS = 20;

/** 前台 `bash` 阻塞预算（**默认 15s**）。
 *  演进：先对齐 zcode 的 **assistant-mode blocking budget**（`bash-model-content.ts:13`
 *  `ASSISTANT_BLOCKING_BUDGET_MS = 15_000`），再收到 **5s**；2026-12-06 真机体感
 *  复盘（「测试/构建常 6–12s，5s 几乎每次都要多一轮往返」）后用户两轮拍板收敛为
 *  **两档制**：缺省 = 15s 前台等待；`to_async_timer: 0` = 不等，派发即转后台
 *  （显式异步声明，zcode `run_in_background` 收编进同一参数，避免双出口误选）。
 *
 *  三个数各司其职，别混：
 *  - 10s = **助手这一轮愿意被 bash 占住的时间**（本常量，上限 20s）。zcode 的定位
 *    就是「主会话必须始终可响应」：超过窗口不算失败，而是转后台 + 唤醒。
 *  - 120s = zcode `DEFAULT_BASH_TIMEOUT_MS`，那是 **bash 自己的 timeout 缺省值**
 *    （`bash-timeout-policy.ts:7`），在纯 CLI 里是「前台杀/转后台」的 deadline；
 *    我们不再拿它当阻塞窗口——否则一条 5 分钟命令白占 turn 两分钟。
 *  - 600s = `DEFAULT_TASK_TIMEOUT_SECONDS`，**未声明 timeout 时的默认总时长**
 *    （pi-flash-6bxp：任务必然结算、退出通知必然到达）。2026-12-13 软预估后它多
 *    一个身份：**自动延长的目标硬顶**——声明值比它小时，到点先延到这里并唤醒
 *    一次（只延不缩、只延一次）。
 *  - 7200s = `MAX_TASK_TIMEOUT_SECONDS`，**任务总时长的绝对锅盖**（2026-12-09 拍板，
 *    顶替旧 600s 锅盖）：声明 timeout 就按声明走（`timeout: 3600` = 一小时），超过
 *    7200s 才钳到这里，到点杀整棵进程树 + 结算通知；它跟上面的阻塞窗口是两回事。
 *  - 25s = `FOREGROUND_SLEEP_MIN_SECONDS`，只作用于 `sleep` 命令的拦截。
 *
 *  pi 没有「超时转后台」（zcode `bash.ts:239` `mode:"auto_on_timeout"`），只有
 *  两种结局：阻塞到底，或到点被杀（活白干）。所以本仓把 bash 接管过来自己做转后台
 *  （`bash-override.ts`）。 */
export const FOREGROUND_BUDGET_SECONDS = 15;

/** `to_async_timer` 的档位：**0 = 直接异步**（不等前台、派发即转后台）；缺省或
 *  任何非 0 值都按默认 15s 等待——只有两档，没有连续区间（2026-12-06 用户拍板
 *  「不是 [0,15]，是 0 和 15，15 是默认值」）。 */
export const TO_ASYNC_TIMER_IMMEDIATE_SECONDS = 0;

/** 前台等待预算（毫秒）——与上面同源，唯一真源。 */
export const FOREGROUND_BUDGET_MS = FOREGROUND_BUDGET_SECONDS * 1000;

// 2026-12-06 终版：上面这个数**不再是拦截阈值**，而是真实等待上限——
// `bash-override.ts` 接管内置 bash，到点把命令转后台（进程不死、输出继续落盘）
// 并立刻把 turn 还给模型，等价于 zcode `mode:"auto_on_timeout"`。参数级预算闸
// 已删：闸只能拦「声明」，模型不写 timeout 就绕过；只有接管执行权才算数。

/** 前台 sleep 拦截阈值（25s）——与 sleep 闸的拒绝文案同源（run_async 已删）。
 *  2026-12-06 复盘：zcode 的 25s **只作用于 `sleep` 命令**（它从不拦 timeout
 *  参数，只做 min(输入||120s,600s) 钳制 + 超时转后台）。本仓曾把它误套到
 *  `bash` 的显式 timeout 上（timeout>25 也拦），既误伤 `cargo test`+timeout:120
 *  这类正当用法，也是「模型退守写 timeout:15」的数学源头；该闸已删。 */
export const FOREGROUND_SLEEP_MIN_SECONDS = 25;

/** 任务总时长**默认值**（600s）——未声明 timeout 时兜底（pi-flash-6bxp：永不退出
 *  的命令此前会无限 running 且零信号；任务必然结算、退出通知必然到达）。 */
export const DEFAULT_TASK_TIMEOUT_SECONDS = 600;

/** 任务总时长默认值（毫秒）。 */
export const DEFAULT_TASK_TIMEOUT_MS = DEFAULT_TASK_TIMEOUT_SECONDS * 1000;

/** 任务总时长**绝对上限**（7200s = 2h，2026-12-09 拍板，顶替旧 600s 锅盖/zcode
 *  `DEFAULT_BASH_MAX_TIMEOUT_MS`）：模型声明 `timeout` 就按声明走（3600 = 一小时），
 *  只有超过 7200s 才被钳到这里——到点杀整棵进程树 + 结算通知（状态 `killed`，
 *  通知必达）。 */
export const MAX_TASK_TIMEOUT_SECONDS = 7200;

/** 任务总时长绝对上限（毫秒）。 */
export const MAX_TASK_TIMEOUT_MS = MAX_TASK_TIMEOUT_SECONDS * 1000;
