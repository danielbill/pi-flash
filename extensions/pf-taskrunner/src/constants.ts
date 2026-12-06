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

/** 运行中 `updated` 行的最小落盘间隔（签名去重之上再压一层，台账恒 KB 级）。 */
export const UPDATED_MIN_INTERVAL_MS = 2000;

/** settled 行超过此数就轮转（未终态行搬运到新文件头）。 */
export const SETTLED_ROTATE_CAP = 200;

/** `query_tasks` 单次最多回多少行（防模型一次拉爆上下文；只回最近 N 条）。 */
export const MAX_QUERY_ROWS = 20;

/** 前台 `bash` 阻塞预算（120s）——取自 zcode `DEFAULT_BASH_TIMEOUT_MS`
 *  （`bash-timeout-policy.ts`）：它既是缺省 timeout，也是 `auto_on_timeout` 的
 *  转后台时刻。**与 `FOREGROUND_SLEEP_MIN_SECONDS`（25s）是两个不同的数**：
 *  25s 是 zcode 拦前台 sleep 的口径，只作用于 sleep 命令；120s 才是预算。
 *
 *  pi 没有「超时转后台」（zcode `bash.ts:239` `mode:"auto_on_timeout"`），只有
 *  两种结局：阻塞到底，或到点被杀（活白干）。所以本仓把 bash 接管过来自己做转后台
 *  （`bash-override.ts`）——即 zcode auto_on_timeout 在 pi 上的等价物。 */
export const FOREGROUND_BUDGET_SECONDS = 120;

/** 前台等待预算（毫秒）——与上面同源，唯一真源。 */
export const FOREGROUND_BUDGET_MS = FOREGROUND_BUDGET_SECONDS * 1000;

// 2026-12-06 终版：上面这个数**不再是拦截阈值**，而是真实等待上限——
// `bash-override.ts` 接管内置 bash，到点把命令转后台（进程不死、输出继续落盘）
// 并立刻把 turn 还给模型，等价于 zcode `mode:"auto_on_timeout"`。参数级预算闸
// 已删：闸只能拦「声明」，模型不写 timeout 就绕过；只有接管执行权才算数。

/** 前台 sleep 拦截阈值（25s）——与 run_async 的 description/guideline 同源。
 *  2026-12-06 复盘：zcode 的 25s **只作用于 `sleep` 命令**（它从不拦 timeout
 *  参数，只做 min(输入||120s,600s) 钳制 + 超时转后台）。本仓曾把它误套到
 *  `bash` 的显式 timeout 上（timeout>25 也拦），既误伤 `cargo test`+timeout:120
 *  这类正当用法，也是「模型退守写 timeout:15」的数学源头；该闸已删。 */
export const FOREGROUND_SLEEP_MIN_SECONDS = 25;

/** run_async 未传 timeoutMs 时的默认硬上限：任务必然结算、退出通知必然到达
 *  （pi-flash-6bxp：永不退出的命令此前会无限 running 且零信号）。 */
export const DEFAULT_TIMEOUT_MS = 10 * 60_000;
