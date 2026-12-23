//! カメラのパンと、配置との競合（docs/14「盤面カメラのパン」）。
//!
//! 本命は「ドラッグしたのに建物も置かれる」を起こさないこと。
//! ジェスチャの状態遷移そのものは `tests/gesture.rs` が見るので、
//! ここはカメラへの当て方と盤面の範囲を見る。

use bevy::math::{Rect, Vec2};
use bevy::prelude::*;
use game_app::play::design::city::{GRID_H, GRID_W, TILE_H, TILE_W, cell_to_world};
use game_app::play::input::camera_pan::{
    apply_pan_with_ui, board_rect, pan_margin, pan_margins, recenter,
};

/// 本番と同じ UI の重なり（[`pan_margins`]）でカメラを動かす
fn apply_pan(camera: &mut Transform, projection: &Projection, screen_delta: Vec2, window: Vec2) {
    apply_pan_with_ui(camera, projection, screen_delta, window, pan_margins());
}

/// 盤面より狭い視野（＝「画面が盤面から出ない」側の規則が効く）。
fn narrow_view() -> Projection {
    Projection::Orthographic(OrthographicProjection {
        area: Rect::from_center_size(Vec2::ZERO, Vec2::new(200.0, 120.0)),
        ..OrthographicProjection::default_2d()
    })
}

/// `narrow_view` を等倍で映す画面（表示範囲と同じ大きさ）
const NARROW: Vec2 = Vec2::new(200.0, 120.0);

/// 表示範囲と同じ大きさの画面（等倍）
fn viewport(view: &Projection) -> Vec2 {
    match view {
        Projection::Orthographic(o) => o.area.size(),
        _ => unreachable!("2D の試験"),
    }
}

fn camera_at(x: f32, y: f32) -> Transform {
    Transform::from_xyz(x, y, 100.0)
}

// =============================================================================
// 動かし方
// =============================================================================

#[test]
fn dragging_right_moves_the_view_left() {
    // 掴んだ場所が指に付いてくる——右へドラッグしたら中身は右へ流れる＝カメラは左へ動く
    let center = board_rect().center();
    let mut camera = camera_at(center.x, center.y);
    apply_pan(&mut camera, &narrow_view(), Vec2::new(30.0, 0.0), NARROW);
    assert!(camera.translation.x < center.x, "{}", camera.translation.x);
}

#[test]
fn dragging_down_moves_the_view_up() {
    // 画面は下向きが正・ワールドは上向きが正。Yを反転する
    let center = board_rect().center();
    let mut camera = camera_at(center.x, center.y);
    apply_pan(&mut camera, &narrow_view(), Vec2::new(0.0, 30.0), NARROW);
    assert!(camera.translation.y > center.y, "{}", camera.translation.y);
}

/// 拡大していても、掴んだ点が指に付いてくる（docs/71 R2-2）。
///
/// 本番のカメラは 1.4倍（`main.rs` の `BOARD_ZOOM`）——画面 1px にワールド 1/1.4 単位を映す。
/// 移動量を換算しないと、100px 動かすと中身は 140px 流れ、掴んだ点が指より先へ逃げる。
#[test]
fn a_zoomed_in_view_follows_the_pointer() {
    const ZOOM: f32 = 1.4;
    // 表示範囲 200×120 を、1.4倍の画面 280×168 に映す
    let window = NARROW * ZOOM;
    let center = board_rect().center();
    for (drag, expect) in [
        (Vec2::new(100.0, 0.0), Vec2::new(-100.0 / ZOOM, 0.0)),
        (Vec2::new(0.0, 70.0), Vec2::new(0.0, 70.0 / ZOOM)),
    ] {
        let mut camera = camera_at(center.x, center.y);
        apply_pan(&mut camera, &narrow_view(), drag, window);
        let moved = camera.translation.truncate() - center;
        assert!(
            (moved - expect).length() < 1e-3,
            "画面上で {drag} 動かしたら、カメラは {expect} 動くはず（掴んだ点が指に付く）——実際は {moved}"
        );
    }
}

/// 画面の大きさが分からない（0）ときは動かさない——比が無限大になって盤面の端まで飛ばない。
#[test]
fn an_unknown_window_size_does_not_move_the_view() {
    let center = board_rect().center();
    let mut camera = camera_at(center.x, center.y);
    apply_pan(
        &mut camera,
        &narrow_view(),
        Vec2::new(30.0, 30.0),
        Vec2::ZERO,
    );
    assert_eq!(camera.translation.truncate(), center);
}

#[test]
fn the_z_is_never_touched() {
    // カメラのZを動かすと描画順が崩れる（2Dの重なりはZで決まる）
    let mut camera = camera_at(0.0, 0.0);
    apply_pan(&mut camera, &narrow_view(), Vec2::new(50.0, 50.0), NARROW);
    assert_eq!(camera.translation.z, 100.0);
}

// =============================================================================
// 境界
// =============================================================================

/// 端まで送り切ったカメラの位置。
fn shoved(view: &Projection, dir: Vec2) -> Vec2 {
    let center = board_rect().center();
    let mut camera = camera_at(center.x, center.y);
    for _ in 0..400 {
        apply_pan(&mut camera, view, dir * 100.0, viewport(view));
    }
    camera.translation.truncate()
}

#[test]
fn a_view_narrower_than_the_board_stops_when_the_screen_reaches_the_margin() {
    // 盤面のほうが広いので、画面が盤面（＋余白）から出ないところで止まる。
    // 期待値は `board_rect` と `pan_margins` から出す——数を書き写さない。
    // 余白は辺ごとに違う（上だけ `GLOBAL` 帯の建物のぶん広い）
    let view = narrow_view();
    let half = Vec2::new(200.0, 120.0) / 2.0;
    let board = board_rect();
    let m = pan_margins();

    // 画面を右へ流す＝カメラは左へ
    let left = shoved(&view, Vec2::new(1.0, 0.0));
    assert_eq!(left.x, board.min.x - m.min.x + half.x, "左端がずれた");

    let right = shoved(&view, Vec2::new(-1.0, 0.0));
    assert_eq!(right.x, board.max.x + m.max.x - half.x, "右端がずれた");

    // 画面下向きが正なので、下へ流す＝カメラは上へ
    let up = shoved(&view, Vec2::new(0.0, 1.0));
    assert_eq!(up.y, board.max.y + m.max.y - half.y, "上端がずれた");

    let down = shoved(&view, Vec2::new(0.0, -1.0));
    assert_eq!(down.y, board.min.y - m.min.y + half.y, "下端がずれた");
}

/// ゲームの既定のウィンドウ（1280x720）。盤面より広い。
fn game_view() -> Projection {
    Projection::Orthographic(OrthographicProjection {
        area: Rect::from_center_size(Vec2::ZERO, Vec2::new(1280.0, 720.0)),
        ..OrthographicProjection::default_2d()
    })
}

#[test]
fn the_board_is_now_larger_than_the_default_window() {
    // 盤面を 32×18 へ広げてから（docs/29）、盤面＋余白は既定の窓に収まらない——
    // 実機のパンは「画面が盤面から出ない」側の規則で動く。グリッドを変えてここが崩れたら、
    // 効いている規則が切り替わっている。
    //
    // 比べるのは盤面＋余白——`clamp_axis` の分岐は余白を含んだ範囲と視野の比較なので、
    // 盤面だけを見ると切替の瞬間を見逃す
    let board = board_rect();
    let m = pan_margins();
    let outer = board.size() + (m.min + m.max);
    assert!(
        outer.x > 1280.0,
        "横がまだ窓に収まっている（{}）——切替が起きていない",
        outer.x
    );
    assert!(outer.y > 720.0, "縦がまだ窓に収まっている（{}）", outer.y);
}

#[test]
fn a_view_wider_than_the_board_can_still_be_moved() {
    // 収まっていても動かせる（2026-08-01 利用者判断）——中心へ固定すると、
    // 盤面に重なる左パネルの裏の建物を出せない
    let view = game_view();
    let center = board_rect().center();
    let mut camera = camera_at(center.x, center.y);
    apply_pan(
        &mut camera,
        &view,
        Vec2::new(120.0, 0.0),
        Vec2::new(1280.0, 720.0),
    );
    assert!(
        (camera.translation.x - center.x).abs() > 1.0,
        "収まっているとまったく動かない: {}",
        camera.translation.x
    );
}

#[test]
fn the_screen_stops_at_the_edge_of_the_widened_board() {
    // 盤面のほうが窓より大きい側（docs/29）。止まる位置は「画面が盤面＋余白の中に収まる」
    // ところ——中心は端から視野の半分だけ内側。止まりが早すぎると盤面の隅の建物へ届かない
    let view = game_view();
    let board = board_rect();
    let m = pan_margins();
    let half = Vec2::new(1280.0, 720.0) / 2.0;

    assert_eq!(
        shoved(&view, Vec2::new(-1.0, 0.0)).x,
        board.max.x + m.max.x - half.x
    );
    assert_eq!(
        shoved(&view, Vec2::new(1.0, 0.0)).x,
        board.min.x - m.min.x + half.x
    );
    assert_eq!(
        shoved(&view, Vec2::new(0.0, 1.0)).y,
        board.max.y + m.max.y - half.y
    );
    assert_eq!(
        shoved(&view, Vec2::new(0.0, -1.0)).y,
        board.min.y - m.min.y + half.y
    );

    // 盤面の四隅が、止まった位置から見えていること——
    // 「止まる」だけを見ても、見えない隅が残っていないかは分からない
    let right_edge = shoved(&view, Vec2::new(-1.0, 0.0)).x + half.x;
    assert!(
        right_edge >= board.max.x,
        "右端まで見られない: 見えるのは {right_edge} まで、盤面は {} まで",
        board.max.x
    );
    let bottom_edge = shoved(&view, Vec2::new(0.0, -1.0)).y - half.y;
    assert!(
        bottom_edge <= board.min.y,
        "下端まで見られない: {bottom_edge} / {}",
        board.min.y
    );
}

#[test]
fn the_margin_is_one_tile_on_each_axis() {
    // 1つの数を両軸へ使わない——タイルは横64・縦32なので、`TILE_W` を両軸に使うと縦だけ2タイルぶんになる
    assert_eq!(pan_margin(), Vec2::new(TILE_W, TILE_H));
}

// =============================================================================
// 中心に戻す
// =============================================================================

#[test]
fn recentering_puts_the_board_back_in_view() {
    let mut camera = camera_at(9999.0, -9999.0);
    recenter(&mut camera);
    let center = board_rect().center();
    assert!((camera.translation.x - center.x).abs() < 0.001);
    assert!((camera.translation.y - center.y).abs() < 0.001);
    assert_eq!(camera.translation.z, 100.0, "Zは触らない");
}

// =============================================================================
// 盤面の範囲
// =============================================================================

#[test]
fn the_board_rect_covers_every_cell() {
    // 定数を書き写さない——`GRID_W`/`GRID_H` を広げたら範囲も広がること
    let rect = board_rect();
    for gx in 0..GRID_W {
        for gy in 0..GRID_H {
            let p = cell_to_world((gx, gy));
            assert!(rect.contains(p), "({gx},{gy}) が範囲の外: {p:?} / {rect:?}");
        }
    }
}

#[test]
fn the_board_rect_ends_exactly_half_a_tile_past_the_edge_cells() {
    // `cell_to_world` はタイルの中心を返すので、そのままだと端が半タイル欠ける。
    // 足すのは半タイル——1タイル足すと余白（`pan_margin` の役目）と二重に付く
    let rect = board_rect();
    let half = Vec2::new(TILE_W, TILE_H) / 2.0;

    // アイソメトリックなので、各方向の端は別々のセルが持つ。
    // 左と下は地面の端のセルが持つ（`GLOBAL` 帯は上と右へしか出ない）
    assert_eq!(
        rect.min.x,
        cell_to_world((0, GRID_H - 1)).x - half.x,
        "左端"
    );
    assert_eq!(
        rect.min.y,
        cell_to_world((GRID_W - 1, GRID_H - 1)).y - half.y,
        "下端"
    );

    // 上と右は地面より外——`GLOBAL` 帯は地面の外の行に敷いてある。
    // 帯の縁ちょうどであることは `play/input/camera_pan.rs` の
    // `the_board_rect_covers_the_global_strip` が見る（帯の行はクレート内の定数）
    assert!(
        rect.max.y > cell_to_world((0, 0)).y + half.y,
        "上端が地面で止まっている（GLOBAL 帯を含んでいない）: {}",
        rect.max.y
    );
    assert!(
        rect.max.x > cell_to_world((GRID_W - 1, 0)).x + half.x,
        "右端が地面で止まっている（GLOBAL 帯を含んでいない）: {}",
        rect.max.x
    );
}

#[test]
fn every_tile_fits_whole_inside_the_board_rect() {
    // 中心だけでなく菱形ぜんぶが入る（端のタイルが欠けない）
    let rect = board_rect();
    let half = Vec2::new(TILE_W, TILE_H) / 2.0;
    for gx in 0..GRID_W {
        for gy in 0..GRID_H {
            let c = cell_to_world((gx, gy));
            assert!(rect.contains(c - half), "({gx},{gy}) の左下がはみ出す");
            assert!(rect.contains(c + half), "({gx},{gy}) の右上がはみ出す");
        }
    }
}

// =============================================================================
// 実経路: ドラッグしたのに建物も置かれる（本命）
// =============================================================================

use game_app::play::input::camera_pan::{BoardClick, GestureState};
use game_app::play::input::gesture::{Gesture, PAN_THRESHOLD, Pointer, PressContext, step};

/// `pan_input` が毎フレームやっていることを、そのままの型で通す。
///
/// 本番の `step` を呼ぶ——擬似の判定を書くと、本番が規則を変えても気付けない。
fn feed(state: &mut GestureState, click: &mut BoardClick, pointer: Pointer) {
    let (next, outcome) = step(state.0, pointer);
    state.0 = next;
    click.0 = outcome.click;
}

fn on_empty_ground() -> PressContext {
    PressContext {
        over_ui: false,
        wiring: false,
        on_node: false,
        on_label: false,
        file_hovering: false,
    }
}

#[test]
fn dragging_on_empty_ground_never_hands_a_click_to_placement() {
    // 本命: `place_or_remove` は `BoardClick` だけを見るので、
    // ここが `None` のままなら建物は置かれない
    let (mut state, mut click) = (GestureState::default(), BoardClick::default());
    let start = Vec2::new(400.0, 300.0);

    feed(
        &mut state,
        &mut click,
        Pointer::Pressed {
            at: start,
            ctx: on_empty_ground(),
        },
    );
    assert_eq!(click.0, None, "押した瞬間に置いた");

    let mut seen_click = false;
    for step_px in 1..=10 {
        let at = start + Vec2::new(PAN_THRESHOLD * step_px as f32, 0.0);
        feed(&mut state, &mut click, Pointer::Held { at });
        seen_click |= click.0.is_some();
    }
    feed(
        &mut state,
        &mut click,
        Pointer::Released {
            at: start + Vec2::new(PAN_THRESHOLD * 10.0, 0.0),
        },
    );
    seen_click |= click.0.is_some();

    assert!(!seen_click, "ドラッグしたのに配置のクリックが渡った");
    assert_eq!(state.0, Gesture::Idle);
}

#[test]
fn a_still_click_on_empty_ground_does_hand_a_click_to_placement() {
    // 動かさなければこれまでどおり置ける——パンを入れて配置ができなくなっては困る
    let (mut state, mut click) = (GestureState::default(), BoardClick::default());
    let at = Vec2::new(400.0, 300.0);
    feed(
        &mut state,
        &mut click,
        Pointer::Pressed {
            at,
            ctx: on_empty_ground(),
        },
    );
    feed(&mut state, &mut click, Pointer::Released { at });
    assert_eq!(click.0, Some(at), "動かしていないのに置けない");
}

#[test]
fn a_press_on_a_building_hands_nothing_to_placement() {
    // 建物の上は既存の移動が持つ。ここでクリックを渡すと、移動しながら配置も走る
    let (mut state, mut click) = (GestureState::default(), BoardClick::default());
    let at = Vec2::new(400.0, 300.0);
    feed(
        &mut state,
        &mut click,
        Pointer::Pressed {
            at,
            ctx: PressContext {
                on_node: true,
                ..on_empty_ground()
            },
        },
    );
    feed(&mut state, &mut click, Pointer::Released { at });
    assert_eq!(click.0, None);
}

// =============================================================================
// 入場時に中心へ戻る（実際に遷移させる）
// =============================================================================

#[test]
fn entering_the_game_with_an_off_center_camera_brings_the_board_back() {
    // 前のミッションで端まで送ったカメラを持ち越さない。`recenter_on_enter` が `OnEnter` へ
    // 登録されていることまで見るため、状態遷移で確かめる
    use game_app::GameState;

    let mut app = App::new();
    app.add_plugins((MinimalPlugins, bevy::state::app::StatesPlugin))
        .init_state::<GameState>()
        .add_systems(
            OnEnter(GameState::InGame),
            game_app::play::input::camera_pan::recenter_on_enter,
        );
    let cam = app
        .world_mut()
        .spawn((Camera2d, camera_at(9999.0, -9999.0)))
        .id();

    app.world_mut()
        .resource_mut::<NextState<GameState>>()
        .set(GameState::InGame);
    app.update();

    let tf = app.world().get::<Transform>(cam).expect("カメラが消えた");
    let center = board_rect().center();
    assert!((tf.translation.x - center.x).abs() < 0.001, "{tf:?}");
    assert!((tf.translation.y - center.y).abs() < 0.001, "{tf:?}");
    assert_eq!(tf.translation.z, 100.0, "Zは触らない");
}

// =============================================================================
// UI が盤面に重なるぶんの余白（docs/29）
// =============================================================================

/// 左パネルの裏に盤面の端が残らない——残ると、そこの建物を掴むことも見ることもできない。
#[test]
fn the_left_edge_of_the_board_comes_out_from_behind_the_panel() {
    use game_app::play::input::camera_pan::pan_margin_with_ui;
    use game_app::play::input::gesture::clamp_center;

    let window = Vec2::new(1280.0, 720.0);
    let viewport = window; // 等倍
    // 左パネル（実機の幅に近い 340px）
    let panel = Rect::from_corners(Vec2::ZERO, Vec2::new(340.0, window.y));
    let margin = pan_margin_with_ui(&[panel], window, viewport);

    let board = board_rect();
    // 左いっぱいまで押した中心
    let left_most = clamp_center(Vec2::new(-100_000.0, 0.0), board, margin, viewport);
    let screen_left = left_most.x - viewport.x / 2.0;
    // 盤面の左端が、パネルの右端より右に出ていること
    let panel_right_in_world = screen_left + panel.width();
    assert!(
        board.min.x >= panel_right_in_world,
        "盤面の左端 {} がパネルの裏（パネルの右端は {panel_right_in_world}）",
        board.min.x
    );
}

/// パネルの幅を書き写していない——広げれば余白も広がる。
#[test]
fn a_wider_panel_gets_a_wider_margin() {
    use game_app::play::input::camera_pan::pan_margin_with_ui;

    let window = Vec2::new(1280.0, 720.0);
    let narrow = Rect::from_corners(Vec2::ZERO, Vec2::new(200.0, window.y));
    let wide = Rect::from_corners(Vec2::ZERO, Vec2::new(400.0, window.y));
    let a = pan_margin_with_ui(&[narrow], window, window);
    let b = pan_margin_with_ui(&[wide], window, window);
    assert!(
        b.min.x > a.min.x,
        "パネルを広げても余白が変わらない（幅を書き写している）: {} / {}",
        a.min.x,
        b.min.x
    );
}

/// UI が無ければ足さない（土台のまま）。
#[test]
fn without_any_panel_the_margin_stays_at_the_base() {
    use game_app::play::input::camera_pan::pan_margin_with_ui;

    let window = Vec2::new(1280.0, 720.0);
    let m = pan_margin_with_ui(&[], window, window);
    assert_eq!(m, pan_margins(), "UIが無いのに余分に動ける");
    // 土台そのものが四方均等ではない——上だけ `GLOBAL` 帯の建物のぶん広い
    assert_eq!(m.min, pan_margin(), "下と左が1タイルより広い");
    assert_eq!(m.max.x, pan_margin().x, "右が1タイルより広い");
}

/// 上部バーの高さが、帯のぶんを「置き換えて」しまわないこと。
///
/// 辺ごとの土台に足さず1つの数へ潰すと、上部バーを `STRIP_HEADROOM` より低くした日に
/// 帯の建物が切れる——UI の寸法でゲームの可動範囲が決まる形になる。
#[test]
fn a_top_bar_is_added_on_top_of_the_strip_headroom() {
    use game_app::play::input::camera_pan::pan_margin_with_ui;

    let window = Vec2::new(1280.0, 720.0);
    let bar = Rect::from_corners(Vec2::ZERO, Vec2::new(window.x, 40.0));
    let m = pan_margin_with_ui(&[bar], window, window);
    assert_eq!(
        m.max.y,
        pan_margins().max.y + bar.height(),
        "上部バーのぶんが帯のぶんに乗っていない（置き換わっている）"
    );
}
