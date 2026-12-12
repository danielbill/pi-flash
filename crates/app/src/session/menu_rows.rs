//! InputPanel 弹出菜单共用件：思考/工具预设档位表 + pill 菜单行渲染。
//!
//! 消费方两处：composer 胶囊菜单（shell/render/pill.rs）与设置·子代理页
//! 表单（模型/思考/工具下拉）——档位文案、行样式、激活判定只有这一份，
//! 两处不许再各自漂移（2026-11-07 子代理表单对齐 InputPanel）。

use gpui::{AnyElement, Context, MouseButton, SharedString, div, prelude::*, px, rgb};

use super::picker_shell::{PAD, ROW_H};
use crate::Chat;
use crate::appearance::theme::theme as T;
use crate::i18n::tr;
use pi_link::protocol::{ModelInfo, supported_thinking_levels};

/// pill 菜单一行：主文案 + 右侧说明 + ✓ 槽位。
pub(crate) struct PillRow {
    /// 档位键（回调拿它写状态）
    pub key: &'static str,
    /// 主文案（思考/工具菜单 = 键本身；工具 full+ 档显示自定义名）
    pub label: String,
    /// 右侧说明（ui11 text_dim）
    pub desc: String,
    pub active: bool,
}

/// 思考档位表：auto = 「使用 pi 默认设置」（清 override）恒为第一行；其余
/// 档按 [`supported_thinking_levels`] 按模型裁剪（pi models schema
/// `thinkingLevelMap` 语义：无元数据 = 全七档不裁剪，reasoning=false = 只
/// off，null 档隐藏，xhigh/max 需商家显式映射；选了不支持的档 pi 端
/// setThinkingLevel 会静默钳回，菜单只是 UI 对齐）。`cur` = 当前生效档
/// （"auto" = 未覆盖）。主文案 = 键，右侧 = 中文说明。
pub(crate) fn thinking_rows(cur: &str, model: Option<&ModelInfo>) -> Vec<PillRow> {
    const ROWS: [(&str, &str); 8] = [
        ("auto", "thinking.use_pi_default"),
        ("off", "thinking.off"),
        ("minimal", "thinking.minimal_reasoning"),
        ("low", "thinking.low_reasoning"),
        ("medium", "thinking.medium_reasoning"),
        ("high", "thinking.high_reasoning"),
        ("xhigh", "thinking.extra_high_reasoning"),
        ("max", "thinking.max_reasoning"),
    ];
    let allowed = supported_thinking_levels(model);
    ROWS.iter()
        .filter(|(k, _)| {
            let k = *k;
            k == "auto" || allowed.contains(&k)
        })
        .map(|(k, desc)| PillRow {
            key: k,
            label: (*k).to_string(),
            desc: tr(desc).to_string(),
            active: *k == cur,
        })
        .collect()
}

/// 目录查模型：按 (provider,id) 找 [`ModelInfo`]，供思考菜单按模型裁剪。
/// 查找顺序与 `catalog_slice_for` 同口径（2026-12-10）：**进程答案
/// （`models_by_cwd[cwd]`）优先**，未命中回落启动装载的全局目录
/// （catalog-cache ∪ models.json ∪ models-store）。此前只查 globals——
/// 进程已答到带 `thinkingLevelMap` 的真值，菜单却仍按缓存旧条目（无元数据
/// = 全档位）裁剪，是「新会话页思考档全量」的根因之一。查不到 → `None`
/// → 全档位。
pub(crate) fn catalog_model(
    c: &Chat,
    cx: &gpui::App,
    provider: &str,
    id: &str,
) -> Option<ModelInfo> {
    let cwd = c.rt().read(cx).cwd.to_string_lossy().to_string();
    let by_process = c
        .pool
        .models_by_cwd
        .get(&cwd)
        .and_then(|v| v.iter().find(|m| m.provider == provider && m.id == id))
        .cloned();
    by_process.or_else(|| {
        c.pool
            .globals
            .models
            .iter()
            .find(|m| m.provider == provider && m.id == id)
            .cloned()
    })
}

/// 会话当前生效模型键（pending 手选 > RPC state > 新会话默认），供
/// 「继承会话模型」的菜单（任务表单未选 / 子代理表单继承 / 插件
/// Session 档）裁剪思考档。链路对齐 input/area 标签显示链（2026-11-17）。
pub(crate) fn session_model_key(c: &Chat, cx: &Context<Chat>) -> Option<(String, String)> {
    let r = c.rt();
    let rt = r.read(cx);
    if let Some((p, id)) = rt.pending_model.as_ref() {
        return Some((p.clone(), id.clone()));
    }
    if let Some(m) = rt.state.as_ref().and_then(|s| s.model.as_ref()) {
        return Some((m.provider.clone(), m.id.clone()));
    }
    c.new_session_default().0
}

/// 工具预设三档表（2026-12-07 用户令：菜单收敛三档，全消费方同源）：
/// 只读 / 核心 / 扩展（2026-12-13 用户令改名）。主文案 = 中文档名
/// （`preset_display_label`，表内统一出显示名，消费方不许再二次加工），
/// 右侧 = 档位说明。`cur` = 当前
/// 预设键（profile「full+」档在子代理侧映射成 composer
/// 键 `custom` 后传入）。chat-only / full 旧档不再进任何菜单——档位本身
/// 与 spawn 分支保留（存量会话可能停在该档，pill 照显示
/// `preset_display_label`、可换出）。
pub(crate) fn tools_preset_rows(cur: &str) -> Vec<PillRow> {
    const ROWS: [(&str, &str); 3] = [
        ("read-only", "tools.preset_readonly_count"),
        ("default", "tools.preset_full_count"),
        // full+ = 全部工具 + 本会话选中扩展（默认档；清单按会话保存）
        ("custom", "tools.preset_full_desc"),
    ];
    ROWS.iter()
        .map(|(k, desc)| PillRow {
            key: k,
            // 档名中文化（2026-12-07 用户令）表内统一出：只读/核心/扩展
            // （2026-12-13 改名）——composer 与设置·子代理页共用，消费方禁再
            // 各自覆盖 label（上次只改 composer 消费端导致设置页露英文键，
            // 2026-12-08 修正）
            label: preset_display_label(k),
            desc: tr(desc).to_string(),
            active: *k == cur,
        })
        .collect()
}

/// 工具档显示名（2026-12-07 用户令：中文界面出中文档名；2026-12-13 用户令
/// 三档改名）：chat-only→仅聊天 / read-only→只读 / default→核心 / full→全量 /
/// custom→扩展。档名键 = i18n 表 `tools.preset_*_name` 三行相邻，InputPanel
/// 与设置·子代理页不许各自另译。composer 胶囊行、runtime `tool_preset_label`、
/// 任务表单 `tools_display`、设置·子代理页触发钮共用；未知键（configured 等
/// 运行态）原样返回。
pub(crate) fn preset_display_label(key: &str) -> String {
    match key {
        "chat-only" => tr("thinking.chat_only").to_string(),
        "read-only" => tr("tools.preset_readonly_name").to_string(),
        "default" => tr("tools.preset_default_name").to_string(),
        "full" => tr("tools.preset_full_name").to_string(),
        "custom" => tr("tools.preset_custom_name").to_string(),
        other => other.to_string(),
    }
}

/// pill 菜单行（✓槽位 + 主文案 + 右侧说明）：composer 胶囊菜单与设置页
/// 下拉共用。`on_pick` 由调用方写入各自状态（composer 写 runtime，设置写
/// 表单字段）；行内点击 stop_propagation，不冒泡到「点外关闭」。
pub(crate) fn pill_row(
    weak: &gpui::WeakEntity<Chat>,
    on_pick: impl Fn(&mut Chat, &mut gpui::Context<Chat>) + 'static,
    row: PillRow,
) -> AnyElement {
    let t = T();
    let weak = weak.clone();
    let key_id = row.key.replace('/', "+");
    div()
        .id(SharedString::from(format!("pm-row-{key_id}")))
        // 行内只有水平 PAD；上下不塞 padding（行高钉 ROW_H，与扩展菜单
        // 同款节奏，条目间不松散）
        .h(px(ROW_H))
        .px(px(PAD))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.bg_hover)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            let _ = weak.update(cx, |c, cx| on_pick(c, cx));
        })
        .child(
            div()
                .w(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .children(row.active.then(|| crate::ui::icon("check", 13., t.accent))),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(12.))
                .font_weight(if row.active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(rgb(t.text))
                .child(SharedString::from(row.label)),
        )
        // 说明右缘对齐禁 ml_auto（实测 CJK 标签参与测量时 auto margin
        // 收不满，各行墨缘差参差=英文菜单看着没对齐的根因；
        // pi_extension_picker.rs 同款结论）——flex_1 弹性垫片把说明
        // 顶到行内容右缘，中英两语右缘都钉死
        .child(div().flex_1())
        .child(
            div()
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(row.desc)),
        )
        .into_any_element()
}
