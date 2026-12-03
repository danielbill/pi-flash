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

/** 前台慢命令统一阈值（25s）——一值管两道闸：sleep-guard 的 `sleep N` 拦截、
 *  bash 显式 timeout 钳制（`evaluateForegroundTimeout`），并与 run_async 的
 *  description/guideline 同源。教训同 zcode（095-1 §4.5）：拦截阈值与模型
 *  引导必须读同一个常量，否则模型看到的和实际被拦的会漂移。 */
export const FOREGROUND_SLEEP_MIN_SECONDS = 25;

/** run_async 未传 timeoutMs 时的默认硬上限：任务必然结算、退出通知必然到达
 *  （pi-flash-6bxp：永不退出的命令此前会无限 running 且零信号）。 */
export const DEFAULT_TIMEOUT_MS = 10 * 60_000;
