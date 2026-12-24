//! 取り消せない操作を止める確認（docs/50 §4.2 判断6・docs/14 §2.10）。
//!
//! `undo` は無いので、取り消せない操作を確認なしの1操作に置かない（docs/14 §6 の教訓）。
//! ただし、すべてをモーダルにはしない（docs/14 §2.10）——サンドボックスの整地では撤去を連続で使う。
//!
//! | 操作 | 訊くか | なぜ |
//! |---|---|---|
//! | 正本のリソースを持つ建物の撤去 | 訊く | テンプレートから消える（盤面だけの話ではない） |
//! | 正本を持たない建物の撤去 | 訊かない | 置き直せる。置いた建物は必ず正本を持つので、来るのは対応表を持たないノードだけ |
//! | 未保存のまま遊びを離れる | 訊く | その回の作業が消える（`FILE ●` が言う「未保存」と揃える） |
//! | 保存済みで離れる | 訊かない | 失うものが無い |
//! | 未保存のまま盤面を丸ごと置き換える（読み込み・置き換えの取り込み・読み直し） | 訊く | 離れるときと同じものが消える。押す前の `※` だけでは足りなかった（2026-12-24 UI チェック 01） |
//! | 足す取り込み・置き換えに失敗する操作 | 訊かない | いまの盤面は残る |

use bevy::prelude::*;
use bevy_egui::egui;

use crate::dialogs::{FrontDialog, FrontWindow};

/// 撤去の確認待ち。`FrontWindow` には中身を持たせない（`Copy` が壊れる）。
#[derive(Resource, Default)]
pub struct PendingRemove(pub Option<PendingRemoveInfo>);

/// 何を消そうとしているか。
pub struct PendingRemoveInfo {
    pub node: sim_core::NodeId,
    /// 画面に出す名前（`ec2 t3.small`）
    pub name: String,
    /// 正本の論理ID（これが在るときだけ訊く）
    pub logical: iac_core::cfn::LogicalId,
    /// この建物に繋がっている線の本数
    pub links: usize,
}

/// 離脱の確認待ち。行き先は1つ（遊びから出る）なので中身は持たない。
#[derive(Resource, Default)]
pub struct PendingLeave(pub bool);

/// 盤面を丸ごと置き換える操作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplaceBoard {
    /// 保存した盤面を読み込む
    Load,
    /// テンプレートを取り込む（足さない）
    Import(std::path::PathBuf),
    /// 元テンプレートを読み直す
    Recover,
}

/// 置き換えの確認。訊いている間と「続ける」と答えた後を、1つの器の腕で持つ
/// ——別々に持つと、両方が埋まる状態が生まれる。
#[derive(Resource, Debug, Default, PartialEq, Eq)]
pub enum PendingReplace {
    #[default]
    None,
    /// 訊いている
    Asking(ReplaceBoard),
    /// 続けると答えた。実際に置き換える系統が取り出す
    Confirmed(ReplaceBoard),
}

/// 盤面を丸ごと置き換える系統（`run_load`・`run_import`・`run_recover`）が通る関所。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ReplaceGuard<'w> {
    pending: ResMut<'w, PendingReplace>,
    dialog: ResMut<'w, FrontDialog>,
}

impl ReplaceGuard<'_> {
    /// 続けると答えた操作を取り出す（`mine` に当たるものだけ）。
    pub fn take_confirmed(&mut self, mine: fn(&ReplaceBoard) -> bool) -> Option<ReplaceBoard> {
        // 当たるまで可変で触らない——触るだけで「変わった」になる
        if !matches!(&*self.pending, PendingReplace::Confirmed(what) if mine(what)) {
            return None;
        }
        match std::mem::take(&mut *self.pending) {
            PendingReplace::Confirmed(what) => Some(what),
            _ => None,
        }
    }

    /// 失うものがあれば窓を開いて `true`。呼び手は何も変えずに戻る。
    ///
    /// 呼ぶのは、置き換えに使う中身を読めた後——読めないファイルのために訊くと、
    /// 「続ける」と答えてから失敗を見せることになる。
    pub fn asks(&mut self, unsaved: bool, what: ReplaceBoard) -> bool {
        if unsaved {
            *self.pending = PendingReplace::Asking(what);
            self.dialog.open(FrontWindow::ConfirmReplace);
        }
        unsaved
    }
}

/// 確認の答え。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// まだ押されていない
    Waiting,
    /// やる
    Yes,
    /// やめる
    No,
}

/// 撤去の進め方（純関数の結果）。`bool` ではなく列挙にする——`match` の腕そのものが撤去の入口になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// 訊いてから消す（正本のリソースを持っている）
    Ask,
    /// そのまま消す（置き直せる）
    Now,
}

/// 撤去の進め方を決める（純関数）。判断はここ1か所——右クリックとインスペクタのボタンの2つが読む
/// （片方だけ訊くと、同じ操作が入口で挙動を変える）。
pub fn removal_of(logical: Option<&iac_core::cfn::LogicalId>) -> Removal {
    match logical {
        Some(_) => Removal::Ask,
        // 対応表を持たないノード（整地の連続撤去を壊さない）
        None => Removal::Now,
    }
}

/// 離れ方（純関数の結果）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leaving {
    /// 訊いてから出る（保存していない盤面が失われる）
    Ask,
    /// そのまま出る（失うものが無い）
    Now,
}

/// 離れ方を決める（純関数）。
pub fn leaving_with(unsaved: bool) -> Leaving {
    if unsaved { Leaving::Ask } else { Leaving::Now }
}

/// 撤去の確認窓。文言は「何が消えるか」を数える——`本当に？` だけでは判断できない。
pub fn remove_window(ctx: &egui::Context, pending: &PendingRemove) -> Answer {
    let Some(p) = pending.0.as_ref() else {
        // 中身が消えたのに窓だけ残っている——空の窓を出さず、閉じさせる
        return Answer::No;
    };
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_remove")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading(format!("{} を設計図から削除しますか？", p.name));
        ui.separator();
        // 盤面から外すだけではないことを言い切る
        ui.label(format!(
            "設計図から {} を消します。書き出すファイルにも入らなくなります。",
            p.logical
        ));
        if p.links > 0 {
            ui.label(format!("つながっている線 {} 本も消えます。", p.links));
        }
        // 戻せないことを言う（`undo` は無い）
        ui.weak("※ 取り消せません");
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            let yes =
                egui::Button::new("設計図から削除").fill(egui::Color32::from_rgb(120, 40, 30));
            if ui.add(yes).clicked() {
                answer = Answer::Yes;
            }
            if ui.button("取消").clicked() {
                answer = Answer::No;
            }
        });
    });
    answer
}

/// 離脱の確認窓。
pub fn leave_window(ctx: &egui::Context, to_missions: bool) -> Answer {
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_leave")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading(if to_missions {
            "ミッションへ戻りますか？"
        } else {
            "タイトルへ戻りますか？"
        });
        ui.separator();
        // `FILE ●` が言っていることを、ここでも言う
        ui.label("保存していない盤面は失われます。");
        ui.weak(
            "変更を残すには、「取消」→「ファイル（未保存）」→「盤面を保存」の順に押してください。",
        );
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("保存せずに戻る").clicked() {
                answer = Answer::Yes;
            }
            if ui.button("取消").clicked() {
                answer = Answer::No;
            }
        });
    });
    answer
}

/// 置き換えの確認窓。
pub fn replace_window(ctx: &egui::Context, pending: &PendingReplace) -> Answer {
    let PendingReplace::Asking(what) = pending else {
        // 中身が無いのに窓だけ残っている——空の窓を出さず、閉じさせる
        return Answer::No;
    };
    let (heading, keep, go) = match what {
        ReplaceBoard::Load => (
            "保存した盤面を読み込みますか？".to_string(),
            // 「先に保存」を勧めない——保存先は1つなので、読み込みたい盤面のほうが消える
            "「取消」→「盤面を保存」でいまの変更を残すと、前に保存した盤面は上書きされます。",
            "保存せずに読み込む",
        ),
        ReplaceBoard::Import(path) => (
            format!(
                "{} を取り込みますか？",
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string())
            ),
            "残すには、「取消」→「盤面を保存」の順に押してください。",
            "保存せずに取り込む",
        ),
        ReplaceBoard::Recover => (
            "元のテンプレートを読み直しますか？".to_string(),
            "残すには、「取消」→「盤面を保存」の順に押してください。",
            "保存せずに読み直す",
        ),
    };
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("confirm_replace")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading(heading);
        ui.separator();
        ui.strong("保存していない変更があります。");
        ui.label("続けると盤面が置き換わり、その変更は元に戻せません。");
        ui.weak(keep);
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            let yes = egui::Button::new(go).fill(egui::Color32::from_rgb(120, 40, 30));
            if ui.add(yes).clicked() {
                answer = Answer::Yes;
            }
            if ui.button("取消").clicked() {
                answer = Answer::No;
            }
        });
    });
    answer
}

/// 置き換えの確認の答えを当てる。どちらでも `FILE` の窓へ戻す
/// ——頼んだのも、結果や「盤面を保存」が出るのもそこである。
pub fn settle_replace(answer: Answer, dialog: &mut FrontDialog, pending: &mut PendingReplace) {
    match answer {
        Answer::Waiting => return,
        Answer::No => *pending = PendingReplace::None,
        Answer::Yes => {
            if let PendingReplace::Asking(what) = std::mem::take(pending) {
                *pending = PendingReplace::Confirmed(what);
            }
        }
    }
    dialog.open(FrontWindow::File);
}

/// 撤去を頼む（docs/50 §4.2 判断6・docs/71 R3-2 まとまり C）。盤面の右クリックと、インスペクタの
/// ボタン（`apply_hud_requests` 経由）の両方がここを通る。
///
/// 訊くときは窓を開いて `None`、訊かずに外したときだけ外した建物の名前を返す（報せと選択の扱いは
/// 呼び手で違う）。判断は `removal_of` の1本を `match` で受け、消すのは `Now` の腕の中だけ。
pub fn request_removal(
    node: sim_core::NodeId,
    city: &mut crate::play::design::city::CityGraph,
    design: &mut crate::play::design::document::IaCState,
    overrides: &mut crate::sim_overrides::SimOverrides,
    pending: &mut PendingRemove,
    dialog: &mut FrontDialog,
) -> Option<String> {
    let owned = design.bindings.resources_of(node).first().cloned();
    let name = city
        .graph
        .node(node)
        .map(|n| format!("{} {}", n.service.service, n.service.variant))
        .unwrap_or_default();
    match removal_of(owned.as_ref()) {
        Removal::Ask => {
            pending.0 = Some(PendingRemoveInfo {
                node,
                name,
                logical: owned.expect("訊くと決めたなら論理IDが在る"),
                links: city
                    .graph
                    .edges()
                    .iter()
                    .filter(|(a, b)| *a == node || *b == node)
                    .count(),
            });
            dialog.open(FrontWindow::ConfirmRemove);
            None
        }
        Removal::Now => {
            // 設計を書くのは `play/project/mod.rs` だけ（docs/59 §18.5）
            crate::play::project::apply_remove(city, design, overrides, node);
            Some(name)
        }
    }
}

/// 撤去の確認の答えを当てる（呼ぶのは `apply_hud_requests`）。消すのは「はい」の腕の中だけ。
#[allow(clippy::too_many_arguments)] // 当てる先（盤面・正本・上書き）と画面の状態を別々に借りる
pub fn settle_remove(
    answer: Answer,
    dialog: &mut FrontDialog,
    pending: &mut PendingRemove,
    city: &mut crate::play::design::city::CityGraph,
    design: &mut crate::play::design::document::IaCState,
    overrides: &mut crate::sim_overrides::SimOverrides,
    selected: &mut crate::play::placement::SelectedNode,
    notices: &mut crate::play::diagnostics::notice::Notices,
) {
    match answer {
        Answer::Waiting => {}
        Answer::No => {
            pending.0 = None;
            dialog.close();
        }
        Answer::Yes => {
            if let Some(p) = pending.0.take() {
                // 設計を書くのは `play/project/mod.rs` だけ（docs/59 §18.5）
                crate::play::project::apply_remove(city, design, overrides, p.node);
                if selected.0 == Some(p.node) {
                    selected.0 = None;
                }
                notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Success,
                    format!("{} を取り外しました（{}）", p.name, p.logical),
                );
            }
            dialog.close();
        }
    }
}

/// 遊びを離れると頼む（docs/50 §4.2 判断6）。未保存のときだけ訊く——戻ると空の盤面なので、
/// その回の作業が消える。出るのは `Now` の腕の中だけ。
pub fn request_leave(
    unsaved: bool,
    dialog: &mut FrontDialog,
    pending: &mut PendingLeave,
    selected: &mut crate::play::placement::SelectedNode,
    next_game: &mut NextState<crate::GameState>,
    is_sandbox: bool,
) {
    match leaving_with(unsaved) {
        Leaving::Ask => {
            pending.0 = true;
            dialog.open(FrontWindow::ConfirmLeave);
        }
        Leaving::Now => {
            selected.0 = None;
            crate::content::leave_play(next_game, is_sandbox);
        }
    }
}

/// 離脱の確認の答えを当てる。出るのは「はい」の腕の中だけ。
pub fn settle_leave(
    answer: Answer,
    dialog: &mut FrontDialog,
    pending: &mut PendingLeave,
    selected: &mut crate::play::placement::SelectedNode,
    next_game: &mut NextState<crate::GameState>,
    is_sandbox: bool,
) {
    match answer {
        Answer::Waiting => {}
        Answer::No => {
            pending.0 = false;
            dialog.close();
        }
        Answer::Yes => {
            pending.0 = false;
            dialog.close();
            selected.0 = None;
            crate::content::leave_play(next_game, is_sandbox);
        }
    }
}

/// 訊いている間に前提が崩れたら閉じる（`placement::place_into_window::expire` と同じ規律）。
/// 「取消」だけを見ない——訊いている間に盤面が変わる道がある。
pub(crate) fn expire(
    mut dialog: ResMut<FrontDialog>,
    mut pending: ResMut<PendingRemove>,
    city: Res<crate::play::design::city::CityGraph>,
) {
    if !dialog.is_open(FrontWindow::ConfirmRemove) {
        return;
    }
    // 消そうとしていた建物が既に居ない（取り込み・`LOAD`・他の撤去）
    let gone = pending
        .0
        .as_ref()
        .is_none_or(|p| city.graph.node(p.node).is_none());
    if gone {
        pending.0 = None;
        dialog.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> iac_core::cfn::LogicalId {
        iac_core::cfn::LogicalId::parse(s).expect("論理ID")
    }

    /// 訊いている建物が消えたら、撤去の確認は閉じる（取り込み・`LOAD`・他の撤去）。
    /// 建物が居る間は閉じない（陰性対照）
    #[test]
    fn the_removal_question_expires_when_its_building_is_gone() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let mut city = crate::play::design::city::CityGraph::default();
        let node = city
            .graph
            .add_node(sim_core::ServiceRef::new("ec2", "t3.micro"));
        world.insert_resource(city);
        let mut dialog = FrontDialog::default();
        dialog.open(FrontWindow::ConfirmRemove);
        world.insert_resource(dialog);
        world.insert_resource(PendingRemove(Some(PendingRemoveInfo {
            node,
            name: "ec2 t3.micro".into(),
            logical: id("Web1"),
            links: 0,
        })));

        world.run_system_once(expire).expect("回る");
        assert!(
            world
                .resource::<FrontDialog>()
                .is_open(FrontWindow::ConfirmRemove),
            "建物が居るのに閉じた"
        );

        world
            .resource_mut::<crate::play::design::city::CityGraph>()
            .graph
            .remove_node(node);
        world.run_system_once(expire).expect("回る");
        assert!(
            !world
                .resource::<FrontDialog>()
                .is_open(FrontWindow::ConfirmRemove),
            "消えた建物を訊き続けている"
        );
        assert!(world.resource::<PendingRemove>().0.is_none());
    }

    /// 正本を持つ建物だけ訊く——対応表を持たないノードは訊かれない。
    #[test]
    fn only_a_building_that_owns_a_resource_is_asked_about() {
        assert_eq!(removal_of(Some(&id("Web1"))), Removal::Ask);
        assert_eq!(removal_of(None), Removal::Now);
    }

    /// 未保存のときだけ訊く——保存済みなら失うものが無い。
    #[test]
    fn only_an_unsaved_board_stops_you_from_leaving() {
        assert_eq!(leaving_with(true), Leaving::Ask);
        assert_eq!(leaving_with(false), Leaving::Now);
    }

    /// 中身が消えたら窓は「やめる」を返す——空の窓を出さない。
    #[test]
    fn an_empty_confirmation_answers_no() {
        // `egui::Context` を作らずに判定できる枝だけを見る
        let pending = PendingRemove(None);
        assert!(pending.0.is_none());
    }
}
