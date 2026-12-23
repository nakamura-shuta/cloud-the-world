//! 盤面のポインタ操作の所有権（docs/05・2026-08-01）。
//!
//! 空き地の左ドラッグでカメラを動かすと、同じボタンが3つの意味（建物移動・配線・配置）を
//! 持つ。各システムが個別に判定すると、ドラッグしたのに建物も置かれる——組み合わせを試して塞ぐ。

use bevy::math::{Rect, Vec2};
use game_app::play::input::gesture::{
    Gesture, Outcome, PAN_THRESHOLD, Pointer, PressContext, clamp_center, pointer_is_over_ui, step,
};

/// 空き地（何にも当たっていない）。
fn empty_ground() -> PressContext {
    PressContext {
        over_ui: false,
        wiring: false,
        on_node: false,
        on_label: false,
        file_hovering: false,
    }
}

fn press(at: Vec2, ctx: PressContext) -> Pointer {
    Pointer::Pressed { at, ctx }
}

/// 押下 → 一連の動き → 解放 を通し、最後の結果と状態を返す。
fn play(moves: &[Vec2], ctx: PressContext) -> (Gesture, Vec<Outcome>) {
    let start = Vec2::new(100.0, 100.0);
    let mut state = Gesture::Idle;
    let mut out = Vec::new();
    let (s, o) = step(state, press(start, ctx));
    state = s;
    out.push(o);
    for at in moves {
        let (s, o) = step(state, Pointer::Held { at: *at });
        state = s;
        out.push(o);
    }
    let last = moves.last().copied().unwrap_or(start);
    let (s, o) = step(state, Pointer::Released { at: last });
    state = s;
    out.push(o);
    (state, out)
}

// =============================================================================
// 本命: ドラッグしたのに建物も置かれる、を起こさない
// =============================================================================

#[test]
fn dragging_never_also_places() {
    // 本命: 閾値を超えて動かしたら、離しても配置しない
    let far = Vec2::new(100.0 + PAN_THRESHOLD * 4.0, 100.0);
    let (state, outcomes) = play(&[far], empty_ground());

    assert_eq!(state, Gesture::Idle, "押下が残っている");
    assert!(
        outcomes.iter().all(|o| o.click.is_none()),
        "ドラッグしたのに配置した: {outcomes:?}"
    );
    assert!(outcomes.iter().any(|o| o.pan.is_some()), "パンしていない");
}

#[test]
fn a_click_without_moving_places() {
    // 閾値未満で離したときだけ配置・選択
    let (state, outcomes) = play(&[Vec2::new(101.0, 100.0)], empty_ground());
    assert_eq!(state, Gesture::Idle);
    let clicks: Vec<Vec2> = outcomes.iter().filter_map(|o| o.click).collect();
    assert_eq!(clicks.len(), 1, "配置が1回でない: {outcomes:?}");
    assert!(
        outcomes.iter().all(|o| o.pan.is_none()),
        "動いていないのにパン"
    );
}

#[test]
fn a_press_and_release_without_any_move_places() {
    // まったく動かさない場合（`Held` が来ない）
    let (state, outcome) = step(Gesture::Idle, press(Vec2::new(50.0, 50.0), empty_ground()));
    assert_eq!(
        state,
        Gesture::PendingClick {
            press: Vec2::new(50.0, 50.0)
        }
    );
    assert_eq!(outcome, Outcome::default(), "押しただけで何かした");

    let (state, outcome) = step(
        state,
        Pointer::Released {
            at: Vec2::new(50.0, 50.0),
        },
    );
    assert_eq!(state, Gesture::Idle);
    assert_eq!(outcome.click, Some(Vec2::new(50.0, 50.0)));
}

#[test]
fn a_fast_flick_without_any_held_frame_does_not_place() {
    // `Held` が1フレームも来ずに離れることがある（速く振って離す）。状態は `PendingClick` の
    // ままなので、解放時にも距離を見ないと遠くまで動かしたのに置かれる
    let press_at = Vec2::new(100.0, 100.0);
    let (state, _) = step(Gesture::Idle, press(press_at, empty_ground()));
    let far = press_at + Vec2::new(PAN_THRESHOLD * 20.0, 0.0);
    let (state, out) = step(state, Pointer::Released { at: far });

    assert_eq!(state, Gesture::Idle);
    assert_eq!(out.click, None, "遠くで離したのに配置した");
}

#[test]
fn the_threshold_is_the_boundary() {
    // ちょうど閾値ではまだ確定しない（超えたら確定）。境界の寄せ方を固定する
    let at_threshold = Vec2::new(100.0 + PAN_THRESHOLD, 100.0);
    let (state, _) = step(
        Gesture::PendingClick {
            press: Vec2::new(100.0, 100.0),
        },
        Pointer::Held { at: at_threshold },
    );
    assert!(matches!(state, Gesture::PendingClick { .. }), "{state:?}");

    let past = Vec2::new(100.0 + PAN_THRESHOLD + 0.1, 100.0);
    let (state, out) = step(
        Gesture::PendingClick {
            press: Vec2::new(100.0, 100.0),
        },
        Pointer::Held { at: past },
    );
    assert!(matches!(state, Gesture::Panning { .. }), "{state:?}");
    assert!(out.pan.is_some());
}

#[test]
fn panning_moves_by_the_difference_each_frame() {
    // 毎フレームの差を渡す。累積を渡すと2倍速で飛ぶ
    let (state, out) = step(
        Gesture::Panning {
            last: Vec2::new(100.0, 100.0),
        },
        Pointer::Held {
            at: Vec2::new(110.0, 105.0),
        },
    );
    assert_eq!(out.pan, Some(Vec2::new(10.0, 5.0)));
    assert_eq!(
        state,
        Gesture::Panning {
            last: Vec2::new(110.0, 105.0)
        }
    );
}

// =============================================================================
// 何の上で押したか
// =============================================================================

#[test]
fn a_press_on_something_else_starts_no_board_gesture() {
    // UI・配線・建物・ファイルの上では盤面の操作を始めない
    for (name, ctx) in [
        (
            "UI",
            PressContext {
                over_ui: true,
                ..empty_ground()
            },
        ),
        (
            "配線ハンドル",
            PressContext {
                wiring: true,
                ..empty_ground()
            },
        ),
        (
            "建物",
            PressContext {
                on_node: true,
                ..empty_ground()
            },
        ),
        (
            "ファイルを掴んでいる",
            PressContext {
                file_hovering: true,
                ..empty_ground()
            },
        ),
    ] {
        let (state, out) = step(Gesture::Idle, press(Vec2::new(10.0, 10.0), ctx));
        assert_eq!(state, Gesture::Idle, "{name} でジェスチャを始めた");
        assert_eq!(out, Outcome::default(), "{name}");
        assert!(!ctx.starts_board_gesture(), "{name}");
    }
    assert!(empty_ground().starts_board_gesture(), "空き地では始める");
}

/// 枠の名札（docs/72 §13.3）。動かしたら枠を持ち上げ、盤面は動かさない。動かさずに離したら、
/// 空き地と同じ「下のマスのクリック」になる
#[test]
fn a_press_on_a_frame_label_lifts_the_frame_instead_of_panning() {
    let label = PressContext {
        on_label: true,
        ..empty_ground()
    };
    let start = Vec2::new(100.0, 100.0);
    let near = start + Vec2::X * (PAN_THRESHOLD - 1.0);
    let far = start + Vec2::X * (PAN_THRESHOLD + 1.0);

    let (state, out) = play(&[near, far, far * 2.0], label);
    assert_eq!(state, Gesture::Idle);
    assert!(
        out.iter().all(|o| o.pan.is_none() && o.click.is_none()),
        "枠を持ち上げたのに、盤面も動くか、置かれる: {out:?}"
    );
    let lifted: Vec<_> = out.iter().map(|o| o.lift).collect();
    assert_eq!(
        lifted,
        [None, None, Some(start), None, None],
        "持ち上げるのは、閾値を超えたときの1回だけ"
    );

    let (_, out) = play(&[near], label);
    assert_eq!(out.last().unwrap().click, Some(near), "動かしていない");
    assert!(out.iter().all(|o| o.lift.is_none() && o.pan.is_none()));
}

/// 名札より先に当たるもの（docs/72 §13.3）——パネル・配線の丸・建物の上では、名札が重なっていても掴まない
#[test]
fn a_frame_label_gives_way_to_what_is_above_it() {
    let label = PressContext {
        on_label: true,
        ..empty_ground()
    };
    assert!(label.lifts_a_frame());
    for (name, ctx) in [
        ("空き地", empty_ground()),
        (
            "UI",
            PressContext {
                over_ui: true,
                ..label
            },
        ),
        (
            "配線の丸",
            PressContext {
                wiring: true,
                ..label
            },
        ),
        (
            "建物",
            PressContext {
                on_node: true,
                ..label
            },
        ),
        (
            "ファイル",
            PressContext {
                file_hovering: true,
                ..label
            },
        ),
    ] {
        assert!(!ctx.lifts_a_frame(), "{name}");
        let (state, _) = step(Gesture::Idle, press(Vec2::ZERO, ctx));
        let (_, out) = step(state, Pointer::Held { at: Vec2::X * 99.0 });
        assert_eq!(out.lift, None, "{name}");
    }
}

#[test]
fn a_press_elsewhere_cancels_a_pending_click() {
    // 押しっぱなしのまま別の押下が来ることは無いが、状態を持ち越さないことを固定する
    let pending = Gesture::PendingClick {
        press: Vec2::new(1.0, 1.0),
    };
    let (state, _) = step(
        pending,
        press(
            Vec2::new(5.0, 5.0),
            PressContext {
                over_ui: true,
                ..empty_ground()
            },
        ),
    );
    assert_eq!(state, Gesture::Idle);
}

#[test]
fn losing_the_pointer_clears_the_gesture() {
    // ウィンドウ外へ出るなどで押下が失われたとき、掴んだままにしない
    for state in [
        Gesture::PendingClick { press: Vec2::ZERO },
        Gesture::PendingLift { press: Vec2::ZERO },
        Gesture::Panning { last: Vec2::ZERO },
    ] {
        let (next, out) = step(state, Pointer::Nothing);
        assert_eq!(next, Gesture::Idle, "{state:?}");
        assert_eq!(out, Outcome::default());
    }
}

// =============================================================================
// カメラの境界
// =============================================================================

#[test]
fn a_board_larger_than_the_screen_keeps_the_screen_inside_it() {
    // 端まで送ると盤面が画面から消えて戻れなくなる。
    // 盤面のほうが広いので、画面が盤面（＋余白）に収まるところまで
    let board = Rect::new(0.0, 0.0, 1000.0, 600.0);
    let viewport = Vec2::new(400.0, 300.0);
    // 四方に同じ余白——ここで試すのは「小さいほうが大きいほうから出ない」規則で、向きの違いではない
    let margin = game_app::play::input::gesture::Margins::even(Vec2::splat(50.0));

    // 画面の右端 = center + 200 が、盤面の右端 + 余白 を超えない
    let far = clamp_center(Vec2::new(9000.0, 9000.0), board, margin, viewport);
    assert_eq!(far, Vec2::new(1000.0 + 50.0 - 200.0, 600.0 + 50.0 - 150.0));

    let near = clamp_center(Vec2::new(-9000.0, -9000.0), board, margin, viewport);
    assert_eq!(near, Vec2::new(-50.0 + 200.0, -50.0 + 150.0));

    let inside = Vec2::new(500.0, 300.0);
    assert_eq!(
        clamp_center(inside, board, margin, viewport),
        inside,
        "中は動かさない"
    );
}

#[test]
fn a_board_smaller_than_the_screen_can_still_be_moved() {
    // 収まっていても動かせる（2026-08-01 利用者判断）——中心へ固定すると、
    // 盤面に重なる左パネルの裏の建物を出せない
    let board = Rect::new(0.0, 0.0, 200.0, 100.0);
    let viewport = Vec2::new(1600.0, 900.0);
    let margin = game_app::play::input::gesture::Margins::even(Vec2::new(20.0, 10.0));

    let moved = clamp_center(Vec2::new(60.0, 30.0), board, margin, viewport);
    assert_eq!(moved, Vec2::new(60.0, 30.0), "収まっているのに動かせない");

    // ただし中心が盤面（＋余白）から出ない——画面のまん中には常に盤面がある
    let far = clamp_center(Vec2::new(9000.0, -9000.0), board, margin, viewport);
    assert_eq!(far, Vec2::new(200.0 + 20.0, 0.0 - 10.0));
}

#[test]
fn the_margin_is_per_axis() {
    // 1つの数を両軸へ使わない——タイルは横64・縦32なので、縦の余白だけ2倍になる
    let board = Rect::new(0.0, 0.0, 100.0, 100.0);
    let far = clamp_center(
        Vec2::splat(9000.0),
        board,
        game_app::play::input::gesture::Margins::even(Vec2::new(64.0, 32.0)),
        Vec2::ZERO,
    );
    assert_eq!(far, Vec2::new(164.0, 132.0));

    // 向きごとにも違えられる（docs/29）——左だけ余分に動けないと、左パネルの裏の建物が出せない
    let lopsided = clamp_center(
        Vec2::splat(-9000.0),
        board,
        game_app::play::input::gesture::Margins {
            min: Vec2::new(300.0, 32.0),
            max: Vec2::new(64.0, 32.0),
        },
        Vec2::ZERO,
    );
    assert_eq!(
        lopsided,
        Vec2::new(-300.0, -32.0),
        "左右で同じ余白になっている（向きの違いが効いていない）"
    );
}

// =============================================================================
// パネルの上では盤面の操作を始めない
// =============================================================================

#[test]
fn a_press_inside_a_panel_is_over_ui() {
    // 本命: egui はこのゲームのパネルを自分のエリアと思っていない（手製の `Ui` へ描いている）
    // ので、自前で見ないとパネルの空白のドラッグでカメラが動き、クリックで建物が置ける
    let left = Rect::new(0.0, 0.0, 320.0, 720.0);
    let right = Rect::new(1040.0, 0.0, 1280.0, 720.0);
    let panels = [left, right];

    assert!(
        pointer_is_over_ui(&panels, Some(Vec2::new(160.0, 400.0))),
        "左パネルの空白で盤面の操作を始めた"
    );
    assert!(
        pointer_is_over_ui(&panels, Some(Vec2::new(1100.0, 400.0))),
        "右パネルの空白で盤面の操作を始めた"
    );
    assert!(
        !pointer_is_over_ui(&panels, Some(Vec2::new(640.0, 400.0))),
        "盤面なのに操作を始めない"
    );
}

#[test]
fn an_unknown_pointer_position_counts_as_over_ui() {
    // 位置が分からないときは始めない——誤って建物を置いたり盤面が飛んだりしない
    assert!(pointer_is_over_ui(&[], None));
}

#[test]
fn with_no_panels_the_board_is_free() {
    // パネルを記録する前（入場直後の1フレーム）は盤面が全部使える。
    // ここを `true` にすると永久に操作できない
    assert!(!pointer_is_over_ui(&[], Some(Vec2::new(10.0, 10.0))));
}

#[test]
fn the_panel_edge_belongs_to_the_panel() {
    // 境界の1pxで挙動が変わると「たまに動く」になる。内側に寄せる
    let panels = [Rect::new(0.0, 0.0, 320.0, 720.0)];
    assert!(
        pointer_is_over_ui(&panels, Some(Vec2::new(320.0, 400.0))),
        "右端"
    );
    assert!(
        pointer_is_over_ui(&panels, Some(Vec2::new(0.0, 0.0))),
        "左上"
    );
    assert!(!pointer_is_over_ui(&panels, Some(Vec2::new(320.1, 400.0))));
}
