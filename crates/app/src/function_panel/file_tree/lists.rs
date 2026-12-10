//! 文件树/变更列表体（itlq.12 自 file_tree.rs 切出，纯结构搬移）：主树
//! vlist（行内新建虚拟行落点 + sticky 祖先链装饰）、「只看变更」扁平
//! vlist（文件名前置 + 目录段后置 dim）+ 共用滚动条条带。行渲染本体在
//! `super::rows`（tree_row / changes_row）。

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    HighlightStyle, SharedString, StyledText, UniformListDecoration, div, prelude::*, px, rgb,
};

use crate::Chat;
use crate::appearance::theme;
use crate::function_panel::file_tree_drag::{TreeDrag, drag_items};
use crate::function_panel::file_tree_edit::{
    edit_chrome, edit_input_slot, tree_edit_row, validation_note,
};
use crate::function_panel::file_tree_sticky::StickyAncestors;
use crate::services::file_tree::TreeRow;
use crate::ui::{VListHeight, vlist};
use crate::{i18n::tr, same_path};

use super::{FILE_TREE_LIST_ID, ROW_H};

/// 主树列表体：行内新建虚拟行的落点计算 + sticky 祖先链装饰 + vlist。
/// 会话列表同款滚动条挂法：vlist 自带的 menu_scrollbar 关掉，改 relative
/// 包裹 + 右缘 absolute 条；容器 px(6) → 条外扩 6 抵消，右缘齐 dock 右缘
/// （同会话列表贴边）。
pub(crate) fn tree_list_view(
    chat: &Chat,
    rows: Arc<Vec<TreeRow>>,
    weak: &gpui::WeakEntity<Chat>,
    cx: &mut gpui::Context<Chat>,
) -> gpui::AnyElement {
    let weak = weak.clone();
    let weak_bg = weak.clone();
    let weak_root_drop = weak.clone();
    let root_bg = chat.ws.tree_root.clone();
    let edit = chat.dlg.tree_edit.clone();
    // 021 多选：行高亮对象 = 动作对象集（Zed effective_entries 合并规则，
    // 活动条目与标记集的并语义）；拖拽载荷带标记集起手快照
    let sel_set = std::sync::Arc::new(chat.tree_effective_sel());
    let drag_marked = std::sync::Arc::new(
        chat.ws
            .tree_marked
            .iter()
            .map(|p| {
                let is_dir = chat
                    .ws
                    .tree_rows
                    .iter()
                    .find(|r| same_path(&r.path, p))
                    .map(|r| r.is_dir)
                    .unwrap_or(p.is_dir());
                (p.clone(), is_dir)
            })
            .collect::<Vec<_>>(),
    );
    // 新建行的落点（Zed new_entry：虚拟行插在目录行下方、子项之前；
    // 目标 = 项目根时插列表顶）。改名行不注入（原地替换该行）。公式收在
    // Chat::tree_new_edit_slot，open_file_new 的编辑行自动滚动同源。
    let edit_slot: Option<(usize, usize)> = edit.as_ref().and_then(|e| match &e.kind {
        crate::function_panel::TreeEditKind::New { dir } => Some(chat.tree_new_edit_slot(dir)),
        crate::function_panel::TreeEditKind::Rename { .. } => None,
    });
    let edit_ix = edit_slot.map(|(ix, _)| ix);
    let total = rows.len() + edit_slot.map_or(0, |_| 1);
    // 键入中的文件名（Zed：新建文件行的类型图标跟名字实时换）
    let live_name = edit
        .as_ref()
        .map(|e| e.input.read(cx).value().to_string())
        .unwrap_or_default();
    let sticky = Box::new(StickyAncestors {
        weak: weak.clone(),
        edit_ix,
    }) as Box<dyn UniformListDecoration>;
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        // 设计稿 .ft-list（020-1）：上 4 左右 6 下 6；根行图标随
        // 容器 pl6 + 行内 CONTENT_PAD 6 落到 ICON_LINE 12
        .pt(px(4.))
        .px(px(6.))
        .pb(px(6.))
        // 空白处右键 = 根目录菜单（同变更分支，根行入口兜底）
        .on_mouse_down(
            gpui::MouseButton::Right,
            move |ev: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let Some(root_bg) = root_bg.clone() else {
                    return;
                };
                let _ = weak_bg.update(cx, |c, cx| {
                    c.dlg.tree_menu = Some(crate::function_panel::TreeMenu::Dir {
                        path: root_bg,
                        x: f32::from(ev.position.x),
                        y: f32::from(ev.position.y),
                    });
                    cx.notify();
                });
            },
        )
        // 列表空白处 drop = 移到项目根（Zed 背景落点语义）。行先于
        // 容器拿走 drop（后代监听冒泡相先派发），这里只兜行与钉住
        // 行之外的空隙；原地 drop 由 tree_move_commit 静默 no-op
        .on_drop::<TreeDrag>(move |drag, _, cx| {
            let _ = weak_root_drop.update(cx, |c, cx| {
                if let Some(root) = c.ws.tree_root.clone() {
                    // 标记集成员 = 整组移到根（Zed 背景落点逐 item 同语义）；
                    // 逐条落点判定，根内的原地 drop 静默 no-op
                    for (src, src_is_dir) in drag_items(&drag) {
                        c.tree_move_commit(&src, src_is_dir, &root, cx);
                    }
                }
            });
        })
        .child(
            div()
                .id("tree-scroll-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                // 同上：显式 flex 列，vlist 的 flex_1 才拿得到定高
                .flex()
                .flex_col()
                .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                    this.ws.tree_sb_state.set_parent_hovered(*hovered);
                    cx.notify();
                }))
                .child(vlist(
                    FILE_TREE_LIST_ID,
                    total,
                    ROW_H,
                    VListHeight::Fill,
                    false,
                    false,
                    tr("file_tree.no_files"),
                    Some(sticky),
                    move |ix, _window, _cx| {
                        // 行内新建：该输出位渲染编辑行，其余行做索引平移
                        if edit_slot.is_some_and(|(eix, _)| ix == eix) {
                            let Some((_, depth)) = edit_slot else {
                                return div().into_any_element();
                            };
                            return tree_edit_row(
                                edit.clone().expect("slot checked"),
                                depth,
                                &live_name,
                            );
                        }
                        let row_ix = match edit_ix {
                            Some(eix) if ix > eix => ix - 1,
                            _ => ix,
                        };
                        let Some(row) = rows.get(row_ix) else {
                            return div().into_any_element();
                        };
                        // 邻行深度决定各段引导线的首尾裁剪（整段只在首行留上
                        // 4px、尾行留下 4px，段中连续成一条线）；编辑行占位时
                        // 邻行深度取编辑行的深度
                        let depth_at = |out_ix: usize| -> Option<usize> {
                            if Some(out_ix) == edit_ix {
                                edit_slot.map(|(_, d)| d)
                            } else {
                                let rix = match edit_ix {
                                    Some(eix) if out_ix > eix => out_ix - 1,
                                    _ => out_ix,
                                };
                                rows.get(rix).map(|r| r.depth)
                            }
                        };
                        let prev_depth = if ix == 0 { None } else { depth_at(ix - 1) };
                        let next_depth = depth_at(ix + 1);
                        super::rows::tree_row(
                            row.clone(),
                            prev_depth,
                            next_depth,
                            edit.clone(),
                            sel_set.iter().any(|p| same_path(p, &row.path)),
                            &drag_marked,
                            weak.clone(),
                        )
                    },
                ))
                .child(tree_scrollbar(chat, FILE_TREE_LIST_ID, 6.)),
        )
        .into_any_element()
}

/// 「只看变更」列表体：容器 + vlist（行头由 files_view 构建，这里只管
/// 滚动列表）。会话列表同款滚动条挂法（psp-scroll-wrap 镜像）：vlist
/// 自带的 menu_scrollbar 关掉，改 relative 包裹 + 右缘 absolute 条；变更
/// 容器无水平内边距，条 right(0) 已贴 dock 右缘。
pub(crate) fn changes_list_view(
    chat: &Chat,
    rows: Arc<Vec<TreeRow>>,
    weak: &gpui::WeakEntity<Chat>,
    cx: &mut gpui::Context<Chat>,
) -> gpui::AnyElement {
    let weak = weak.clone();
    let weak_c = weak.clone();
    let weak_bg = weak.clone();
    let root_bg = chat.ws.tree_root.clone();
    let editing = chat.dlg.tree_edit.clone();
    // 038-2 重设计：勾选常驻（进来即可提交），行点选 = 勾/取消勾选
    //（不开文件）；082 选中高亮随「点击开文件」一并退场。
    // 2026-12-30 勾选模型统一：勾选 = 真实 git 暂存区（与 039 diff 页
    // 同源联动，废弃旧 commit_pick 本地集），集合 = staged 文件路径
    let staged_set: std::sync::Arc<std::collections::HashSet<PathBuf>> = std::sync::Arc::new(
        chat.ws
            .git_files
            .iter()
            .filter(|f| f.staged)
            .map(|f| f.path.clone())
            .collect(),
    );
    // 目录行三态勾选（038-4）：一次遍历变更文件沿祖先目录累加计数
    // O(files×depth)（原逐目录×全文件 starts_with 是 O(目录×文件)，
    // 大变更集每次重绘数万次路径比较）；渲染期查表零重算
    let dir_tri: std::sync::Arc<std::collections::HashMap<PathBuf, (bool, bool)>> = {
        // 每个祖先目录 -> (子树变更文件数, 已暂存数)
        let mut cnt: std::collections::HashMap<PathBuf, (usize, usize)> =
            std::collections::HashMap::new();
        for f in &chat.ws.git_files {
            let staged = staged_set.contains(&f.path);
            let mut dir = f.path.parent().map(|p| p.to_path_buf());
            while let Some(d) = dir {
                let e = cnt.entry(d.clone()).or_insert((0, 0));
                e.0 += 1;
                if staged {
                    e.1 += 1;
                }
                dir = d.parent().map(|p| p.to_path_buf());
            }
        }
        rows.iter()
            .filter(|r| r.is_dir)
            .filter_map(|r| {
                cnt.get(&r.path).map(|&(n, got)| {
                    let st = match (got, n) {
                        (0, _) => (false, false),
                        (p, tot) if p == tot => (true, false),
                        _ => (false, true),
                    };
                    (r.path.clone(), st)
                })
            })
            .collect::<std::collections::HashMap<_, _>>()
            .into()
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .py(px(6.))
        // 空白处右键 = 根目录菜单（021 四改：根行已移除，根下的
        // 新建/改名等入口由这里兜底；行内右键自己 stop_propagation
        // 不会漏到这层）
        .on_mouse_down(
            gpui::MouseButton::Right,
            move |ev: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                let Some(root_bg) = root_bg.clone() else {
                    return;
                };
                let _ = weak_bg.update(cx, |c, cx| {
                    c.dlg.tree_menu = Some(crate::function_panel::TreeMenu::Dir {
                        path: root_bg,
                        x: f32::from(ev.position.x),
                        y: f32::from(ev.position.y),
                    });
                    cx.notify();
                });
            },
        )
        .child(
            div()
                .id("changes-scroll-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                // gpui div 默认 block：不显式 flex 列，内层 vlist 的
                // flex_1 失效、absolute 列表不撑高 → 高度塌 0 整树不可见
                .flex()
                .flex_col()
                .on_hover(cx.listener(|this, hovered: &bool, _w, cx| {
                    this.ws.tree_sb_state.set_parent_hovered(*hovered);
                    cx.notify();
                }))
                .child(vlist(
                    FILE_TREE_LIST_ID,
                    rows.len(),
                    CHANGES_ROW_H,
                    VListHeight::Fill,
                    false,
                    false,
                    tr("file_tree.no_changes"),
                    None,
                    move |ix, _window, _cx| match rows.get(ix) {
                        Some(row) => {
                            // 邻行深度：引导线首尾裁剪（4px PADDING_Y）依据
                            let prev_d = if ix == 0 {
                                None
                            } else {
                                rows.get(ix - 1).map(|r| r.depth)
                            };
                            let next_d = rows.get(ix + 1).map(|r| r.depth);
                            changes_row(
                                row.clone(),
                                editing.clone(),
                                staged_set.contains(&row.path),
                                dir_tri.get(&row.path).copied(),
                                prev_d,
                                next_d,
                                weak_c.clone(),
                            )
                        }
                        None => div().into_any_element(),
                    },
                ))
                .child(tree_scrollbar(chat, FILE_TREE_LIST_ID, 0.)),
        )
        .into_any_element()
}

/// 树/变更列表共用的滚动条条带（会话列表 psp-scroll 同款挂法）：absolute
/// 贴列表区右缘、宽 10 命中区，内容 = psp_scrollbar（hover 常显 + 3s 淡出
/// + thumb 悬停加宽，与会话列表一根代码）。`right_ext` = 条带相对列表
/// 包裹的外扩量，抵消所在容器的水平内边距让条带右缘齐 dock 右缘（树列表
/// 容器 px(6) → 6；变更容器无边距 → 0）；thumb 右缘最终 = dock 右 − 4，
/// 与会话列表逐像素同位。
pub(crate) fn tree_scrollbar(
    chat: &Chat,
    list_id: &'static str,
    right_ext: f32,
) -> gpui::AnyElement {
    div()
        .absolute()
        .top(px(0.))
        .bottom(px(0.))
        .right(px(-right_ext))
        .w(px(10.))
        .child(crate::ui::psp_scrollbar::psp_scrollbar(
            &chat.ws.tree_sb_state,
            &crate::ui::vlist::scroll_handle(list_id)
                .0
                .borrow()
                .base_handle,
        ))
        .into_any_element()
}

/// 变更列表行高（比树行稍宽舒，对齐 pi-web 截图的呼吸感）。
const CHANGES_ROW_H: f32 = 28.;

/// 缩进引导线（Zed indent_guides 行内画法，rows::guide_lines 的变更行
/// 变体，几何随变更行：缩进步进 14、pl 基 12、行高 CHANGES_ROW_H）：
/// 第 L 级竖线在 19+L×14（folder 图标列中央），整段只在首行缩顶 4px、
/// 尾行缩底 4px（Zed PADDING_Y），段中行互相续上成一条线。
fn changes_guide_lines(
    depth: usize,
    prev: Option<usize>,
    next: Option<usize>,
    color: u32,
) -> impl Iterator<Item = gpui::AnyElement> {
    (0..depth).map(move |level| {
        let top = if prev.is_none_or(|d| d <= level) {
            4.
        } else {
            0.
        };
        let bottom = if next.is_none_or(|d| d <= level) {
            4.
        } else {
            0.
        };
        div()
            .absolute()
            .left(px(19. + level as f32 * 14.))
            .top(px(top))
            .h(px(CHANGES_ROW_H - top - bottom))
            .w(px(1.))
            .bg(rgb(color))
            .into_any_element()
    })
}

/// 「只看变更」的扁平行：文件名前置左对齐（恒可见，shrink 0）+
/// 目录段后置 dim（过长收缩截断），点击开文件 tab，右键沿用文件菜单。
/// 行处于行内改名时（Zed 同款）名字段整体换成紧凑输入框，点击开文件
/// 让位给输入框。`selected` = 082 选中条目（常驻薄纱底，F2 改名对象）。
fn changes_row(
    row: crate::services::file_tree::TreeRow,
    editing: Option<crate::function_panel::TreeEdit>,
    picked: bool,
    dir_state: Option<(bool, bool)>,
    prev_depth: Option<usize>,
    next_depth: Option<usize>,
    weak: gpui::WeakEntity<Chat>,
) -> gpui::AnyElement {
    let t = theme::theme();
    // 树模式目录行（onu1）：folder 开/闭图标 + 目录名（含单链压缩段，
    // Zed 同款整段暗色），点击折叠/展开；行尾三态勾选框（038-4 对齐 Zed：
    // ✓ 全选/− 部分/空未选，点击整子树选/清，不冒泡到折叠）；行基左距与
    // 文件行同 px(12)、depth 步进 14（同树行缩进观感）；行高同
    // CHANGES_ROW_H（vlist 统一行高零改动）
    if row.is_dir {
        let folder = crate::services::file_icons::get_generic_folder_icon(row.expanded);
        let mut el = div()
            // ui-raw: ok 变更树目录行：几何复刻既有变更行同款（pr12/gap7 在
            // 基线豁免内）+ 树行缩进步进 14 均无 token 可依
            .id(SharedString::from(format!("chg-{}", row.path.display())))
            .relative()
            .w_full()
            .h(px(CHANGES_ROW_H))
            .flex()
            .items_center()
            .pl(px(12. + row.depth as f32 * 14.))
            .pr(px(12.))
            .gap(px(7.))
            .overflow_hidden()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(t.bg_hover)))
            .text_size(crate::appearance::ui_size(11.5));
        // 缩进引导线：Zed indent_guides 行内画法（同主树 guide_lines 语义）
        for g in changes_guide_lines(row.depth, prev_depth, next_depth, t.border) {
            el = el.child(g);
        }
        el = el
            .child(
                div()
                    .flex_shrink_0()
                    .child(crate::ui::icon_path(folder, 14., t.text_dim)),
            )
            .child(
                div()
                    .flex_shrink()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgb(t.text_dim))
                    .child(SharedString::from(row.name.clone())),
            )
            .child(div().flex_1());
        // 三态勾选框：点击整子树选/清（部分态点击 → 全选），压住冒泡
        // 不触发行折叠
        let (dir_checked, dir_partial) = dir_state.unwrap_or((false, false));
        let dp_pick = row.path.clone();
        let weak_tri = weak.clone();
        el = el.child(
            div()
                .flex_shrink_0()
                .id(SharedString::from(format!(
                    "chg-tri-{}",
                    row.path.display()
                )))
                .cursor_pointer()
                .child(crate::ui::kit::checkbox_xl_tri(dir_checked, dir_partial))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = weak_tri.update(cx, |c, cx| {
                        // 勾选 = 真实 git 暂存区（与 diff 页同源）：子树全
                        // staged 则整组取消，否则整组 stage（一次子进程）
                        let sub: Vec<PathBuf> =
                            c.ws.git_files
                                .iter()
                                .map(|f| f.path.clone())
                                .filter(|p| p.starts_with(&dp_pick))
                                .collect();
                        let all = !sub.is_empty()
                            && sub
                                .iter()
                                .all(|p| c.ws.git_files.iter().any(|f| &f.path == p && f.staged));
                        c.diff_stage_paths(sub, !all, cx);
                    });
                }),
        );
        let dp = row.path.clone();
        let weak_fold = weak.clone();
        // 点目录 = 展开/收拢（Zed git panel Tree 同语义；039 的「点目录 =
        // 开 diff」是扁平列表时代定案——树形态下目录必须有折叠入口，否则
        // 折叠的目录永不可展开，实测 npm/bin。diff 入口只剩文件行点击。
        // row.path = 压缩链尾目录，与 flatten_changes_tree 的展开判据
        //（expanded.contains(tail_dir)）同一把钥匙）；勾选仍在三态
        // checkbox 本身（上方 chg-tri，stop_propagation 不冒泡）
        el = el.on_click(move |_, _, cx| {
            let _ = weak_fold.update(cx, |c, cx| {
                if !c.ws.expanded_dirs.remove(&dp) {
                    c.ws.expanded_dirs.insert(dp.clone());
                }
                c.rebuild_tree();
                cx.notify();
            });
        });
        return el
            .child(super::rows::tree_right_click(&weak, &row))
            .into_any_element();
    }
    let rel = row.name.clone();
    let file_name = rel.rsplit('/').next().unwrap_or(&rel).to_string();
    let dir_part = rel[..rel.len() - file_name.len()].to_string();
    let editing = editing.filter(|e| {
        matches!(&e.kind, crate::function_panel::TreeEditKind::Rename { path } if same_path(path, &row.path))
    });
    // 编辑态行让位给校验边框（不再叠选中底）
    // 021 三改：徽标与文件图标都去掉（信息冗余——变更态整表皆然，
    // 数量/增删在头行 numstat），行 = 纯路径
    let mut el = div()
        .id(SharedString::from(format!("chg-{}", row.path.display())))
        .relative()
        .w_full()
        .h(px(CHANGES_ROW_H))
        .flex()
        .items_center()
        .overflow_hidden()
        .cursor_pointer()
        // 树模式按 depth 缩进（List 模式 depth 恒 0 = 原 px(12) 等价）
        .pl(px(12. + row.depth as f32 * 14.))
        .pr(px(12.))
        .gap(px(7.))
        // 行框：**禁止挂 border**。gpui 走 border-box，1px 边框把内容盒左右
        // 各内缩 1px，行尾贴右缘的勾选框列就整列左移 1px（与本行目录/头行的
        // 勾选框不在同一竖线；真机 1.5x = 2 图像 px，肉眼可见）。编辑/校验
        // 边框改走 absolute overlay（只画不占布局），见下方 editing 分支
        .hover(|s| s.bg(rgb(t.bg_hover)))
        .text_size(crate::appearance::ui_size(11.5));
    // 缩进引导线：Zed indent_guides 行内画法（同主树 guide_lines 语义）
    for g in changes_guide_lines(row.depth, prev_depth, next_depth, t.border) {
        el = el.child(g);
    }
    if let Some(e) = editing {
        // 行内改名态：输入框吃满名字区（目录段一并隐去），边框与校验
        // 消息同 Zed 编辑行；边框走 overlay（absolute 不入布局）——换色
        // 零位移，同行勾选框列不受边框宽度影响
        let (border, message) = edit_chrome(&e, t);
        el = el
            .child(
                div()
                    .absolute()
                    .inset(px(0.))
                    .border_1()
                    .border_color(rgb(border)),
            )
            .relative()
            .child(edit_input_slot(e.input.clone()))
            .children(message.map(|m| validation_note(m, border)));
    } else {
        // 状态图标列（038-4 对齐 Zed git_ui GitStatusIcon）：形状随状态
        //（plus/minus/dot/alert），色走 GitStatus::color 语义盘
        if let Some(st) = row.git {
            el = el.child(div().flex_shrink_0().child(crate::ui::icon(
                st.status_icon(),
                14.,
                st.color(),
            )));
        }
        // 删除/冲突行名字染状态色（Zed 同款）；其余名字正常色。名字列与
        // 勾选框列各管一列（见下）：名字列自行截断，勾选框恒在行尾
        let name_color = match row.git {
            Some(s)
                if matches!(
                    s,
                    crate::services::git::GitStatus::Deleted
                        | crate::services::git::GitStatus::Conflict
                ) =>
            {
                s.color()
            }
            _ => t.text,
        };
        // 名字列（bug 修复）：名字 + 目录段 = **一个** StyledText 文本行，
        // 装进 flex_1（basis 0）+ min_w_0 的名字列里，列宽 = 行宽 − 固定
        // 列，超出由文本层单行截断（尾部 …）：头部文件名优先生存、目录段
        //（dim）先让位。旧写法名字 `flex_shrink_0` 无上限，名字自身超过
        // 行宽时整条 flex 行溢出，排在后面的固定宽勾选框被顶出行外（目录
        // 段一并被遮）；basis 0 的名字列对行的贡献恒为 0，永不溢出。
        let name_color_hsla = rgb(name_color);
        let name_len = file_name.len();
        let line: SharedString = if dir_part.is_empty() {
            SharedString::from(file_name)
        } else {
            SharedString::from(format!("{file_name} {dir_part}"))
        };
        let dir_span = name_len..line.len();
        let mut text = StyledText::new(line);
        if !dir_span.is_empty() {
            text = text.with_highlights([(
                dir_span,
                HighlightStyle {
                    color: Some(rgb(t.text_faint).into()),
                    ..Default::default()
                },
            )]);
        }
        let fp_pick = row.path.clone();
        let weak_pick = weak.clone();
        el = el
            .text_color(name_color_hsla)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(text),
            )
            // 勾选框列：固定宽 + 不可收缩，名字多长都推不动它；自带点击
            //（切换勾选，stop_propagation 不触发行的开 diff）——2026-12-29
            // 定案：点文件条目 = 打开未提交变更 diff 页，勾选收进 checkbox
            .child(
                div()
                    .id(SharedString::from(format!(
                        "chg-pick-{}",
                        row.path.display()
                    )))
                    .flex_shrink_0()
                    .w(px(crate::ui::tokens::checkbox::SIZE_XL))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        let _ = weak_pick.update(cx, |c, cx| {
                            // 勾选 = 真实 git 暂存区（与 diff 页同源）：点击
                            // 即 stage/unstage，完成后双刷新两视图
                            c.diff_stage_file(&fp_pick.to_string_lossy(), !picked, cx);
                        });
                    })
                    // 038-2：勾选框右对齐（视觉件 = ui/kit checkbox）；
                    // 038-3 终验收升 XL 20px
                    .child(crate::ui::kit::checkbox_xl(picked)),
            );
        let fp = row.path.clone();
        let weak_click = weak.clone();
        // 点文件条目 = 打开未提交变更 diff 页（039 唯一入口，2026-12-29
        // 用户定案；替代旧「行点选 = 切换勾选」——勾选已收进 checkbox）
        el = el.on_click(move |_, _, cx| {
            let _ = weak_click.update(cx, |c, cx| c.open_git_diff_tab(Some(fp.clone()), cx));
        });
    }
    el.child(super::rows::tree_right_click(&weak, &row))
        .into_any_element()
}
