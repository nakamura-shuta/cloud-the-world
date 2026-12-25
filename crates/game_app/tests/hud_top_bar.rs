//! 上の帯・実行の操作・地域の切り替え・HUD が組み立てるパネル（docs/71 R3-2 まとまり F2）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、上の帯を押した結果
//! （フェーズ・シム・窓・見ている地域）と、場面ごとに各パネルが描かれることを見る。

use super::hud_frame::{Drawn, Hud};
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::Phase;
use game_app::play::rendering::board_view::BoardView;
use game_app::play::simulation::run::{SimRes, speed_multiplier};

fn phase(hud: &Hud) -> Phase {
    *hud.world().resource::<State<Phase>>().get()
}

fn sim(hud: &Hud) -> &SimRes {
    hud.world().get_resource::<SimRes>().expect("走っている")
}

/// 上の帯（画面の上端の帯）に描かれた字のうち、ちょうど `label` のもの
fn in_top_bar(hud: &Hud, label: &str) -> Drawn {
    hud.drawn()
        .into_iter()
        .find(|d| d.text == label && d.rect.max.y <= 43.0)
        .unwrap_or_else(|| panic!("上の帯に「{label}」が無い: {:?}", hud.texts()))
}

/// 走らせて、警報で止まるまで先へ送る（サンドボックスの初期構成は 21 時台に容量を超える）
fn run_until_the_alarm(hud: &mut Hud) {
    hud.click("▶ 実行");
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(100_000);
    hud.run(game_app::play::simulation::run::tick_sim);
    assert!(
        sim(hud).paused && sim(hud).alarm_kind.is_some(),
        "前提: 警報で止まった"
    );
}

// =============================================================================
// 実行の操作（`the_run_controls_share_one_path` の HUD 側の条項の置き換え）
// =============================================================================

/// 上の帯のボタンは、キーと同じ命令を同じ入口で当てる（docs/71 R3-2 まとまり G の試験と対）。
///
/// 実行 → 一時停止 → 再開 → 速送り → 等速 → 中断を押し、フェーズとシムの状態を見る
#[test]
fn the_top_bar_buttons_drive_the_run() {
    let mut hud = Hud::sandbox();
    assert_eq!(phase(&hud), Phase::Design);
    hud.click_at(in_top_bar(&hud, "▶ 実行").rect.center());
    assert_eq!(phase(&hud), Phase::Run, "「▶ 実行」で走らない");
    assert!(!sim(&hud).paused && !sim(&hud).fast);

    hud.click_at(in_top_bar(&hud, "∥ 一時停止").rect.center());
    assert!(sim(&hud).paused, "「∥ 一時停止」で止まらない");
    hud.click_at(in_top_bar(&hud, "▶ 再開").rect.center());
    assert!(!sim(&hud).paused, "「▶ 再開」で動かない");

    // 速さのボタンの字は、本物の tick の速さ（`speed_multiplier`）から出す。
    // 書き写すと、速さを変えたときに表示だけ古くなる
    let fast_label = format!("x{}", speed_multiplier(true));
    let normal_label = format!("x{}", speed_multiplier(false));
    assert!(speed_multiplier(true) > 1, "速送りなのに倍率が1");
    hud.click_at(in_top_bar(&hud, &fast_label).rect.center());
    assert!(sim(&hud).fast, "「{fast_label}」で速送りにならない");
    hud.click_at(in_top_bar(&hud, &normal_label).rect.center());
    assert!(!sim(&hud).fast, "「{normal_label}」で等速に戻らない");

    hud.click_at(in_top_bar(&hud, "実行を終えて設計へ").rect.center());
    assert_eq!(
        phase(&hud),
        Phase::Design,
        "「実行を終えて設計へ」で設計へ戻らない"
    );
}

// =============================================================================
// 上の帯は頼むだけ・`apply_hud_requests` が当てる（`a_panel_never_switches_the_screen_by_itself` の置き換え。
// 上の帯が自分で当てないことは `top_bar::tests` が見る）
// =============================================================================

/// 上の帯で頼んだことを、同じフレームで当てる——設定の窓・戻る・概要
#[test]
fn the_hud_applies_what_the_top_bar_asks_for() {
    let mut hud = Hud::sandbox();
    hud.click_at(in_top_bar(&hud, "⚙").rect.center());
    assert!(
        hud.world()
            .resource::<FrontDialog>()
            .is_open(FrontWindow::Settings),
        "⚙ を押しても設定の窓が開かない"
    );
    hud.world_mut().resource_mut::<FrontDialog>().close();

    // 未保存のまま戻ろうとすると、先に訊く
    hud.world_mut()
        .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>()
        .unsaved = true;
    hud.settle();
    hud.click_at(in_top_bar(&hud, "◀ タイトル").rect.center());
    assert!(
        hud.world()
            .resource::<FrontDialog>()
            .is_open(FrontWindow::ConfirmLeave),
        "未保存のまま「◀ タイトル」を押しても確認が出ない"
    );
    hud.world_mut().resource_mut::<FrontDialog>().close();

    // 地域が2つになると「◀ 全体」が出て、押すと概要を映す
    put_one_building_in(&mut hud, "us-east-1");
    hud.click_at(in_top_bar(&hud, "◀ 全体").rect.center());
    assert_eq!(
        *hud.world().resource::<BoardView>(),
        BoardView::Overview,
        "「◀ 全体」を押しても概要を映さない"
    );
}

// =============================================================================
// 地域（`the_current_region_is_visible_and_switchable` の置き換え）
// =============================================================================

/// 盤面の最初の建物を `region` へ移す
fn put_one_building_in(hud: &mut Hud, region: &str) {
    let id = hud
        .world()
        .resource::<game_app::play::design::city::CityGraph>()
        .graph
        .nodes()[0]
        .id;
    hud.world_mut()
        .resource_mut::<game_app::play::design::city::CityGraph>()
        .graph
        .set_region(id, Some(region.into()));
    hud.settle();
}

/// いまの地域を上の帯に出し、建物の数を添えて切り替えられる（docs/28 §1.2a）。
///
/// 選ぶと見ている地域と置く地域が揃って移る（`synced`）。次に置く地面を選ぶ欄は左パネルに戻さない
#[test]
fn the_current_region_is_shown_and_can_be_switched() {
    let mut hud = Hud::sandbox();
    put_one_building_in(&mut hud, "us-east-1");
    hud.must_show("表示・配置先");
    hud.click_at(in_top_bar(&hud, "JP 東京 (ap-northeast-1)").rect.center());
    let option = hud
        .drawn()
        .into_iter()
        .find(|d| d.text.contains("(us-east-1)") && d.text.contains("・建物 1"))
        .unwrap_or_else(|| panic!("地域の一覧に建物の数が出ていない: {:?}", hud.texts()));
    // 選んだフレームのうちに置く地域も揃う——後段の左パネルは同じフレームで
    // 「配置先」を描くので、次のフレームの補正を待つと1フレーム食い違って見える
    let press = |pressed| egui::Event::PointerButton {
        pos: option.rect.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    hud.frame(vec![
        egui::Event::PointerMoved(option.rect.center()),
        press(true),
    ]);
    hud.frame(vec![press(false)]);
    let place_line = hud
        .find("→ 配置先：")
        .unwrap_or_else(|| panic!("配置先の行が無い: {:?}", hud.texts()));
    assert!(
        !place_line.text.contains("東京"),
        "選んだフレームの配置先が古い地域のまま（`synced` を通っていない）: {}",
        place_line.text
    );
    hud.settle();
    assert_eq!(
        *hud.world().resource::<BoardView>(),
        BoardView::Region("us-east-1".into()),
        "選んだ地域を映していない"
    );
    assert_eq!(
        hud.world()
            .resource::<game_app::play::SandboxSetup>()
            .place_region,
        "us-east-1",
        "見ている地域と置く地域がずれた（`synced` を通っていない）"
    );
    let left_servers: Vec<String> = hud
        .drawn()
        .into_iter()
        .filter(|d| d.text.starts_with("配置先  ") && d.rect.max.x <= 320.0 && d.rect.min.y > 43.0)
        .map(|d| d.text)
        .collect();
    assert!(
        left_servers.is_empty(),
        "左パネルに次に置く地面の欄が戻っている: {left_servers:?}"
    );
}

// =============================================================================
// HUD が組み立てるパネル（`the_hud_calls_every_panel_it_delegated` の置き換え）
// =============================================================================

/// 字がすべて収まる背の高い画面（左パネルを送らずに全部見る）
fn tall_sandbox() -> Hud {
    Hud::sandbox_sized(1600.0, 2400.0)
}

/// 切り出したパネルは、それぞれの場面で画面に出る——呼び忘れると、在っても出ない
#[test]
fn every_panel_shows_up_in_the_design_screen() {
    let mut hud = tall_sandbox();
    for (panel, label) in [
        ("上の帯", "▶ 実行"),
        ("盤面のバッジ", "リクエスト元  "),
        ("依頼の見出し", "需要"),
        ("サンドボックスの地域", "リクエスト元"),
        ("サービスの一覧", "サービス"),
        ("配線の要約", "線を消す: 線を選んで Delete"),
    ] {
        assert!(
            hud.is_visible(label),
            "{panel}が出ていない（「{label}」）: {:?}",
            hud.texts()
        );
    }
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    assert!(
        hud.is_visible("(DBInstance4)"),
        "建物のインスペクタが出ていない"
    );
    hud.select(None);
    let edge = *hud
        .world()
        .resource::<game_app::play::design::city::CityGraph>()
        .graph
        .edges()
        .first()
        .expect("線がある");
    hud.world_mut()
        .resource_mut::<game_app::play::input::wiring::SelectedEdge>()
        .0 = Some(edge);
    hud.settle();
    assert!(
        hud.is_visible("線を消す（Delete）"),
        "線のインスペクタが出ていない"
    );

    let mission = Hud::mission();
    assert!(
        mission.is_visible("JP 需要元 東京"),
        "ミッションの地域の要約が出ていない: {:?}",
        mission.texts()
    );
}

/// 配線の判定は、線と同じ色の字と次の一手でカーソルの横に出て、出したら消える（docs/50）
#[test]
fn the_link_verdict_is_shown_in_words_once() {
    use game_app::play::input::wiring::{LinkAction, LinkHint};
    let mut hud = Hud::sandbox();
    let at = egui::pos2(900.0, 500.0);
    // 判定は毎フレーム配線の系統が置く。窓は初めのフレームを測るだけに使うので、2回置く
    for _ in 0..2 {
        hud.world_mut().resource_mut::<LinkHint>().0 = Some(LinkAction::Invalid);
        hud.frame(vec![egui::Event::PointerMoved(at)]);
    }
    assert!(
        hud.world().resource::<LinkHint>().0.is_none(),
        "判定を出した後も残している（離した後に古い判定が出る）"
    );
    let label = hud
        .find(LinkAction::Invalid.label())
        .unwrap_or_else(|| panic!("配線の判定が字で出ていない: {:?}", hud.texts()));
    let [r, g, b] = LinkAction::Invalid.rgb();
    let want = egui::Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8);
    assert_eq!(label.color, want, "判定の字が線と違う色で出ている");
    assert!(
        hud.is_visible(LinkAction::Invalid.hint()),
        "次の一手が出ていない"
    );
    hud.settle();
    assert!(
        hud.find(LinkAction::Invalid.label()).is_none(),
        "判定が置かれていないフレームにも出ている"
    );
}

/// 走っている間のパネル——左パネルの料金の内訳・警報の窓（原因つき）・結果の窓（料金つき）
#[test]
fn every_panel_shows_up_while_running() {
    let mut hud = tall_sandbox();
    run_until_the_alarm(&mut hud);
    assert!(
        hud.is_visible("料金の内訳"),
        "左パネルに料金の内訳が出ていない"
    );
    assert!(hud.is_visible("警報"), "警報の窓が出ていない");
    assert!(
        hud.is_visible("原因（押すとその建物を選びます）"),
        "警報の原因が出ていない"
    );

    hud.world_mut().resource_mut::<SimRes>().paused = false;
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(100_000);
    hud.run(game_app::play::simulation::run::tick_sim);
    assert!(sim(&hud).outcome.is_some(), "前提: 走り終えた");
    assert!(hud.is_visible("実行結果"), "結果の窓が出ていない");
    assert!(
        hud.is_visible("料金（メーター別）"),
        "結果の窓に料金の内訳が出ていない"
    );

    // 同じ請求は、左パネルと結果の窓で同じ形の行になる（内訳の描き方は1つ）
    let bill_lines = |left: bool| -> Vec<String> {
        hud.drawn()
            .into_iter()
            .filter(|d| d.text.contains("  $") && d.text.ends_with("%)"))
            .filter(|d| (d.rect.max.x <= 320.0) == left)
            .map(|d| d.text)
            .collect()
    };
    let (in_left, in_result) = (bill_lines(true), bill_lines(false));
    assert!(
        in_left.iter().any(|l| in_result.contains(l)),
        "左パネルと結果の窓で、同じ請求の行が出ていない（内訳が2通りに見える）\n左: {in_left:?}\n結果: {in_result:?}"
    );
}

// =============================================================================
// 入り直すと前の実行が残らない（`play_state_reset` から移した・docs/71 R8-1c）
// =============================================================================

/// 走らせたままタイトルへ戻って入り直しても、前の実行が残らない（docs/59 §8.1）。
///
/// 時刻・滞留・累計・RNG を持ち越すと、入った瞬間に前の続きから走る。
/// `Phase` の遷移（`simulation::run::stop_sim`）だけに任せない——タイトル経由は `GameState` 側の遷移で来る。
/// 走らせるのは本物の「▶ 実行」（試験だけの作り方を持たない）
#[test]
fn re_entering_drops_the_running_simulation() {
    let mut hud = Hud::sandbox();
    hud.click_at(in_top_bar(&hud, "▶ 実行").rect.center());
    assert!(
        hud.world().get_resource::<SimRes>().is_some(),
        "前提: 走っている"
    );
    for state in [game_app::GameState::Title, game_app::GameState::InGame] {
        hud.world_mut()
            .resource_mut::<NextState<game_app::GameState>>()
            .set(state);
        hud.world_mut().run_schedule(StateTransition);
    }
    assert!(
        hud.world().get_resource::<SimRes>().is_none(),
        "前の実行が残っている（時刻・滞留・累計・RNG を持ち越す）"
    );
}
