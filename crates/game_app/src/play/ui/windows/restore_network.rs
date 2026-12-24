//! 既定ネットワークを戻す確認（docs/63 §2）。
//!
//! 既存の窓に相乗りしない理由は `remove_resource.rs` と同じ（docs/59 §18.14）。
//!
//! 何を戻すかを押す前に列挙する——「復元しますか？」だけでは、全部なのか1つだけなのか読めない
//! （docs/37 §2.3 の削除と同じ規律）。

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::cfn::LogicalId;

use crate::dialogs::{FrontDialog, FrontWindow};

/// 答え待ちの復元。`FrontWindow` には中身を持たせない（`Copy` が壊れる）。
#[derive(Resource, Default)]
pub struct PendingRestore(pub Option<Restoring>);

/// 何を戻すか。
pub struct Restoring {
    /// これから作るもの `(論理ID, 型)`。押す前に全部見せる
    pub creates: Vec<(LogicalId, String)>,
}

/// 確認の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Waiting,
    Yes,
    No,
}

/// 確認を開く。窓の器は [`FrontDialog`]。
pub fn open(dialog: &mut FrontDialog, pending: &mut PendingRestore, r: Restoring) {
    pending.0 = Some(r);
    dialog.open(FrontWindow::ConfirmRestoreNetwork);
}

/// 確認を閉じる。前面の窓は自分の窓のときだけ閉じる。
pub fn close(dialog: &mut FrontDialog, pending: &mut PendingRestore) {
    if dialog.is_open(FrontWindow::ConfirmRestoreNetwork) {
        dialog.close();
    }
    pending.0 = None;
}

/// 計画から、窓に出す形へ（純関数）。一覧は [`crate::iac::author::plan_restore`] が決める（画面で数え直さない）。
pub fn restoring_from(missing: &[(LogicalId, iac_core::IaCResource)]) -> Restoring {
    Restoring {
        creates: missing
            .iter()
            .map(|(id, r)| (id.clone(), r.cfn_type.clone()))
            .collect(),
    }
}

/// 確認の窓を描く。答えだけを返し、正本には触らない。
pub fn window(ctx: &egui::Context, dialog: &FrontDialog, pending: &PendingRestore) -> Answer {
    if !dialog.is_open(FrontWindow::ConfirmRestoreNetwork) {
        return Answer::Waiting;
    }
    let Some(p) = pending.0.as_ref() else {
        // 中身が消えたのに窓だけ残っている——空の窓を出さず、閉じさせる
        return Answer::No;
    };
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_restore_network")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading("不足しているネットワーク部品を追加しますか？");
        ui.separator();
        // 何を作るかを全部出す（「ほか N件」と畳まない）
        ui.label(format!("追加するもの（{}件）:", p.creates.len()));
        for (id, cfn_type) in &p.creates {
            // 型は末尾だけ（`AWS::EC2::Subnet` → `Subnet`）
            let short = cfn_type.rsplit("::").next().unwrap_or(cfn_type);
            ui.horizontal_wrapped(|ui| {
                ui.weak(format!("{}（{short}）", id.as_str()));
            });
        }
        // 既存に触らないことを言う（作り直しではない）
        ui.weak("※ すでに在るものには触れません（値も変えません）");
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("追加する").clicked() {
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
    use iac_core::IaCResource;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 計画をそのまま写すこと（画面で数え直さない）。
    #[test]
    fn the_window_lists_exactly_what_the_plan_said() {
        let missing = vec![
            (id("SandboxVpc"), IaCResource::new("AWS::EC2::VPC")),
            (
                id("SandboxPublicSubnet"),
                IaCResource::new("AWS::EC2::Subnet"),
            ),
        ];
        let r = restoring_from(&missing);
        assert_eq!(
            r.creates,
            vec![
                (id("SandboxVpc"), "AWS::EC2::VPC".to_string()),
                (id("SandboxPublicSubnet"), "AWS::EC2::Subnet".to_string()),
            ]
        );
    }
}
