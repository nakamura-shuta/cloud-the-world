//! 置くときに論理IDを訊く窓（2026-08-19 利用者判断）。
//!
//! - 置いた瞬間に訊く。既定名が入った状態で出るので、OK を押すだけなら手数は実質増えない。
//!   パレットに「名前」欄を出す案は、絞り込みと同じ見た目の欄が増えるだけで気付きようがなかった。
//! - 窓は1つしか出せない（[`crate::dialogs::FrontWindow`] は単一）ので、Subnet を選ぶ窓とは
//!   順番にする——名前 → （要るなら）Subnet → 確定。
//! - クリックした時点では何も決めず、この窓を開くだけ。`decide_into` も `author_place` も、
//!   名前が決まった後の1か所（`placement::answer_name_place`）から呼ぶ——クリック側でも配置を
//!   進めると入口が2つになる。
//! - ミッションでも出す（docs/20 §1.8）。ミッションも正本へ通すので、訊いた名前がそのまま論理IDになる。

use bevy::prelude::*;
use bevy_egui::egui;
use sim_core::catalog::ServiceRef;

use crate::dialogs::{FrontDialog, FrontWindow};

/// 答え待ちの命名。盤面にも正本にも、まだ何も置いていない（`PendingPlace` と同じ）ので、
/// 取消で戻すものが無い。
#[derive(Resource, Default)]
pub struct PendingName(pub Option<PendingNaming>);

pub struct PendingNaming {
    pub service: ServiceRef,
    pub cell: (i32, i32),
    /// サンドボックスで選んでいた配置リージョン（後の流れがそのまま使う）
    pub region: Option<String>,
    /// 打っている字。既定名を入れた状態で開く
    pub text: String,
    /// 直前の答えが使えなかった理由（重複など）。窓を閉じずにその場で出す
    pub problem: Option<iac_core::NameProblem>,
}

/// 窓を開く。既定名を入れて開く——空欄で開くと「何を書けばいいのか」から始まる。
pub fn open(
    dialog: &mut FrontDialog,
    pending: &mut PendingName,
    service: ServiceRef,
    cell: (i32, i32),
    region: Option<String>,
    default_name: String,
) {
    pending.0 = Some(PendingNaming {
        service,
        cell,
        region,
        text: default_name,
        problem: None,
    });
    dialog.open(FrontWindow::NameForPlacement);
}

/// 窓の答え。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// まだ押されていない
    Waiting,
    /// この名前で置く（空なら自動採番）
    Named(iac_core::ChosenName),
    /// 取消——盤面も正本も触らない
    Cancel,
}

/// 窓を描く（`egui` の中で判断しない）。
///
/// 字の妥当性は `ChosenName::parse` の1本——画面で英数字を数えない。重複だけは正本を持つ
/// 呼ぶ側が知っているので、`problem` として受け取って出すだけにする。
pub fn ui(ui: &mut egui::Ui, pending: &mut PendingName) -> Answer {
    let Some(p) = pending.0.as_mut() else {
        return Answer::Cancel;
    };
    ui.heading("名前を決める");
    ui.label(format!(
        "{} を ({}, {}) へ置きます",
        p.service.service, p.cell.0, p.cell.1
    ));
    ui.separator();
    // CFn の論理IDだと言っておく（ゲーム内の呼び名ではない）
    ui.weak("CloudFormation の論理ID（英数字のみ）");
    let mut submitted = false;
    ui.horizontal(|ui| {
        ui.label("ID");
        let field = ui.add(
            egui::TextEdit::singleline(&mut p.text)
                .desired_width(240.0)
                .hint_text("空欄なら自動"),
        );
        // Enter でも決まる（既定のままなら指1本で終わる）
        submitted = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    });
    // 打っている途中で言う——押してから断ると、何が悪いのか分からない
    let parsed = iac_core::ChosenName::parse(&p.text);
    let live_problem = parsed.as_ref().err().copied().or(p.problem);
    if let Some(problem) = live_problem {
        crate::play::diagnostics::style::DiagnosticStyle::of(
            crate::play::diagnostics::Severity::Blocking,
        )
        .label(ui, problem.note());
    }
    ui.separator();
    let mut answer = Answer::Waiting;
    ui.horizontal(|ui| {
        // 形が正しくなければ押せない（押せるのに断られる形にしない）
        let ok = ui.add_enabled(parsed.is_ok(), egui::Button::new("決定"));
        if (ok.clicked() || (submitted && parsed.is_ok()))
            && let Ok(name) = parsed
        {
            answer = Answer::Named(name);
        }
        if ui.button("取消").clicked() {
            answer = Answer::Cancel;
        }
    });
    answer
}

/// 窓を閉じる。
pub fn close(dialog: &mut FrontDialog, pending: &mut PendingName) {
    pending.0 = None;
    dialog.close();
}
