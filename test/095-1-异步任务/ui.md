# 095-1-T3 pif-ui 自动化验收记录（2026-11-29）

范围：`tasks/agent/` 视图（fn bar【任务】按钮 → 后台任务弹层、完成卡片、
孤儿裁决）。跑法遵守 `.agents/skills/pi-flash-ui-test/SKILL.md`：隔离实例 +
pif-ui，全程不抢真实屏幕、不用 OS 截图。

## 自动化面

| 项 | 值 |
|---|---|
| op | `agent_tasks.open` / `agent_tasks.close`（`pi_link::automation::method`，幂等） |
| 快照 | `snapshot dialogs` → `agent_tasks` 键 |
| 字段 | `open` / `owner`（台账所属会话）/ `running` / `done` / `rows[{task_id,status,pid,output}]` |
| status 字面 | `running` / `completed` / `failed` / `cancelled` / `killed` / `stopped` / `lost`（与扩展台账一致） |
| 渲染陷阱 | 面板行文本列已按 `docs/agents/gpui.md`「flex_col 省略文本须 w_full」修过，复跑若见行内只有 `…` 先查这一条 |

## 夹具（复跑可直接照抄）

会话与台账落在隔离 `PI_CODING_AGENT_SESSION_DIR`，台账 = 会话同目录
`<stem>.tasks.jsonl`（PF 与扩展各自算同一路径）：

```bash
cd D:/ai_workspace/pi-flash
rm -rf tmp/ui-095-1-t3 && mkdir -p tmp/ui-095-1-t3/{sessions/--D--ai_workspace-pi-flash--,data,out}

# 一个"活着"的 pid（台账 running 行要真活进程；记下 Windows pid）
node -e 'require("fs").writeFileSync("tmp/ui-095-1-t3/holder.pid", String(process.pid)); setTimeout(()=>{},600000);' &
sleep 1; HOLD=$(cat tmp/ui-095-1-t3/holder.pid)

# 会话：必须是**合法 pi entry**（id/parentId/timestamp 齐全），否则 pi 载入后
# 会把裸消息丢掉（首跑实测 messages.count 1 → 0）。最后一条 = 完成卡片源。
node -e '
const fs=require("fs"),path=require("path");const d="tmp/ui-095-1-t3";
const g=path.join(d,"sessions","--D--ai_workspace-pi-flash--");const stem="2026-11-29T10-00-00-000Z_fixture095";
const out=path.resolve(d,"out"), ts="2026-11-29T05:10:00.000Z";
fs.writeFileSync(path.join(g,stem+".jsonl"),[
 {type:"session",version:3,id:"fixture095",timestamp:ts,cwd:"D:\\ai_workspace\\pi-flash"},
 {type:"model_change",id:"m1",parentId:null,timestamp:ts,provider:"deepseek",modelId:"deepseek-flash"},
 {type:"message",id:"u1",parentId:"m1",timestamp:ts,message:{role:"user",
  content:"[PF 事件|task.settled|s7.task_file:donefix:4] task:donefix completed exit=0 12.5s output="+path.join(out,"donefix.out")}}
].map(x=>JSON.stringify(x)).join("\n")+"\n");'

# 台账：running(活 pid) + 已结算 + 死 pid 的孤儿（pid 4000000 必死）
node -e '
const fs=require("fs"),path=require("path");const d="tmp/ui-095-1-t3";
const g=path.join(d,"sessions","--D--ai_workspace-pi-flash--");const stem="2026-11-29T10-00-00-000Z_fixture095";
const out=path.resolve(d,"out"), now=Date.now(), pid=Number(fs.readFileSync(path.join(d,"holder.pid"),"utf8"));
const rows=[
 {ts:now-60000,seq:1,type:"started",taskId:"runfix",carrier:"shell",command:"node -e \\"setTimeout(()=>{},600000)\\"",description:"fixture running",cwd:"D:/ai_workspace/pi-flash",shell:"bash",pid,startedAt:now-60000,outputPath:path.join(out,"runfix.out")},
 {ts:now-50000,seq:2,type:"started",taskId:"lostfix",carrier:"shell",command:"node crash",description:"fixture lost",cwd:"D:/ai_workspace/pi-flash",shell:"bash",pid:4000000,startedAt:now-50000,outputPath:path.join(out,"lostfix.out")},
 {ts:now-40000,seq:3,type:"started",taskId:"donefix",carrier:"shell",command:"node -e done",description:"fixture done",cwd:"D:/ai_workspace/pi-flash",shell:"bash",pid:999999,startedAt:now-40000,outputPath:path.join(out,"donefix.out")},
 {ts:now-30000,seq:4,type:"settled",taskId:"donefix",status:"completed",exitCode:0,durationMs:12500,outputBytes:2048}
];
fs.writeFileSync(path.join(g,stem+".tasks.jsonl"),rows.map(r=>JSON.stringify(r)).join("\n")+"\n");'

# 起隔离实例
PI_FLASH_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-1-t3/data \
PI_CODING_AGENT_SESSION_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-1-t3/sessions \
PI_FLASH_AUTOMATION=auto D:/ai_workspace/pi-flash/target/debug/pi-flash.exe \
  > D:/ai_workspace/pi-flash/tmp/ui-095-1-t3/app.log 2>&1 &
export PI_FLASH_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-1-t3/data
PUI=D:/ai_workspace/pi-flash/target/debug/pif-ui.exe
$PUI wait --path app.booted --truthy --timeout 40
```

## 执行记录（2026-11-29，单实例 6 断言 + 2 张 shot）

```
✓ 启动并载入夹具会话
  exec session.open path=…/2026-11-29T10-00-00-000Z_fixture095.jsonl
  snapshot session.messages.count = 1（合法 pi entry，卡片源在）

✓ 打开面板：运行/完成计数 + 行序
  exec agent_tasks.open
  snapshot dialogs.agent_tasks =
    open=true  running=1  done=2  owner=…fixture095.jsonl
    rows = [
      {task_id:"runfix",  status:"running",   pid:<活>, output:…/runfix.out},
      {task_id:"donefix", status:"completed", pid:null, output:…/donefix.out},
      {task_id:"lostfix", status:"lost",      pid:null, output:…/lostfix.out},
    ]
  # 运行中恒排最前；孤儿裁决后重新排序（lost 从运行组落到历史组）

✓ 孤儿裁决：lostfix（pid 4000000 不存在）→ status=lost、pid 清空

✓ 完成卡片：消息流渲染系统卡（shot: card.png）
  "✓ 后台任务完成 #donefix 12s" + 输出路径行（点击资源管理器定位）
  # 文本源 = 台账 settled → S7 → Wake 注入的 `[PF 事件|task.settled|…]`；
  # 整条都是事件行才换卡片，混入用户文本按原气泡渲染（单测钉死）

✓ 按钮开面板（真实点击，非 op）
  exec agent_tasks.close → snapshot open=false
  exec input.mouse x=312 y=55（fn bar【任务 1】钮中心）
  snapshot open=true

✓ 关闭面板：exec agent_tasks.close → snapshot {"open": false}
```

## 断言覆盖对照

| 验收项 | 证据 |
|---|---|
| 按钮开面板 | 真实 `input.mouse` 点击 → `agent_tasks.open=true` |
| 运行中行 | rows[0] = runfix / running / 活 pid / 秒级 elapsed（1s tick 重绘） |
| 完成卡片 | shot `tmp/ui-095-1-t3/card.png`；单测 `card::tests::*` 钉解析/标题/混合文本不吞 |
| 过期卡片不渲染 | 过期 = gen fencing 在 Wake 就丢弃（095-0 已有单测 `started_gen_wins_over_settled_gen`），**没有注入就没有卡片**；本卡未新增第二条渲染通道 |
| 孤儿裁决 | lostfix 由 `crates/pi-link/src/proc_alive.rs` 探活判死 → 面板显示「已失联」 |
| 控件来源 | 状态点 `ui::kit::status_dot`、文本省略 `ui::kit::SingleLine`、弹层 `picker_shell`（无手搓组件） |

## 本卡不做（v1 边界）

- 面板**只读**：停止任务仍走模型工具 `stop_task`（PF 侧强杀 pid 需要新的所有权协议，
  留给 T4/后续；避免与扩展 CAS 双杀）；
- 不做 footer chip（运行数已上 fn bar 按钮「任务 N」）；不做 `ContentView::Tasks` 分段
  （v1 锚定弹层，046 整页路由不混入）；
- 台账只有当前会话视角：面板 `owner` 随会话切换重载（`switch_to` 钩子）。
