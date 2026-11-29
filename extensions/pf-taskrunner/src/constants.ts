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

/** 读输出尾巴的硬上限：单次回给模型的字节数（大产出走文件，不进上下文）。 */
export const OUTPUT_TAIL_MAX_BYTES = 256 * 1024;

/** `read_task_output` 未指定 tailBytes 时的默认值。 */
export const READ_TAIL_DEFAULT_BYTES = 64 * 1024;

/** 运行中 `updated` 行的最小落盘间隔（签名去重之上再压一层，台账恒 KB 级）。 */
export const UPDATED_MIN_INTERVAL_MS = 2000;

/** settled 行超过此数就轮转（未终态行搬运到新文件头）。 */
export const SETTLED_ROTATE_CAP = 200;

/** `query_tasks` 单次最多回多少行（防模型一次拉爆上下文）。 */
export const MAX_QUERY_ROWS = 50;

/** 前台 `sleep N`（N ≥ 25s）拦截阈值——T2 的 sleep 守卫与工具描述共用。 */
export const FOREGROUND_SLEEP_MIN_SECONDS = 25;
