//! MCP 勾选菜单（043 定稿：完全对照 plugin_picker，勾选即生效；
//! 2026-12-01 二改：普通会话也走会话快照，全局文件只有设置页能改）。
//!
//! 入口 = 扩展按钮右边的 `server` 按钮（全局 mcp.json 无条目时整个
//! 隐藏）。与扩展按钮的两处刻意差异：
//!
//! - **不设档位守卫**：扩展只在 full+ 档挂载，MCP 各档都装载
//!   （builtin:mcp 全档放行），故按钮常亮可点。
//! - **勾选落点按宿主分流**（2026-12-01）：任务页表单勾选写任务配方
//!   （`tasks.page.mcp`），不碰文件；会话区（任务会话与普通会话同口径）
//!   勾选写**会话快照**（`tmp/mcp/<key>.json` 完整开关表）+ 配方镜像
//!   `rt.session_mcp_servers`，spawn 传 adapter 的 `--mcp-config`，下一轮
//!   `send_input` 空闲发送前重绑生效（turn 级）。**无论运行与否都必须标
//!   记** `pending_mcp_reload`——MCP 装载只在 pi 进程启动时读，空闲但活着
//!   的进程永远不会自己重读（真机 2026-11-03 教训）；运行中由
//!   `rebind_pending` 自动推迟到空闲发送（flag 不清）。
//! - **`~/.pi/agent/mcp.json` 从此只有设置页能写**：会话内的临时选择
//!   不再污染全局默认（否则新会话也跟着挂，要手动点回）。菜单底部
//!   「↺ 跟随全局默认」撤销会话显式集（置 None + 删快照 + 重绑）。
//! - **会话级 MCP 配置**（2026-12-01）：任务跑出来的会话带 MCP 配方 →
//!   spawn 写会话快照并传 `--mcp-config`。菜单读**快照开关表**（不再看
//!   全局 enabled），否则真机 2026-12-01 出现「菜单 0/0 / 无已配置，
//!   但 ghzw 明明可用」。普通会话没有快照时，初始勾选态回落全局合并集。

use gpui::{AnyElement, MouseButton, SharedString, div, prelude::*, px, rgb};

use super::Chat;
use super::picker_shell::{
    PAD, capped_list, capped_list_h, empty_row, picker_card, pill_anchor_edges,
};
use crate::appearance::theme::theme as T;

/// 行高（10 行限高 = `ROW_H × 10`，与 pi_extension_picker 一致）。
use super::picker_shell::ROW_H;

/// 菜单宿主：决定清单来源与勾选落点。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum McpHost {
    /// 任务页表单：清单 = 全局∪项目全量，勾选写任务配方（不碰文件）。
    TaskPage,
    /// 会话区（任务会话与普通会话同口径）：清单 = 全量，勾选写会话快照。
    Session,
}

/// 打开时的滚动位（勾选当即落盘，无「取消丢弃」态可存）。
pub(crate) struct McpPicker {
    pub(crate) scroll: gpui::ScrollHandle,
    /// 两宿主共用的「全局 ∪ 项目」MCP 全清单 `(名称, 传输, 生效态)`，
    /// **含全局关闭的 server**（2026-12-01 用户令：全 mcp 清单才能选）。
    /// TaskPage 的生效态 = 全局 `enabled`（真实勾选另看任务配方）；
    /// Session 的生效态 = 会话快照开关表（无快照回落全局 enabled）。
    pub(crate) entries: Option<Vec<(String, String, bool)>>,
    pub(crate) host: McpHost,
}

impl McpPicker {
    fn new(entries: Option<Vec<(String, String, bool)>>, host: McpHost) -> Self {
        Self {
            scroll: gpui::ScrollHandle::new(),
            entries,
            host,
        }
    }
}

impl Chat {
    /// 打开 MCP 菜单时的清单快照（**打开瞬间一次**：`mcp::load`/快照文件
    /// 都走盘，渲染帧不得重读）。返回 (清单, 宿主)：两宿主都回全量清单
    /// （含全局关闭的，才能选）。
    fn mcp_picker_snapshot(
        &mut self,
        cx: &mut gpui::Context<Self>,
    ) -> (Option<Vec<(String, String, bool)>>, McpHost) {
        if self.layout.content_view == crate::ContentView::Tasks {
            // 任务页表单：全量清单，初始勾选态 = 全局 enabled（真实勾选另看
            // 任务配方 checked()）；script 任务同口径（配方字段对 script 无效，
            // 但类型切回 Agent 时选择还在）
            let (entries, _) = pi_link::mcp::load(self.tasks.page.project.as_deref());
            let items = entries
                .iter()
                .map(|e| (e.name.clone(), e.transport().to_string(), e.enabled))
                .collect();
            return (Some(items), McpHost::TaskPage);
        }
        let rt = self.rt().read(cx);
        let want = rt.session_mcp_servers.clone();
        // 会话快照是 spawn/勾选写的完整开关表；优先级最高。普通会话没有
        // 快照时回落：配方 Some → 名单口径；None → 全局 enabled（跟随默认）。
        let switches = pi_link::paths::session_mcp_config_file(&rt.key)
            .map(|p| pi_link::mcp::read_session_switches(&p))
            .unwrap_or_default();
        let (entries, _) = pi_link::mcp::load(Some(&rt.cwd));
        let items = entries
            .iter()
            .map(|e| {
                let on = switches
                    .get(&e.name)
                    .copied()
                    .unwrap_or_else(|| match &want {
                        Some(list) => list.contains(&e.name),
                        None => e.enabled,
                    });
                (e.name.clone(), e.transport().to_string(), on)
            })
            .collect();
        (Some(items), McpHost::Session)
    }

    /// 自动化入口（无点击坐标）：锚点缺省走面板的右下兜底定位。
    pub(crate) fn open_mcp_picker(&mut self, cx: &mut gpui::Context<Self>) {
        self.dlg.pill_anchor = None;
        let (entries, host) = self.mcp_picker_snapshot(cx);
        self.dlg.mcp_picker = Some(McpPicker::new(entries, host));
        cx.notify();
    }

    /// MCP 按钮点击：已开则收，未开则打开（无档位守卫）。
    pub(crate) fn toggle_mcp_menu_at(
        &mut self,
        at: gpui::Point<gpui::Pixels>,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.dlg.mcp_picker.is_some() {
            self.dlg.mcp_picker = None;
            cx.notify();
            return;
        }
        self.dlg.pill_anchor = Some(crate::PillBtns::anchor(&self.dlg.pill_btn.mcp, at));
        let (entries, host) = self.mcp_picker_snapshot(cx);
        self.dlg.mcp_picker = Some(McpPicker::new(entries, host));
        cx.notify();
    }

    /// 勾选即生效，落点按宿主分流（全局文件从此只有设置页能写）：
    /// - TaskPage：写表单 `tasks.page.mcp` 白名单（随【保存】进 spec，不碰
    ///   文件、不标重绑——MCP 配方是未来 spawn 的参数）；
    /// - Session（任务会话与普通会话同口径）：写**本会话**快照 + 镜像
    ///   `rt.session_mcp_servers`，下一轮发送前重绑。
    pub(crate) fn mcp_picker_toggle(&mut self, name: &str, cx: &mut gpui::Context<Self>) {
        let (host, entries) = match self.dlg.mcp_picker.as_ref() {
            Some(p) => (p.host, p.entries.clone()),
            None => return,
        };
        if host == McpHost::Session {
            let Some(entries) = entries else { return };
            // 翻一个位，其它保持——写**完整**开关表（会话快照自描述）。
            let mut items: Vec<(String, String, bool)> = Vec::with_capacity(entries.len());
            let mut selected: Vec<String> = Vec::new();
            for (n, transport, on) in &entries {
                let next = if n == name { !*on } else { *on };
                if next {
                    selected.push(n.clone());
                }
                items.push((n.clone(), transport.clone(), next));
            }
            let enable: Vec<String> = items
                .iter()
                .filter(|(_, _, on)| *on)
                .map(|(n, _, _)| n.clone())
                .collect();
            let disable: Vec<String> = items
                .iter()
                .filter(|(_, _, on)| !*on)
                .map(|(n, _, _)| n.clone())
                .collect();
            let key = self.rt().read(cx).key.clone();
            let Some(path) = pi_link::paths::session_mcp_config_file(&key) else {
                self.set_status(
                    crate::i18n::tf("mcp.save_failed", &[("e", "no data dir".to_string())]),
                    cx,
                );
                return;
            };
            if let Err(e) = pi_link::mcp::write_session_mcp_config(&path, &enable, &disable) {
                self.set_status(crate::i18n::tf("mcp.save_failed", &[("e", e)]), cx);
                return;
            }
            let rt = self.rt();
            rt.update(cx, |r, _| {
                r.session_mcp_servers = Some(selected);
                r.pending_mcp_reload = true;
            });
            if let Some(p) = self.dlg.mcp_picker.as_mut() {
                p.entries = Some(items);
            }
            self.set_status(crate::i18n::tr("mcp.next_turn").to_string(), cx);
            cx.notify();
            return;
        }
        if let Some(entries) = entries {
            // None（沿用全局）先物化成全局启用集再增删——否则「勾一个就把
            // 其余全丢了」
            let mut list: Vec<String> = match &self.tasks.page.mcp {
                Some(l) => l.clone(),
                None => entries
                    .iter()
                    .filter(|(_, _, e)| *e)
                    .map(|(n, _, _)| n.clone())
                    .collect(),
            };
            match list.iter().position(|s| s.as_str() == name) {
                Some(i) => {
                    list.remove(i);
                }
                None => list.push(name.to_string()),
            }
            // 归一：按全清单顺序排（保存内容与勾选先后无关，dirty 比对稳定）
            list.sort_by_key(|n| {
                entries
                    .iter()
                    .position(|(e, _, _)| e == n)
                    .unwrap_or(usize::MAX)
            });
            list.dedup();
            self.tasks.page.mcp = Some(list);
            cx.notify();
            return;
        }
    }

    /// 「↺ 跟随全局默认」（仅普通会话显示）：撤销本会话显式集——置
    /// `None` + 删快照 + 标重绑。下一轮发送前重绑后严格回到全局基线
    /// （否则会话一旦点过就永久钉死旧集合）。任务会话不提供（配方属任务定义）。
    pub(crate) fn mcp_picker_follow_global(&mut self, cx: &mut gpui::Context<Self>) {
        let rt = self.rt();
        let key = rt.read(cx).key.clone();
        rt.update(cx, |r, _| {
            r.session_mcp_servers = None;
            r.pending_mcp_reload = true;
        });
        if let Some(path) = pi_link::paths::session_mcp_config_file(&key) {
            if let Err(e) = std::fs::remove_file(&path) {
                if e.kind() != std::io::ErrorKind::NotFound {
                    pi_link::client::ext_trace(&format!(
                        "mcp follow_global: remove snapshot failed: {e}"
                    ));
                }
            }
        }
        self.dlg.mcp_picker = None;
        self.set_status(crate::i18n::tr("mcp.follow_global_done").to_string(), cx);
        cx.notify();
    }

    /// mcp.json 已变更：标记活跃会话在下一轮空闲发送前重绑（幂等）。
    /// 运行中不清 flag、不掐轮 —— `rebind_pending` 开头的 agent_running
    /// 分支原样保留 flag，等到空闲发送那刻才 kill+respawn。
    pub(crate) fn mark_mcp_reload(&mut self, cx: &mut gpui::Context<Self>) {
        let rt = self.rt();
        rt.update(cx, |r, _| r.pending_mcp_reload = true);
    }
}

/// MCP 菜单条目（设置·子代理页用；composer 菜单 2026-12-01 改为按宿主
/// 分流自带清单，见 [`view`]）：全局 scope 服务器（含 disabled，`enabled`
/// 由调用方语义决定），按名称排序，`is_selected` 者稳定置顶。
/// 返回 (名称, 传输类型)。
pub(crate) fn mcp_menu_items(
    chat: &Chat,
    is_selected: &impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let mut items: Vec<&pi_link::mcp::ServerEntry> = chat
        .cfg
        .mcp_servers
        .iter()
        .filter(|s| s.scope == pi_link::mcp::Scope::Global)
        .collect();
    items.sort_by(|a, b| a.name.cmp(&b.name));
    items.sort_by_key(|s| !is_selected(&s.name));
    items
        .into_iter()
        .map(|s| (s.name.clone(), s.transport().to_string()))
        .collect()
}

/// MCP 菜单头（标题 + 已启用 n/total）：两侧共用同一版式。
pub(crate) fn mcp_menu_header(enabled: usize, total: usize) -> gpui::Div {
    let t = T();
    let ui = crate::appearance::ui_size;
    div()
        .px(px(PAD))
        .pt(px(PAD))
        .pb(px(PAD))
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .text_size(ui(12.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text))
                .child(SharedString::from(crate::i18n::tr("mcp.select"))),
        )
        .child(div().flex_1())
        .child(
            div()
                .text_size(ui(10.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(crate::i18n::tf(
                    "mcp.enabled_count",
                    &[("n", enabled.to_string()), ("total", total.to_string())],
                ))),
        )
}

/// 面板元素（`None` = 没开）。挂在 app root 上，锚点同扩展菜单。
pub(crate) fn view(
    chat: &Chat,
    weak: &gpui::WeakEntity<Chat>,
    window: &gpui::Window,
    cx: &mut gpui::Context<Chat>,
) -> Option<AnyElement> {
    let picker = chat.dlg.mcp_picker.as_ref()?;
    let t = T();

    // 清单来源按宿主分流（2026-12-01 用户令：全 mcp 清单，全局文件从此
    // 只有设置页能写）：
    // - 任务页表单 = 打开时快照的 全局∪项目 全量（含 disabled），勾选写
    //   `tasks.page.mcp`（任务配方），不写 mcp.json；
    // - 会话区（任务会话与普通会话同口径）= 同一份全量，生效态来自会话
    //   快照（无快照回落全局 enabled），勾选写会话快照；底部多一行
    //   「↺ 跟随全局默认」撤销会话显式集（仅普通会话）。
    let host = picker.host;
    let mut items: Vec<(String, String, bool)> = match &picker.entries {
        Some(v) => v.clone(),
        None => {
            let mut v: Vec<(String, String, bool)> = chat
                .cfg
                .mcp_servers
                .iter()
                .filter(|s| s.scope == pi_link::mcp::Scope::Global && s.enabled)
                .map(|s| (s.name.clone(), s.transport().to_string(), true))
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0));
            v
        }
    };
    let checked = |name: &str, enabled: bool| -> bool {
        match (host, chat.tasks.page.mcp.as_ref()) {
            (McpHost::TaskPage, Some(list)) => list.iter().any(|s| s.as_str() == name),
            _ => enabled,
        }
    };
    items.sort_by_key(|(name, _, enabled)| !checked(name, *enabled));
    let selected_n = items.iter().filter(|(n, _, e)| checked(n, *e)).count();
    let rows: Vec<AnyElement> = items
        .iter()
        .map(|(name, transport, enabled)| {
            let name = name.clone();
            let pick = name.clone();
            // 任务页：全局关闭的 server 标「· 全局关→任务启用」；任务会话：
            // 未选中的标「· 关」（生效态来自会话快照）
            let tag = match (host, *enabled) {
                (McpHost::TaskPage, false) => {
                    format!("{transport} · {}", crate::i18n::tr("mcp.global_off"))
                }
                (McpHost::Session, false) => {
                    format!("{transport} · {}", crate::i18n::tr("mcp.off"))
                }
                _ => transport.clone(),
            };
            mcp_row(
                weak,
                &name,
                checked(&name, *enabled),
                &tag,
                move |c, cx| c.mcp_picker_toggle(&pick, cx),
                t,
            )
        })
        .collect();
    let n_rows = rows.len();

    let mut body = rows;
    if body.is_empty() {
        body.push(empty_row(SharedString::from(crate::i18n::tr(
            "mcp.none_configured",
        ))));
    }

    // 「↺ 跟随全局默认」footer（仅普通会话且有显式集时）：与列表视觉分隔
    let show_follow = host == McpHost::Session && {
        let rt = chat.rt().read(cx);
        !rt.task_owned && rt.session_mcp_servers.is_some()
    };
    if show_follow {
        let row_weak = weak.clone();
        body.push(
            div()
                .id("mcp-follow-global")
                .h(px(ROW_H))
                .px(px(PAD))
                .flex()
                .items_center()
                .gap(px(crate::ui::tokens::space::SP3))
                .cursor_pointer()
                .border_t_1()
                .border_color(rgb(t.border))
                .hover(|s| s.bg(rgb(t.bg_hover)))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = row_weak.update(cx, |c, cx| c.mcp_picker_follow_global(cx));
                })
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(crate::i18n::tr("mcp.follow_global")))
                .into_any_element(),
        );
    } // 10 行限高：内容不到就按内容高（不出滚动条），超出才截到 300px 滚动
    let list_h = capped_list_h(n_rows + usize::from(show_follow));

    let header = mcp_menu_header(selected_n, items.len());

    // 锚点算法与扩展菜单一致（统一定位：按钮居中 + 半屏定向，唯一落点
    // pill_anchor_edges）
    let vp = window.viewport_size();
    let panel_w = px(320.);
    let pos = pill_anchor_edges(chat.dlg.pill_anchor, vp, panel_w);

    let layer = crate::ui::menu::menu_layer(None, weak, |c, _cx| c.dlg.mcp_picker = None);

    let card = crate::ui::overlay::stop_click(
        picker_card(pos, panel_w, t)
            .child(header)
            .child(capped_list("mcp-picker-list", &picker.scroll, list_h, body)),
    );
    Some(layer.child(card).into_any_element())
}

/// 勾选行：14px 勾选框 + 名称（等宽）+ 右侧传输类型小标。`on_toggle` 由
/// 调用方写入各自状态（composer 写 runtime，设置页写表单清单）。
pub(crate) fn mcp_row(
    weak: &gpui::WeakEntity<Chat>,
    name: &str,
    checked: bool,
    transport: &str,
    on_toggle: impl Fn(&mut Chat, &mut gpui::Context<Chat>) + 'static,
    t: &'static crate::appearance::theme::Theme,
) -> AnyElement {
    let ui = crate::appearance::ui_size;
    let row_weak = weak.clone();
    div()
        .id(SharedString::from(format!("mcp-row-{name}")))
        .h(px(ROW_H))
        .px(px(PAD))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.bg_hover)))
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            // 行内点击不冒泡到「点外关闭」
            cx.stop_propagation();
            let _ = row_weak.update(cx, |c, cx| on_toggle(c, cx));
        })
        .child(crate::ui::kit::checkbox(checked))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(ui(11.))
                .text_color(rgb(t.text))
                .child(SharedString::from(name.to_string())),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(ui(9.))
                .text_color(rgb(t.text_faint))
                .child(SharedString::from(transport.to_string())),
        )
        .into_any_element()
}
