//! Transcript system prompt + tool declarations.
//!
//! pi 0.86+ moved both out of `get_state`: every run appends a
//! `role:"system"` message to the transcript carrying `content` (appended to
//! the base prompt), `sections` (patched by name, `null` deletes),
//! `toolsAdded` / `toolsRemoved` (declaration deltas). pi's own state getter
//! replays those messages (`@earendil-works/pi-ai`
//! `utils/transcript.js` + `utils/text.js`), and that replay is the only
//! supported read — the CLI RPC exposes neither `systemPrompt` nor
//! `get_tools`.
//!
//! Both `get_messages` payloads and session-file entries feed this module:
//! entries may be raw messages or whole session entries (`{message: …}`).

use serde_json::Value;

/// One tool declaration as it appears in the transcript (`toolsAdded`).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDecl {
    pub name: String,
    pub description: String,
    /// JSON Schema as declared to the model (may be `Null` when absent).
    pub parameters: Value,
}

/// Current system prompt text + declared tools of one transcript.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TranscriptSystem {
    pub prompt: String,
    pub tools: Vec<ToolDecl>,
    /// 分类明细：`(label, text)`，label = `"content"`（基础 content 段）或
    /// section 名（preamble / tools / rules / skills / 扩展名…），text 为该类
    /// 的现值（sections 按 replay 后最新值）。`prompt` = 全部 text 按序
    /// `"\n\n"` 连接 —— token 分类统计（app 面板的比例条）以此为准。
    pub parts: Vec<(String, String)>,
}

/// transcript 从未写过 `tools` section 时的补插形态：裸名单逐行（无
/// description —— snippet 数据 transcript/RPC 均不暴露，拼 description 会把
/// 多段长文灌进列表，面板实测乱）；仅保证 agent 视图中恒存在的段不缺席。
pub fn render_tools_text(tools: &[ToolDecl]) -> String {
    let lines = if tools.is_empty() {
        "(none)".to_string()
    } else {
        tools
            .iter()
            .map(|t| format!("- {}", t.name))
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!("{lines}\n\nAdditional tools may be available.")
}

/// 工具声明按发往模型的 wire 形态（`{name, description, input_schema}` JSON）
/// 串接 —— 「工具声明」分类的 token 估算输入。
pub fn tools_wire_text(tools: &[ToolDecl]) -> String {
    tools
        .iter()
        .map(|t| {
            serde_json::to_string(&serde_json::json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.parameters,
            }))
            .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 系统提示词 token 消耗的 7 个大类（app 面板「分析块」的固定口径，顺序 =
/// 展示顺序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemBucket {
    /// PI 内置提示 + 全局 AGENTS.md
    GlobalPrompt,
    /// 工具说明文本（`tools` section）+ 核心内置工具声明
    SystemTools,
    Skills,
    /// 扩展/包注入的 section + 扩展注册的工具声明
    Plugins,
    /// MCP 网关工具声明（pi 1.0 的 MCP 工具描述不进提示词，走网关动态调用）
    Mcp,
    /// 项目 AGENTS.md（`project_context` 里非全局的 `<project_instructions>` 块）
    ProjectPrompt,
    /// `cwd` 等剩余 section
    Other,
}

/// 展示顺序 = 用户口径 1-7。
pub const SYSTEM_BUCKETS: [SystemBucket; 7] = [
    SystemBucket::GlobalPrompt,
    SystemBucket::SystemTools,
    SystemBucket::Skills,
    SystemBucket::Plugins,
    SystemBucket::Mcp,
    SystemBucket::ProjectPrompt,
    SystemBucket::Other,
];

/// pi 核心内置工具名（dist/core/tools，钉 1.3.0）。声明无来源字段，以此
/// 名单差集分桶：核心 → 系统工具，`mcp` → MCP，其余 → 插件。vendor bump
/// 时由协议符合性测试把关。
const CORE_TOOLS: &[&str] = &[
    "bash",
    "read",
    "write",
    "edit",
    "find",
    "grep",
    "ls",
    "powershell",
];

/// 提示词文本的有序分类分段：`(桶, 文本)`。顺序 = prompt 里的出现顺序；
/// 同一 part 内的碎片段（project_context 切块）已合并，part 之间保持独立
/// （跨 part 合并会改变 token 估算口径，且分段本就对应不同 section）。token
/// 统计（[`breakdown`]）与文本区按类铺背景色（app 面板）共用这一份切分。
///
/// `agent_dir` = pi 全局目录（`~/.pi/agent`）：`project_context` 里
/// `<project_instructions path="...">` 块的 path 落在该目录下 → 全局
/// AGENTS.md，否则 → 项目提示词；传 `None` 时全部按项目算。
pub fn segments(
    sys: &TranscriptSystem,
    agent_dir: Option<&std::path::Path>,
) -> Vec<(SystemBucket, String)> {
    let mut out: Vec<(SystemBucket, String)> = Vec::new();
    for (label, text) in &sys.parts {
        if text.is_empty() {
            continue;
        }
        let mut frags: Vec<(SystemBucket, &str)> = match label.as_str() {
            "content" | "preamble" | "rules" | "docs" => {
                vec![(SystemBucket::GlobalPrompt, text)]
            }
            "tools" => vec![(SystemBucket::SystemTools, text)],
            "skills" => vec![(SystemBucket::Skills, text)],
            "cwd" => vec![(SystemBucket::Other, text)],
            "project_context" => project_context_segments(text, agent_dir),
            // 未知名 section = 扩展/包注入（如 agent_browser）
            _ => vec![(SystemBucket::Plugins, text)],
        };
        // 同 part 内相邻同桶合并（切块产生的碎片拼回连续文本）；part 之间
        // 不合并 —— 分段保持 section 边界，估算口径与逐段一致
        let mut merged: Vec<(SystemBucket, String)> = Vec::new();
        for (b, seg) in frags.drain(..) {
            match merged.last_mut() {
                Some((b0, s0)) if *b0 == b => s0.push_str(seg),
                _ => merged.push((b, seg.to_string())),
            }
        }
        out.extend(merged);
    }
    out
}

/// 工具来源四栏（PF 工具定义面板左列表分组展示用；与 token 估算的
/// [`SystemBucket`] 是两套口径——那边按 token 成本分桶，这边按产品归属）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolOrigin {
    /// pi 出厂自带：内核工具（[`CORE_TOOLS`] = dist/core/tools）+ 内置
    /// 能力型扩展（codemode / tool_search，见 [`BUILTIN_EXT_TOOLS`]）。
    /// vendor bump 由协议符合性测试把关。注意：`mcp` 虽同为内置扩展，
    /// 但它是**外部接入网关**，单列 [`ToolOrigin::Mcp`]。
    Core,
    /// PF 生态：三个宿主扩展 + app 侧挂载扩展（plan 模式 / 046-S6 计划
    /// 任务）+ PF 插件市场插件（bac 的 session_recall 等）
    Flash,
    /// 用户自装扩展 / npm 包（pi-web-access、rpiv 等，默认兜底）
    Ext,
    /// MCP 外部接入网关：`mcp` 管理工具 + `mcp__<server>` 命名空间动态
    /// 工具。虽是 pi 内置扩展，但按接入形态单列。
    Mcp,
}

/// pi 出厂内置的**能力型**扩展工具（`dist/extensions/index.js`
/// builtInExtensions，随 pi 分发、不接外部服务）。`mcp` 同在此列但它是
/// 外部接入网关，单列 Mcp（见 [`ToolOrigin::Core`] 注）。
const BUILTIN_EXT_TOOLS: &[&str] = &["codemode", "tool_search"];

/// PF 宿主自有工具名名单（来源）：
/// - `pf-subagents`（[`crate::subagents`]）：`agent` / `subagent_send` /
///   `subagent_interrupt` / `subagent_list`
/// - `pfctx-manager`（[`crate::pfctx_manager`]）：`pfctx_manager`
/// - `pf-taskrunner`（[`crate::taskrunner`]）：`run_async` / `query_tasks` /
///   `stop_task`
/// - plan 模式扩展（app `mode::PRESENT_PLAN_TOOL`）：`present_plan`
/// - 计划任务扩展（app `tasks/schedule_task.ts`，046-S6，app 侧 spawn
///   `-e` 挂载、不在 dist/pi-flash/extensions）：`schedule_task`
/// - PF 插件市场插件（运行时 `~/.pi-flash/plugins/`，按装装载）：
///   `@pi-flash-plugins__background-auto-compact`（bac）的 `session_recall`
///
/// 声明无来源字段，同 [`CORE_TOOLS`] 一样靠名单差集；扩展侧改名由
/// parity 测试与 app 侧接线测试把关。（2026-12-09 四工具合一：旧
/// `agent` / `subagent_send` / `subagent_interrupt` / `subagent_list`
/// 收敛为单一 `subagent`；旧名不再进面板，但 app 侧建卡匹配双名兼容。）
const FLASH_TOOLS: &[&str] = &[
    "pfctx_manager",
    "present_plan",
    "query_tasks",
    "run_async",
    "schedule_task",
    "session_recall",
    "stop_task",
    "subagent",
];

/// 单个工具名的归属判定（[`grouped_tools`] 的分桶核）。`mcp` 与
/// `mcp__<server>` 命名空间工具是外部接入网关 → [`ToolOrigin::Mcp`]。
pub fn tool_origin(name: &str) -> ToolOrigin {
    if name == "mcp" || name.starts_with("mcp__") {
        ToolOrigin::Mcp
    } else if CORE_TOOLS.contains(&name) || BUILTIN_EXT_TOOLS.contains(&name) {
        ToolOrigin::Core
    } else if FLASH_TOOLS.contains(&name) {
        ToolOrigin::Flash
    } else {
        ToolOrigin::Ext
    }
}

/// 四栏分组（顺序固定 Core / Flash / Ext / Mcp，空组保留由展示层决定
/// 去留），组内按字母序（case-insensitive，原名决胜）——PF 工具定义面板
/// 左列表「分组 + 组内字母序」的唯一排序口径。
pub fn grouped_tools<'a>(tools: &'a [ToolDecl]) -> Vec<(ToolOrigin, Vec<&'a ToolDecl>)> {
    let mut groups: Vec<(ToolOrigin, Vec<&ToolDecl>)> = vec![
        (ToolOrigin::Core, Vec::new()),
        (ToolOrigin::Flash, Vec::new()),
        (ToolOrigin::Ext, Vec::new()),
        (ToolOrigin::Mcp, Vec::new()),
    ];
    for decl in tools {
        let idx = match tool_origin(&decl.name) {
            ToolOrigin::Core => 0,
            ToolOrigin::Flash => 1,
            ToolOrigin::Ext => 2,
            ToolOrigin::Mcp => 3,
        };
        groups[idx].1.push(decl);
    }
    for (_, group) in &mut groups {
        group.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
    }
    groups
}

/// 分组排序后的全局首项（空组跳过）——面板「未选中回落列表首项」与展示
/// 首行一致的口径。
pub fn grouped_first<'a>(tools: &'a [ToolDecl]) -> Option<&'a ToolDecl> {
    grouped_tools(tools)
        .into_iter()
        .flat_map(|(_, group)| group.into_iter())
        .next()
}

/// 各桶的工具声明（只含有声明的桶，按 SYSTEM_BUCKETS 顺序）：文本区
/// 「调用声明」折叠块与 [`breakdown`] 的声明 token 共用同一分桶。
pub fn declarations(sys: &TranscriptSystem) -> Vec<(SystemBucket, Vec<ToolDecl>)> {
    let mut core = Vec::new();
    let mut mcp = Vec::new();
    let mut plugins = Vec::new();
    for t in &sys.tools {
        if t.name == "mcp" {
            mcp.push(t.clone());
        } else if CORE_TOOLS.contains(&t.name.as_str()) {
            core.push(t.clone());
        } else {
            plugins.push(t.clone());
        }
    }
    [
        (SystemBucket::SystemTools, core),
        (SystemBucket::Mcp, mcp),
        (SystemBucket::Plugins, plugins),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .collect()
}

/// 把 transcript 系统态按 7 大类估算 token（[`estimate_tokens`] 口径）：
/// 文本走 [`segments`] 汇总，工具声明按名单分桶（核心 → 系统工具，`mcp` →
/// MCP，其余 → 插件）经 [`tools_wire_text`] 估算。
pub fn breakdown(sys: &TranscriptSystem, agent_dir: Option<&std::path::Path>) -> [u64; 7] {
    let mut out = [0u64; 7];
    let idx = |b: SystemBucket| SYSTEM_BUCKETS.iter().position(|x| *x == b).unwrap();

    for (bucket, text) in segments(sys, agent_dir) {
        out[idx(bucket)] += crate::estimate::estimate_tokens(&text);
    }

    for (bucket, tools) in declarations(sys) {
        out[idx(bucket)] += crate::estimate::estimate_tokens(&tools_wire_text(&tools));
    }
    out
}

/// 切 `project_context` 为有序分段：`<project_instructions path="...">…</
/// project_instructions>` 逐块按 path 归全局/项目，标签外的包装文字归项目桶。
fn project_context_segments<'a>(
    text: &'a str,
    agent_dir: Option<&std::path::Path>,
) -> Vec<(SystemBucket, &'a str)> {
    const OPEN: &str = "<project_instructions path=\"";
    const CLOSE: &str = "</project_instructions>";
    let norm = |s: &str| s.replace('/', "\\").to_ascii_lowercase();
    let global_prefix = agent_dir.map(|p: &std::path::Path| norm(p.to_string_lossy().as_ref()));

    let mut out: Vec<(SystemBucket, &str)> = Vec::new();
    let mut tail = text;
    while let Some(at) = tail.find(OPEN) {
        if at > 0 {
            // 标签前的包装文字归项目桶
            out.push((SystemBucket::ProjectPrompt, &tail[..at]));
        }
        let rest = &tail[at + OPEN.len()..];
        let Some(q) = rest.find('"') else { break };
        let path = &rest[..q];
        let Some(close) = rest[q..].find(CLOSE) else {
            break;
        };
        let body = &rest[q + 2..q + close]; // 路径引号后的 `>` 不算正文
        let is_global = global_prefix
            .as_ref()
            .is_some_and(|p: &String| norm(path).starts_with(p.as_str()));
        out.push((
            if is_global {
                SystemBucket::GlobalPrompt
            } else {
                SystemBucket::ProjectPrompt
            },
            body,
        ));
        tail = &rest[q + close + CLOSE.len()..];
    }
    if !tail.is_empty() {
        out.push((SystemBucket::ProjectPrompt, tail));
    }
    out
}

/// Text of a `content` value: a string, or the concatenated text blocks of an
/// array (pi-ai `contentText`).
fn content_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter(|b| b["type"].as_str() == Some("text"))
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Replay a transcript's system messages into the current system prompt and
/// tool set.
///
/// Mirrors pi-ai's `getCurrentSystemMessage` / `getSystemMessageText`:
///
/// - prompt = non-empty `content` parts followed by every live section value,
///   joined `\n\n` (section order = first-insert order, hence serde_json's
///   `preserve_order`)
/// - tools = replay `toolsRemoved` then `toolsAdded` over an insertion-ordered
///   map (re-declaring a name keeps its slot, exactly like a JS `Map.set`)
///
/// Returns `None` when the transcript carries no system message at all, so
/// callers can tell "not loaded" from "empty prompt".
pub fn transcript_system(entries: &[Value]) -> Option<TranscriptSystem> {
    let mut fold = TranscriptFold::new();
    for entry in entries {
        fold.apply(entry);
    }
    fold.finish()
}

/// 增量折算器（047-内存削减 P1-4）：系统提示词/工具声明的累积态。逐条
/// [`apply`](Self::apply) 与全量 [`transcript_system`] **同一折算口径**
/// （content 追加、sections 增删、tools 移除/声明、插入序保序）——app 侧
/// 增量喂单条 message_start 的 raw_system，不再整表持有原始 system 消息
/// （数百 run 长会话曾累积 6~30MB 常驻）。
///
/// `finish()` = None 表示从未见过 system 消息（「尚未加载」语义），与
/// [`transcript_system`] 的 None 同源。
#[derive(Debug, Default)]
pub struct TranscriptFold {
    parts: Vec<(String, String)>,
    sections: Vec<(String, String)>,
    tools: Vec<ToolDecl>,
    seen_system: bool,
}

impl TranscriptFold {
    pub fn new() -> Self {
        Self::default()
    }

    /// 折进一条原始条目（裸 message 或 `{message: …}` 包装均可）；非
    /// system 角色为 no-op（调用方无需预过滤）。
    pub fn apply(&mut self, entry: &Value) {
        let m = entry.get("message").unwrap_or(entry);
        if m["role"].as_str() != Some("system") {
            return;
        }
        self.seen_system = true;

        let text = content_text(&m["content"]);
        if !text.is_empty() {
            self.parts.push(("content".to_string(), text));
        }
        if let Some(patch) = m["sections"].as_object() {
            for (name, value) in patch {
                if value.is_null() {
                    self.sections.retain(|(n, _)| n != name);
                    continue;
                }
                let text = content_text(value);
                match self.sections.iter_mut().find(|(n, _)| n == name) {
                    Some(slot) => slot.1 = text,
                    None => self.sections.push((name.clone(), text)),
                }
            }
        }
        for removed in m["toolsRemoved"].as_array().into_iter().flatten() {
            if let Some(name) = removed["name"].as_str() {
                self.tools.retain(|t| t.name != name);
            }
        }
        for added in m["toolsAdded"].as_array().into_iter().flatten() {
            let Some(decl) = tool_of(added) else { continue };
            match self.tools.iter_mut().find(|t| t.name == decl.name) {
                Some(slot) => *slot = decl,
                None => self.tools.push(decl),
            }
        }
    }

    /// 产出当前折算态；从未见过 system 消息 → None。
    ///
    /// `tools` 段保留 transcript 原文（pi 每次 run 都 diff 重写，即最近一轮
    /// agent 视图真容，行文本 = promptSnippet 短句）；仅在整段被 sections
    /// patch 删除/从未写过时补插裸名单（[`render_tools_text`]），保证 agent
    /// 视图中恒存在的段不缺席（pi-flash-8krp）。description 不参与拼接：
    /// 它是多段长文，与 agent 视图的紧凑 snippet 行形态不符。
    pub fn finish(&self) -> Option<TranscriptSystem> {
        if !self.seen_system {
            return None;
        }
        let mut parts = self.parts.clone();
        parts.extend(self.sections.iter().cloned());
        if !parts.iter().any(|(label, _)| label == "tools") {
            let rendered = render_tools_text(&self.tools);
            let at = parts
                .iter()
                .position(|(label, _)| label != "content" && label != "preamble")
                .unwrap_or(parts.len());
            parts.insert(at, ("tools".to_string(), rendered));
        }
        Some(TranscriptSystem {
            prompt: parts
                .iter()
                .map(|(_, text)| text.as_str())
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n"),
            tools: self.tools.clone(),
            parts,
        })
    }
}

fn tool_of(v: &Value) -> Option<ToolDecl> {
    let name = v["name"].as_str()?.to_string();
    Some(ToolDecl {
        name,
        description: v["description"].as_str().unwrap_or("").to_string(),
        parameters: v.get("parameters").cloned().unwrap_or(Value::Null),
    })
}

#[cfg(test)]
mod tests;
