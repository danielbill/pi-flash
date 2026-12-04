//! 031-1 计划模式：Chat 侧动作（工具菜单 toggle / 弹窗两动作）。
//!
//! 状态纪律（§2 裁决 1）：扩展是唯一事实源，本文件的乐观翻转只是**菜单
//! 响应速度**；真值永远以 setStatus("pf-plan") 广播为准（防哑弹见
//! runtime/response.rs 的 plan_cmd_inflight 分支；草稿意图见
//! plan_sync_pending 的 spawn 同步）。

use crate::*;
use gpui::{Context, Window};
use pi_link::protocol::Command;

impl Chat {
    /// 工具菜单「计划模式」行（P2）：乐观翻转 + `/plan` 发送（流式中也
    /// 立即执行，pi 原子判定）。在途回执记入 plan_cmd_inflight 供防哑弹；
    /// 无进程（新会话草稿/断线）记为意图态，spawn 后由 spawn_attached
    /// 补发 `/plan on` 同步扩展（先于用户首条消息，闸门首轮生效）。
    pub(crate) fn mc_toggle_plan(&mut self, cx: &mut Context<Self>) {
        let (id, prev) = {
            let rt = self.rt();
            let r = rt.read(cx);
            let prev = r.plan_enabled;
            let id = r.rpc_id(&Command::Prompt {
                message: "/plan".into(),
                images: Vec::new(),
                streaming_behavior: None,
            });
            (id, prev)
        };
        let rt = self.rt();
        match id {
            Some(id) => rt.update(cx, |r, _| {
                r.plan_enabled = !prev;
                r.plan_cmd_inflight = Some((id, prev));
            }),
            None => rt.update(cx, |r, _| {
                // 031-1 草稿意图窗口（2026-11-08 bug 修复）：勾选被记住，
                // spawn 后同步；同窗口期广播里相反的值被忽略
                r.plan_enabled = !prev;
                r.plan_sync_pending = true;
            }),
        }
        cx.notify();
    }

    /// 弹窗【批准】（裁决 5）：`/plan-approve` 放行挂起裁决——扩展关计划
    /// （工具集未动过，无需恢复），resolve present_plan，agent 同轮继续。
    pub(crate) fn mc_plan_approve(&mut self, cx: &mut Context<Self>) {
        self.rt().read(cx).rpc(&Command::Prompt {
            message: "/plan-approve".into(),
            images: Vec::new(),
            streaming_behavior: None,
        });
        self.dlg.plan.approval = None;
        cx.notify();
    }

    /// 弹窗【否决/取消 + Esc + 标题 ×】（2026-11-08 终版裁决）：关弹窗 +
    /// Abort+ClearQueue 配对——**取消即停**，无收尾发言轮；模型视角的
    /// 反馈由扩展 context 钩子把中止错误结果改写为「用户拒绝或取消了
    /// 你的计划」（tool_result 钩子无 terminate，abort + 请求时改写是
    /// 唯一组合，plan_mode.ts 已实现）。用户的新想法直接在 composer
    /// 输入，零阻断。
    pub(crate) fn mc_plan_reject(&mut self, cx: &mut Context<Self>) {
        self.dlg.plan.approval = None;
        self.rt().update(cx, |r, cx| r.abort_stream(cx));
        cx.notify();
    }

    /// 弹窗意见框【回车】（2026-11-22 重设计）：`/plan-feedback <意见>`
    /// 发回——扩展以 feedback 判定放行 present_plan（计划态保持，模型
    /// 看到意见同轮重排再 present），PF 关弹窗等下一份计划到达。
    pub(crate) fn mc_plan_feedback(&mut self, feedback: String, cx: &mut Context<Self>) {
        self.rt().read(cx).rpc(&Command::Prompt {
            message: format!("/plan-feedback {}", feedback).into(),
            images: Vec::new(),
            streaming_behavior: None,
        });
        self.dlg.plan.approval = None;
        cx.notify();
    }

    /// 审批卡上屏唯一收口（pi-flash-tahr）：三路到达共用——活跃首到 /
    /// 活跃换卡（后到计划取代前者：同一时刻仅一个挂起裁决，前一份已随
    /// 工具结果落账）/ 切回重水合（switch_to 对 plan_pending 的兑现）。
    /// 置全局槽 + 意见框清稿 + placeholder 重取（i18n 切换随新计划
    /// 生效；ask 卡同款防残留）。
    pub(crate) fn plan_card_open(&mut self, plan: String, cx: &mut Context<Self>) {
        self.dlg.plan.approval = Some(plan);
        self.dlg.plan.feedback.update(cx, |ti, cx| {
            ti.set_placeholder(Some(crate::i18n::tr("plan.feedback_ph").into()));
            ti.set_value(String::new(), cx);
        });
        cx.notify();
    }

    /// Enter = 确认焦点所在组件（2026-11-22 重设计）：意见框打字态让位
    /// （on_submit 自理，卡级监听器再确认 = 双发，ask 卡同款教训）；焦点
    /// 在否决钮 = 否决，其余（批准钮/dialog_focus 悬空）= 默认批准。
    pub(crate) fn plan_enter_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .dlg
            .plan
            .feedback
            .read(cx)
            .focus_handle_in(cx)
            .is_focused(window)
        {
            return;
        }
        if self.dlg.plan.focus_reject.is_focused(window) {
            self.mc_plan_reject(cx);
        } else {
            self.mc_plan_approve(cx);
        }
    }

    /// tab 循环焦点：意见框 → 批准钮 → 否决钮 → 回意见框（PlanCard 上下
    /// 文绑定 + ComposerTab 兜底两条路都汇到这里；意见框用内件真句柄——
    /// fallback 句柄不在元素树里，推上焦点位是空路径，text_input has_inner
    /// 注释）。
    pub(crate) fn plan_cycle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.dlg.plan.feedback.read(cx).focus_handle_in(cx);
        let order = [
            input,
            self.dlg.plan.focus_approve.clone(),
            self.dlg.plan.focus_reject.clone(),
        ];
        let cur = order.iter().position(|h| h.is_focused(window));
        let next = cur.map_or(0, |i| (i + 1) % order.len());
        window.focus(&order[next]);
    }
}
