use super::*;
use serde_json::json;

/// pi-ai transcript.js/text.js parity: sections patch by name, prompts
/// append, tools replay add/remove, order follows first insertion.
#[test]
fn replays_sections_and_tools() {
    let entries = vec![
        json!({"role":"user","content":"hi"}),
        json!({"role":"system","content":"base",
        "sections":{"preamble":"P1","rules":"R1","tools":"T1"},
        "toolsAdded":[
            {"name":"read","description":"read a file","parameters":{"type":"object"}},
            {"name":"bash","description":"run","parameters":{"type":"object"}}
        ]}),
        json!({"role":"system","sections":{"rules":"R2","cwd":"/x","tools":null},
            "toolsRemoved":[{"name":"bash"}],
            "toolsAdded":[{"name":"edit","description":"edit","parameters":{"type":"object"}}]}),
    ];
    let sys = transcript_system(&entries).expect("has system message");
    // content + live sections in first-insert order; "tools" section deleted
    // from the transcript → 补插裸名单（agent 视图恒有 tools 段）；"cwd"
    // appended, "rules" patched in place.
    assert_eq!(
        sys.prompt,
        "base\n\nP1\n\n- read\n- edit\n\nAdditional tools may be available.\n\nR2\n\n/x"
    );
    let names: Vec<&str> = sys.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["read", "edit"]);
    assert_eq!(sys.tools[0].description, "read a file");
}

/// Re-declaring a name replaces the definition but keeps its slot (JS Map.set).
#[test]
fn tool_redeclaration_keeps_slot() {
    let entries = vec![
        json!({"role":"system","toolsAdded":[{"name":"a","description":"1"},{"name":"b","description":"2"}]}),
        json!({"role":"system","toolsAdded":[{"name":"a","description":"1b"}]}),
    ];
    let sys = transcript_system(&entries).expect("has system message");
    let names: Vec<&str> = sys.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(sys.tools[0].description, "1b");
    assert_eq!(sys.tools[1].description, "2");
}

/// Whole session entries (`{message:{…}}`) parse the same as raw messages,
/// and a transcript without any system message reports None (≠ empty prompt).
#[test]
fn accepts_entries_and_reports_absent() {
    let entries = vec![
        json!({"type":"message","id":"a","message":{"role":"system","sections":{"a":"A"}}}),
        json!({"type":"message","id":"b","message":{"role":"user","content":"x"}}),
    ];
    assert_eq!(
        transcript_system(&entries).expect("sys").prompt,
        "(none)\n\nAdditional tools may be available.\n\nA",
        "无声明的 transcript 也补出 tools 段，插在自定义 section 之前"
    );
    assert!(transcript_system(&[json!({"role":"user","content":"x"})]).is_none());
}

/// tools 段恒存在：无 tools section 的 transcript 也补出（声明空 → `(none)`）。
#[test]
fn tools_part_present_even_without_declarations() {
    let entries =
        vec![json!({"type":"message","id":"a","message":{"role":"system","sections":{"a":"A"}}})];
    let sys = transcript_system(&entries).expect("sys");
    let tools_part = sys
        .parts
        .iter()
        .find(|(label, _)| label == "tools")
        .map(|(_, text)| text.as_str())
        .expect("tools part always present");
    assert_eq!(tools_part, "(none)\n\nAdditional tools may be available.");
}

/// tools 段被 sections patch 删除后，finish 补插裸名单（无 description，
/// snippet 数据 transcript 不暴露，不拼长文）；原文本在时保留原文不动。
#[test]
fn tools_part_always_present_and_replayed_from_declarations() {
    let entries = vec![
        json!({"role":"system","content":"base",
        "sections":{"tools":"T-old"},
        "toolsAdded":[
            {"name":"read","description":"read a file","parameters":{"type":"object"}},
            {"name":"bash","description":"run","parameters":{"type":"object"}}
        ]}),
        // sections.tools:null 删除快照 + 声明摘除 bash —— 剩 read
        json!({"role":"system","sections":{"tools":null},
            "toolsRemoved":[{"name":"bash"}]}),
    ];
    let sys = transcript_system(&entries).expect("sys");
    let tools_part = sys
        .parts
        .iter()
        .find(|(label, _)| label == "tools")
        .map(|(_, text)| text.as_str())
        .expect("tools part always present");
    assert_eq!(tools_part, "- read\n\nAdditional tools may be available.");
    // transcript 写过 tools 段且未被删：保留原文不动（pi 每 run diff 重写，
    // 即最近一轮 agent 视图真容）
    let entries = vec![
        json!({"role":"system","sections":{"tools":"T-keep"},
        "toolsAdded":[{"name":"edit","description":"edit","parameters":null}]}),
        json!({"role":"system","sections":{"rules":"R"}}),
    ];
    let sys = transcript_system(&entries).expect("sys");
    let tools_part = sys
        .parts
        .iter()
        .find(|(label, _)| label == "tools")
        .map(|(_, text)| text.as_str())
        .expect("tools part");
    assert_eq!(tools_part, "T-keep", "原文保留，不重拼");
}

/// breakdown：7 桶归属 + project_context 按路径切全局/项目。
#[test]
fn breakdown_buckets_sections_and_tools() {
    use super::super::estimate::estimate_tokens;
    use SystemBucket::*;
    let entries = vec![json!({
        "role": "system",
        "content": "base prompt",
        "sections": {
            "preamble": "you are pi",
            "tools": "<tools>- read</tools>",
            "rules": "<rules>- be careful</rules>",
            "skills": "<skills>- mx-data</skills>",
            "cwd": "<cwd>D:/x</cwd>",
            "ext_thing": "<ext_thing>extension rules</ext_thing>",
            "project_context": concat!(
                "<project_context>Project-specific:\n",
                "<project_instructions path=\"C:\\Users\\u\\.pi\\agent\\AGENTS.md\">global rules</project_instructions>\n",
                "<project_instructions path=\"D:/repo/AGENTS.md\">project rules</project_instructions>",
            ),
        },
        "toolsAdded": [
            {"name":"read","description":"read a file"},
            {"name":"mcp","description":"mcp gateway"},
            {"name":"computer_use_click","description":"click"},
        ],
    })];
    let sys = transcript_system(&entries).expect("sys");
    let b = breakdown(&sys, Some(std::path::Path::new("C:/Users/u/.pi/agent")));

    let at = |bucket: SystemBucket| SYSTEM_BUCKETS.iter().position(|x| *x == bucket).unwrap();
    let t = |s: &str| estimate_tokens(s);
    let tool_est = |names: &[&str]| {
        let subset: Vec<ToolDecl> = sys
            .tools
            .iter()
            .filter(|d| names.contains(&d.name.as_str()))
            .cloned()
            .collect();
        t(&tools_wire_text(&subset))
    };
    // 全局 = content + preamble + rules + 全局 AGENTS 块
    assert_eq!(
        b[at(GlobalPrompt)],
        t("base prompt") + t("you are pi") + t("<rules>- be careful</rules>") + t("global rules")
    );
    assert_eq!(b[at(Skills)], t("<skills>- mx-data</skills>"));
    assert_eq!(
        b[at(SystemTools)],
        t("<tools>- read</tools>") + tool_est(&["read"])
    );
    assert_eq!(b[at(Mcp)], tool_est(&["mcp"]));
    assert_eq!(
        b[at(Plugins)],
        t("<ext_thing>extension rules</ext_thing>") + tool_est(&["computer_use_click"])
    );
    assert_eq!(b[at(Other)], t("<cwd>D:/x</cwd>"));
    // declarations：分桶与 breakdown 的声明部分一致
    let decls = declarations(&sys);
    assert_eq!(
        decls,
        vec![
            (SystemTools, vec![sys.tools[0].clone()]),
            (Mcp, vec![sys.tools[1].clone()]),
            (Plugins, vec![sys.tools[2].clone()]),
        ]
    );
    // 项目 = 包装句 + 块间换行 + 项目 AGENTS 块（分段逐段估算）
    assert_eq!(
        b[at(ProjectPrompt)],
        t("<project_context>Project-specific:\n") + t("\nproject rules")
    );

    // agent_dir 传 None：所有块归项目，全局只剩非 project_context 部分
    let b = breakdown(&sys, None);
    assert_eq!(
        b[at(GlobalPrompt)],
        t("base prompt") + t("you are pi") + t("<rules>- be careful</rules>")
    );
    assert!(b[at(ProjectPrompt)] > t("project rules"));
}

/// segments：分段顺序 = prompt 顺序；project_context 切块产生全局/项目
/// 交替段；同 part 内相邻同桶合并、part 之间不合并。
#[test]
fn segments_follow_prompt_order() {
    use SystemBucket::*;
    let entries = vec![json!({
        "role": "system",
        "content": "base",
        "sections": {
            "skills": "S",
            // json! 按 JSON 原文解析字面量：\\\\ 在值里是双反斜杠；
            // 这里源码写 \\u → JSON \u… 值即单反斜杠路径
            "project_context": "<pc>wrap <project_instructions path=\"C:\\u\\.pi\\agent\\AGENTS.md\">G</project_instructions>|<project_instructions path=\"D:/p/AGENTS.md\">P</project_instructions>",
        },
    })];
    let sys = transcript_system(&entries).expect("sys");
    let segs = segments(&sys, Some(std::path::Path::new("C:/u/.pi/agent")));
    assert_eq!(
        segs,
        vec![
            (GlobalPrompt, "base".to_string()),
            // tools 段恒存在（无声明 → `(none)`，pi-flash-8krp）
            (
                SystemTools,
                "(none)\n\nAdditional tools may be available.".to_string()
            ),
            (Skills, "S".to_string()),
            // 前缀 "wrap " 与分隔符 "|" 各自归项目，但中间隔着全局块，
            // 三个项目段被全局块隔开：wrap / G / |P
            (ProjectPrompt, "<pc>wrap ".to_string()),
            (GlobalPrompt, "G".to_string()),
            (ProjectPrompt, "|P".to_string()),
        ]
    );
}

/// project_context_segments：原始切分（未合并）；标签外文字归项目、
/// 路径归一化（/ 与 \ 等价、大小写不敏感）。
#[test]
fn split_project_context_by_path() {
    let text = "head <project_instructions path=\"C:/Users/u/.pi/agent/AGENTS.md\">G</project_instructions> mid <project_instructions path=\"D:\\repo\\AGENTS.md\">P</project_instructions> tail";
    let segs =
        project_context_segments(text, Some(std::path::Path::new("c:\\users\\u\\.pi\\agent")));
    assert_eq!(
        segs,
        vec![
            (SystemBucket::ProjectPrompt, "head "),
            (SystemBucket::GlobalPrompt, "G"),
            (SystemBucket::ProjectPrompt, " mid "),
            (SystemBucket::ProjectPrompt, "P"),
            (SystemBucket::ProjectPrompt, " tail"),
        ]
    );
}

/// P1-4（047-内存削减）：TranscriptFold 增量折算与全量 transcript_system
/// 逐条等价——content 追加 / sections 增删 / tools 移除声明 / 非 system
/// no-op / 从未见过 system 消息 finish=None。
#[test]
fn fold_incremental_equals_batch() {
    let m1 = json!({"role":"system","content":"base prompt",
        "toolsAdded":[{"name":"read","description":"d","parameters":{"type":"object"}}]});
    let m2 = json!({"role":"system","sections":{"rules":"R1"},
        "toolsAdded":[{"name":"bash","description":"b","parameters":null}]});
    let m3 = json!({"role":"system","sections":{"rules":null},
        "toolsRemoved":[{"name":"read"}]});
    let noise = json!({"role":"user","content":"not a system message"});
    let all = [m1, m2, m3, noise];

    let batch = transcript_system(&all).expect("batch fold");
    let mut fold = TranscriptFold::new();
    for e in &all {
        fold.apply(e);
    }
    let mut fold = TranscriptFold::new();
    for e in &all {
        fold.apply(e);
    }
    let incremental = fold.finish().expect("incremental fold");
    assert_eq!(batch, incremental, "增量与全量逐字段一致");
    // 折算语义抽查
    assert!(incremental.prompt.contains("base prompt"));
    assert!(
        !incremental.prompt.contains("R1"),
        "sections:null 删除规则段"
    );
    assert!(
        !incremental.tools.iter().any(|t| t.name == "read"),
        "toolsRemoved 生效"
    );
    assert!(
        incremental.tools.iter().any(|t| t.name == "bash"),
        "toolsAdded 保留"
    );
    // 包装形态（{message: …}）与裸 message 同口径
    let wrapped = json!({"id":"e1","parentId":"e0","message": all[1]});
    let mut f = TranscriptFold::new();
    f.apply(&wrapped);
    assert!(f.finish().is_some(), "包装条目可折算");

    // 从未见过 system 消息 → finish None（「尚未加载」语义）
    let mut f = TranscriptFold::new();
    f.apply(&all[3]);
    assert!(f.finish().is_none());
}

// -------------------------------------------------------------------------
// 工具四栏分组（ToolOrigin / grouped_tools）：PF 工具定义面板口径
// -------------------------------------------------------------------------

fn decl(name: &str) -> ToolDecl {
    ToolDecl {
        name: name.to_string(),
        description: String::new(),
        parameters: Value::Null,
    }
}

#[test]
fn tool_origin_buckets_four_ways() {
    // Core = pi 内核名单（dist/core/tools）+ 内置能力型扩展
    assert_eq!(tool_origin("read"), ToolOrigin::Core);
    assert_eq!(tool_origin("grep"), ToolOrigin::Core);
    assert_eq!(tool_origin("powershell"), ToolOrigin::Core);
    assert_eq!(tool_origin("codemode"), ToolOrigin::Core);
    assert_eq!(tool_origin("tool_search"), ToolOrigin::Core);
    // Flash = PF 生态（三宿主扩展 + plan 模式 + 046-S6 计划任务 + PF 插件 bac）
    assert_eq!(tool_origin("subagent"), ToolOrigin::Flash);
    // 四工具合一前的旧名不再是任何工具：别的扩展若注册同名工具归 Ext
    assert_eq!(tool_origin("agent"), ToolOrigin::Ext);
    assert_eq!(tool_origin("pfctx_manager"), ToolOrigin::Flash);
    assert_eq!(tool_origin("bash_bg_task"), ToolOrigin::Flash);
    assert_eq!(tool_origin("present_plan"), ToolOrigin::Flash);
    assert_eq!(tool_origin("schedule_task"), ToolOrigin::Flash);
    assert_eq!(tool_origin("session_recall"), ToolOrigin::Flash);
    // pf-taskrunner 旧名（run_async/query_tasks/stop_task）已死：归 Ext 兜底
    assert_eq!(tool_origin("run_async"), ToolOrigin::Ext);
    assert_eq!(tool_origin("query_tasks"), ToolOrigin::Ext);
    assert_eq!(tool_origin("stop_task"), ToolOrigin::Ext);
    // Ext = 用户自装 npm 包 / 扩展（默认兜底）
    assert_eq!(tool_origin("ask_user_question"), ToolOrigin::Ext);
    assert_eq!(tool_origin("web_search"), ToolOrigin::Ext);
    assert_eq!(tool_origin("anything_else"), ToolOrigin::Ext);
    // Mcp = 外部接入网关（`mcp` + `mcp__<server>` 命名空间）
    assert_eq!(tool_origin("mcp"), ToolOrigin::Mcp);
    assert_eq!(tool_origin("mcp__ghzw"), ToolOrigin::Mcp);
}

#[test]
fn grouped_tools_fixed_order_and_alphabetical() {
    let tools = vec![
        decl("web_search"),
        decl("write"),
        decl("pfctx_manager"),
        decl("bash"),
        decl("subagent"),
        decl("bash_bg_task"),
        decl("read"),
        decl("mcp"),
        decl("codemode"),
        decl("session_recall"),
        decl("mcp__ghzw"),
    ];
    let groups = grouped_tools(&tools);
    assert_eq!(groups.len(), 4);
    assert_eq!(groups[0].0, ToolOrigin::Core);
    assert_eq!(groups[1].0, ToolOrigin::Flash);
    assert_eq!(groups[2].0, ToolOrigin::Ext);
    assert_eq!(groups[3].0, ToolOrigin::Mcp);
    // 组内字母序（case-insensitive）
    let names: Vec<&str> = groups[0].1.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["bash", "codemode", "read", "write"]);
    let names: Vec<&str> = groups[1].1.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "bash_bg_task",
            "pfctx_manager",
            "session_recall",
            "subagent"
        ]
    );
    let names: Vec<&str> = groups[2].1.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["web_search"]);
    let names: Vec<&str> = groups[3].1.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["mcp", "mcp__ghzw"]);
}

#[test]
fn grouped_tools_keeps_empty_groups_and_borrows() {
    let tools = vec![decl("bash")];
    let groups = grouped_tools(&tools);
    assert_eq!(groups.len(), 4, "空组保留，展示层决定去留");
    assert_eq!(groups[0].1.len(), 1);
    assert!(groups[1].1.is_empty());
    assert!(groups[2].1.is_empty());
    assert!(groups[3].1.is_empty());
}
