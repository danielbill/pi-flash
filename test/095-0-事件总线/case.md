# 095-0 事件总线与完成唤醒：A 阶段（总线 + 唤醒器）验收

> bead `pi-flash-gpg4` ｜ 2026-11-29 ｜ 模块：095-0-A（`services/eventbus/` + `session/pool/wake.rs`）

## 范围与已知边界

A 阶段交付的是**管道**，不是"任务系统"：总线（幂等 / TTL / 500ms 合批）+
唤醒器三分支 + 首批两个事件源 S1 / S2 + 退役豁免闸。**首个真实"注入型"生产者
是 095-1 的 S7（`tasks.jsonl` watcher）**，所以本阶段：

- 合批窗口、TTL 丢弃、eventId 幂等、三分支路由判定 —— 由 Rust 单测钉死（确定性强）；
- S1 / S2 两条真实链路 —— 真机可观测（`[wake]` 台账行 + `PI_FLASH_PERF` 计时）；
- 注入 / 重开两条分支的**端到端**（真被 pi 吃到、退役后真被秒开重开）——
  随 095-1-T2 落地补跑，本阶段只有路由单测，不做假生产者。

## 用例

### T1 单元层（`cargo test -p app --bin pi-flash`）

| 用例 | 钉住什么 |
|---|---|
| `eventbus::tests::expire_drops_ttl_expired_only` | TTL 从 `created` 算；无 TTL 永不过期；传旧 `now` 不误杀 |
| `eventbus::tests::dedupe_is_idempotent_within_ttl_and_reopens_after` | 同 eventId 60s 内只放行首发；窗口外重新放行 |
| `eventbus::tests::group_merges_same_target_keeping_order` | 同目标合批、首见顺序、广播（`None`）合成一条 |
| `eventbus::tests::pipeline_batches_dedupes_and_expires` | 端到端线程链：投 4 条（1 重幂等 + 1 过期）→ 出队 1 批 2 条 |
| `eventbus::envelope::tests::*` | 注入正文只带定位信息（`[PF 事件|kind|id] detail]`），不带 payload |
| `wake::tests::in_pool_with_process_injects` | 在池 + 有进程 + Wake → Inject |
| `wake::tests::observer_and_processless_are_silent` | observer / 无进程 → Silent（不注入，第二驱动防线） |
| `wake::tests::retired_member_reopens_but_stranger_does_not` | 曾是池成员 → Reopen；陌生目标 → Missing（永不为外部路径 spawn） |
| `wake::tests::refresh_never_spawns_a_process` | Refresh 只刷新在池会话，绝不为刷新开进程 |
| `wake::tests::gen_fencing_is_monotonic` | fencing 语义（C 阶段接线前的纯函数） |
| `external_append::tests::*` | 只认 `.jsonl` 本体（临时文件/`.bak`/目录不惊动）；sig 随内容变 |

### T2 S1 链路（任务结算 → 总线广播）

前置：dev-flag `auto_tasks` 开（默认开），建一个每分钟任务。

1. 任务页对该任务点【立即运行】，等它跑完；
2. 断言日志出现一行台账：`[wake] t=<ms> broadcast kind=s1.task_settle target=None events=1 first=s1.task_settle:<origin>:<key>:<ok|failed>`；
3. 断言任务页运行记录照常刷新（S1 不改变 046 原有链路，只是旁路广播）；
4. `PI_FLASH_PERF=1` 起进程时，唤醒路径打印 `[perf] eventbus.wake: +<µs>`（只在真有批次的一跳出现）。

### T3 S2 链路（外部会话追加 → 刷新）

前置：打开一个池内**空闲**会话（记下其 `.jsonl` 路径），PF 不要对该会话发消息。

1. 外部（另一终端）向该会话文件追加一行合法 JSON entry：
   `printf '\n' >> <session>.jsonl`（长度变化即可，内容不必合法——刷新只看 sig）；
2. 1s 内断言日志：`[wake] ... refresh kind=s2.external_append target=<path> events=1`；
3. 断言该会话内容区未被打断、无新气泡（Refresh 不注入文本）；
4. 重复同一写入（长度再变）→ 再出现一行 refresh；**同一次写入被 watcher 拆成多个事件 → 只出 1 行**（1s 脏集合并）；
5. watcher 起不来（如 `~/.pi/agent/sessions` 不可读）时退回 3s 轮询：kill 掉 `pf-evt-s2` 线程不可能，改为在无 sessions 目录的 `PI_FLASH_DIR` 下起进程 → 走轮询分支，行为与旧版一致（本项为代码检视项）。

### T4 退役豁免闸（代码 + 单测级）

A 阶段无注入型生产者，端到端随 T2 补跑。当前可验证的部分：

- 唤醒器 `pending` 表命中 `WAKE_EXEMPT_TTL`（120s）内的会话时，`retire_due` 的
  `live_service` 闸为真 → 该会话不退役（`session/retire.rs` 里 `chat.wake_exempt(key)`）；
- 台账里有 `reopen` 行的会话，下一跳 120ms 泵会在 `agent.session.is_some() && !agent_running`
  时追投摘要（`wake_flush_pending`）；120s 未兑现即清出 `pending`（不再拦退役）。

## 回归面

- `cargo check -p app` + `cargo test -p app --bin pi-flash` 全绿（607 用例）；
- 空闲期 120ms 泵每跳多一次 `try_recv`（无批次时 ~百 ns），`[perf] eventbus.wake`
  只在有批次时输出；
- 外部追加刷新从「3s 全池轮询」变为「watcher 信号」，若环境不支持 watcher 自动退回轮询（功能不回退）。
