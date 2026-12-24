//! VPC の中・Subnet の外（帯）に置いたときだけ訊く（docs/36 §3.1）。
//!
//! VPC の枠は Subnet より大きいので、その差の帯が必ず在る。そこへ置くと画面では「VPC の中に
//! 置いた」ように見えるのに、正本には何も書かれない（`VpcId` は直接書かない・docs/32 §0）。
//! この帯だけが「見えているのに書かれない」場所になるので、ここで訊いて塞ぐ。
//!
//! | 落とした場所 | |
//! |---|---|
//! | Subnet の枠の中 | 訊かない——その Subnet に入れる |
//! | 帯 | ここ——窓で訊く |
//! | VPC の外 | 訊かない——`Loose`（S3 等はここが正常） |
//!
//! 毎回訊くと配置の流れが切れる（10個置けば10回）ので、訊くのは帯だけ。
//! 「どこにも入れない」と「取消」では何も書かない——`VpcId` を書けば「別の VPC の Subnet を指す」
//! 嘘の構成を画面だけで作れる。

use bevy::prelude::*;
use bevy_egui::egui;
use iac_core::cfn::LogicalId;
use sim_core::catalog::ServiceRef;

use crate::dialogs::{FrontDialog, FrontWindow};

/// Subnet を選ぶ窓の、ただ1人の持ち主（2026-08-28 利用者指定・docs/59 §18.14）。
///
/// 窓は1つ（[`FrontWindow::ChooseSubnetForPlacement`]）なのに、荷物を「配置」と「移動」の
/// 2つの資源に分けて持つと、窓を読む系統も2本になり、荷物を持たない側が相手の窓を閉じる
/// （名前を決めた直後に置いた建物が消えた）。「自分の荷物が無ければ帰る」を各系統へ足すだけでは
/// 3本目の読み手で再発するので、持ち主を enum の腕にして、両方が待つ状態を作れなくした。
///
/// | | |
/// |---|---|
/// | 窓を読む系統 | 1本だけ（`placement::answer_subnet_window`） |
/// | 配送 | `match` で配置／移動へ分ける |
/// | 書き込み | 共有しない（`author_place` / `apply_multi_subnet_move`） |
/// | 取消 | いまの持ち主だけを降ろす |
/// | 「両方が待っている」 | 型として作れない |
///
/// `Option` で包まない——`Closed` は「窓が無い」という状態で、二重の `Option` にすると
/// `Some(Closed)` という意味の無い形が生まれる。
#[derive(Resource, Default)]
pub enum PendingSubnetWindow {
    /// 誰も訊いていない（窓は出ていない）
    #[default]
    Closed,
    /// 新しく置く——盤面にも正本にも、まだ何も無い
    Place(PendingPlacement),
    /// 掴んで移す——盤面には見えていて、正本はまだ古い
    Move(MovingInto),
}

impl PendingSubnetWindow {
    pub fn is_closed(&self) -> bool {
        matches!(self, Self::Closed)
    }

    /// 窓が見るぶんだけ。どちらの用事かは窓に伝えない。
    pub fn choice(&self) -> Option<Choice<'_>> {
        match self {
            Self::Closed => None,
            Self::Place(p) => Some(p.choice()),
            Self::Move(p) => Some(p.choice()),
        }
    }

    /// 訊いている先の VPC（失効の判定に使う）
    pub fn vpc(&self) -> Option<&LogicalId> {
        match self {
            Self::Closed => None,
            Self::Place(p) => Some(&p.vpc),
            Self::Move(p) => Some(&p.vpc),
        }
    }

    /// 置く（動かす）先のマス（失効の判定に使う）
    pub fn cell(&self) -> Option<(i32, i32)> {
        match self {
            Self::Closed => None,
            Self::Place(p) => Some(p.cell),
            Self::Move(p) => Some(p.cell),
        }
    }

    /// いまの持ち主だけを降ろす（もう一方は存在しない）。
    pub fn take(&mut self) -> Self {
        std::mem::take(self)
    }
}

/// 答え待ちの配置（docs/36 §3.1）。
///
/// 盤面にも正本にも、まだ何も置いていない——移動の確認（`subnet_move_window`）は「落とした先に
/// 見えている」状態で訊くが、こちらは建物がまだ存在しない。取消で戻すものが無い。
pub struct PendingPlacement {
    pub service: ServiceRef,
    pub cell: (i32, i32),
    /// もう決まっている論理ID。名前の窓が先に出る（窓は1つしか出せないので順番で解いてある）。
    pub name: iac_core::ChosenName,
    /// サンドボックスで選んでいた配置リージョン（`author_place` がそのまま使う）
    pub region: Option<String>,
    /// 落ちた帯の VPC。文言に出す
    pub vpc: LogicalId,
    /// その VPC の Subnet だけ（別の VPC のものを混ぜない）
    pub subnets: Vec<LogicalId>,
    /// その VPC に在る既存の Group（docs/52 §3.2）——選ばせる側。
    ///
    /// 同じ VPC のものだけ（2026-08-16 利用者指定）。単一 Subnet の種類では空。
    pub groups: Vec<LogicalId>,
    /// その VPC に在る Security Group（docs/53 §3 決定1）。`Nested` の種類でしか使わない
    /// （RDS の Group は SG を持たない）。
    pub security_groups: Vec<LogicalId>,
    /// 複数の Subnet を選ぶ種類なら、その書き先の形（docs/52 §3.2・docs/53）。`None` なら1つ選ぶ。
    ///
    /// `bool` を持たない——`many: bool` では `ViaGroup`（RDS）と `Nested`（Lambda）を見分けられず、
    /// 「Group を作る」文言が Lambda にも出る。
    pub shape: Option<iac_core::subnet_move::ManySubnets>,
}

/// 選び途中の印（docs/52 §3.2・docs/53）。egui の窓は毎フレーム作り直されるので、窓に状態を持たせない。
/// Security Group も選ぶのは Lambda のため（docs/53 §3 決定1）。
#[derive(Default)]
pub struct Picks {
    pub subnets: std::collections::BTreeSet<LogicalId>,
    /// `Nested` のときだけ使う
    pub security_groups: std::collections::BTreeSet<LogicalId>,
}

impl Picks {
    /// 両方まとめて空にする——片方だけ消すと、次の窓で「Subnet は空なのに SG が選ばれている」状態になる。
    pub fn clear(&mut self) {
        self.subnets.clear();
        self.security_groups.clear();
    }
}

/// 確認を開く。窓の器は既存の [`FrontDialog`] を使う（「前面の窓は高々1つ」の契約を引き継ぐ）。
pub fn open(
    dialog: &mut FrontDialog,
    pending: &mut PendingSubnetWindow,
    // 開くたびに空にする——答えが出たときにしか消さないと、`expire` で閉じた窓の選択が次に開いた
    // 窓へ残り、何も触っていないのに確定が押せる
    picked: &mut Picks,
    p: PendingPlacement,
) {
    picked.clear();
    // 前の持ち主が居れば、そのまま置き換わる（並んで待つことは無い）
    *pending = PendingSubnetWindow::Place(p);
    dialog.open(FrontWindow::ChooseSubnetForPlacement);
}

/// 確認を閉じる。まだ何も置いていないので、盤面を戻す必要は無い。
///
/// 自分の窓なら閉じるに限る——`close()` は他の窓が前面にいるときに呼ぶと、その窓まで閉じてしまう。
/// 降ろすのは、いま持っている側だけ。
pub(crate) fn cancel(
    dialog: &mut FrontDialog,
    pending: &mut PendingSubnetWindow,
) -> PendingSubnetWindow {
    if dialog.is_open(FrontWindow::ChooseSubnetForPlacement) {
        dialog.close();
    }
    pending.take()
}

/// 確認の答え。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// まだ答えていない（窓が出たまま）
    Waiting,
    /// この Subnet に入れる——`SubnetId` を書く
    Into(LogicalId),
    /// どこにも入れない——置くが、何も書かない
    Nowhere,
    /// 取消——置かない。何も書かない
    Cancel,
    /// 選んだ Subnet から Group を作って入れる（RDS・docs/52 §3.2）
    NewGroup(Vec<LogicalId>),
    /// 既存の Group に入れる（作らない）
    ExistingGroup(LogicalId),
    /// 自分の入れ子へ直接書く（Lambda の `VpcConfig`・docs/53）。Subnet と Security Group を両方持つ
    /// ——片方だけでは実物にならない。
    Nested {
        subnets: Vec<LogicalId>,
        security_groups: Vec<LogicalId>,
    },
}

/// 文言（純関数・docs/36 §3.1 で固定）。「VPC の中です」で終わらせない——どの VPC かが
/// 分からないと、複数の VPC が在る盤面では選びようがない。
pub fn message(vpc: &LogicalId) -> String {
    format!(
        "この VPC（{}）内ですが、どの Subnet に入れますか？",
        vpc.as_str()
    )
}

/// AZ を見ていないことの但し書き（docs/52 §3.3）。「作れる」と言わない。文言は1本で、
/// 書き出しの前（`ui/windows/export.rs`）も同じものを出す。
pub const AZ_NOT_CHECKED: &str =
    "※ AZ は見ていません。実物では異なる AZ の Subnet が2つ以上必要です";

/// 選べる Subnet が1つも無いときの説明（純関数）。空の窓を出さず、「選べません」と言う。
fn no_subnets_note() -> &'static str {
    "この VPC には、いまこの地面に出ている Subnet がありません"
}

/// Security Group が1つも無いときの説明（純関数・docs/53）。
///
/// 「作ってください」と言わない——ゲームは Security Group を作れない（`NetworkOp` に無い）。
/// できない操作を促すと、探して見つからない。
fn no_security_groups_note() -> &'static str {
    "この VPC には Security Group がありません（テンプレートに含めて取り込むと選べます）"
}

/// 押せない理由を名指しする（純関数・docs/53）。
///
/// 「選んでください」だけにしない——一覧が2つ在るので、どちらが足りないのか分からない。
/// 候補がそもそも無いときは、選べない旨を先に言う（選べるものが無いのに「選んでください」は
/// 指示として成立しない）。
fn missing_note(
    no_subnet_picked: bool,
    no_sg_picked: bool,
    no_sg_available: bool,
) -> Option<&'static str> {
    match (no_subnet_picked, no_sg_picked, no_sg_available) {
        // 候補が無いほうを先に言う——選びようが無い側が本当の理由
        (_, true, true) => Some("※ Security Group が無いので、この VPC には入れられません"),
        (true, true, false) => Some("※ Subnet と Security Group を1つ以上ずつ選んでください"),
        (true, false, _) => Some("※ Subnet を1つ以上選んでください"),
        (false, true, false) => Some("※ Security Group を1つ以上選んでください"),
        (false, false, _) => None,
    }
}

/// もう1つ選べるか（純関数・docs/53 §3.4）。
///
/// 上限はプロバイダの制限（Lambda の `VpcConfig` は Subnet 16・SG 5）——超えたテンプレートを
/// 書けるようにしない。「普通はそんなに増えない」は制約の代わりにならない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickState {
    /// まだ選べる
    Open,
    /// 上限に達した——選んでいないものは押せない（外すのはできる）
    Full { max: usize },
}

/// いま選んでいる数と上限から、次の1つを選べるかを決める（純関数）。
///
/// `max` が `None` なら固定上限なし（RDS の `DBSubnetGroup`——超過はアカウントのクォータで、
/// 正本からは分からない）。上限ちょうどで閉じる（「超えたら」にすると、次の1つで超える）。
pub fn pick_state(picked: usize, max: Option<usize>) -> PickState {
    match max {
        Some(max) if picked >= max => PickState::Full { max },
        _ => PickState::Open,
    }
}

/// 上限に達したときの理由（純関数）。数を出す——「これ以上選べません」だけだと、
/// いくつまでなのか分からないまま外す作業になる。
pub fn full_note(what: &str, max: usize) -> String {
    format!("※ {what} は最大 {max} 個までです（AWS の制限）")
}

/// チェックボックスの一覧（`Subnet` と `Security Group` で同じ形）。
///
/// `salt` で分ける——egui の Id は位置で決まるので、2つの一覧を並べると片方を押したつもりで
/// もう片方が反応する形になりうる（docs/31）。
///
/// 上限に達したら、選んでいないものだけ押せなくする——選んだものは押せるままでないと、外して選び直せない。
fn pick_list(
    ui: &mut egui::Ui,
    salt: &str,
    candidates: &[LogicalId],
    picked: &mut std::collections::BTreeSet<LogicalId>,
    max: Option<usize>,
) -> PickState {
    let state = pick_state(picked.len(), max);
    for c in candidates {
        let mut on = picked.contains(c);
        // 既に選んであるものは常に触れる（外すため）
        let enabled = on || state == PickState::Open;
        let box_ = ui.push_id((salt, c.as_str()), |ui| {
            ui.add_enabled(enabled, egui::Checkbox::new(&mut on, c.as_str()))
        });
        if box_.inner.changed() {
            if on {
                picked.insert(c.clone());
            } else {
                picked.remove(c);
            }
        }
    }
    state
}

/// 掴んで移すときの荷物（docs/62「置けるのに掴んで動かせない」）。
///
/// 配置用（[`PendingPlacement`]）と分ける（利用者指定）——配置は「何を・どこへ・どんな名前で」、
/// 移動は「どれを・どこへ」で持ち回すものが違う。窓の描画だけ共有する。
/// 資源としては持たず、[`PendingSubnetWindow`] の腕にする（別々の資源にすると、両方が同時に
/// 待っている状態を型が許す）。
pub struct MovingInto {
    /// 動かしている盤面のノード
    pub node: sim_core::NodeId,
    /// その主リソース
    pub logical_id: LogicalId,
    /// 落とした先のマス。確定するまで盤面へ書かない
    pub cell: (i32, i32),
    /// 落ちた先の Subnet が属する VPC
    pub vpc: LogicalId,
    /// 落とした枠そのもの。窓を開いた時点で分かっているので選択済みにする
    pub dropped: LogicalId,
    pub subnets: Vec<LogicalId>,
    pub groups: Vec<LogicalId>,
    pub security_groups: Vec<LogicalId>,
    pub shape: Option<iac_core::subnet_move::ManySubnets>,
    /// 元の VPC と違うか（2026-08-28 利用者指定）。
    ///
    /// Security Group は VPC に属するので、跨ぐときは持ち越せない——`true` なら既存 SG を
    /// 選択済みにせず、移動先の SG を選ばせる。
    pub crossing: bool,
}

impl MovingInto {
    /// 移動の荷物から、窓が見るぶんだけを取る。
    pub fn choice(&self) -> Choice<'_> {
        Choice {
            vpc: &self.vpc,
            subnets: &self.subnets,
            groups: &self.groups,
            security_groups: &self.security_groups,
            shape: self.shape,
            moving: true,
        }
    }
}

/// 移動の窓を開く。`open` と同じく、開くたびに選択を空にする。
///
/// 同じ VPC の中なら、いま付いている SG を選択済みにする（触らずに確定すれば、そのまま残る）。
/// 跨ぐときは選ばず、移動先の VPC の SG を選ばせる。
pub fn open_move_into(
    dialog: &mut FrontDialog,
    pending: &mut PendingSubnetWindow,
    picked: &mut Picks,
    p: MovingInto,
    // いま付いている SG（同じ VPC のときだけ使う）
    current_security_groups: &[LogicalId],
) {
    picked.clear();
    // 落とした枠は選択済み（置くときと同じ作法）
    picked.subnets.insert(p.dropped.clone());
    if !p.crossing {
        for sg in current_security_groups {
            if p.security_groups.contains(sg) {
                picked.security_groups.insert(sg.clone());
            }
        }
    }
    *pending = PendingSubnetWindow::Move(p);
    dialog.open(FrontWindow::ChooseSubnetForPlacement);
}

/// 窓が描くのに要るものだけ。
///
/// 描画は配置と移動で共有する（利用者指定）が荷物は別なので、窓が見るぶんだけをここへ写して渡す。
/// `service` や `node` は入れない——書き込みは窓の外で、用事ごとに別の入口が行う。
pub struct Choice<'a> {
    pub vpc: &'a LogicalId,
    pub subnets: &'a [LogicalId],
    pub groups: &'a [LogicalId],
    pub security_groups: &'a [LogicalId],
    pub shape: Option<iac_core::subnet_move::ManySubnets>,
    /// 移す用事か。ボタンの字と、移すときに意味の無いボタンを出さないためだけに使う
    pub moving: bool,
}

impl PendingPlacement {
    /// 配置の荷物から、窓が見るぶんだけを取る。
    pub fn choice(&self) -> Choice<'_> {
        Choice {
            vpc: &self.vpc,
            subnets: &self.subnets,
            groups: &self.groups,
            security_groups: &self.security_groups,
            shape: self.shape,
            moving: false,
        }
    }
}

/// 確認の窓を描く。答えだけを返し、正本にも盤面にも触らない。
pub fn window(
    ctx: &egui::Context,
    dialog: &FrontDialog,
    // `Option` では受けない——「荷物が空なら取消」という受け皿を持つと、読み手が2本になった
    // 瞬間に、荷物を持たない側が相手の窓を閉じる。持ち主が居るときしか描けない形にする
    choice: Choice<'_>,
    // 複数選ぶときの途中の状態（docs/52 §3.2）。窓は状態を持たないので外から渡す
    picked: &mut Picks,
) -> Answer {
    if !dialog.is_open(FrontWindow::ChooseSubnetForPlacement) {
        return Answer::Waiting;
    }
    let p = &choice;
    let mut answer = Answer::Waiting;
    egui::Modal::new(egui::Id::new("choose_subnet_for_placement")).show(ctx, |ui| {
        ui.set_min_width(380.0);
        ui.heading(message(p.vpc));
        ui.separator();
        if p.subnets.is_empty() {
            ui.weak(no_subnets_note());
        } else if let Some(iac_core::subnet_move::ManySubnets::ViaGroup { .. }) = p.shape {
            // 複数選ぶ種類（RDS・docs/52 §3.2）——Group を作るか、既存を選ぶ
            if !p.groups.is_empty() {
                ui.label("既存の DB サブネットグループを使う");
                for g in p.groups {
                    if ui.button(g.as_str()).clicked() {
                        answer = Answer::ExistingGroup(g.clone());
                    }
                }
                ui.separator();
            }
            ui.label("Subnet を選んで DB サブネットグループを作る");
            // `ViaGroup` に固定上限は無い（`max_subnets()` が `None`）
            if let PickState::Full { max } = pick_list(
                ui,
                "subnet",
                p.subnets,
                &mut picked.subnets,
                p.shape.and_then(|s| s.max_subnets()),
            ) {
                ui.weak(full_note("Subnet", max));
            }
            // AZ は見ていない（docs/52 §3.3）
            ui.weak(AZ_NOT_CHECKED);
            let ready = !picked.subnets.is_empty();
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new("選んだ Subnet でグループを作って配置"),
                )
                .clicked()
            {
                answer = Answer::NewGroup(picked.subnets.iter().cloned().collect());
            }
            if !ready {
                ui.weak("※ Subnet を1つ以上選んでください");
            }
        } else if let Some(iac_core::subnet_move::ManySubnets::Nested { .. }) = p.shape {
            // 入れ子へ直接書く種類（Lambda・docs/53）。Group は作らないので、「Group を作る」と言わない
            // ——作らないものの名前を出すと、撤去したときに何が残るのかが読めなくなる
            ui.label("Subnet を選ぶ");
            // 上限に達したら数を出す（docs/53 §3.4）
            if let PickState::Full { max } = pick_list(
                ui,
                "subnet",
                p.subnets,
                &mut picked.subnets,
                p.shape.and_then(|s| s.max_subnets()),
            ) {
                ui.weak(full_note("Subnet", max));
            }
            ui.separator();
            // Security Group も選ばせる（docs/53 §3.1）。これはアプリの方針で AWS の制約ではない
            // （API 定義では `SecurityGroupIds` は必須でなく最小0件）。暗黙の default security group に
            // 頼らず、書き出しを自己完結させるため
            ui.label("Security Group を選ぶ");
            if p.security_groups.is_empty() {
                ui.weak(no_security_groups_note());
            } else if let PickState::Full { max } = pick_list(
                ui,
                "sg",
                p.security_groups,
                &mut picked.security_groups,
                p.shape.and_then(|s| s.max_security_groups()),
            ) {
                ui.weak(full_note("Security Group", max));
            }
            // AZ の但し書きは出さない——Lambda は Group を作らないので「異なる AZ の2つ以上」が掛からない
            // （同じ字を機械的に増やすと読まれなくなる）
            let ready = !picked.subnets.is_empty() && !picked.security_groups.is_empty();
            if ui
                .add_enabled(ready, egui::Button::new("この VPC に入れる"))
                .clicked()
            {
                answer = Answer::Nested {
                    subnets: picked.subnets.iter().cloned().collect(),
                    security_groups: picked.security_groups.iter().cloned().collect(),
                };
            }
            // 足りないほうを名指しする
            if let Some(why) = missing_note(
                picked.subnets.is_empty(),
                picked.security_groups.is_empty(),
                p.security_groups.is_empty(),
            ) {
                ui.weak(why);
            }
        } else {
            for s in p.subnets {
                if ui.button(s.as_str()).clicked() {
                    answer = Answer::Into(s.clone());
                }
            }
        }
        ui.add_space(8.0);
        ui.separator();
        ui.horizontal(|ui| {
            // 選んだのだから契約に反しない（docs/33 §2.4）。ただし既定にはしない。
            // 移すときは出さない——押しても何も変わらない（`apply_move_answer`）
            if !p.moving && ui.button("Subnet を指定せず配置").clicked() {
                answer = Answer::Nowhere;
            }
            // `取消` だけでは、置いたものを消すのか、置くのをやめるのかが読めない
            let give_up = if p.moving {
                "移動をやめる"
            } else {
                "配置をやめる"
            };
            if ui.button(give_up).clicked() {
                answer = Answer::Cancel;
            }
        });
    });
    answer
}

/// 確認が失効していないか毎フレーム確かめる（`placement::subnet_move_window::expire` と同じ規律）。
///
/// 「取消」だけを見ない。訊いている間に前提が崩れる道がある:
///
/// | きっかけ | なぜ失効か |
/// |---|---|
/// | VPC が正本から消えた | 取り込み・LOAD。無い VPC の中を訊いている |
/// | 置く先のマスが埋まった | 他の操作で建物が来た。置けば重なる |
/// | 概要へ出た | 盤面を触れない（docs/28 §1.2） |
pub(crate) fn expire(
    mut dialog: ResMut<FrontDialog>,
    // 持ち主がどちらでも同じように失効する
    mut pending: ResMut<PendingSubnetWindow>,
    city: Res<crate::play::design::city::CityGraph>,
    proj: Res<crate::play::rendering::board_view::BoardProjection>,
    iac: Res<crate::play::design::document::IaCState>,
    view: Res<crate::play::rendering::board_view::BoardView>,
) {
    let (Some(vpc), Some(cell)) = (pending.vpc(), pending.cell()) else {
        return;
    };
    let vpc_gone = iac.resources().get(vpc).is_none();
    let cell_taken = proj.node_at(&city, cell).is_some();
    let left_the_board = matches!(
        *view,
        crate::play::rendering::board_view::BoardView::Overview
    );
    if vpc_gone || cell_taken || left_the_board {
        cancel(&mut dialog, &mut pending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// どの VPC かが文言に出る——複数在ると選びようがない。
    #[test]
    fn the_message_names_the_vpc() {
        let m = message(&id("SandboxVpc"));
        assert!(m.contains("SandboxVpc"), "VPC の名前が出ていない: {m}");
        assert!(m.contains("Subnet"), "何を訊いているか読めない: {m}");
    }
}
