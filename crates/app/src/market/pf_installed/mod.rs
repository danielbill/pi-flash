//! PF 插件市场【已安装】页签（090-4 v4）：插件管理视图，版式对齐
//! settings-扩展页（左列表 + 右详情），差异：无安装栏，
//! 详情不出「说明 / 提示词大小」。
//!
//! 文件组织：渲染（列表 / 详情）在本文件；启停/卸载动作与卸载确认浮层在
//! [`actions`]。数据源 = PF 插件台账 `plugins.json`（市场安装的唯一落点），
//! **不是** pi 扩展 settings.json——所以 settings 页的行内启停开关 / 总开关 /
//! 更新全部不出（PF 插件没有持久启停概念，加载在启动扫描定死）。
//! 展示名 / 发布人 / 描述补全查市场索引（`pf_market::index_snapshot()`），索引
//! 拉不到时回落包名。
//!
//! 头段沿用 [`super::pf_market`] 的段骨架（居中外壳 + 页签行 + 计数 +
//! 错误行）；主体 = 定宽段盒子内 左列表（LIST_W=450，与 settings 五页同款）+
//! 右详情（状态 / 来源 / 路径 + 卸载垃圾桶，确认浮层 040 同款机制）。

mod actions;
mod settings;

pub(crate) use actions::remove_confirm_overlay;
pub(crate) use settings::{PfSettingsAnchors, PfSettingsDraft, menus_overlay};

use gpui::prelude::*;
use gpui::{AnyElement, FontWeight, MouseButton, SharedString, px, rgb};

use pi_link::pf_plugins;

use crate::Chat;
use crate::appearance::theme::Theme;
use crate::i18n::{tf, tr};
use crate::market::pf_market::{MONO, centered, index_snapshot, pf_updatable_entry, slice_shell};
use crate::market::pi_native_market::design::Metrics;
use crate::ui::kit::{
    LIST_W, config_switch, detail_shell, field, sidebar_item, sidebar_list, sidebar_shell,
};

/// 清单 ↔ 台账包名对账：`m.pkg` 是**目录名形态**（台账 name 经
/// `pf_plugins::dir_name` 转写，manifest/mod.rs pkg 字段契约），台账 name 是
/// npm 形态（`@scope/name`）——直比在 market 装的 scoped 包上永远不中
/// （dev 短名台账侥幸掩盖；2026-11-29 真机：market 装的 bac 设置区 / desc 链 /
/// display 回落三处全哑）。经 `dir_aliases` 展开比对，host_tabs 同款。
pub(crate) fn manifest_for<'a>(
    manifests: &'a [crate::pf_plugin::PluginManifest],
    name: &str,
) -> Option<&'a crate::pf_plugin::PluginManifest> {
    let aliases = pf_plugins::dir_aliases(name);
    manifests
        .iter()
        .find(|m| aliases.iter().any(|a| *a == m.pkg))
}

/// 一条已装插件（台账 × 索引 display 补全后的展示行）。
struct InstalledItem {
    name: String,
    display: String,
    version: String,
    source: String,
    disabled: bool,
    /// 索引上的更高版本（090-10；None = 已是最新 / 索引缺失）
    update: Option<String>,
    /// 本版 PF 拒载原因（090-10 迁移体验；None = 正常）——行标签 + 详情状态
    stale: Option<crate::pf_plugin::StaleKind>,
}

/// 【已安装】body：定宽段盒子内两栅（列表 / 详情），吃满骨架剩余高度。
/// 头段与底留白由 `pf_market::page_frame` 统一提供（两个页签共用一套骨架）。
pub(crate) fn body(chat: &Chat, weak: &gpui::WeakEntity<Chat>, m: &Metrics) -> AnyElement {
    let t = crate::appearance::theme::theme();
    let st = &chat.aux.market.pf;

    let items: Vec<InstalledItem> = {
        let ix = index_snapshot();
        // 未上架的包（dev 侧载/内层私有包）索引里查不到 display：回落已装
        // 清单的 title_zh，裸 slug 只作最后兑底（用户看名字，不看包名）
        let manifests = crate::pf_plugin::scan_manifests();
        st.ledger
            .iter()
            .map(|l| {
                let stale_entry = st.stale.iter().find(|s| s.name == l.name);
                let display = ix
                    .entry(&l.name)
                    .map(|e| e.display.zh.clone())
                    .or_else(|| manifest_for(&manifests, &l.name).map(|m| m.title_zh.clone()))
                    // 被拒清单 parse 不过、manifest_title_for 也拿不到：用扫描期
                    // peek 出的标题
                    .or_else(|| stale_entry.map(|s| s.title_zh.clone()))
                    // 停用插件被 scan 过滤、不在 manifests 里：盘上直读清单标题，
                    // 裸包名只作最后兜底
                    .or_else(|| crate::pf_plugin::manifest_title_for(&l.name))
                    .unwrap_or_else(|| l.name.clone());
                // 090-10：索引版本更高**且**新版 min_pf 满足（082 v2 定稿：
                // 提示算法加门，本版装不上的新版不出提示）→ 列表 ↑ + 详情更新钮
                let update = ix
                    .entry(&l.name)
                    .filter(|e| pf_updatable_entry(&l.version, e))
                    .map(|e| e.version.clone());
                InstalledItem {
                    name: l.name.clone(),
                    display,
                    version: l.version.clone(),
                    source: l.source.clone(),
                    disabled: l.disabled,
                    update,
                    stale: stale_entry.map(|s| s.kind.clone()),
                }
            })
            .collect()
    };

    let selected_name = st
        .section
        .clone()
        .filter(|s| items.iter().any(|i| &i.name == s))
        .or_else(|| items.first().map(|i| i.name.clone()));
    let selected = items
        .iter()
        .find(|i| Some(&i.name) == selected_name.as_ref());

    let removing = st.removing.clone();
    let pending = st.pending.clone();
    let weak_c = weak.clone();

    // ── 左列表（LIST_W，对齐 settings-扩展；无开关——PF 插件无持久启停）──
    // 列表头不再画「已安装」——页签行就在正上方，同一个词不重复
    // 上内距对齐右详情（detail_shell 的 p(15)）：左列表首行不再贴着段盒顶边
    let mut list = sidebar_list().px(px(7.)).pt(px(15.));
    for (n, item) in items.iter().enumerate() {
        let active = selected_name.as_deref() == Some(item.name.as_str());
        let weak_item = weak_c.clone();
        let name = item.name.clone();
        let weak_sw = weak_c.clone();
        let sw_name = item.name.clone();
        let enable = item.disabled;
        list = list.child(
            sidebar_item(format!("pf-installed-{n}-{}", item.name), active)
                .bg(rgb(t.bg))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = weak_item.update(cx, |c, cx| {
                        c.aux.market.pf.section = Some(name.clone());
                        cx.notify();
                    });
                })
                .child(
                    gpui::div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(SharedString::from(item.display.clone())),
                )
                // 需更新标签（090-10 迁移体验）：本版 PF 拒载该版本清单
                .children(item.stale.is_some().then(|| {
                    crate::ui::kit::tag(
                        &tr("market.pf.stale_tag"),
                        crate::ui::kit::warn_bg(),
                        crate::ui::kit::warn_fg(),
                    )
                }))
                .child(
                    gpui::div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .font_family(MONO)
                        .text_size(crate::appearance::ui_size(10.))
                        .text_color(rgb(t.text_faint))
                        .child(SharedString::from(item.version.clone()))
                        // ↑ 可更新（090-10）
                        .children(
                            item.update
                                .is_some()
                                .then(|| crate::ui::icon("arrow-up", 11., t.accent)),
                        ),
                )
                // 启停开关（090-4 v5）：停用 = PF 不装载不绘制（台账 disabled
                // 位 + 运行态 entry.disabled，状态栏/文件树/分发全部隐身）
                .child(config_switch(
                    SharedString::from(format!("pf-installed-sw-{n}")),
                    &weak_sw,
                    !item.disabled,
                    removing.is_some(),
                    move |c, cx| c.pf_toggle_plugin(sw_name.clone(), enable, cx),
                )),
        );
    }
    let sidebar = sidebar_shell("pf-installed-sidebar")
        .w(px(LIST_W))
        .bg(rgb(t.bg))
        .child(list);

    let detail = detail_pane(
        chat,
        selected,
        removing.as_deref(),
        pending.as_deref(),
        weak,
        t,
    );

    // 段盒吃满全高：centered 外壳必须是 flex（否则 flex_1 的 shell 在块级父里
    // 拿不到剩余高度 → 段盒只到内容高度，和【所有插件】页不一样高）
    let body = centered(
        slice_shell(m, false, true, t).flex_1().min_h_0().child(
            gpui::div()
                .flex_1()
                .min_h_0()
                .flex()
                .child(sidebar)
                .child(detail),
        ),
        m,
    )
    .flex_1()
    .min_h_0()
    .min_w_0()
    .flex();

    body.into_any_element()
}

/// 右详情（040 五行裁掉说明/提示词大小 → 状态 / 来源 / 路径）：
/// 名称行 = 展示名（mono semibold）+ [全局] 标 + 垃圾桶。
/// 契约 v6（003-1）：插件说明下方 = 统一插件设置区（[`settings::settings_rows`]）。
fn detail_pane(
    chat: &Chat,
    item: Option<&InstalledItem>,
    removing: Option<&str>,
    pending: Option<&str>,
    weak: &gpui::WeakEntity<Chat>,
    t: &'static Theme,
) -> AnyElement {
    // 没有选中/没有安装：详情栏留空（不加任何提示文案）
    let Some(item) = item else {
        return detail_shell("pf-installed-detail").into_any_element();
    };

    // 垃圾桶（settings-扩展同款 danger 盒；卸载本插件 → spinner，任一卸载中禁用）
    let removing_this = removing == Some(item.name.as_str());
    let updating_this = pending == Some(item.name.as_str());
    let busy_any = removing.is_some() || pending.is_some();

    // 更新钮（090-10：详情随列表同出升级入口；有新版才渲染）——
    // danger 盒同款几何，accent 描边；更新本插件 → 「更新中…」+ spinner，
    // 任一安装/卸载动作进行中都禁用
    let update_btn = item.update.is_some().then(|| {
        let weak_u = weak.clone();
        let name_u = item.name.clone();
        let mut btn = gpui::div()
            .id("pf-installed-update")
            .h(px(28.))
            .px(px(9.))
            .relative()
            .top(px(6.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(5.))
            .border_1()
            .border_color(super::pf_market::accent_alpha(t, 0.59))
            .bg(super::pf_market::accent_alpha(t, 0.06));
        if updating_this {
            btn = btn
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.accent))
                .child(tr("market.pf.updating"))
                .child(crate::ui::spinner(11., t.accent));
        } else if busy_any {
            btn = btn
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.accent))
                .opacity(0.5)
                .child(tr("market.btn.update"))
                .child(crate::ui::icon("arrow-up", 11., t.accent));
        } else {
            btn = btn
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.accent))
                .cursor_pointer()
                .hover(|s| s.bg(super::pf_market::accent_alpha(t, 0.1)))
                .child(tr("market.btn.update"))
                .child(crate::ui::icon("arrow-up", 11., t.accent))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    let _ = weak_u.update(cx, |c, cx| c.pf_update(name_u.clone(), cx));
                });
        }
        btn
    });

    let mut trash = gpui::div()
        .id("pf-installed-remove")
        .size(px(28.))
        // 视觉微调：标题是 mono 12px（字形重心偏下），垃圾桶要跟标题垂直居中对齐，
        // 整体下挪 6px（relative 不占布局，不动行高）
        .relative()
        .top(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .border_1()
        .border_color(gpui::rgba(crate::appearance::theme::danger_alpha(
            crate::appearance::theme::theme(),
            0x59,
        )))
        .bg(gpui::rgba(crate::appearance::theme::danger_alpha(
            crate::appearance::theme::theme(),
            0x0f,
        )));
    if removing_this {
        trash = trash.child(crate::ui::spinner(
            12.,
            crate::appearance::theme::theme().danger,
        ));
    } else {
        trash = trash.child(crate::ui::icon("icon-trash-solid", 14., t.danger));
    }
    if removing_this || removing.is_some() {
        trash = trash.opacity(0.5);
    } else {
        let weak_trash = weak.clone();
        let name = item.name.clone();
        trash = trash
            .cursor_pointer()
            .hover(|s| {
                s.bg(gpui::rgba(crate::appearance::theme::danger_wash(
                    crate::appearance::theme::theme(),
                )))
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                let _ = weak_trash.update(cx, |c, cx| c.pf_ask_remove(name.clone(), cx));
            });
    }

    // 索引补全：发布人（来源行）+ 一句话描述（说明行）
    let ix = index_snapshot();
    let entry = ix.entry(&item.name);
    let source_display = match &entry {
        Some(e) if !e.publisher.is_empty() => e.publisher.clone(),
        Some(_) => "Pi-Flash".to_string(),
        None => item.source.clone(),
    };
    // 说明来源链（契约 v6）：清单 desc（已装版本真源；dev 侧载不走索引 =
    // 唯一来源）→ 市场索引 desc（存量旧包）→ —
    let lang2 = crate::i18n::lang_ix() == 2;
    let manifest_desc = manifest_for(&crate::pf_plugin::scan_manifests(), &item.name)
        .filter(|m| !m.desc_zh.is_empty())
        .map(|m| {
            lang2
                .then(|| m.desc_en.clone().unwrap_or_else(|| m.desc_zh.clone()))
                .unwrap_or_else(|| m.desc_zh.clone())
        });
    let description = manifest_desc
        .or_else(|| {
            entry.and_then(|e| e.desc.as_ref()).map(|d| {
                if lang2 && !d.en.is_empty() {
                    d.en.clone()
                } else {
                    d.zh.clone()
                }
            })
        })
        .unwrap_or_else(|| "—".to_string());
    // 安装路径（版本化目录，与 install 落点一致）；索引/版本缺失退插件根目录
    let path = match pi_link::paths::plugins_dir() {
        Some(root) => {
            let base = root.join(pf_plugins::dir_name(&item.name));
            if item.version.is_empty() {
                base
            } else {
                base.join(&item.version)
            }
        }
        None => std::path::PathBuf::new(),
    };

    detail_shell("pf-installed-detail")
        .p(px(15.))
        .child(
            gpui::div()
                .flex()
                .items_center()
                .gap(px(8.))
                .min_h(px(28.))
                // 名前标后（与技能页 / settings-扩展 同款）
                .child(
                    gpui::div()
                        .font_family(crate::editor::markdown::MONO_FAMILY)
                        .text_size(crate::appearance::ui_size(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text))
                        .child(SharedString::from(item.display.clone())),
                )
                .child(gpui::div().flex_1())
                .children(update_btn)
                .child(trash),
        )
        .child(field(
            &tr("about.description"),
            gpui::div()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(description)),
        ))
        .child(field(
            &tr("pi_extensions.state"),
            gpui::div()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(match &item.stale {
                    // 本版 PF 拒载（090-10 迁移体验）：说清原因 + 该做什么
                    Some(crate::pf_plugin::StaleKind::SchemaUnsupported { got }) => {
                        tf("market.pf.stale_state", &[("got", got.to_string())])
                    }
                    Some(crate::pf_plugin::StaleKind::Invalid(reason)) => {
                        tf("market.pf.stale_invalid", &[("reason", reason.clone())])
                    }
                    None if item.disabled => tr("status.disabled").to_string(),
                    None => tr("status.enabled").to_string(),
                })),
        ))
        .child(field(
            &tr("extensions.source"),
            gpui::div()
                .text_size(crate::appearance::ui_size(12.))
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(source_display)),
        ))
        .child(field(
            &tr("extensions.path"),
            gpui::div()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::ui_size(11.))
                .text_color(rgb(t.text_dim))
                .child(SharedString::from(breakable_path(&path.to_string_lossy()))),
        ))
        // 统一插件设置（契约 v6，003-1）：整段字段区之后、容器自带 border_t
        // 横线分隔（用户定 2026-11-28：独立 1px div 实测不可见，改描边机制）；
        // 无设置段/停用插件 = None（零渲染，横线也不出）
        .children(settings::settings_rows(
            chat,
            weak,
            item,
            &chat.aux.market.pf.settings_anchors,
            t,
        ))
        .into_any_element()
}

/// 长路径折行（settings-扩展同款）：分隔符后插零宽空格。
fn breakable_path(path: &str) -> String {
    path.replace('\\', "\\\u{200b}").replace('/', "/\u{200b}")
}
