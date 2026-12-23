//! 盤面に出ないリソースを消す確認（docs/64 段A）。
//!
//! # なぜ既存の窓に相乗りしないのか
//!
//! 1つの窓へ持ち主を2つ作ると壊れる（docs/59 §18.14——名前を決めた直後に建物が消えた）。
//! 専用の窓を1つ足すほうが安い——`FrontDialog` は高々1つしか出さないので、変種が増えても
//! 「両方出ている」は型として作れない。
//!
//! # 参照元の列挙が確認の中身
//!
//! 建物の撤去は見えているものが消えるので結果が読めるが、孤立した Group は字でしか存在せず、
//! 消した影響が画面のどこにも見えない。だから参照元を列挙する（docs/37 §2.3）。
//! 0件でも「0件」と言う——「出し忘れ」と「本当に無い」を分ける。

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::cfn::LogicalId;

use crate::dialogs::{FrontDialog, FrontWindow};

/// 消す確認の待ち。`FrontWindow` には中身を持たせない（`Copy` が壊れる）。
#[derive(Resource, Default)]
pub struct PendingRemoveResource(pub Option<Removing>);

/// 何を消そうとしているか。
pub struct Removing {
    pub id: LogicalId,
    /// これを指しているもの（押す前に見せる）。`(誰が, どの経路で)` の形で持つ——
    /// 「誰が」だけだと直しに行けない。
    pub referrers: Vec<(LogicalId, String)>,
}

/// 確認の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Yes,
    No,
}

/// 確認を開く。窓の器は [`FrontDialog`]。
pub fn open(dialog: &mut FrontDialog, pending: &mut PendingRemoveResource, r: Removing) {
    pending.0 = Some(r);
    dialog.open(FrontWindow::ConfirmRemoveResource);
}

/// 確認を閉じる。前面の窓は自分の窓のときだけ閉じる。
pub fn close(dialog: &mut FrontDialog, pending: &mut PendingRemoveResource) {
    if dialog.is_open(FrontWindow::ConfirmRemoveResource) {
        dialog.close();
    }
    pending.0 = None;
}

/// これを指しているものを集める（純関数）。導出は `relation` の1本から引く（画面で数え直さない）。
/// 並びは `(誰が, 経路)` 順で安定させる。
pub fn referrers_of(props: &iac_core::IaCProperties, id: &LogicalId) -> Vec<(LogicalId, String)> {
    let refs = iac_core::relation::derive_references(props);
    let mut out: Vec<(LogicalId, String)> = iac_core::relation::referrers(&refs, id)
        .map(|r| (r.from_logical_id.clone(), r.property_path.clone()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// 確認の窓を描く。答えだけを返し、正本にも盤面にも触らない。
pub fn window(
    ctx: &egui::Context,
    dialog: &FrontDialog,
    pending: &PendingRemoveResource,
) -> Answer {
    if !dialog.is_open(FrontWindow::ConfirmRemoveResource) {
        return Answer::Waiting;
    }
    let Some(p) = pending.0.as_ref() else {
        // 中身が消えたのに窓だけ残っている——空の窓を出さず、閉じさせる
        return Answer::No;
    };
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_remove_resource")).show(ctx, |ui| {
        ui.set_min_width(360.0);
        ui.heading(format!("{} を削除しますか？", p.id.as_str()));
        ui.separator();
        // 0件でも言う
        if p.referrers.is_empty() {
            ui.weak("これを指しているものはありません（0件）");
        } else {
            ui.label("これを指しているもの:");
            for (from, path) in &p.referrers {
                // 折り返す——長い論理IDでパネルの外へ出さない
                ui.horizontal_wrapped(|ui| {
                    ui.weak(format!("{}（{path}）", from.as_str()));
                });
            }
            // 消した後どうなるかを言う——連鎖削除しないことを明示する
            ui.weak("参照は書き換えません（宙に浮いた参照は書き出し前に報告されます）");
        }
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("削除").clicked() {
                answer = Answer::Yes;
            }
            if ui.button("取消").clicked() {
                answer = Answer::No;
            }
        });
    });
    answer
}

#[cfg(test)]
mod tests {
    use super::*;
    use iac_core::cfn::{CfnValue, PropertyBag};
    use iac_core::{IaCProperties, IaCResource};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 参照元が「誰が・どの経路で」の形で出ること（「誰が」だけだと直しに行けない）。
    #[test]
    fn a_referrer_is_named_with_the_property_that_points_at_it() {
        let mut p = IaCProperties::new();
        p.insert(id("Group"), IaCResource::new("AWS::RDS::DBSubnetGroup"))
            .unwrap();
        let mut db = IaCResource::new("AWS::RDS::DBInstance");
        let mut bag = PropertyBag::new();
        bag.insert(
            "DBSubnetGroupName".to_string(),
            CfnValue::reference("Group").unwrap(),
        );
        db.properties = Some(bag);
        p.insert(id("Db1"), db).unwrap();

        assert_eq!(
            referrers_of(&p, &id("Group")),
            vec![(id("Db1"), "DBSubnetGroupName".to_string())],
            "⚠️ **参照元が経路つきで出ていない**"
        );
    }

    /// 誰も指していなければ空——「0件」を窓が言う。
    #[test]
    fn nothing_pointing_at_it_gives_an_empty_list() {
        let mut p = IaCProperties::new();
        p.insert(id("Group"), IaCResource::new("AWS::RDS::DBSubnetGroup"))
            .unwrap();
        assert!(referrers_of(&p, &id("Group")).is_empty());
    }
}
