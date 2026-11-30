# 095-1-P 压测用例（fn bar 双菜单性能护栏）

> 状态：**待首跑**（2026-11-30 创建）。背景：用户被卡顿搞怕，给【子代理】
> 【后台任务】双菜单建可复跑的性能护栏。所有通过线是**设计意图初值**，首跑
> 把实测值回填 §5 基线表后可修订。
> 跑法遵守 `.agents/skills/pi-flash-ui-test/SKILL.md`：隔离实例 + pif-ui，
> 全程不抢真实屏幕、不用 OS 截图。

## 1. 仪器点（PI_FLASH_PERF=1 门控，stderr `[perf] label: Δt`）

| label | 位置 | 触发频率 | 覆盖工作 |
|---|---|---|---|
| `tasks.ledger_sync` | `crates/app/src/tasks/agent/mod.rs` `agent_tasks_sync` | 台账 mtime/rev 变、打开面板、切会话 | 整读 + parse + 孤儿裁决 + shape |
| `tasks.subagent_sync` | `crates/app/src/session/subagent_panel/mod.rs` `subagent_list_sync` | 账本 rev/属主变、打开面板 | 记录映射 + 排序 |
| `frame.fnbar.tasks` | `crates/app/src/tasks/agent/panel.rs` `overlay` | 面板**开着时每帧** | 行映射 + 壳构建 |
| `frame.fnbar.subagents` | `crates/app/src/session/subagent_panel/panel.rs` `overlay` | 同上 | 同上 |

关闭态两条 overlay 在 `if !open { return None }` 早退——**Instant 之前**，
零开销、零输出；泵每跳只有一次 HashMap get + u64 修订号比对（贵的事全部
1s 节流在 `agent_tasks_tick` / `subagent_list_tick` 里）。

## 2. 设计上界事实（常规负载为什么风险低，压测只打边界）

- 台账由扩展写：`updated` 行限频 **2s/任务**（`UPDATED_MIN_INTERVAL_MS`）、
  `settled` 行轮转 **200 行**（`SETTLED_ROTATE_CAP`）→ 文件天然 ~400 行封顶
- 产出永不进台账不进内存：stdout 直落输出文件，台账只记 `outputBytes`/tail
- `task.*` 事件 → `bus_pump` 立即 sync（无节流），但事件频率被扩展限频压在
  ≤ 0.5Hz/任务；另有 1Hz mtime stat 兜底
- 打开态渲染：`ui::vlist` → gpui `uniform_list` **虚拟化**，每帧只建可见
  ~10 行；行高恒定，1s 时长重刷无布局抖动
- 时长重刷 `cx.notify()` 前置门：面板开 && `running_count() > 0` && ≥1s

## 3. 夹具

模型口径同 `ui.md`（opencode / hy4-flash-free）；fixture 只回放历史，不发模型请求。

### F1 大台账（任务面板）

`<会话 stem>.tasks.jsonl`（与 `ui.md` 夹具同目录规则），生成 **420 行** =
轮转上界口径：200 行 `settled`（status 混取 completed/failed/killed/stopped）+
200 行 `started` + 20 行 `updated`。行字段照抄扩展 `extensions/pf-taskrunner/src/ledger.ts`
的 `#write` 形状（ts/seq/type/taskId/…），ts 递增保证排序确定。

```bash
node - <<'EOF'
const fs=require('fs');
const rows=[];let seq=0,ts=Date.parse('2026-11-30T07:00:00Z');
for(let i=0;i<200;i++){ts+=1000;rows.push({ts,seq:++seq,type:'started',taskId:'task_p'+i,command:'echo '+i,description:'压测'+i,pid:1000+i});}
for(let i=0;i<20;i++){ts+=2000;rows.push({ts,seq:++seq,type:'updated',taskId:'task_p'+i,outputBytes:1024*(i+1),outputTail:'line'});}
const st=['completed','failed','killed','stopped'];
for(let i=0;i<200;i++){ts+=1000;rows.push({ts,seq:++seq,type:'settled',taskId:'task_p'+i,status:st[i%4],exitCode:i%4});}
fs.writeFileSync(process.argv[1],rows.map(r=>JSON.stringify(r)).join('\n')+'\n');
EOF
```

### F2 大账本（子代理面板，兼验重开时长链）

transcript 里循环生成 **300 组** agent 派发（`AGENT_TOOL="agent"`），每组两条
entry（wire 形状见 `crates/pi-link/src/protocol/blocks.rs` 的 `toolCall` 臂 +
`crates/app/src/session/messages/model.rs` 的 `toolResult` 臂）：

```jsonc
// ① assistant 消息，content 带一块 toolCall
{"type":"message","id":"m_a<N>","parentId":"<链上父id>","timestamp":"<T>","message":{"role":"assistant","content":[
  {"type":"toolCall","index":0,"id":"t_p<N>","name":"agent","arguments":{"label":"压测子代理<N>","profile":"worker"}}]}}
// ② toolResult 消息，时间戳比 ① 晚 42s（merge_tool_result 折成 duration_s=42）
{"type":"message","id":"m_r<N>","parentId":"m_a<N>","timestamp":"<T+42s>","message":{"role":"toolResult","toolCallId":"t_p<N>","isError":false,"content":[{"type":"text","text":"done"}]}}
```

### F3 大命令（超常态，验证优雅退化）

F1 台账里把一条 `started` 行的 `command` 字段换成 **1MB 单串**（`'x'.repeat(1<<20)`）。

## 4. 场景矩阵

| # | 目的 | 步骤 | 采集 | 通过线（初值） |
|---|---|---|---|---|
| P1 | 关闭态怠速基线 | 双夹具就位 → 启动（`PI_FLASH_PERF=1`）→ 静置 60s，不开面板 | stderr；`Get-Process <pid>` CPU 采样 ×5 | 无任何 `fnbar`/`tasks.*` `[perf]` 输出；CPU 与无夹具实例差 ≤ 1% |
| P2 | 大台账打开 | F1 → `exec agent_tasks.open` → `snapshot dialogs` | 首条 `tasks.ledger_sync`、首条 `frame.fnbar.tasks` | sync ≤ 5ms；首帧 ≤ 2ms；快照 400 行齐全 |
| P3 | 运行中 1Hz 重刷 | 面板开着 + 1 个真长跑任务（`bash -c 'sleep 300'`）跑 60s | 60s 窗口内 `[perf]` 行计数/耗时分布 | `tasks.ledger_sync` ≤ 35 次（2s 限频）且每次 ≤ 5ms；`frame.fnbar.tasks` P95 ≤ 1ms |
| P4 | 大账本回放（重开时长链） | F2 → 进会话 → 切走 → 切回 → `exec subagents.open` | 切回时的 `tasks.subagent_sync`；快照 `rows[].duration` | sync ≤ 10ms（一次性，不在帧内）；300 行时长全部 = 42s（回放链生效） |
| P5 | 开关反复（资源泄漏） | `exec agent_tasks.open/close` 循环 50 次（两面板各 25） | 每次 exec RTT；前后 `PrivateMemorySize` | 全部 RTT < 200ms；内存增量 ≤ 5MB；末次 `shot` 正常 |
| P6 | 大命令弹窗 | F3 → 打开面板 → 点该行标题开弹窗 → 滚动 | 打开 exec RTT；连拍 `shot` | RTT ≤ 300ms、滚动无白帧。**超线结论 = 正文单段渲染需改虚拟化**（现实现整段 `SharedString` 进一个 scroll div，1MB 文本一次排版） |
| P7 | 超界退化（2000 行） | F1 循环 5 份（去重 taskId）→ 打开面板 | `frame.fnbar.*` 分布、`tasks.ledger_sync` | 帧 P95 ≤ 3ms（虚拟化兜住）、sync ≤ 20ms（排序 O(n log n) 兜住）；不崩、快照行数正确 |

## 5. 基线记录（首跑回填）

| 场景 | 日期 | 实测 | 结论 |
|---|---|---|---|
| P1 | | | |
| P2 | | | |
| P3 | | | |
| P4 | | | |
| P5 | | | |
| P6 | | | |
| P7 | | | |
