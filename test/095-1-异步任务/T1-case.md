# 095-1-T1 验收用例（扩展骨架 + 台账 + 定位链）

> 状态：已实现（扩展 `extensions/pf-taskrunner/`，commit 见 git log `095-1-T1`）。
> 本文件记录**可复跑的验收判据**，不重复设计稿内容（见 `095-1-异步任务系统.md`）。

## 1. 单元测试（扩展本体，真实子进程不 mock）

```bash
cd extensions/pf-taskrunner && node --test test/*.test.ts
```

期望：41 passed / 0 failed。覆盖面：

| 文件 | 钉住的不变量 |
|---|---|
| `registry.test.ts` | 六态终态 Set、终态冻结（二次 settle 不清值）、notified CAS、touchOutput 不回退 |
| `ledger.test.ts` | started→updated→settled 重放、updated 双重节流（2s + 签名）、轮转按任务分组（started 跟着搬）、坏行跳过、seq 跨进程续号 |
| `bash.test.ts` | stdout+stderr 直写文件、退出码透传、`readTail` 按字节截断不劈 UTF-8、中文输出 |
| `runner.test.ts` | run 立即返回 running、exit 后自动结算、failed/killed/stopped 三路、stopAll、台账重放（遗留 running 不自己判 lost） |
| `tools.test.ts` | **三件工具且无 wait_/read 输出类**、run→query 全链路（输出文件由自带 read 读）、isError 路径、stop 幂等 |
| `index.test.ts` | 入口只注册三件 + 两个钩子、shutdown(quit) 全杀、shutdown(reload) 不杀、重启重放可查 |

## 2. Rust 侧（定位链 + 台账路径两侧一致）

```bash
RUST_MIN_STACK=16777216 cargo test -p pi-link --lib
```

新增 5 例：`taskrunner::decide_requires_host_switch` / `decide_requires_dev_flag` /
`default_flag_is_on`（0.8.0 起正式开放，此前为 `default_flag_is_off`） /
`roots_follow_the_four_step_chain` / `env_override_wins_when_file_exists`，
以及 `paths::agent_task_paths_match_extension_rules`（与 `paths.ts` 同规则，含中文目录与大小写）。

## 3. 随包分发（漏登记 = 静默缺席）

```bash
grep -n "SHIP_EXTS=" scripts/release.sh
bash -n scripts/release.sh
```

期望 `SHIP_EXTS=(pf-subagents pfctx-manager pf-svc-runtime pf-taskrunner)`。

## 4. 加载冒烟（不启动 UI）

```bash
timeout --signal=TERM 15 node vendor/pi/node_modules/@earendil-works/pi-coding-agent/dist/cli.js \
  --mode rpc -e "$(pwd)/extensions/pf-taskrunner/src/index.ts" < /dev/null > tmp/taskrunner-smoke.out 2> tmp/taskrunner-smoke.err
```

期望：退出码 0，stderr 无 `taskrunner` / `SyntaxError` / `Cannot find` 字样
（模型匹配告警与本扩展无关）。**`-e` 必须传绝对路径**：相对路径 + 中文目录会静默不加载（T0 实录）。

## 5. 开关语义（默认关）

- 生产包（dev 旗标缺省）不挂载：`dev_enabled() == false` ⇒ 模型看不到 `run_async`。
- 开发验证：`PI_FLASH_TASKRUNNER=1`（env 最高优先）或 `dev-flags.json` 加 `"taskrunner": true`。
- 台账/输出落点：会话旁 `<主名>.tasks.jsonl` / `<主名>.tasks/<taskId>.out`；扩展侧与
  `pi_link::paths::agent_task_*` 各自算、不传参，规则必须一致（第 2 节用例即此护栏）。

## 6. 本卡**不做**的事（T2/T3 才接）

- T1 只写台账；完成通知（`pi.sendMessage` task-completion）属 T2，且不接 095-0 Wake。
- sleep 守卫（`pi.on("tool_call")` 拦截）属 T2。
- PF 侧任务面板 / 孤儿 pid 探活属 T3；完成卡片已删除。
