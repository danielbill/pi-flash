//! 配置文件页（002-1 定稿，两段）：01 Pi 核心配置文件 / 02 PF 核心配置
//! 文件。行 = 文件 chip（Zed 文件图标 + mono 文件名，点击在内容区打开）+
//! 说明栏（标题 + 灰字；警示备注为普通灰字并入说明栏）。auth.json 带锁标
//! （明文已掩码）；pf-auth.json 已退役（042-1），.bak 存量存在则列 .bak。
//! 段头右侧 = 目录全路径 + 资源管理器打开钮。无编辑、无扫描——扩展配置段
//! 已取消（决策记录见设计文档：pi 扩展无统一 settings 约定，PF 插件设置
//! 走各自面板）。

use std::path::PathBuf;

use super::*;

/// 一行配置文件：静态清单（路径运行时解析，缺文件不缺行——面板是清单页，
/// 不做磁盘扫描）。
struct CfgRow {
    /// file_icons 资产路径（002-1：json → code，markdown → book）
    icon: &'static str,
    /// chip 显示名（mono 一体，不拆 name/ext）
    file: String,
    title_key: &'static str,
    desc_key: &'static str,
    /// auth.json 锁标
    locked: bool,
    /// 完整路径；None（目录解析失败）时 chip 不可点
    path: Option<PathBuf>,
}

pub(crate) fn mc_config_files_view(
    _chat: &mut Chat,
    weak: &gpui::WeakEntity<Chat>,
) -> gpui::AnyElement {
    let t = T();
    let mut col = div().id("mc-cfgfiles").flex().flex_col().max_w_full();

    // —— 01 Pi 核心配置文件 ——
    let pi_dir = pi_link::paths::pi_agent_dir();
    col = col.child(section_head(
        "01",
        tr("settings.cfg.pi_core"),
        pi_dir.clone(),
        "cfg-open-pi",
        weak,
    ));
    for row in pi_rows(pi_dir) {
        col = col.child(file_row(row, weak, t));
    }

    // —— 02 PF 核心配置文件 ——
    let pf_dir = pi_link::paths::dir();
    col = col.child(section_head(
        "02",
        tr("settings.cfg.pf_core"),
        pf_dir.clone(),
        "cfg-open-pf",
        weak,
    ));
    for row in pf_rows(pf_dir) {
        col = col.child(file_row(row, weak, t));
    }

    col.into_any_element()
}

// —— 段头：编号徽 + 标题 + 右侧全路径 + 资源管理器打开钮 ——

fn section_head(
    num: &str,
    title: &str,
    dir: Option<PathBuf>,
    btn_id: &'static str,
    weak: &gpui::WeakEntity<Chat>,
) -> gpui::AnyElement {
    let t = T();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .pt(px(14.))
        .pb(px(6.))
        .child(
            // 编号徽（mono dim，与设计稿 01/02 徽同位）
            div()
                .font_family(crate::editor::markdown::MONO_FAMILY)
                .text_size(crate::appearance::ui_size(11.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_dim))
                .child(num.to_string()),
        )
        .child(
            div()
                .text_size(crate::appearance::ui_size(13.))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(t.text_muted))
                .child(SharedString::from(title.to_string())),
        )
        .child(div().flex_1())
        .children(dir.as_ref().map(|d| {
            let d = d.clone(); // 'static 闭包拿所有权，不捕借用
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(mono_text(d.display().to_string(), true))
                .child(crate::ui::kit::icon_btn(
                    btn_id,
                    weak,
                    "folder-open",
                    "file_tree.reveal_in_explorer",
                    false,
                    move |_, _| {
                        crate::services::shell_open::open_in_explorer(&d);
                    },
                ))
        }))
        .into_any_element()
}

// —— 行：文件 chip + 说明栏 ——

fn file_row(
    row: CfgRow,
    weak: &gpui::WeakEntity<Chat>,
    t: &'static crate::appearance::theme::Theme,
) -> gpui::AnyElement {
    let CfgRow {
        icon,
        file,
        title_key,
        desc_key,
        locked,
        path,
    } = row;
    let chip_id = SharedString::from(format!("cfgfile-{file}"));
    let click_path = path.clone();
    let weak = weak.clone(); // 'static 闭包拿所有权
    div()
        .flex()
        .items_center()
        .gap(px(crate::ui::tokens::space::SP6))
        .py(px(crate::ui::tokens::space::SP3))
        .border_b_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x40)))
        // 文件 chip 套定宽槽（表格列口径，说明栏左缘对齐）
        .child(chip_slot(cfg_chip(
            chip_id,
            icon,
            &file,
            locked,
            path.is_some(),
            weak,
            click_path,
            t,
        )))
        // 说明栏：标题 + 灰字（警示备注同款灰字，不额外渲染）
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(crate::ui::tokens::space::SP1))
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(rgb(t.text_muted))
                        .child(SharedString::from(tr(title_key).to_string())),
                )
                .child(
                    div()
                        .text_size(crate::appearance::ui_size(11.5))
                        .text_color(rgb(t.text_dim))
                        .child(SharedString::from(tr(desc_key).to_string())),
                ),
        )
        .into_any_element()
}

/// chip 定宽槽：说明栏左缘对齐（表格列口径，宽度随 UI 密度缩放，
/// 容下最长文件名 custom-provider.json）。槽链无交互方法，
/// 裸几何字面量合法（ui-raw 守卫只拦交互链）。
fn chip_slot(chip: gpui::AnyElement) -> gpui::AnyElement {
    div()
        .flex_shrink_0()
        .w(crate::appearance::ui_size(200.))
        .child(chip)
        .into_any_element()
}

/// 文件 chip 本体：交互链（几何全 tokens）。
#[allow(clippy::too_many_arguments)]
fn cfg_chip(
    chip_id: SharedString,
    icon: &'static str,
    file: &str,
    locked: bool,
    clickable: bool,
    weak: gpui::WeakEntity<Chat>,
    click_path: Option<PathBuf>,
    t: &'static crate::appearance::theme::Theme,
) -> gpui::AnyElement {
    div()
        .id(chip_id)
        .flex()
        .items_center()
        .gap(px(crate::ui::tokens::space::SP3))
        .px(px(crate::ui::tokens::space::SP5))
        .py(px(crate::ui::tokens::space::SP3))
        .rounded(px(crate::ui::tokens::radius::CARD))
        .border_1()
        .border_color(gpui::rgba(crate::appearance::theme::border_alpha(t, 0x66)))
        .when(clickable, |d| {
            d.cursor_pointer().hover(|s| s.bg(rgb(t.bg_hover)))
        })
        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
            cx.stop_propagation();
            if let Some(p) = click_path.clone() {
                let _ = weak.update(cx, |c, cx| c.open_file_tab(p.clone(), cx));
            }
        })
        .child(crate::ui::icon_path(icon, 14., t.text_muted))
        .when(locked, |d| {
            d.child(crate::ui::icon("lock", 12., t.text_dim))
        })
        .child(mono_text(file.to_string(), false))
        .into_any_element()
}

// —— 两段静态清单（002-1 §2）——

fn pi_rows(pi_dir: Option<PathBuf>) -> Vec<CfgRow> {
    let f = |name: &str| pi_dir.as_ref().map(|d| d.join(name));
    vec![
        CfgRow {
            icon: "icons/file_icons/book.svg",
            file: "AGENTS.md".into(),
            title_key: "settings.cfg.agents_md.title",
            desc_key: "settings.cfg.agents_md.desc",
            locked: false,
            path: f("AGENTS.md"),
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "settings.json".into(),
            title_key: "settings.cfg.settings_json.title",
            desc_key: "settings.cfg.settings_json.desc",
            locked: false,
            path: f("settings.json"),
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "models.json".into(),
            title_key: "settings.cfg.models_json.title",
            desc_key: "settings.cfg.models_json.desc",
            locked: false,
            path: f("models.json"),
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "auth.json".into(),
            title_key: "settings.cfg.auth_json.title",
            desc_key: "settings.cfg.auth_json.desc",
            locked: true,
            path: f("auth.json"),
        },
    ]
}

fn pf_rows(pf_dir: Option<PathBuf>) -> Vec<CfgRow> {
    let f = |name: &str| pf_dir.as_ref().map(|d| d.join(name));
    // pf-auth.json 已退役（042-1 迁入 pi auth.json）：.bak 存量存在则列 .bak
    let pf_auth = f("pf-auth.json");
    let pf_auth_bak = pf_auth
        .as_ref()
        .map(|p| {
            let mut s = p.as_os_str().to_os_string();
            s.push(".bak");
            PathBuf::from(s)
        })
        .filter(|p| p.exists());
    let (pf_auth_name, pf_auth_path) = match &pf_auth_bak {
        Some(p) => ("pf-auth.json.bak".to_string(), Some(p.clone())),
        None => ("pf-auth.json".to_string(), pf_auth),
    };
    vec![
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "app-settings.json".into(),
            title_key: "settings.cfg.app_settings_json.title",
            desc_key: "settings.cfg.app_settings_json.desc",
            locked: false,
            path: f("app-settings.json"),
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "custom-provider.json".into(),
            title_key: "settings.cfg.custom_provider_json.title",
            desc_key: "settings.cfg.custom_provider_json.desc",
            locked: false,
            path: f("custom-provider.json"),
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: pf_auth_name,
            title_key: "settings.cfg.pf_auth_json.title",
            desc_key: "settings.cfg.pf_auth_json.desc",
            locked: true,
            path: pf_auth_path,
        },
        CfgRow {
            icon: "icons/file_icons/code.svg",
            file: "workspace.json".into(),
            title_key: "settings.cfg.workspace_json.title",
            desc_key: "settings.cfg.workspace_json.desc",
            locked: false,
            path: f("workspace.json"),
        },
    ]
}
