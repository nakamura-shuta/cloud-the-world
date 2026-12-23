//! 囲いをまたぐ移動の確認（docs/28 §4.2.2）。
//!
//! - 落とした瞬間に正本を書かない。ドラッグは見た目だけを動かす操作（`change_count` に数えない）で、
//!   同じ手つきの延長で正本が変わるのは予期できないので、落とす → 確認 → 適用 の3段にする。
//! - 正本を書く入口を増やさない。`edit::apply_action` の呼び出しは `project::apply_edits` の
//!   1か所だけ（番人が守っている）で、ここは `EditAction` を作って返すだけ。
//! - 「取消」だけを見ない。正本を書かずに元へ戻す道は4つある（`expire`）。

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::cfn::LogicalId;
use iac_core::subnet_move::Move;
use sim_core::NodeId;

use crate::dialogs::{FrontDialog, FrontWindow};

/// 確認待ちの移動（§4.2.2）。
///
/// 落とした先を「仮位置」として持つだけで、設計は書かない（docs/59 §18.6）。だから取消・失効・
/// 「もうできない」のどれにも「戻す処理」が無い——先に設計を書いて取消で戻す形では、戻す処理が
/// 3か所に散り、1つ忘れると建物が勝手に動いたままになった。
#[derive(Resource, Default)]
pub struct PendingSubnetMove(pub Option<PendingMove>);

pub struct PendingMove {
    /// 盤面のどの建物か。
    pub node: NodeId,
    /// 落とした先のマス（仮位置）。確定したときだけ `pos` になる
    pub to_cell: (i32, i32),
    /// 正本の側の移動（`from` / `to` は `LogicalId`）。
    pub mv: Move,
}

/// 確認を開く。窓の器は既存の [`FrontDialog`] を使う（「前面の窓は高々1つ」の契約を引き継ぐ）。
pub fn open(dialog: &mut FrontDialog, pending: &mut PendingSubnetMove, m: PendingMove) {
    pending.0 = Some(m);
    dialog.open(FrontWindow::ConfirmSubnetMove);
}

/// 確認を閉じる（§4.2.2）。設計は書いていないので、戻すものは無い。
///
/// 窓が出ているかを見てから閉じる——`close()` は他の窓が前面にいるときに呼ぶと、その窓まで
/// 閉じてしまう。ここは「自分の窓なら閉じる」に限る。
pub(crate) fn cancel(
    dialog: &mut FrontDialog,
    pending: &mut PendingSubnetMove,
) -> Option<PendingMove> {
    if dialog.is_open(FrontWindow::ConfirmSubnetMove) {
        dialog.close();
    }
    pending.0.take()
}

/// 確認が失効していないか毎フレーム確かめる（docs/28 §4.2.2）。
///
/// 「取消」だけを見ない。正本を書かずに元へ戻す道は4つある:
///
/// | きっかけ | ここで拾えるか |
/// |---|---|
/// | 取消 | [`settle`] が拾う（答えとして返る） |
/// | 対象ノードの削除 | ここ——盤面からノードが消えた |
/// | 取り込み / LOAD | ここ——正本から論理IDが消えた・入れ替わった |
/// | 画面遷移 | ここ——概要へ出た |
///
/// 消えたノードへ `SubnetId` を書くと、正本に存在しない論理IDの編集が積まれる。
pub(crate) fn expire(
    mut dialog: ResMut<FrontDialog>,
    mut pending: ResMut<PendingSubnetMove>,
    // 読むだけ（docs/59 §18.6）——戻す処理が無いので書かない
    city: Res<crate::play::design::city::CityGraph>,
    iac: Res<crate::play::design::document::IaCState>,
    view: Res<crate::play::rendering::board_view::BoardView>,
) {
    let Some(p) = pending.0.as_ref() else {
        return;
    };
    let node_gone = city.graph.node(p.node).is_none();
    let resource_gone = iac.resources().get(&p.mv.logical_id).is_none();
    let target_gone = iac.resources().get(&p.mv.to).is_none();
    // 概要では盤面を触れない（docs/28 §1.2）——確認だけ残すと宙に浮く
    let left_the_board = matches!(
        *view,
        crate::play::rendering::board_view::BoardView::Overview
    );

    if !(node_gone || resource_gone || target_gone || left_the_board) {
        return;
    }
    // 閉じるだけ——設計を書いていないので、戻すものが無い
    cancel(&mut dialog, &mut pending);
}

/// 確認の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// まだ答えていない（窓が出たまま）
    Waiting,
    Move,
    Cancel,
}

/// 確認の文言（純関数・§4.2.2）。
///
/// 「SubnetId を変更します」だけにしない——どの値からどの値へかが分からないと、押す前に確かめようがない。
pub fn message(mv: &Move) -> (String, String) {
    let title = format!("{} へ移しますか？", mv.to.as_str());
    let from = mv
        .from
        .as_ref()
        .map(|f| f.as_str().to_string())
        // まだどこにも属していないのは正常な入力（§4.2.1）
        .unwrap_or_else(|| "（未設定）".to_string());
    let body = format!(
        "テンプレートの SubnetId を\n{from} → {} に変更します。",
        mv.to.as_str()
    );
    (title, body)
}

/// 確認の窓を描く。答えだけを返し、正本には触らない。
pub fn window(ctx: &egui::Context, dialog: &FrontDialog, pending: &PendingSubnetMove) -> Answer {
    if !dialog.is_open(FrontWindow::ConfirmSubnetMove) {
        return Answer::Waiting;
    }
    let Some(p) = pending.0.as_ref() else {
        // 中身が消えたのに窓だけ残っている——空の窓を出さず、閉じさせる
        return Answer::Cancel;
    };
    let (title, body) = message(&p.mv);
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_subnet_move")).show(ctx, |ui| {
        ui.set_min_width(360.0);
        ui.heading(title);
        ui.separator();
        ui.label(body);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("移す").clicked() {
                answer = Answer::Move;
            }
            if ui.button("取消").clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    answer
}

/// 確認された移動を編集へ翻訳する（純関数）。正本は書かず `EditAction` を返すだけ
/// （適用は `project::apply_edits` の1か所）。
pub fn to_action(mv: &Move) -> crate::play::project::edit::EditAction {
    crate::play::project::edit::EditAction::Commit {
        logical_id: mv.logical_id.clone(),
        property: iac_core::subnet_move::SUBNET_PROPERTY,
        committed: crate::play::project::edit::Committed::Set(reference_to(&mv.to)),
        // 所属が変われば盤面の見え方も変わるので当て直す
        replan: true,
    }
}

/// `{ "Ref": "SubnetB" }`。
///
/// 文字列そのものを書かない——取り込んだテンプレートの `SubnetId` は同じスタックの Subnet への
/// 参照で、生の ID 文字列を書くと囲いの親子が切れる（`enclosure::subnet_of` は参照しか追わない）。
fn reference_to(subnet: &LogicalId) -> iac_core::cfn::CfnValue {
    iac_core::cfn::CfnValue::reference(subnet.as_str())
        .expect("正本に在る論理IDなので Ref にできる")
}

/// 確認の答えを当てる（docs/28 §4.2.2・docs/71 R3-2 まとまり C）。
///
/// 正本は書かない——「はい」で成り立てば盤面の位置だけ動かし、正本への編集を返す。当てるのは
/// 呼び手（`project::hud_requests` → `project::apply_edits`）で、正本を書く入口を1か所に保つ。
pub fn settle(
    answer: Answer,
    dialog: &mut FrontDialog,
    pending: &mut PendingSubnetMove,
    city: &mut crate::play::design::city::CityGraph,
    resources: &iac_core::IaCProperties,
    notices: &mut crate::play::diagnostics::notice::Notices,
) -> Option<crate::play::project::edit::EditAction> {
    match answer {
        Answer::Move => {
            let p = cancel(dialog, pending)?;
            // 押した時点でもう一度確かめる（docs/28 §4.2.3）。確認を出している間に盤面が変わりうる
            // （他の建物を動かした・取り込み直した）ので、出したときの判断のまま書くと、いまの盤面では
            // 成り立たない編集が入る。判定は落とすときと同じ1本（`subnet_move::decide`）
            let still_ok = matches!(
                iac_core::subnet_move::decide(resources, &p.mv.logical_id, Some(&p.mv.to)),
                iac_core::subnet_move::DropOutcome::Confirm(_)
            );
            if still_ok {
                // ここで初めて設計が動く（docs/59 §18.6）——盤面の位置と正本の `SubnetId` が、同じ「はい」で一緒に変わる
                crate::play::project::apply_move(city, p.node, p.to_cell);
                return Some(to_action(&p.mv));
            } else {
                // 理由を出すだけ。設計を書いていないので、建物は元の位置に居る
                notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    "いまの構成では、その移動はできなくなりました",
                );
            }
            None
        }
        Answer::Cancel => {
            // 閉じるだけ（docs/59 §18.6）。設計を書いていないので、建物は元の位置に居る
            cancel(dialog, pending);
            None
        }
        Answer::Waiting => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn mv(from: Option<&str>, to: &str) -> Move {
        Move {
            logical_id: id("WebA"),
            from: from.map(id),
            to: id(to),
        }
    }

    /// どの値からどの値へかが文言に出る。
    #[test]
    fn the_message_names_both_ends() {
        let (title, body) = message(&mv(Some("SubnetPublic"), "SubnetPrivate"));
        assert!(title.contains("SubnetPrivate"));
        assert!(
            body.contains("SubnetPublic") && body.contains("SubnetPrivate"),
            "移動の前後が文言に出ていない: {body}"
        );
    }

    /// まだどこにも属していない建物も移せる（正常な入力）。
    #[test]
    fn a_building_with_no_subnet_yet_still_gets_a_readable_message() {
        let (_, body) = message(&mv(None, "SubnetPrivate"));
        assert!(body.contains("（未設定）"), "未設定が読めない: {body}");
    }

    /// 書き込むのは `Ref`——生の文字列だと囲いの親子が切れる。
    #[test]
    fn the_edit_writes_a_reference_not_a_plain_string() {
        let action = to_action(&mv(Some("A"), "SubnetPrivate"));
        let crate::play::project::edit::EditAction::Commit {
            property,
            committed: crate::play::project::edit::Committed::Set(value),
            ..
        } = action
        else {
            panic!("Commit にならない");
        };
        assert_eq!(property, "SubnetId");
        assert_eq!(
            value,
            iac_core::cfn::CfnValue::reference("SubnetPrivate").unwrap(),
            "Ref ではなく生の文字列を書いている（囲いの親子が切れる）"
        );
    }
}
