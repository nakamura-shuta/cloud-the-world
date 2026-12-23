//! ネットワーク部品の操作の確認（docs/37 段3）。
//!
//! - 作成も関連付けも削除も例外なく確認を通す（2026-08-12決定）——「これくらいは訊かなくてよい」を
//!   1つ作ると、そこだけ規律が抜ける。
//! - 窓には、どの論理IDでどんなプロパティが書かれるかを出す（docs/37 §2.2）。これが「人が選んだ」の
//!   実体で、省くと押した人が何を作ったのか分からないまま正本が変わる。
//! - 取消では正本・採番・保存状態のどれも動かさない（`network_ops::plan` は副作用を持たない）。
//! - 作ったものを UI の一時状態で補完しない（docs/37 §6）——正本に無い「画面だけの部品」ができる。

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::cfn::LogicalId;
use iac_core::network_ops::{NetworkOp, Plan};

use crate::dialogs::{FrontDialog, FrontWindow};

/// 答え待ちの操作。`plan` の答えをそのまま持つ——別に組み直すと、窓に出したものと違うものが書かれる。
#[derive(Resource, Default)]
pub struct PendingNetworkOp(pub Option<PendingOp>);

pub struct PendingOp {
    pub op: NetworkOp,
    pub plan: Plan,
}

/// 確認を開く。窓の器は [`FrontDialog`]（前面の窓は高々1つ）。
pub fn open(dialog: &mut FrontDialog, pending: &mut PendingNetworkOp, p: PendingOp) {
    pending.0 = Some(p);
    dialog.open(FrontWindow::ConfirmNetworkOp);
}

/// 確認を閉じる。正本も採番も触らない（まだ何も書いていない）。
pub(crate) fn cancel(
    dialog: &mut FrontDialog,
    pending: &mut PendingNetworkOp,
) -> Option<PendingOp> {
    if dialog.is_open(FrontWindow::ConfirmNetworkOp) {
        dialog.close();
    }
    pending.0.take()
}

/// 確認の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Apply,
    Cancel,
}

/// 見出し（純関数）——何をするのかを操作の言葉で言う。
pub fn title(op: &NetworkOp) -> String {
    match op {
        NetworkOp::CreateRouteTable { vpc } => {
            format!("{} に Route Table を作りますか？", vpc.as_str())
        }
        NetworkOp::AddRoute {
            table, destination, ..
        } => format!(
            "{} に {} のルートを足しますか？",
            table.as_str(),
            destination
        ),
        NetworkOp::Associate { subnet, table } => format!(
            "{} を {} に関連付けますか？",
            subnet.as_str(),
            table.as_str()
        ),
        NetworkOp::AttachInternetGateway { vpc } => {
            format!("{} に Internet Gateway を付けますか？", vpc.as_str())
        }
        NetworkOp::Delete { id } => format!("{} を消しますか？", id.as_str()),
    }
}

/// 何が書かれるかを1行ずつ（純関数・docs/37 §2.2）。論理IDまで出す——`created` はこれから採番される名前。
fn what_happens(plan: &Plan, created: &[LogicalId]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, c) in plan.creates.iter().enumerate() {
        let name = created
            .get(i)
            .map(|id| id.as_str().to_string())
            .unwrap_or_else(|| "（採番されます）".to_string());
        let short = c.cfn_type.rsplit("::").next().unwrap_or(c.cfn_type);
        let mut props: Vec<String> = c
            .refs
            .iter()
            .map(|(k, to)| format!("{k}: {}", to.as_str()))
            .collect();
        for (k, at) in &c.pending_refs {
            let to = created
                .get(*at)
                .map(|id| id.as_str().to_string())
                .unwrap_or_else(|| "（採番されます）".to_string());
            props.push(format!("{k}: {to}"));
        }
        for (k, v) in &c.literals {
            props.push(format!("{k}: {v}"));
        }
        props.sort();
        out.push(if props.is_empty() {
            format!("作る: {name}（{short}）")
        } else {
            format!("作る: {name}（{short}）{{ {} }}", props.join(", "))
        });
    }
    for d in &plan.deletes {
        out.push(format!("消す: {}", d.as_str()));
    }
    out
}

/// 確認の窓を描く。答えだけを返し、正本にも盤面にも触らない。
pub fn window(
    ctx: &egui::Context,
    dialog: &FrontDialog,
    pending: &PendingNetworkOp,
    // これから採番される名前——`author` に訊いた答えをそのまま出す
    created: &[LogicalId],
) -> Answer {
    if !dialog.is_open(FrontWindow::ConfirmNetworkOp) {
        return Answer::Waiting;
    }
    let Some(p) = pending.0.as_ref() else {
        // 中身が消えたのに窓だけ残っている——空の窓を出さず閉じさせる
        return Answer::Cancel;
    };
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_network_op")).show(ctx, |ui| {
        ui.set_min_width(420.0);
        ui.heading(title(&p.op));
        ui.separator();
        for line in what_happens(&p.plan, created) {
            ui.label(line);
        }
        // 止めないが言う（docs/37 §2.2）——黙って作ると、デプロイで初めて壊れる理由を隠すことになる
        for w in &p.plan.warnings {
            ui.colored_label(
                egui::Color32::from_rgb(230, 180, 90), // 印は `×`（U+26A0 は同梱フォントに無い。notice.rs と同じ理由）
                format!("× {w}"),
            );
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .button(if p.plan.deletes.is_empty() {
                    "作る"
                } else {
                    "消す"
                })
                .clicked()
            {
                answer = Answer::Apply;
            }
            if ui.button("取消").clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    answer
}

/// 確認が失効していないか毎フレーム確かめる（`placement::subnet_move_window::expire` と同じ規律）。
///
/// 「取消」だけを見ない——訊いている間に前提が崩れる道がある:
///
/// | きっかけ | なぜ失効か |
/// |---|---|
/// | 正本が入れ替わった | 取り込み・LOAD。無いものを指した操作になる |
/// | 概要へ出た | 盤面を触れない（docs/28 §1.2） |
pub(crate) fn expire(
    mut dialog: ResMut<FrontDialog>,
    mut pending: ResMut<PendingNetworkOp>,
    iac: Res<crate::play::design::document::IaCState>,
    view: Res<crate::play::rendering::board_view::BoardView>,
) {
    let Some(p) = pending.0.as_ref() else {
        return;
    };
    // 同じ1本で確かめ直す——出したときの判断のまま書かない
    let stale = iac_core::network_ops::plan(iac.resources(), &p.op).is_err();
    let left_the_board = matches!(
        *view,
        crate::play::rendering::board_view::BoardView::Overview
    );
    if stale || left_the_board {
        cancel(&mut dialog, &mut pending);
    }
}

/// 確認の答えを当てる（docs/37 段3）。呼ぶのは `project::hud_requests::apply_hud_requests`。
///
/// 正本を書くのは `project::apply_network_op` の1本（docs/59 §18.8）——押した時点の確かめ直し
/// （`network_ops::plan`）もその中。報せはここで出す（`Notices` は UI 状態・§15.1）。
pub fn settle(
    answer: Answer,
    dialog: &mut FrontDialog,
    pending: &mut PendingNetworkOp,
    design: &mut crate::play::design::document::IaCState,
    notices: &mut crate::play::diagnostics::notice::Notices,
) {
    match answer {
        Answer::Apply => {
            let Some(p) = cancel(dialog, pending) else {
                return;
            };
            match crate::play::project::apply_network_op(design, &p.op) {
                // `None` は「当てる先が無い」（正本を取り込む前）
                None => {}
                // 成功も報せる（手応えが無いと、押したのに何も起きていないように見える）。作った名前を出す
                Some(Ok(done)) => notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Success,
                    if done.made.is_empty() {
                        format!(
                            "{} を消しました",
                            done.deletes
                                .iter()
                                .map(|i| i.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    } else {
                        format!(
                            "{} を作りました",
                            done.made
                                .iter()
                                .map(|i| i.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    },
                ),
                Some(Err(crate::play::project::NetworkOpError::Stale(why))) => notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    format!("いまの構成では、その操作はできなくなりました（{why}）"),
                ),
                Some(Err(crate::play::project::NetworkOpError::Write(why))) => notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    why.to_string(),
                ),
            }
        }
        // 取消では何も動かさない（`plan` は副作用を持たないので、捨てれば何も起きなかったことになる）
        Answer::Cancel => {
            cancel(dialog, pending);
        }
        Answer::Waiting => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 「作ります」で終わらせない——論理IDとプロパティが出る。
    #[test]
    fn the_window_names_what_will_be_written() {
        let mut props = iac_core::IaCProperties::new();
        props
            .insert(id("Vpc"), iac_core::IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        let plan = iac_core::network_ops::plan(
            &props,
            &NetworkOp::AttachInternetGateway { vpc: id("Vpc") },
        )
        .unwrap();
        let lines = what_happens(
            &plan,
            &[id("InternetGateway1"), id("VPCGatewayAttachment2")],
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("InternetGateway1"), "{lines:?}");
        // これから採番される名前を指した参照も出る
        assert!(
            lines[1].contains("InternetGatewayId: InternetGateway1")
                && lines[1].contains("VpcId: Vpc"),
            "書かれるプロパティが出ていない: {lines:?}"
        );
    }
}
