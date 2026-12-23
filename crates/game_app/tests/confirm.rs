//! 取り消せない操作は先に訊く（docs/50 §4.2 判断6・docs/71 R3-2 まとまり C）。
//!
//! 本番の `ui::windows::confirm::request_removal`・`settle_remove`・`request_leave`・`settle_leave` を
//! そのまま呼ぶ（`hud::ui` と盤面の右クリックが呼ぶのと同じ関数）。

use bevy::prelude::*;
use game_app::GameState;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::notice::{NoticeStyle, Notices, Topic};
use game_app::play::placement::SelectedNode;
use game_app::play::ui::windows::confirm::{
    Answer, PendingLeave, PendingRemove, request_leave, request_removal, settle_leave,
    settle_remove,
};
use game_app::sim_overrides::SimOverrides;
use iac_core::cfn::LogicalId;
use sim_core::NodeId;

struct Board {
    city: CityGraph,
    iac: IaCState,
    overrides: SimOverrides,
    dialog: FrontDialog,
    pending: PendingRemove,
    selected: SelectedNode,
    notices: Notices,
    /// 正本を持つ建物（EC2 `Web1`）
    owned: NodeId,
    /// 正本を持たない建物
    bare: NodeId,
}

fn board() -> Board {
    let out = game_app::iac::import_pipeline::import_template(
        r#"{"Resources":{"Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}}}"#,
        &sim_core::Catalog::slice_default(),
        game_app::iac::build::Layout {
            width: 16,
            height: 9,
        },
        None,
        game_app::iac::import_pipeline::Existing::Replace,
        &SimOverrides::default(),
    )
    .expect("取り込める");
    let mut city = CityGraph::default();
    let bindings = city.apply_board(out.board);
    let owned = bindings
        .owner_of(&LogicalId::parse("Web1").unwrap())
        .expect("盤面に在る");
    let bare = city
        .graph
        .add_node(sim_core::ServiceRef::new("sqs", "standard"));
    city.pos.insert(bare, (10, 5));
    Board {
        city,
        iac: IaCState {
            document: Some(out.document),
            bindings,
            ..Default::default()
        },
        overrides: SimOverrides::default(),
        dialog: FrontDialog::default(),
        pending: PendingRemove::default(),
        selected: SelectedNode(Some(owned)),
        notices: Notices::default(),
        owned,
        bare,
    }
}

#[derive(Clone, Copy)]
enum Which {
    Owned,
    Bare,
}

fn request(b: &mut Board, which: Which) -> Option<String> {
    let node = match which {
        Which::Owned => b.owned,
        Which::Bare => b.bare,
    };
    request_removal(
        node,
        &mut b.city,
        &mut b.iac,
        &mut b.overrides,
        &mut b.pending,
        &mut b.dialog,
    )
}

fn answer(b: &mut Board, a: Answer) {
    settle_remove(
        a,
        &mut b.dialog,
        &mut b.pending,
        &mut b.city,
        &mut b.iac,
        &mut b.overrides,
        &mut b.selected,
        &mut b.notices,
    );
}

fn web1_in_template(b: &Board) -> bool {
    b.iac
        .document
        .as_ref()
        .unwrap()
        .resources
        .get(&LogicalId::parse("Web1").unwrap())
        .is_some()
}

/// 正本を持つ建物は、訊いてから消す——訊いている間・「いいえ」では何も消えない
#[test]
fn a_building_with_a_template_resource_is_asked_about_first() {
    let mut b = board();
    assert_eq!(request(&mut b, Which::Owned), None, "訊かずに消した");
    assert!(
        b.dialog.is_open(FrontWindow::ConfirmRemove),
        "確認の窓が開いていない"
    );
    assert!(
        b.city.graph.node(b.owned).is_some(),
        "訊いている間に建物が消えた"
    );
    assert!(web1_in_template(&b), "訊いている間に正本が消えた");

    answer(&mut b, Answer::Waiting);
    assert!(b.city.graph.node(b.owned).is_some());

    answer(&mut b, Answer::No);
    assert!(
        b.city.graph.node(b.owned).is_some(),
        "「いいえ」なのに消えた"
    );
    assert!(web1_in_template(&b));
    assert!(b.pending.0.is_none());
    assert!(!b.dialog.is_open(FrontWindow::ConfirmRemove));
}

/// 「はい」で建物と正本の両方が消え、選択も外れ、手応えが残る
#[test]
fn yes_removes_the_building_and_its_resource() {
    let mut b = board();
    request(&mut b, Which::Owned);
    answer(&mut b, Answer::Yes);
    assert!(
        b.city.graph.node(b.owned).is_none(),
        "「はい」で建物が消えていない"
    );
    assert!(!web1_in_template(&b), "「はい」で正本が消えていない");
    assert_eq!(b.selected.0, None, "消した建物を選んだまま");
    let notice = b.notices.get(Topic::Board).expect("手応えが無い");
    assert_eq!(notice.style, NoticeStyle::Success);
    assert!(!b.dialog.is_open(FrontWindow::ConfirmRemove));
}

/// 正本を持たない建物は、訊かずに外して名前を返す（報せは呼び手）
#[test]
fn a_building_without_a_resource_goes_at_once() {
    let mut b = board();
    let removed = request(&mut b, Which::Bare);
    assert_eq!(removed.as_deref(), Some("sqs standard"));
    assert!(b.city.graph.node(b.bare).is_none(), "外していない");
    assert!(
        !b.dialog.is_open(FrontWindow::ConfirmRemove),
        "訊かなくてよいのに訊いた"
    );
    assert!(web1_in_template(&b), "関係ない正本が消えた");
}

// --- 遊びを離れる ---

struct Leaving {
    dialog: FrontDialog,
    pending: PendingLeave,
    selected: SelectedNode,
    next: NextState<GameState>,
}

fn leaving() -> Leaving {
    Leaving {
        dialog: FrontDialog::default(),
        pending: PendingLeave::default(),
        selected: SelectedNode(Some(NodeId(3))),
        next: NextState::default(),
    }
}

fn leaves(l: &Leaving) -> bool {
    matches!(l.next, NextState::Pending(GameState::Title))
}

/// 未保存なら訊き、「いいえ」では離れず、「はい」で離れる
#[test]
fn leaving_with_unsaved_work_is_asked_about_first() {
    let mut l = leaving();
    request_leave(
        true,
        &mut l.dialog,
        &mut l.pending,
        &mut l.selected,
        &mut l.next,
        true,
    );
    assert!(!leaves(&l), "未保存なのに訊かずに離れた");
    assert!(l.dialog.is_open(FrontWindow::ConfirmLeave));

    for a in [Answer::Waiting, Answer::No] {
        settle_leave(
            a,
            &mut l.dialog,
            &mut l.pending,
            &mut l.selected,
            &mut l.next,
            true,
        );
        assert!(!leaves(&l), "{a:?} なのに離れた");
    }
    assert!(
        !l.dialog.is_open(FrontWindow::ConfirmLeave),
        "「いいえ」で窓が閉じない"
    );

    request_leave(
        true,
        &mut l.dialog,
        &mut l.pending,
        &mut l.selected,
        &mut l.next,
        true,
    );
    settle_leave(
        Answer::Yes,
        &mut l.dialog,
        &mut l.pending,
        &mut l.selected,
        &mut l.next,
        true,
    );
    assert!(leaves(&l), "「はい」なのに離れない");
    assert_eq!(l.selected.0, None);
}

/// 保存済みなら訊かずに離れる
#[test]
fn leaving_a_saved_board_goes_at_once() {
    let mut l = leaving();
    request_leave(
        false,
        &mut l.dialog,
        &mut l.pending,
        &mut l.selected,
        &mut l.next,
        true,
    );
    assert!(leaves(&l), "保存済みなのに離れない");
    assert!(
        !l.dialog.is_open(FrontWindow::ConfirmLeave),
        "訊かなくてよいのに訊いた"
    );
}
