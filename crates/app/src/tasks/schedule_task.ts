// 046-S6 对话内建任务：schedule_task 工具（单工具面，显示名「计划任务」）。
//
// 注册门（本文件头部）：env PF_TASK_ENDPOINT / PF_TASK_TOKEN 任一缺席即
// 不注册——覆盖三类缺席：PF 未启动端点（auto_tasks 关）、user 手动裸跑
// pi（无 PF spawn）、任务会话自身（spawn.rs 递归硬门：无 env 无端点）。
//
// 数据流：模型 → 本工具 fetch → PF task-endpoint（127.0.0.1 + token，
// services/task_endpoint.rs）→ TaskStore → 调度泵。校验在 PF 侧当轮
// 闭环：错误随 HTTP 响应回传，模型可当轮自纠。仅周期档（once 已整体
// 删除——一次性对话任务低价值高危，2026-11-30 用户决策）。修改/暂停/
// 删除不进工具面，用户走任务面板（单工具方案的刻意收窄：写面只剩
// add，读面 list）。
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { Type } from "typebox";

export default function (pi: ExtensionAPI) {
  const endpoint = process.env.PF_TASK_ENDPOINT;
  const token = process.env.PF_TASK_TOKEN;
  if (!endpoint || !token) return;

  const UNITS = ["minute", "hourly", "daily", "weekly", "monthly"] as const;

  pi.registerTool({
    name: "schedule_task",
    label: "计划任务",
    description: `创建或查看 PF 计划任务（两种类型：kind=agent 到点启动新 agent 会话执行指令；kind=script 到点直接运行一个本地脚本，不开会话）。

add（创建，仅周期任务，不支持一次性）：
- unit=minute（每 interval 分钟）/ hourly（每小时第 minute 分）/ daily / weekly（配 weekdays，1-7 周一=1）/ monthly（配 month_day）；daily/weekly/monthly 默认 09:00，可用 hour/minute 调整。
- kind=agent（默认）：需要 prompt——到点启动的新会话的完整指令：新会话看不到当前对话，必须自带全部上下文（做什么、在哪做、产出写到哪）。适合需要思考/调用工具的任务。工具档固定 full+（无 allowlist，扩展与 MCP 可用）；可选 ext/MCP 清单在 add 结果的 select 字段回显——若承诺的工具能力超出内置件（如 web_search），立即用 update 传 extensions/mcp 二次选择（二段式，add 不收这两字段）。
- kind=script：需要 script_path（脚本绝对路径；运行目录=脚本所在目录；支持 exe/com/bat/cmd/ps1/js/py/sh）。适合纯命令任务（备份/清理/蜂鸣/请求接口）；脚本输出记入运行历史，不启动会话、不消耗模型。
list（查看）：返回全部任务（id/类型/开关/计划/下次触发时刻/最近一次结果）。先 list 拿 id 再 update/delete。
update（修改）：部分补丁——传了才覆盖，未传保持原值；改周期自动重排下次触发。可改：title/enabled(启停)/prompt/project/tools/thinking/extensions(任务专属扩展清单，候选见 add 结果 select；[] = 一个不挂)/mcp(server 名清单，[] = 全部禁用)/script_path/unit/interval/hour/minute/weekdays/month_day。不支持改 kind（改类型请删除重建）。
delete（删除）：按 id 删除任务（连带运行历史，不可恢复）。

任务上限 20 条。`,
    promptSnippet: "计划任务（定时自动运行 agent 会话或本地脚本：创建/查看/修改/删除）",
    parameters: Type.Object({
      action: Type.Union(
        [
          Type.Literal("add"),
          Type.Literal("list"),
          Type.Literal("update"),
          Type.Literal("delete"),
        ],
        {
          description:
            "add=创建，list=列出，update=按 id 部分修改（先 list 拿 id），delete=按 id 删除",
        },
      ),
      id: Type.Optional(
        Type.String({ description: "update/delete：任务 id（从 list 获得）" }),
      ),
      enabled: Type.Optional(
        Type.Boolean({ description: "update：启停（true=启用，false=停用）" }),
      ),
      title: Type.Optional(
        Type.String({ description: "add：任务名（面板列表展示用）；update：改名" }),
      ),
      kind: Type.Optional(
        Type.Union([Type.Literal("agent"), Type.Literal("script")], {
          description:
            "add：任务类型。agent(默认)=到点启动新会话执行 prompt；script=到点直接运行本地脚本（update 不支持改类型）",
        }),
      ),
      script_path: Type.Optional(
        Type.String({
          description:
            "add+kind=script：脚本绝对路径（运行目录=脚本所在目录，支持 exe/com/bat/cmd/ps1/js/py/sh）；update：script 任务换脚本",
        }),
      ),
      prompt: Type.Optional(
        Type.String({
          description:
            "add+kind=agent：到点启动的新会话的完整指令（自带全部上下文，不继承本对话）",
        }),
      ),
      unit: Type.Optional(
        Type.Union(
          UNITS.map((u) => Type.Literal(u)),
          { description: "add 必填：minute | hourly | daily | weekly | monthly（无一次性档）" },
        ),
      ),
      interval: Type.Optional(
        Type.Number({ description: "add+unit=minute：每 N 分钟（默认 1）" }),
      ),
      hour: Type.Optional(
        Type.Number({
          description: "add+daily/weekly/monthly：时 0-23（默认 9）",
        }),
      ),
      minute: Type.Optional(
        Type.Number({ description: "add+hourly/daily/weekly/monthly：分 0-59（默认 0）" }),
      ),
      weekdays: Type.Optional(
        Type.Array(Type.Number(), {
          description: "add+weekly：1-7（周一=1），如 [1,3,5]",
        }),
      ),
      month_day: Type.Optional(
        Type.Number({ description: "add+monthly：几号 1-31（默认 1）" }),
      ),
      project: Type.Optional(
        Type.String({ description: "add：新会话工作目录（默认当前工作区）" }),
      ),
      tools: Type.Optional(
        Type.Union([Type.Literal("full+")], {
          description:
            "add/update：工具档位，只发 full+（无工具白名单，扩展与 MCP 工具可用）。ext/MCP 候选清单见 add 结果 select 字段，用 update 传 extensions/mcp 二次选择",
        }),
      ),
      extensions: Type.Optional(
        Type.Array(Type.String(), {
          description:
            "update：任务专属扩展清单（full+ 档 -e 源串，候选见 add 结果 select.extensions；全清单，enabled 标全局启用态）；[] = 一个不挂；不传 = 保持原值",
        }),
      ),
      mcp: Type.Optional(
        Type.Array(Type.String(), {
          description:
            "update：任务级 MCP server 名清单（候选见 add 结果 select.mcp，全清单，enabled 标全局开关态）；[] = 全部禁用；不传 = 保持原值（继承全局装载）。enabled:false 的 server 选中也能用：任务运行时 PF 会在任务项目的 .pi/mcp.json 写项目级启用覆盖",
        }),
      ),
    }),
    async execute(_toolCallId, params, _signal, _onUpdate, _ctx) {
      const body: Record<string, unknown> = { action: params.action };
      if (params.action === "add") {
        for (const key of [
          "title",
          "kind",
          "script_path",
          "prompt",
          "unit",
          "interval",
          "hour",
          "minute",
          "month_day",
          "project",
          "tools",
        ] as const) {
          const v = params[key];
          if (v !== undefined) body[key] = v;
        }
        if (Array.isArray(params.weekdays) && params.weekdays.length > 0) {
          body.weekdays = params.weekdays;
        }
        if (body.kind === undefined) body.kind = "agent";
        if (body.kind === "agent" && body.project === undefined) body.project = process.cwd();
      } else if (params.action === "update" || params.action === "delete") {
        if (params.id === undefined) {
          return {
            content: [
              { type: "text", text: `${params.action} 需要 id（先 list 获取任务 id）。` },
            ],
            details: { ok: false },
          };
        }
        body.id = params.id;
        if (params.action === "update") {
          for (const key of [
            "title",
            "enabled",
            "script_path",
            "prompt",
            "unit",
            "interval",
            "hour",
            "minute",
            "month_day",
            "project",
            "tools",
            "extensions",
            "mcp",
          ] as const) {
            const v = params[key];
            if (v !== undefined) body[key] = v;
          }
          if (Array.isArray(params.weekdays) && params.weekdays.length > 0) {
            body.weekdays = params.weekdays;
          }
        }
      }

      let res: Response;
      try {
        res = await fetch(endpoint!, {
          method: "POST",
          headers: {
            authorization: `Bearer ${token}`,
            "content-type": "application/json",
          },
          body: JSON.stringify(body),
        });
      } catch (e) {
        return {
          content: [
            {
              type: "text",
              text: `计划任务服务不可达（PF 端点未响应：${String(e)}）。请让用户在任务面板手动操作。`,
            },
          ],
          details: { ok: false },
        };
      }
      const data = (await res.json().catch(() => null)) as
        | (Record<string, unknown> & { ok?: boolean; error?: string })
        | null;
      if (!res.ok || !data || data.ok !== true) {
        const err = data?.error ?? `HTTP ${res.status}`;
        return {
          content: [
            {
              type: "text",
              text:
                params.action === "add"
                  ? `计划任务创建失败：${err}`
                  : params.action === "update"
                    ? `计划任务修改失败：${err}`
                    : params.action === "delete"
                      ? `计划任务删除失败：${err}`
                      : `计划任务查询失败：${err}`,
            },
          ],
          details: { ok: false },
        };
      }

      if (params.action === "add") {
        const next = fmtLocal(data.next_run_at as number | null);
        // kind 以服务端返回为准（显式字段，不藏文案里——模型可字段级自校验）
        const kind = data.kind === "script" ? "script" : "agent";
        let text = `已创建计划任务「${params.title ?? ""}」（id=${data.id ?? "?"}，类型=${kind}${next ? `，下次触发 ${next}` : "，当前停用"}）。到点 PF 会${kind === "script" ? "直接运行脚本" : "自动启动新会话执行指令"}）。`;
        // 二段式（2026-12-01）：agent 任务带 select 候选清单回显——清单只在
        // 需要显式配方时进上下文（不前置、不占工具描述）；[] 语义要讲明。
        // 项形状：ext = {source, desc?}（desc = 包 package.json description）；
        // mcp = {name, desc?}；字符串形状兼容旧服务端。
        const sel = data.select as
          | { extensions?: unknown[]; mcp?: unknown[] }
          | undefined;
        if (kind === "agent" && sel) {
          const fmt = (label: string, x: unknown) => {
            if (typeof x === "string") return x;
            const o = x as Record<string, unknown>;
            const key = label === "ext" ? "source" : "name";
            const base = typeof o[key] === "string" ? (o[key] as string) : "?";
            return typeof o.desc === "string" && o.desc
              ? `${base}（${o.desc}）`
              : base;
          };
          const exts = (sel.extensions ?? []).map((x) => fmt("ext", x));
          const mcps = (sel.mcp ?? []).map((x) => fmt("mcp", x));
          text += ` 工具档=full+。未配 extensions 时运行沿用全局启用集（当前 ${exts.length} 个）；未配 mcp 时全局 MCP 全量装载（当前 ${mcps.length} 个）。若任务需收窄或显式配方，立即 update（id=${data.id ?? "?"}）传 extensions（候选: ${exts.join(", ") || "无"}；[] = 一个不挂）与 mcp（候选: ${mcps.join(", ") || "无"}；[] = 全部禁用）。`;
        }
        return {
          content: [{ type: "text", text }],
          details: data,
        };
      }

      if (params.action === "update") {
        const kind = data.kind === "script" ? "script" : "agent";
        const next = fmtLocal(data.next_run_at as number | null);
        const state = data.enabled === true ? "启用" : "停用";
        return {
          content: [
            {
              type: "text",
              text: `已修改计划任务（id=${data.id ?? "?"}，类型=${kind}，当前${state}${next ? `，下次触发 ${next}` : ""}）。`,
            },
          ],
          details: data,
        };
      }
      if (params.action === "delete") {
        const runs = typeof data.deleted_runs === "number" ? data.deleted_runs : 0;
        return {
          content: [
            {
              type: "text",
              text: `已删除计划任务（id=${data.id ?? "?"}${runs > 0 ? `，连带运行记录 ${runs} 条` : ""}）。`,
            },
          ],
          details: data,
        };
      }

      // list：模型友好的紧凑文本（机器明细在 details）
      const tasks = Array.isArray(data.tasks) ? data.tasks : [];
      if (tasks.length === 0) {
        return {
          content: [{ type: "text", text: "当前没有计划任务。" }],
          details: data,
        };
      }
      const lines = tasks.map((t) => {
        const r = record(t);
        const sched = r.schedule ? describeSchedule(record(r.schedule)) : "?";
        const last = r.last_run ? describeLast(record(r.last_run)) : "未运行过";
        const kind = r.kind === "script" ? "脚本" : "agent";
        const detail =
          typeof r.detail === "string" && r.detail ? `，${r.detail.slice(0, 80)}` : "";
        return `- [${r.id}] ${r.title}（${kind}${detail}）— ${r.enabled ? "启用" : "停用"}，${sched}，下次 ${fmtLocal(r.next_run_at as number | null) ?? "—"}，上次 ${last}`;
      });
      return {
        content: [{ type: "text", text: `共 ${tasks.length} 个计划任务：\n${lines.join("\n")}` }],
        details: data,
      };
    },
  });
}

// ---- 展示辅助（无依赖，纯格式化）----

function record(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

function pad(n: number): string {
  return n < 10 ? `0${n}` : String(n);
}

function fmtLocal(ms: unknown): string | null {
  if (typeof ms !== "number" || !Number.isFinite(ms) || ms <= 0) return null;
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function describeSchedule(s: Record<string, unknown>): string {
  const hm = `${pad(Number(s.hour) || 0)}:${pad(Number(s.minute) || 0)}`;
  switch (s.unit) {
    case "minute":
      return `每 ${s.interval ?? 1} 分钟`;
    case "hourly":
      return `每小时第 ${s.minute ?? 0} 分`;
    case "daily":
      return `每天 ${hm}`;
    case "weekly": {
      const names = ["一", "二", "三", "四", "五", "六", "日"];
      const wd = Array.isArray(s.weekdays)
        ? (s.weekdays as unknown[])
            .map((w) => Number(w))
            .filter((w) => w >= 1 && w <= 7)
            .map((w) => `周${names[w - 1]}`)
            .join("、")
        : "";
      return `每${wd || "周?"} ${hm}`;
    }
    case "monthly":
      return `每月 ${s.month_day ?? 1} 日 ${hm}`;
    default:
      return JSON.stringify(s);
  }
}

function describeLast(r: Record<string, unknown>): string {
  const at = fmtLocal(r.finished_at);
  const outcome = typeof r.outcome === "string" ? r.outcome : "?";
  return `${outcome}${at ? ` @ ${at}` : ""}`;
}
