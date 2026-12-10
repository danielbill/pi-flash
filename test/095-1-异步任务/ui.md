# 095-1-T3/T4 pif-ui 自动化验收记录（2026-11-29，2026-11-29 二次修订）

范围：fn bar【子代理】【任务】双按钮、两面板同壳同版式、任务完成通知 = **扩展
消息 toast**（`ctx.ui.notify` → `ext_notice`，右上绿框，与「子代理完成」同一条
通道）；transcript 对 `task-completion` **零接触**（三路径过滤，不渲染）。

> 二次修订（2026-11-29，用户定调）：transcript 里不写任何自定义元素——subagent
> 完成通知人看到的就是 toast，任务同款。下文「只读扩展行」相关断言属修前
> 构建，已作废；复验口径见文末。
跑法遵守 `.agents/skills/pi-flash-ui-test/SKILL.md`：隔离实例 + pif-ui，全程不抢真实
屏幕、不用 OS 截图。

## 自动化面

| 项 | 值 |
|---|---|
| op | `agent_tasks.open` / `agent_tasks.close`、`subagents.open` / `subagents.close`（幂等） |
| 快照 | `snapshot dialogs` → `agent_tasks` / `subagents` 键 |
| 任务字段 | `open` / `owner` / `running` / `done` / `rows[{task_id,status,pid,output}]` |
| 子代理字段 | `open` / `owner` / `running` / `done` / `rows[{call_id,child_id,label,profile,status,turn}]` |
| status 字面 | `running` / `completed` / `failed` / `cancelled` / `killed` / `stopped` / `lost` |

两个面板共用 `session/fn_bar/panel.rs`（2026-11-30 定稿：宽 450、`ui::vlist` 封顶
500、与 fn bar 下沿 2px；行高自持公式 = 标题行（面板设置字号原值）×1.25 +
副行 10×1.25 + `ROW_LINE_GAP`(6) + `ROW_PAD_Y`×2(10)、行距 1.25、
行间分隔线；行三列 = 状态点列 15px 垂直居中 / 文本列 / 停止钮列 40px），领域
文件只做行映射：第二行 = 状态 + 运行时长，停止钮仅运行中出现；任务标题点击 =
命令弹窗（宽 600、高随内容封顶 500），子代理标题点击 = 子会话观察窗。无内容时
按钮 disable，`agent_tasks.open` / `subagents.open` 对空集是 **no-op**（幂等，
不抛错）——空态断言要预置台账/账本行，或断言 `open:false`。

停止钮唯一实现 = 扩展命令（`/pf-task-stop <taskId>`、`/pf-subagent-stop <childId>`）；
PF 只在 `get_commands` 里看到该命令时才展示/下发，扩展未装时行内无停止钮。

## 夹具（复跑可直接照抄）

模型一律用 **opencode / hy4-flash-free**（免费档，2026-11-29 用户口径：测试别用
贵模型）。下面的夹具只回放历史消息，不发起任何模型请求；需要真实发送时用
`model.pick provider=opencode id=hy4-flash-free` 现切。

会话与台账落在隔离 `PI_CODING_AGENT_SESSION_DIR`；台账 = 会话同目录
`<stem>.tasks.jsonl`。会话里预置一条 `custom_message`（task-completion，display:false），验证
transcript **不渲染**（过滤生效；人的通知在 ext_notice toast）：

```bash
cd D:/ai_workspace/pi-flash
rm -rf tmp/ui-095-fnbar && mkdir -p tmp/ui-095-fnbar/{sessions/--D--ai_workspace-pi-flash--,data,out}
node - <<'EOF'
const fs=require('fs'),path=require('path');
const d='tmp/ui-095-fnbar';
const g=path.join(d,'sessions','--D--ai_workspace-pi-flash--');
const stem='2026-11-29T15-00-00-000Z_fixturefn';
const ts='2026-11-29T07:00:00.000Z';
const entries=[
 {type:'session',version:3,id:'fixturefn',timestamp:ts,cwd:'D:/ai_workspace/pi-flash'},
 {type:'model_change',id:'m1',parentId:null,timestamp:ts,provider:'opencode',modelId:'hy4-flash-free'},
 {type:'message',id:'u1',parentId:'m1',timestamp:ts,message:{role:'user',content:[{type:'text',text:'看看后台任务'}]}},
 {type:'custom_message',id:'c1',parentId:'u1',timestamp:'2026-11-29T07:00:05.000Z',
  customType:'task-completion',
  content:'Background task task_demo completed in 12.5s.\nOutput: D:/tmp/task_demo.out',
  display:false,
  details:{taskId:'task_demo',status:'completed',exitCode:0,durationMs:12500,outputPath:'D:/tmp/task_demo.out'}}
];
fs.writeFileSync(path.join(g,stem+'.jsonl'),entries.map(x=>JSON.stringify(x)).join('\n')+'\n');
EOF

PI_FLASH_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/data \
PI_CODING_AGENT_SESSION_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/sessions \
PI_FLASH_AUTOMATION=auto D:/ai_workspace/pi-flash/target/debug/pi-flash.exe \
  > D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/app.log 2>&1 &
export PI_FLASH_DIR=D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/data
PUI=D:/ai_workspace/pi-flash/target/debug/pif-ui.exe
$PUI wait --path app.booted --truthy --timeout 40
$PUI exec session.open path=D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/sessions/--D--ai_workspace-pi-flash--/2026-11-29T15-00-00-000Z_fixturefn.jsonl
```

追加 running 行（pid 用 app 自己的活进程；**不要**先打开任务面板）：

```bash
APP_PID=$(grep -o 'pid=[0-9]*' tmp/ui-095-fnbar/app.log | tail -1 | cut -d= -f2)
export APP_PID
node - <<'EOF'
const fs=require('fs'),path=require('path');
const d='tmp/ui-095-fnbar';
const g=path.join(d,'sessions','--D--ai_workspace-pi-flash--');
const stem='2026-11-29T15-00-00-000Z_fixturefn';
const f=path.join(g,stem+'.tasks.jsonl');
const now=Date.now();
const row={ts:now,seq:1,type:'started',taskId:'bootcheck',carrier:'shell',
  command:'node -e "setTimeout(()=>{},600000)"',description:'无面板启动检查',
  cwd:'D:/ai_workspace/pi-flash',shell:'bash',pid:Number(process.env.APP_PID),
  startedAt:now,outputPath:path.resolve(d,'out','bootcheck.out')};
fs.writeFileSync(f,JSON.stringify(row)+'\n');
EOF
sleep 2
$PUI shot D:/ai_workspace/pi-flash/tmp/ui-095-fnbar/fnbar3.png
```

## 执行记录（2026-11-29，单实例，修前构建——「扩展行」断言已作废）

```
✗→改 会话载入：messages.count = 2（修前构建含只读扩展行）
   二次修订后 messages.count = 1（custom task-completion 被过滤，
   transcript 零接触；单测 task_completion_custom_msg_is_not_in_transcript /
   task_completion_msg_is_hidden_from_transcript 双路径覆盖）

✓ fn bar 双按钮 + 无末尾分隔符（shot 人工核对）
   pi-flash › 会话目录 | 打开终端 | 子代理 | 任务 2
   末尾不再出现 `|`

✓ 面板关闭时运行数已刷新
   台账追加 started 后 sleep 2s →
     snapshot dialogs.agent_tasks = {open:false, running:1, done:0}
     shot 显示【任务 1】（未打开任何面板）
   1s mtime 兜底 + S7 first-sight 0 读取双保险

✓ 真实点击【子代理】→ 面板打开
   input.mouse x=330 y=52 → dialogs.subagents.open=true
   标题「子代理面板 运行 0 · 完成 0」，空态「本会话还没有子代理…」
   与任务面板同壳同版式（模型列表同款行、500 封顶）

✓ 子代理非空行（冷启动回放 transcript 的 `subagent` 派发块）
   snapshot dialogs.subagents =
     {open:true, running:1, done:0,
      rows:[{call_id:"call_demo_1", child_id:null, label:null,
             profile:null, status:"running", turn:0}]}
   行文本「call_demo_1 / 运行中 · #call_demo_1 / 第 1 轮」
   与任务行同版式：状态点 + 标题 + meta + 右侧轮次

✓ 真实点击【任务】→ 面板打开
   dialogs.agent_tasks =
     open=true  running=2  done=0  owner=…fixturefn.jsonl
     rows = [
       {task_id:"bootcheck",  status:"running", pid:<活>},
       {task_id:"bootcheck2", status:"running", pid:<活>},
     ]
   行文本「无面板启动检查 / 运行中 · #bootcheck / 25s」

✓ 无队列卡：InputPanel 为空；完成通知人侧可见面 = ext_notice toast
```

## 断言覆盖对照

| 验收项 | 证据 |
|---|---|
| 双按钮 | shot：会话目录 / 打开终端 / 子代理 / 任务，`|` 只在按钮之间 |
| 无末尾 `|` | shot 最后一项是【任务 2】，后面无分隔符 |
| 运行数不依赖开面板 | 追加台账后 2s shot 直接显示【任务 2】；面板全程关闭 |
| 两面板同设计 | 共用 `session/fn_bar/panel.rs`；shot 对比同壳、同标题/计数/空态 |
| 完成通知可见 | 人的通知 = ext notice toast（snapshot `runtime.ext_notices` 数组可断言，取末条；与「子代理完成」同通道）；agent 通知 = `task-completion` display:false，transcript 不渲染（单测覆盖） |
| 不再是队列卡 | InputPanel 空；`[PF 事件]` 注入链路已删除；transcript 也不再有自定义行（二次修订） |

## 二次修订复验口径（2026-11-29）

- **单测**（已跑，全绿）：`task_completion_custom_msg_is_not_in_transcript`（磁盘尾读过滤）、
  `task_completion_msg_is_hidden_from_transcript`（live 流过滤）、pf-taskrunner
  `结算发 task-completion custom message：display:false…`（display:false + toast + entry）。
- **toast 通道**：`ext_notices` 是 pi-usage「Edit settings manually」同一条渲染路
  （`shell/render/overlay.rs`，右上绿框 + 圆点，队列化：在屏上限 5 向下堆叠、
  队首 5s 自隐）——通道本身无需新验收；
  要断言时用 pif-ui snapshot 的 `runtime.ext_notices` 键（真实结算 5s 窗口内抓）。

## 本卡不做 / 限制（v1 边界）

- 面板**只读**：停止任务仍走模型工具 `bash_bg_task` stop（PF 侧强杀 pid 需要新的所有权协议）。
- 子代理行由 transcript 的 `subagent` 派发块冷启动回放验证；有 `child_id` 的行点击打开
  观察窗由 `PanelAction::OpenSubagent` 代码路径保证，本夹具没有真实 child
  （未跑真实模型派发）。
- 台账只有当前会话视角：面板 `owner` 随会话切换重载（`switch_to` 钩子）。
