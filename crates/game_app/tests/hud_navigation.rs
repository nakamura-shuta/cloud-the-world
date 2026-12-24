//! 診断・処理能力の総覧・警報から建物へ行く道と、HUD が盤面の事実を診断へ渡すこと
//! （docs/71 R3-2 まとまり F4）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、行を押した結果
//! （選択・カメラの寄せ先・見ている地域）を見る。行から建物へ行く道は検索（項目14）と同じ
//! 「切替 → 選択 → カメラ」の1本で、押したフレームのうちに当たること。

use super::hud_frame::Hud;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::play::design::city::CityGraph;
use game_app::play::input::camera_pan::FocusRequest;
use game_app::play::placement::SelectedNode;
use game_app::play::rendering::board_view::{BoardProjection, BoardView};
use game_app::play::simulation::run::SimRes;
use game_app::play::ui::windows::capacity::CapacityWindow;
use sim_core::NodeId;

/// 左パネルの右端（`hud_layout` の試験と同じ幅）
const LEFT_EDGE: f32 = 320.0;
/// 右のインスペクタの左端より右（1600 幅の画面）
const RIGHT_SIDE: f32 = 1150.0;
/// 盤面の事実から出る「DB へ届かない」診断の文言の一部
const DB_PATH_MISSING: &str = "この建物から DB まで線がつながっていません";
const GO: &str = "この建物へ行く";

fn selected(hud: &Hud) -> Option<NodeId> {
    hud.world().resource::<SelectedNode>().0
}

fn focus(hud: &Hud) -> Option<NodeId> {
    hud.world().resource::<FocusRequest>().0
}

/// 選択とカメラの寄せ先を空にする（押した結果だけを見るため）
fn clear_selection_and_focus(hud: &mut Hud) {
    hud.world_mut().resource_mut::<FocusRequest>().0 = None;
    hud.select(None);
    assert_eq!(focus(hud), None, "前提: 寄せ先が空");
}

/// 押して離す2フレームだけ回す。`click_at` と違い、後で描き直さない——
/// 押したフレームのうちに当たるかを見る（当てる前に窓を描かないと、1フレーム遅れる）
fn press_and_release(hud: &mut Hud, at: egui::Pos2) {
    let press = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    hud.frame(vec![egui::Event::PointerMoved(at), press(true)]);
    hud.frame(vec![press(false)]);
}

// =============================================================================
// 盤面の事実を診断へ渡す（`the_hud_hands_the_board_to_the_diagnostics` の置き換え）
// =============================================================================

/// `service` の建物から DB への線を1本切り、切った側の建物を返す
fn cut_one_worker_from_the_db(hud: &mut Hud) -> NodeId {
    let (worker, db) = {
        let g = &hud.world().resource::<CityGraph>().graph;
        let db = g
            .nodes()
            .iter()
            .find(|n| n.service.service == "rds")
            .expect("前提: 盤面に RDS がある")
            .id;
        let worker = g
            .edges()
            .iter()
            .find(|(_, to)| *to == db)
            .expect("前提: RDS へ線が来ている")
            .0;
        (worker, db)
    };
    hud.world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .disconnect(worker, db);
    hud.settle();
    worker
}

/// DB を経由することを求める依頼では、DB へ届かない建物を走らせる前から左パネルで言う
/// （docs/49 §4）。`DbPathMissing` は正本からは出ない——盤面の事実を HUD が渡したときだけ出る
#[test]
fn the_board_facts_reach_the_diagnostics_in_a_mission_that_asks_for_the_db() {
    let mut hud = Hud::mission();
    assert!(
        !hud.is_visible(DB_PATH_MISSING),
        "前提: 初期構成は DB へ繋がっている"
    );
    cut_one_worker_from_the_db(&mut hud);
    let line = hud.find(DB_PATH_MISSING).unwrap_or_else(|| {
        panic!(
            "DB へ届かない建物が診断に出ていない（盤面を診断へ渡していない）: {:?}",
            hud.texts()
        )
    });
    assert!(
        line.rect.max.x <= LEFT_EDGE + 1.0,
        "左パネルの診断に出ていない: {line:?}"
    );
}

/// DB を求めない依頼では、DB へ届かなくても言わない——依頼の達成条件を渡していないと、
/// DB を使わない構成が正常な場（サンドボックス・M3・M4）に警告が出て本物の欠落が埋もれる。
///
/// 試験の土台はサンドボックスの資産を読めず、埋め込みの M1（DB を求める）で入るので、
/// 同じ盤面のまま達成条件だけを落として比べる
#[test]
fn a_mission_that_does_not_ask_for_the_db_says_nothing() {
    let mut hud = Hud::sandbox();
    hud.world_mut()
        .resource_mut::<game_app::content::MissionRes>()
        .0
        .clear
        .require_db_path = false;
    cut_one_worker_from_the_db(&mut hud);
    assert!(
        !hud.is_visible(DB_PATH_MISSING),
        "DB を求めない場で DB への経路を求めている: {:?}",
        hud.texts()
    );
}

// =============================================================================
// 診断の行から建物へ行く（`the_diagnostics_go_through_the_same_path_as_the_search` の置き換え）
// =============================================================================

/// 左パネルの診断の行から、その建物へ行ける——押したフレームのうちに、選び、カメラを寄せる。
/// インスペクタの診断には「行く」を出さない（既にその建物を選んでいて、押しても何も起きない）
#[test]
fn the_diagnostic_row_goes_to_the_building_but_not_from_the_inspector() {
    let mut hud = Hud::mission();
    let worker = cut_one_worker_from_the_db(&mut hud);
    clear_selection_and_focus(&mut hud);

    let line = hud.must_show(DB_PATH_MISSING);
    // 行の下に置いたボタン（行と同じ枠の、すぐ下）
    let go = hud
        .drawn()
        .into_iter()
        .filter(|d| d.text == GO && d.rect.min.y >= line.rect.max.y - 1.0)
        .min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y))
        .unwrap_or_else(|| panic!("診断の行に「{GO}」が無い: {:?}", hud.texts()));
    press_and_release(&mut hud, go.rect.center());
    assert_eq!(selected(&hud), Some(worker), "押しても建物を選ばない");
    assert_eq!(
        focus(&hud),
        Some(worker),
        "押したフレームのうちにカメラを寄せていない"
    );

    hud.settle();
    let in_inspector = |hud: &Hud, label: &str| {
        hud.drawn()
            .into_iter()
            .filter(|d| d.text.contains(label) && d.rect.min.x > RIGHT_SIDE)
            .count()
    };
    assert!(
        in_inspector(&hud, DB_PATH_MISSING) > 0,
        "前提: インスペクタにも同じ診断が出ている: {:?}",
        hud.texts()
    );
    assert_eq!(
        in_inspector(&hud, GO),
        0,
        "インスペクタの診断に「{GO}」を出している（既に選んでいる建物へは行けない）"
    );
}

// =============================================================================
// 処理能力の総覧から建物へ行く・行は毎フレーム組み直す
// （`the_capacity_window_goes_through_the_same_path_as_the_search`・
//  `the_capacity_overview_is_not_an_index` の置き換え）
// =============================================================================

/// サンドボックスの最初の EC2 を別の地域へ移し、総覧を開く
fn overview_with_one_ec2_in(region: &str) -> (Hud, NodeId) {
    let mut hud = Hud::sandbox();
    let id = hud
        .world()
        .resource::<CityGraph>()
        .graph
        .nodes()
        .iter()
        .find(|n| n.service.service == "ec2")
        .expect("前提: サンドボックスに EC2 がある")
        .id;
    hud.world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .set_region(id, Some(region.into()));
    hud.world_mut().resource_mut::<CapacityWindow>().open = true;
    hud.settle();
    hud.must_show("建物ごとの処理上限");
    (hud, id)
}

/// 総覧で、ほかの地域にあると添えた行（`／ region`）の「行く」ボタン
fn go_button_on_the_row_in(hud: &Hud, region: &str) -> Option<egui::Rect> {
    let mark = format!("／ {region}");
    let drawn = hud.drawn();
    let row = drawn.iter().find(|d| d.text == mark)?;
    drawn
        .iter()
        .filter(|d| d.text == GO && (d.rect.center().y - row.rect.center().y).abs() < 8.0)
        .map(|d| d.rect)
        .next()
}

/// 総覧の行から、その建物へ行ける——ほかの地域なら見ている地域を切り替え、選び、
/// カメラを寄せる。押したフレームのうちに当たる
#[test]
fn the_capacity_row_goes_to_the_building_in_the_same_frame() {
    let (mut hud, ec2) = overview_with_one_ec2_in("us-east-1");
    clear_selection_and_focus(&mut hud);
    assert_ne!(
        *hud.world().resource::<BoardView>(),
        BoardView::Region("us-east-1".into()),
        "前提: 別の地域を見ている"
    );
    let go = go_button_on_the_row_in(&hud, "us-east-1")
        .unwrap_or_else(|| panic!("ほかの地域の行に「{GO}」が無い: {:?}", hud.texts()));
    press_and_release(&mut hud, go.center());
    assert_eq!(selected(&hud), Some(ec2), "押しても建物を選ばない");
    assert_eq!(
        *hud.world().resource::<BoardView>(),
        BoardView::Region("us-east-1".into()),
        "建物のある地域へ切り替えていない"
    );
    assert_eq!(
        focus(&hud),
        Some(ec2),
        "押したフレームのうちにカメラを寄せていない"
    );
}

/// 総覧の行は毎フレーム組み直す——盤面から建物が消えたら、開いたままの窓からも行が消える
#[test]
fn the_capacity_overview_follows_the_board_while_open() {
    let (mut hud, ec2) = overview_with_one_ec2_in("us-east-1");
    assert!(
        go_button_on_the_row_in(&hud, "us-east-1").is_some(),
        "前提: 移した建物の行が出ている: {:?}",
        hud.texts()
    );
    {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        city.graph.remove_node(ec2);
        city.pos.remove(&ec2);
    }
    hud.settle();
    assert!(hud.is_visible("建物ごとの処理上限"), "前提: 窓は開いたまま");
    assert!(
        go_button_on_the_row_in(&hud, "us-east-1").is_none(),
        "盤面から消えた建物の行が、開いたままの窓に残っている（行を溜めている）"
    );
}

// =============================================================================
// 警報の原因から建物へ行く（`the_hud_lists_the_alarm_causes` の置き換え）
// =============================================================================

fn tall_sandbox() -> Hud {
    Hud::sandbox_sized(1600.0, 2400.0)
}

/// 走らせて、警報で止まるまで先へ送る（サンドボックスの初期構成は 21 時台に容量を超える）
fn run_until_the_alarm(hud: &mut Hud) {
    hud.click("▶ 実行");
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(100_000);
    hud.run(game_app::play::simulation::run::tick_sim);
    let s = hud.world().resource::<SimRes>();
    assert!(s.paused && s.alarm_kind.is_some(), "前提: 警報で止まった");
}

/// いまの盤面で警報の窓に並ぶ原因（本番と同じ純関数で数える）
fn causes(hud: &Hud) -> Vec<game_app::play::simulation::alarm::Cause> {
    let s = hud.world().resource::<SimRes>();
    let r = s.last.as_ref().expect("走った結果がある");
    let city = hud.world().resource::<CityGraph>();
    let bindings = &hud
        .world()
        .resource::<game_app::play::design::document::IaCState>()
        .bindings;
    game_app::play::simulation::alarm::causes(&r.node_stats, &city.graph, bindings, &r.regions)
}

/// 警報の窓は原因を並べ、押すとその建物を選んでカメラを寄せる。盤面から消えた原因は押させない
#[test]
fn the_alarm_causes_select_the_building_and_skip_the_removed_ones() {
    let mut hud = tall_sandbox();
    run_until_the_alarm(&mut hud);
    let cause = causes(&hud)
        .into_iter()
        .find(|c| c.on_board)
        .expect("前提: 盤面にある原因がある");
    let text = format!("{}  {}", cause.name, cause.detail);
    clear_selection_and_focus(&mut hud);
    hud.click_exact(&text);
    assert_eq!(selected(&hud), Some(cause.node), "原因を押しても選ばない");
    assert_eq!(
        focus(&hud),
        Some(cause.node),
        "原因を押してもカメラが寄らない"
    );

    // 盤面から消す（結果は走らせたときのまま残る）
    {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        city.graph.remove_node(cause.node);
        city.pos.remove(&cause.node);
    }
    clear_selection_and_focus(&mut hud);
    let gone = causes(&hud)
        .into_iter()
        .find(|c| c.node == cause.node)
        .expect("消した建物も結果には残っている");
    assert!(!gone.on_board, "前提: 盤面に無い");
    let gone_text = format!("{}  {}  — 撤去済み", gone.name, gone.detail);
    let at = hud
        .drawn()
        .into_iter()
        .find(|d| d.text == gone_text)
        .unwrap_or_else(|| panic!("消した原因に「撤去済み」と添えていない: {:?}", hud.texts()))
        .rect
        .center();
    // 押したフレームの直後に見る——HUD は次のフレームで盤面に無い選択を掃除するので、
    // 描き直してから見ると「押せる行」でも選択は空に戻っている
    press_and_release(&mut hud, at);
    assert_eq!(selected(&hud), None, "盤面に無い原因を押せる");
    assert_eq!(focus(&hud), None, "盤面に無い原因へカメラを寄せようとした");
}

/// 見ている地域に無い原因は押させない——押しても、その建物はいまの画面に描かれていない
#[test]
fn an_alarm_cause_in_another_region_cannot_be_pressed() {
    let mut hud = tall_sandbox();
    run_until_the_alarm(&mut hud);
    let cause = causes(&hud)
        .into_iter()
        .find(|c| c.on_board)
        .expect("前提: 盤面にある原因がある");
    hud.world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .set_region(cause.node, Some("us-east-1".into()));
    hud.run(game_app::play::rendering::board_view::project);
    clear_selection_and_focus(&mut hud);
    hud.settle();
    let at = hud
        .must_show(&format!(
            "{}  {}  — ほかの地域にあります",
            cause.name, cause.detail
        ))
        .rect
        .center();
    press_and_release(&mut hud, at);
    assert_eq!((selected(&hud), focus(&hud)), (None, None));
}

// =============================================================================
// 検索（2026-12-24 UI チェック 27・31）
// =============================================================================

/// `GLOBAL` 帯に出る CloudFront、地面に出る S3、建物にならない VPC と Subnet
const SHOP: &str = r#"{"Resources":{
    "Cdn":{"Type":"AWS::CloudFront::Distribution"},
    "Files":{"Type":"AWS::S3::Bucket"},
    "Net":{"Type":"AWS::EC2::VPC","Properties":{"CidrBlock":"10.0.0.0/16"}},
    "PrivateA":{"Type":"AWS::EC2::Subnet","Properties":{"VpcId":{"Ref":"Net"},"CidrBlock":"10.0.1.0/24"}}
}}"#;

/// 表示の倍率 1.4 倍の窓（1280×720）に映る広さの半分
const HALF_VIEW: Vec2 = Vec2::new(457.0, 257.0);

fn shop() -> super::frame_census::Census1 {
    let mut hud = Hud::sandbox();
    hud.import("shop", SHOP);
    super::frame_census::spawn_window(hud.world_mut());
    let world = hud.world_mut();
    for mut p in world.query::<&mut Projection>().iter_mut(world) {
        if let Projection::Orthographic(o) = &mut *p {
            o.area = Rect::from_center_half_size(Vec2::ZERO, HALF_VIEW);
        }
    }
    super::frame_census::Census1::new(hud)
}

fn search_for(hud: &mut Hud, query: &str) {
    hud.open(game_app::dialogs::FrontWindow::Search);
    hud.world_mut()
        .resource_mut::<game_app::play::ui::windows::search::SearchInput>()
        .query = query.into();
    hud.settle();
}

/// カメラの真ん中から見た、建物の絵の位置
fn from_the_middle(s: &mut super::frame_census::Census1, node: NodeId) -> Vec2 {
    let world = s.hud.world_mut();
    let eye = world
        .query_filtered::<&Transform, With<Camera2d>>()
        .single(world)
        .expect("カメラが1つ")
        .translation
        .truncate();
    let drawn = world
        .resource::<BoardProjection>()
        .drawn_at(world.resource::<CityGraph>(), node)
        .expect("映っている");
    drawn.0 - eye
}

/// 押すと、その建物の絵が見える所までカメラが動く。`GLOBAL` 帯の建物は設計の座標と
/// 絵の座標が違うので、設計の座標へ寄せると帯が画面の外に残る
#[test]
fn a_search_brings_the_drawn_building_into_view() {
    let mut s = shop();
    for (name, row) in [
        ("Files", "Amazon S3"),
        ("Cdn", "Amazon CloudFront  〔GLOBAL 帯〕"),
    ] {
        let node = s.hud.node_of(name);
        search_for(&mut s.hud, name);
        s.hud.click_exact(row);
        s.idle();
        assert_eq!(selected(&s.hud), Some(node));
        let off = from_the_middle(&mut s, node);
        assert!(
            off.abs().cmple(HALF_VIEW * 0.8).all(),
            "{name} が画面に入っていない: 真ん中から {off:?}"
        );
    }
}

/// 概要には帯を描かない。帯の建物を探して押したら、直前に見ていた地域へ入ってから寄せる
#[test]
fn a_strip_building_found_from_the_overview_opens_a_region() {
    let mut s = shop();
    let (cdn, files) = (s.hud.node_of("Cdn"), s.hud.node_of("Files"));
    s.hud
        .world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .set_region(files, Some("us-east-1".into()));
    s.idle();
    let home = s.hud.world().resource::<BoardView>().clone();
    assert!(matches!(home, BoardView::Region(_)), "前提: {home:?}");
    *s.hud.world_mut().resource_mut::<BoardView>() = BoardView::Overview;
    s.idle();
    assert_eq!(
        *s.hud.world().resource::<BoardView>(),
        BoardView::Overview,
        "前提: 2地域あるので概要に居られる"
    );
    search_for(&mut s.hud, "Cdn");
    s.hud.click_exact("Amazon CloudFront  〔GLOBAL 帯〕");
    s.idle();
    assert_eq!(*s.hud.world().resource::<BoardView>(), home);
    let off = from_the_middle(&mut s, cdn);
    assert!(off.abs().cmple(HALF_VIEW * 0.8).all(), "{off:?}");
}

/// 建物にならないものは、何なのかと、なぜ押せないのかを言う。名前は1度だけ
#[test]
fn a_part_without_a_building_says_what_it_is() {
    let mut hud = Hud::sandbox();
    hud.import("shop", SHOP);
    let rows = |hud: &Hud| {
        hud.texts()
            .iter()
            .filter(|t| t.contains("PrivateA"))
            .count()
    };
    let before = rows(&hud);
    search_for(&mut hud, "private");
    hud.must_show("PrivateA（Subnet）");
    hud.must_show("設計図にあります。建物としては選べません");
    assert_eq!(
        rows(&hud) - before,
        1,
        "名前が2度出ている: {:?}",
        hud.texts()
    );
    assert!(hud.find("盤面には出ていません").is_none());
}
