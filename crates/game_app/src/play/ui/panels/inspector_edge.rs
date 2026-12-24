//! 接続線のインスペクタ（`LINK`。docs/42 §2.10）。
//!
//! `&mut CityGraph` を受け取らない——線を切るのも選択を外すのも [`EdgePanel`] で返す。
//! 切るのは `play::project::hud_requests::apply_hud_requests`（docs/71 S6）。

use bevy_egui::egui;
use bevy_egui::egui::Ui;
use sim_core::{Catalog, NodeId, Role, TickReport};

use crate::play::design::city::CityGraph;

/// 接続線のインスペクタが押されて決まったこと。
pub(crate) struct EdgePanel {
    /// この線を切る（頼みごととして積まれ、`apply_hud_requests` が切る）
    pub(crate) cut: bool,
    /// 選択を外す
    pub(crate) deselect: bool,
    /// 覆った矩形
    pub(crate) rect: egui::Rect,
}

/// `LINK` の節を描く。
///
/// 引数は線のパネルに要るものの列挙。束ねないのは、呼び出しが `hud::ui` の1か所だけで、
/// 束ねても「何を渡しているか」が1段深くなるだけだから。
#[allow(clippy::too_many_arguments)]
pub(crate) fn edge_inspector(
    root: &mut Ui,
    city: &CityGraph,
    last: Option<&TickReport>,
    from: NodeId,
    to: NodeId,
    can_wire: bool,
    // どの建物かを言うために要る（無いと `ec2 t3.micro` が2つ並んで区別が付かない）
    bindings: &iac_core::NodeBindings,
    // Role を引くために要る（docs/57 §4.6。`CityGraph` はカタログを持たない）
    catalog: &Catalog,
) -> EdgePanel {
    let mut out = EdgePanel {
        cut: false,
        deselect: false,
        rect: egui::Rect::NOTHING,
    };
    // 幅は建物のパネルと必ず同じ数にする——違うと、選択を切り替えるたびに盤面の見える範囲が動く。
    // 固定なのは左パネルと同じ理由（可変だと pass 間で矩形が動き、egui の ID 警告を誘発する）
    let edge_panel = egui::Panel::right(crate::play::ui::panels::RIGHT_INSPECTOR_ID)
        .exact_size(420.0)
        .show(root, |ui| {
            ui.heading("線");
            // どの建物かを言う。建物のパネルと同じ `NodeTitle` を通す——別々に組み立てると、
            // 片方だけ論理IDが出る
            let label = |id: sim_core::NodeId| {
                let Some(n) = city.graph.node(id) else {
                    return "(gone)".to_string();
                };
                // バリアントも残す（線のパネルでは「どの型か」も要る）
                let service = format!("{} {}", n.service.service, n.service.variant);
                crate::play::ui::inspector::NodeTitle::new(&service, bindings.resources_of(id))
                    .one_line()
            };
            ui.strong(label(from));
            // `│` も `▼` も同梱フォントに在る（cmap で実測。docs/50 §11）
            ui.label("│");
            ui.label("▼");
            ui.strong(label(to));
            ui.separator();

            // 直近 tick の流量。判定は純関数1本（[`crate::play::ui::inspector::edge_flow`]）——
            // 「走っていない」と「流れていない」を分ける（docs/50 §4.1 B-5）
            let flow = crate::play::ui::inspector::edge_flow(last, from, to);
            match flow.flowing {
                Some(rps) => ui.label(format!("流量: {rps:.0}件/秒")),
                // 走らせていないときだけ `-`。走っているなら 0 と言い切る
                None if flow.ran => ui.label("流量: 0件/秒"),
                None => ui.label("流量: -（走らせていません）"),
            };
            // 門で止められた量は流量に出ないが可用性には効く——「0件/秒」だけだと止められたことが消える
            if let Some(rps) = flow.blocked {
                ui.colored_label(
                    egui::Color32::from_rgb(255, 160, 60),
                    format!("門で停止 {rps:.0}件/秒"),
                );
            }
            // 権限までは見ていないことを言う（docs/57 §4.6）——線は設定上の意図であって
            // 実配信の保証ではない。`SNS → Lambda` は Lambda 側の resource-based policy、
            // `SNS → SQS` は Queue policy が要る。権限を予測に入れない線引きは docs/55
            let role = |id: NodeId| {
                city.graph
                    .node(id)
                    .and_then(|n| catalog.resolve(&n.service))
                    .map(|(d, _)| d.role)
            };
            if let (Some(f), Some(t)) = (role(from), role(to))
                && let Some(note) = permission_note(f, t)
            {
                ui.weak(note);
            }
            ui.separator();

            // 切断は設計フェーズか一時停止中のみ。実行中は読めるが切れない
            if can_wire {
                let cut = egui::Button::new("線を切る（Delete）")
                    .fill(egui::Color32::from_rgb(120, 40, 30));
                if ui.add(cut).clicked() {
                    out.cut = true;
                }
            } else {
                ui.weak("実行中は線を切れません。切るときは一時停止してください（SPACE）");
            }
            if ui.button("閉じる").clicked() {
                out.deselect = true;
            }
        });
    out.rect = edge_panel.response.rect;
    out
}

/// 権限を見ていないことを言う1行（docs/57 §4.6）。盤面を受けない純関数にしてテストで固定する。
///
/// 配るものから出る線だけ——そこが「設定を書いただけでは届かない」唯一の組である
/// （同期の経路は同じ VPC に居れば届き、SG の門は別に見ている）。全部の線に出すと読まれなくなる。
/// 判断は [`sim_core::is_event_edge`] の1本（表を写さない）。
pub(crate) fn permission_note(from: Role, to: Role) -> Option<&'static str> {
    (from == Role::EventRouter && sim_core::is_event_edge(from, to))
        .then_some("※ 権限は見ていません（実物では受け側のポリシーが要ります）")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 配るものから出る線にだけ出す（docs/57 §4.6）。
    #[test]
    fn only_a_line_that_leaves_a_router_says_permissions_are_unchecked() {
        assert!(permission_note(Role::EventRouter, Role::Queue).is_some());
        assert!(permission_note(Role::EventRouter, Role::Serverless).is_some());
        // 入る線には出さない——S3 → SNS の権限は S3 側の話で、文言が当たらない
        assert!(permission_note(Role::Storage, Role::EventRouter).is_none());
        // 同期の経路には出さない
        assert!(permission_note(Role::LoadBalancer, Role::Compute).is_none());
        assert!(permission_note(Role::Compute, Role::Database).is_none());
        // 配るものでも、発火の辺でない組には出さない
        assert!(permission_note(Role::EventRouter, Role::Database).is_none());
    }
}
