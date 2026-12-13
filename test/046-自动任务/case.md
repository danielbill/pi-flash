# 046 自动任务 v1：用例台账（S5 收口）

总设计 `docs/模块设计/046-自动任务/046-自动任务.md`（§1 UI 唯一事实源 /
§2 开发计划）+ `046-0-自动任务设计需求.md`。切片 S1→S2→S3→S4→S5，提交
0c09f87b / 24f92659 / b6416707 / 4a51f81d。

## 单测矩阵（随码固化，cargo test -p pf-context / -p app）

| 用例 | 落点（测试名） | 断言要点 |
|---|---|---|
| spec 校验矩阵（unit/interval/hour/minute/weekdays/month_day/kind 互斥/tools/thinking/空标题） | pf-context `domain::tasks::tests::spec_validation_rejects_illegal` + `def_title_must_not_be_empty` | 非法值拒写（写库前拒绝） |
| spec roundtrip | pf-context `spec_roundtrip_keeps_fields` | 序列化/解析零漂移 |
| 任务 20 上限（所有状态计入） | pf-context `create_limit_counts_all_states` | 第 21 条拒；停用不豁免；删一补一 |
| 启停/列表/重排 roundtrip | pf-context `enable_list_reschedule_roundtrip` | list_enabled 过滤；reschedule 写指针；None=清空 |
| 整行更新（created_at 不覆盖；非法 spec 拒写） | pf-context `update_def_overwrites_row_keeps_created_at` | |
| run 生命周期（start→settle；防双结算；bind_run 冻结） | pf-context `run_lifecycle_start_then_settle` | 仅 running 态可结算；model/session_path 回填 |
| 台账只含真实执行（历史 skipped 过滤）+ 排序/截断 | pf-context `list_runs_filters_legacy_skips_and_orders` | started_at 倒序；last_run 同口径 |
| prune 每任务保 50 | pf-context `prune_runs_keeps_newest_per_def` | 60→50 删最老；幂等；keep 收紧再删 |
| 删除连带删 runs | pf-context `delete_cascades_runs` | 同事务级联；重复删报错 |
| next_run：minute 锚点推进不对齐墙钟/防漂移/时钟回拨 | app `tasks::sched::tests::minute_from_anchor_not_wall_clock` | 11:46 建每 10 分不在 11:50 抢跑 |
| next_run：hourly 只对齐分 | app `hourly_aligns_minute_only` | |
| next_run：daily 跨日回滚 | app `daily_rolls_to_next_day_when_today_passed` | |
| next_run：weekly 周一=1 位次/最近周几 | app `weekly_monday_is_one_and_nearest_weekday_wins` | 2026-01-05 是周一 |
| next_run：monthly 溢出日跳过 | app `monthly_skips_overflow_day` | 1/31 → 3/31（2 月无效跳过） |
| claim：due/宽限内/in-flight 接力保持到期/misfire 超窗静默丢弃 | app `claim_filters_inflight_misfire_and_due` | 5min 宽限边界；busy/late 零落账；misfire 锚点不动前推 next |
| 运行中接力：跨格零落账、结算后补跑 | app `in_flight_overlap_relays_after_settle` | 重叠触发保持到期；结算后认领 scheduled_at=重叠格；指针再前推 |
| 接力上界：超长运行拖过宽限 → 静默丢弃 | app `relay_exceeding_grace_drops_silently` | 不追债不排队爆炸；零落账只留执行行 |
| 运行期 tick 零刷屏（刷屏事故回归） | app `running_task_ticks_do_not_spam_ledger` | 运行期多 tick 台账恒 1 行 |
| settle：整行结算不碰指针 | app `settle_writes_outcome_and_never_touches_pointer` | 指针归 claim 认领即消费 |
| settle：manual 不污染周期 | app `settle_manual_never_touches_schedule` | next_run/锚点原样 |
| settle：无 running 行（派发前置失败）空转 | app `settle_without_running_row_is_noop` | 指针已由 claim 前推 |
| settle：timeout 细分键映射 | app `settle_timeout_maps_by_kind` | |
| recover：running 残留置 failed(app_exit)+首轮 prune | app `recover_marks_orphans_failed_and_prunes_first_round` | 二轮幂等 |
| 脚本 runner：exit 0/非零/超时强杀/kill 旗标/不支持扩展名 | app `tasks::run::tests::*`（5 例） | CREATE_NO_WINDOW；输出尾进 result_json |
| spec 扩展清单：显式清单/空表零漂移 + 存量 spec（无 `extensions` 键）= None | pf-context `agent_extensions_roundtrip_and_legacy_default` | None = 沿用全局启用集（pi-flash-jt44） |
| spec 扩展清单：空串条目写库前拒 | pf-context `agent_extensions_reject_blank_entry` | 拒写后库空；合法清单落库读回一致 |
| 表单快照 → spec 扩展清单三态零漂移 | app `tasks::form_spec_tests::build_spec_carries_extensions_verbatim` | None / 显式 / 空表互不串味，均过 validate |
| 非分钟档 interval 恒 1（分钟档 N 不串档，2026-11-26 每15天事故回归） | app `tasks::form_spec_tests::build_spec_pins_interval_one_outside_minute_unit` | hourly/daily/weekly/monthly 恒 1；minute 档保留所选 N |
| plug 计数：Some = 清单长度（空表 [0]）；None = 全局启用集条数 | app `tasks::form_spec_tests::ext_count_reads_list_or_global_enabled` | 禁用条目/空 source 不计 |
| 勾选集 → 源清单：宇宙序去重 + 展示名排序；未勾/不在宇宙的不落 | app `session::pi_extension_picker::picked_sources_tests::*`（2 例） | 会话区/任务页两宿主共用 |
| 派发扩展清单：任务清单原样 + 落台账 draft 键；None = 全局集；两种都清 draft 键残留 | app `tasks::run::tests::dispatch_ext_sources_pins_task_list_and_clears_stale_draft` | 上一实例同名草稿清单不串味；任务配方覆写残留不合并 |
| 全局启用集内存版/计数版与盘读同口径；`entry_source` 借用版同值 | pi-link `skills::tests::display_source_strips_npm_and_enabled_sources_filter_disabled` | 非法形状条目同值 |

## pif-ui 自动化验收（本目录 ui.md 步骤；flag 关/开两实例）

- `tasks.open` op + `snapshot dialogs` 面的 `tasks` 键：三 tab 结构断言、
  空态、表单字段、flag 关时 tasks 键缺席（按钮/弹窗/source 三处同源）。
- 执行记录见 `ui.md`（回填实际运行输出）。
- 2026-11-22 会话 type 属性（执行记录 9）：任务会话落 pf/session-type
  entry（spawn env + session_type.ts 扩展），psp/恢复/搜索按 kind==User
  过滤（sub 复用 subagent/child 派生）；052 过期删除不区分 type。E2E：
  marker 落盘/psp 隐身/日志行点击开话（修 cwd_for_session 隐身会话盲区）/8 连跑正常；搜索层 hit.kind 单测。
- 2026-11-22 五条拍板回归（执行记录 8）：脚本框只读（点框不开选择器）、
  浏览钮 zh「浏览」/en「Browse」无省略号（6e0f9571）、建任务端到端（名称/
  指令注入 + 项目 picker + 保存 defs=1）、行尾动作钮链（tip + trash →
  确认浮层 → 删除 defs=0）。**发现 bug：行尾 icon 显影失效**（self-group +
  group_hover 同 div，gpui compute_style 先于自身 push——修法 = group 挪
  行容器，详见 ui.md 执行记录 8 与 docs/buglist.md）。

## 046-T 可交互任务页签（2026-11-24 拍板：永不降级只读）

点任务日志行名 = 开该会话的**普通可交互 tab**（可看可聊可介入 steering），
原只读观察窗口径作废（子代理观察窗不受影响）。派发照旧后台跑不自动开页；
关闭页签不杀进程（runtime 留池按退役窗清账）。

| 项 | 落点 |
|---|---|
| 页签打开/重建/关闭 | `session::pool::open::open_task_session` / `build_task_rt` / `close_task_tab`（唯一入口：tasks/view.rs 日志行点击） |
| 三态激活分流（不抢固定段） | `session::pool::runtime_link::switch_to`（task_tab 分支：在 panel_tabs 找 Observer\|Task 双变体激活，主指针不动） |
| 草稿/last-open 护栏 | switch_to `!r.task_owned` 守卫（任务页输入不落用户草稿） |
| rekey 迁移 | `pool::session_ops` on_file_bound 迁移循环扩 Observer\|Task 双匹配 |
| tab 激活/批量关/摘牌 | `editor::tabs::activate_content_tab`（池缺失重建）/ `tabs::close`（Task 仅摘牌）/ psp_actions 项目删除双匹配 |
| 退役窗协商 | `retire_due(…, task_tab_open)`：页签开 ⇒ 通用窗 600s+阻塞件保护；页签关 ⇒ 任务窗 30s+跳保护 |
| 徽标 | 无（2026-11-24 用户令撤除：状态看任务日志列表行首点即可，页签每帧零 Entity 读；ea2b34bc 曾加后撤） |
| 快照 | automation/snapshot：tabs `kind=task` / open_tabs `task_tab` |

单测：`session::retire::tests::task_tab_open_upgrades_to_general_window`
（页签开 ⇒ 599s 不退 / 601s+新鲜阻塞件拦 / 601s 无阻塞件退）。

**046-T2 行尾 stop（2026-11-24）**：运行中任务行尾三 icon（▷/↻/垃圾）换单枚
stop（lucide square，占运行钮原槽），停用/移除隐藏。点击 `task_stop_now`：
与 InputPanel 停止按钮同效——ext_cancel_all（仅任务为活跃会话时；aux 弹窗
只属活跃会话，乱清会误伤用户会话弹窗）+ rt.abort_stream（Abort+ClearQueue，
撤回排队按 RecallInput 归位）；脚本任务无 runtime 走 kill 旗标（超时中止同
源）。i18n `task.stop`。同日二轮反馈：①图标换实心方块 `assets/icons/stop.svg`
（square.svg 是 12×12 细描边轮廓 16px 下净宽仅 8px，且被 titlebar 窗口控件
复用不可改）；②stop 后两枚 22px 幽灵占位撑出三钮同宽，stop 钉在 play 原槽
（右边第三位）不跳动；③运行中恒显不 hover 显影、时间恒隐；日志列表原设计
不变。同日三轮反馈：kit 新增 `icon_btn_lg`（LG 18 档变体，钮盒仍 22，
`icon_btn` 委托同体），行尾四钮（stop/play/停用/移除）图标统一 LG；
stop.svg 方块 15→17 视框单位（LG 下净宽 ≈12.7px，与输入栏停止钮同观感）。
（tokens 档位：INDICATOR 10/XS 12/SM 14/MD 16/LG 18/CHECK_CARD 24，无 20 档）

人工验收（真机项）：①点运行中任务日志行 → tab 开、可发消息介入（steer）
且不杀进程；②关闭页签任务继续跑、到期正常退役结算；③退役后点 tab 秒开
重开为可交互（非只读）；④任务 tab 打开期间固定段（用户会话）不被顶替；
⑤任务页输入切走不串用户草稿；⑥重开/持久化后任务
tab 不复活（不进 persist）。

## 人工验收（真机项）

1. 建一个「每 1 分钟」agent 任务（指定任意存在目录）→ 20s 内派发 →
   psp 会话列表出现任务会话、列表行 spinner→结果点、历史行出现；
2. agent 行点击 = 打开该次会话；脚本行点击 = 620 输出查看（含 exit code）；
3. 编辑改周期 → 下一轮按新周期；停用 → 不再触发；启用 → 恢复；
4. 删除运行中任务 → 会话中止、台账连带消失；
5. 模型覆盖生效（会话标签三段链显示覆盖模型）。

## 产出行（2026-12-12：结算摘改动文件，日志行下增产出行）

任务结算后处理摘出改动文件写进 `result_json.files`（帽 20，成功/失败/超时行都
带），日志 tab 主行下增产出行，形制复刻轮末写文件块（mono ui(11) + file 图标
12 + bg_subtle 描边胶囊 wrap），点文件名 `open_file_tab` 开编辑器页签。
口径（2026-12-12 三次拍板收窄）：仅 agent = 会话叶链摘「写文件工具调用」
（报错/无结果不算落盘，相对路径按会话头 cwd 逐组件 join）；脚本侧产出
检测已删（git 对拍 → 静态摘取+窗口验证+常量表三案均因多语言启发式养
不起/间接引用漏报难尽除而撤销），脚本行不出产出行；解析甩后台线程。

### 单测矩阵（追加）

| 用例 | 落点 | 断言要点 |
|---|---|---|
| 会话摘取只认成功写调用 | pi-link `sessions::written::extracts_successful_writes_only` | 报错/重复/无 result 不进 |
| 会话头缺 cwd 不 panic | pi-link `missing_file_is_empty_not_panic` | 空清单非崩 |
| 无结果的调用跳过 | pi-link `no_result_call_is_skipped` | 叶链断头不进 |
| result_json.files 合并 | app `tasks::run::with_files_merges_into_result_payload` | 已有 JSON 打补丁、超帽截断 |
| agent 摘取去重归一 | app `agent_run_files_resolves_and_dedupes` | 相对路径 join cwd + 去重保序 |

### 人工验收（真机项）

1. agent 任务跑完 → 日志行下出现产出行，点文件名开编辑器 tab；
2. 失败任务（写一半报错）→ 失败行仍带已落盘文件的产出行；被中止任务无产出行；
3. 无改动/纯读任务 → 不增产出行（列表行视觉不变）；
4. 脚本任务 → 不出产出行（检测已删，仅 620 弹窗看输出尾）。

## 轮终 ≠ 运行终（2026-12-13：后台子代理场景结算提前，产出行漏摘，pi-flash-63mk）

agent 任务此前把第一次 TurnSettled 当运行终。后台派发的子代理 / 095-1 异步
任务活着时主 agent 派完即收轮 → 结算提前到账，产出全落在后续唤醒的续跑轮
里，摘不到（结果点 / 耗时同样提前定局）。现口径：会话仍有后台活（统一口径
`Chat::session_has_background_work`）且进程在世、用户未叫停 → 轮终不结算，
等后续轮终；停止即结算；等不到轮终的兜底清扫；未结算的任务会话不退役。

### 单测矩阵（追加）

| 用例 | 落点 | 断言要点 |
|---|---|---|
| 轮终是否即运行终 | app `tasks::run::turn_end_is_run_end_only_when_nothing_left` | 后台有活 + 进程在世 + 未叫停 → 不结算；其余任一翻转 → 结算 |
| 轮结局载荷 | app `tasks::run::turn_outcome_maps_flags_and_stop` | error / length 与三色点同源；叫停恒按「用户停止」 |
| 兜底清扫判定 | app `tasks::run::lost_kind_only_when_no_turn_will_come` | 轮在跑 / 后台有活不动；进程退 → ProcessGone；后台空 + 过宽限 → WakeupLost |

### 人工验收（真机项）

1. agent 任务指令让主 agent 先派后台子代理再归档（如「并行派 3 个子代理
   搜索，全部返回后写文件」）→ 首轮结束后任务行仍是 running（不再提前变
   ok），子代理全部返回、续跑轮写完文件后才结算，日志行 / 系统消息面板行
   下出现产出行；pfctx.log 首轮只有「轮终延后」，末轮才有「turn 终态」；
2. 等待期（主 agent 空闲、子代理在跑）点行尾 stop → 立即结算为失败
   「输出中断（用户停止）」，任务可再次「立即运行」；
3. 轮在跑时点 stop → 该轮轮终即结算为「输出中断（用户停止）」，不再等
   后台活；
4. 等待期关闭任务页签 → 任务会话不退役（后台活不被陪葬）；结算后按 047
   任务快窗退役；
5. 等待期关闭该任务会话（或其 pi 进程崩溃）→ 20s 内结算为失败「任务会
   话进程已退出」，in-flight 释放、任务恢复可调度；
6. 回归：无后台活的普通任务 → 行为不变（首轮轮终即结算）。
