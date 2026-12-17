//! overlay 叠放：settings → dialogs → 各确认浮层 → mj 模型弹窗 → 市场/状态
//! 菜单 → psp 悬浮 → pill/勾选/模型 picker → status toast / ext notice。

use crate::*;

impl Chat {
    pub(super) fn overlay_stack(
        &mut self,
        mut root: gpui::Div,
        weak_for_dialog: gpui::WeakEntity<Chat>,
        pill_menu_el: Option<gpui::AnyElement>,
        t: &'static crate::appearance::theme::Theme,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Chat>,
    ) -> gpui::Div {
        if let Some(panel) = self.dlg.settings.clone() {
            let __t = std::time::Instant::now();
            let data = settings::SettingsFormData::snapshot(panel.read(cx), cx);
            root = root.child(settings::render_settings(
                self,
                &weak_for_dialog,
                &data,
                window,
            ));
            crate::perf_span("frame.settings", __t);
            // 子代理页五菜单（2026-11-07 弹层对齐 inputpanel）：同 composer
            // picker 走统一定位 pill_anchor_edges（按钮居中 + 半屏定向），
            // 挂 settings 之后 = 画在模态之上；menu_layer 遮挡不穿透，点外
            // 收菜单不关模态
            if let Some(el) =
                settings::agents::menus::ag_menus_overlay(self, &weak_for_dialog, &data, window, cx)
            {
                root = root.child(el);
            }
        }
        // 046 任务页锚定菜单（调度/tpick/模型/工具/思考——inputpanel 同款
        // pill_anchor_edges 定位）：挂在 dialogs **之前** = 画在模态之下
        // （settings ag_menus 同序；菜单开着时弹模态，菜单不许浮在模态上——
        // 2026-11-15 用户截图：工具菜单+项目弹窗双开浮在弹窗顶上）
        if let Some(el) = crate::tasks::popup::menus_overlay(self, &weak_for_dialog, window, cx) {
            root = root.child(el);
        }
        // 095-1-T3 后台任务面板（fn bar【任务】锚定弹层，v1 只读台账投影）
        if let Some(el) = crate::tasks::agent::panel::overlay(self, &weak_for_dialog, window, cx) {
            root = root.child(el);
        }
        // 044 子代理面板（fn bar【子代理】锚定弹层；与任务面板同壳同行）
        if let Some(el) =
            crate::session::subagent_panel::panel::overlay(self, &weak_for_dialog, window, cx)
        {
            root = root.child(el);
        }
        // 契约 v6 统一插件设置（003-1）：已安装页设置区模型/思考下拉——
        // inputpanel 同款 pill_anchor_edges 定位，挂在 dialogs 之前 = 模态之下
        if let Some(el) = market::pf_installed::menus_overlay(self, &weak_for_dialog, window, cx) {
            root = root.child(el);
        }
        // 弹窗必须挂在 settings **之后**：后渲染者在上——原顺序（dialogs →
        // settings）让设置面板盖住从设置页打开的 ProviderPicker，遮挡层吃掉
        // 全部点击（"看得见点不着"）。弹窗永远是顶层模态，统一放 settings 上。
        root = dialogs::render_dialogs(root, self, &weak_for_dialog, t, cx);
        // 046 任务页移除确认浮层（页签载体随 overlay 栈挂载）
        if let Some(el) = crate::tasks::view::remove_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 040 卸载扩展确认浮层（叠在设置弹窗之上）
        if let Some(el) = settings::pi_extensions::remove_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 090-5 设置-技能【删除】确认浮层（同款机制，叠在设置弹窗之上）
        if let Some(el) = settings::skills::skill_remove_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 090-4 PF 插件市场【已安装】卸载确认浮层（同款机制）
        if let Some(el) = market::pf_installed::remove_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 042 移除内置商确认浮层（同款机制，叠在设置弹窗之上）
        if let Some(el) = settings::models::remove_provider_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 042-1 自定义商【删除】确认浮层（删除自定义商 + 其下全部模型）
        if let Some(el) = settings::custom_models::mj_delete_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 044 子代理【删除】确认浮层（进回收站前确认；2026-11-10 加，同款机制）
        if let Some(el) = settings::agents::agent_delete_confirm_overlay(self, cx) {
            root = root.child(el);
        }
        // 042-1 模型编辑器小弹窗（自定义商模型行 /【+模型】打开；叠在设置弹窗
        // 之上，section = mj:m:{prov}:{ix} 即打开态，关闭退回 Provider 详情）
        {
            let __t = std::time::Instant::now();
            let mj_modal = settings::custom_models::mj_model_modal_overlay(self, cx);
            crate::perf_span("frame.mj_modal", __t);
            if let Some(el) = mj_modal {
                root = root.child(el);
            }
        }
        // 040-1 topbar 三横菜单浮层（入口：Pi扩展市场）
        if self.dlg.market_menu.is_some() {
            let vp = window.viewport_size();
            let vp = (f32::from(vp.width), f32::from(vp.height));
            root = root.child(market::menu::menu_layer(self, vp, t, cx));
        }
        // 034 状态带 [...] 管理菜单（插件勾选 = 常驻/隐藏）
        if self.dlg.status_mgr_menu.is_some() {
            let vp = window.viewport_size();
            let vp = (f32::from(vp.width), f32::from(vp.height));
            root = root.child(session::footer_bar::mgr_menu_layer(self, vp, t, cx));
        }
        // psp 悬浮层（tooltip / 详情卡 / 菜单 / 确认）
        root = root.child(function_panel::psp_overlays::psp_overlays(self, window, cx));
        // toolbar pill popup menus
        if let Some(el) = pill_menu_el {
            root = root.child(el);
        }
        // 插件勾选面板：**独立于工具菜单**。千万别再塞回上面那个 if-let ——
        // 插件按钮点击时 pill_menu 是 None，面板会整块不渲染（"点不开"的根因）。
        if let Some(el) = session::pi_extension_picker::view(self, &weak_for_dialog, window) {
            root = root.child(el);
        }
        // MCP 勾选面板（043）：同上，独立挂载，锚点 = 扩展按钮右边的 MCP 按钮
        if let Some(el) = session::mcp_picker::view(self, &weak_for_dialog, window, cx) {
            root = root.child(el);
        }
        // 模型菜单（042）：同上，独立挂载，锚点 = 输入面板的模型按钮
        if let Some(el) = session::model_picker::view(self, &weak_for_dialog, window, cx) {
            root = root.child(el);
        }
        // status toast（v54: statusbar 无状态文本，改瞬时提示）。2026-10-10
        // 定夺：配色随主题（bg_panel+border+text）、不加阴影（2026-11 用户拍
        // 掉 halo，见上方注释），尺寸自适应 max 600×200、超高滚动、自动换行
        if let Some((msg, _)) = &self.dlg.status_toast {
            let text: SharedString = msg.clone().into();
            // 统一弹出定位（2026-10-11）：纵边按锚点象限取自 ui::popup——
            // 顶槽锚点 (y=0) 恒判「上半」向下弹；水平居中是 2026-10-10 定夺
            //（left_0+right_0+justify_center），不走横向象限规则
            let ve = crate::ui::popup::PopupEdges::vertical(
                0.,
                f32::from(window.viewport_size().height),
                44.,
            );
            let mut slot = div().absolute().left_0().right_0().flex().justify_center();
            slot = match (ve.top, ve.bottom) {
                (Some(tp), _) => slot.top(tp),
                (_, Some(bt)) => slot.bottom(bt),
                _ => slot,
            };
            root = root.child(
                slot.child(
                    div().relative().child(
                        div()
                            .id("status-toast")
                            .max_w(px(600.))
                            .max_h(px(200.))
                            .overflow_y_scroll()
                            .px(px(20.))
                            .py(px(7.))
                            .rounded(px(8.))
                            .border_2()
                            .border_color(rgb(t.border))
                            .bg(rgb(t.bg_panel))
                            .text_size(crate::appearance::ui_size(12.))
                            .text_color(rgb(t.text))
                            // 非 flex 块级容器：文本按容器宽度自动换行
                            //（flex 会让文本 item 按最大内容宽撑开不换行）
                            .child(text),
                    ),
                ),
            );
        }
        // extension notify toast 队列（右上向下堆叠，pi-web NoticeShelf
        // parity：在屏上限 5、条间 6px、队首倒计时 5s 由 120ms 泵收，见
        // ext_ui/actions.rs）。2026-12 用户令：固定宽 500px（同日初令 400，
        // 复令抬 500；更早为 max 600×200 内容自适应，短通知窄条长通知
        // 顶满，宽度不齐）；超高滚动、自动换行；不加阴影。2026-11-30
        // 用户定夺：字体=面板字体、字号=面板设置值-2（ui_size(UI_BASE-2.)）
        if !self.aux.ext_notices.is_empty() {
            // 右上槽锚点 (w, 0) → top 12 / right 12（同算法）；条间 6px（
            // pi-web notice-shelf-item marginBottom 6 parity），右对齐向下排
            let vp = window.viewport_size();
            let edge = crate::ui::popup::PopupEdges::around(
                (f32::from(vp.width), 0.),
                (f32::from(vp.width), f32::from(vp.height)),
                12.,
                12.,
            );
            let mut shelf = edge
                .apply(div().absolute())
                .flex()
                .flex_col()
                .items_end()
                .gap(px(6.));
            for n in &self.aux.ext_notices {
                // 2026-12 用户令：type 色 + 状态 icon 同步 fn_bar 弹层三
                // icon（成功青 NOTICE + circle-check / 失败红 t.danger +
                // circle-x / 警示黄 WARN + circle-slash；警示条原同为 7px
                // 点，同批统一成 icon 供否决）；边框随 type 色——成功边框
                // 原硬编码绿 0x4ade80 换青，失败原 0xf87171 换主题 danger
                let (color, icon_name) = match n.ty {
                    1 => (crate::appearance::theme::WARN, "circle-slash"),
                    2 => (t.danger, "circle-x"),
                    _ => (crate::appearance::theme::NOTICE, "circle-check"),
                };
                let text: SharedString = n.message.clone().into();
                shelf = shelf.child(
                    div()
                        .id(("ext-notice", n.id))
                        .w(px(500.))
                        .max_h(px(200.))
                        .overflow_y_scroll()
                        .px(px(20.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(color))
                        .bg(rgb(t.bg_panel))
                        // 2026-12 用户令：整卡透明度 75%（bg/边框/icon/文字
                        // 同降，卡后内容透出）；gpui Styled::opacity 子树口径
                        .opacity(0.75)
                        .font_family(crate::appearance::panel_font().family.clone())
                        .flex()
                        // 2026-12 用户令：状态标识垂直居中（原 items_start
                        // + mt(4) 顶首行，多行时观感不佳）
                        // 2026-12 用户令：icon 左右留白对称——gap 与容器
                        // padding 同 20（原 gap_2=8，icon 右侧贴字显偏右）
                        .items_center()
                        .gap(px(20.))
                        // 尺寸 MD 16：与任务/子代理列表状态列同档（2026-12
                        // 用户令两侧对齐——列表侧原 XS 12 已升 MD，toast 侧
                        // 漏改致 icon 明显偏小）
                        .child(crate::ui::icon(
                            icon_name,
                            crate::ui::tokens::icon::MD,
                            color,
                        ))
                        .child(
                            div()
                                // min_w_0：文本 item 得被容器宽度约束收缩
                                //（flex 默认 min-width:auto 顶在 min-content
                                // 不折行，同 status toast 注释那条陷阱）
                                .min_w_0()
                                .text_size(crate::appearance::ui_size(
                                    crate::appearance::UI_BASE - 2.,
                                ))
                                .text_color(rgb(t.text))
                                .child(text),
                        ),
                );
            }
            root = root.child(shelf);
        }
        root
    }
}
