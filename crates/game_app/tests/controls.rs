//! 実行操作（docs/14「実行操作をボタン化」）。
//!
//! 本命はキーとボタンが同じことをすること。入口が2つある操作を別々に書くと必ずずれる。

use game_app::play::Phase;
use game_app::play::input::controls::{
    Command, Hint, KeyPress, MAX_PRIMARY_LABEL_CHARS, RunState, command_from_keys,
    command_shortcut, controls,
};

/// 走り出した直後（1tick目はまだ）。
fn running() -> RunState {
    RunState {
        paused: false,
        fast: false,
        finished: false,
        t_min: None,
    }
}

/// ミッションの開始時刻（22:00）。
const START: u32 = 22 * 60;

// =============================================================================
// 本命: キーとボタンが同じことをする
// =============================================================================

#[test]
fn space_does_exactly_what_the_main_button_does() {
    // 本命。入口が2つあるので、規則を書き写すとずれる
    for (name, phase, run) in [
        ("設計中", Phase::Design, None),
        ("走行中", Phase::Run, Some(running())),
        (
            "停止中",
            Phase::Run,
            Some(RunState {
                paused: true,
                ..running()
            }),
        ),
        (
            "判定後",
            Phase::Run,
            Some(RunState {
                finished: true,
                ..running()
            }),
        ),
        // `SimRes` がまだ無い1フレームも同じでなければならない
        ("開始直後", Phase::Run, None),
    ] {
        let button = controls(phase, run, START)
            .primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .command;
        let key = command_from_keys(
            phase,
            run,
            KeyPress {
                space: true,
                ..KeyPress::default()
            },
        );
        assert_eq!(Some(button), key, "{name}: SPACEとボタンが違う");
    }
}

#[test]
fn tab_matches_the_speed_buttons() {
    // TAB は「いまと逆」。ボタンは絶対値を指すが、指す先は同じ
    let key = command_from_keys(
        Phase::Run,
        Some(running()),
        KeyPress {
            tab: true,
            ..KeyPress::default()
        },
    );
    assert_eq!(key, Some(Command::SetFast(true)));

    let key = command_from_keys(
        Phase::Run,
        Some(RunState {
            fast: true,
            ..running()
        }),
        KeyPress {
            tab: true,
            ..KeyPress::default()
        },
    );
    assert_eq!(key, Some(Command::SetFast(false)));
}

#[test]
fn escape_wins_over_space() {
    // 両方押されたら中断が勝つ——止めたい側を優先する
    let key = command_from_keys(
        Phase::Run,
        Some(running()),
        KeyPress {
            space: true,
            escape: true,
            tab: true,
        },
    );
    assert_eq!(key, Some(Command::BackToDesign));
}

#[test]
fn nothing_pressed_is_no_command() {
    assert_eq!(
        command_from_keys(Phase::Run, Some(running()), KeyPress::default()),
        None
    );
}

#[test]
fn escape_in_design_does_nothing() {
    // 設計中のESCで盤面を捨てない
    assert_eq!(
        command_from_keys(
            Phase::Design,
            None,
            KeyPress {
                escape: true,
                ..KeyPress::default()
            }
        ),
        None
    );
}

#[test]
fn tab_in_design_does_nothing() {
    // まだ走っていないので変える速度が無い
    assert_eq!(
        command_from_keys(
            Phase::Design,
            None,
            KeyPress {
                tab: true,
                ..KeyPress::default()
            }
        ),
        None
    );
}

// =============================================================================
// 何が出るか
// =============================================================================

#[test]
fn the_main_button_is_always_exactly_one_thing() {
    // ▶と∥が同時に出ると何を押すか迷う。主ボタンは常に1つ
    // （`⏸` は同梱フォントに無いので `∥`・docs/50 束2）
    let design = controls(Phase::Design, None, START);
    assert_eq!(
        design
            .primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .command,
        Command::Start
    );
    assert!(design.speed.is_none(), "設計中に速度を出している");
    assert!(!design.abort, "設計中に中断を出している");

    let run = controls(Phase::Run, Some(running()), START);
    assert_eq!(
        run.primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .command,
        Command::TogglePause
    );
    assert_eq!(
        run.primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .label,
        "∥ 一時停止"
    );

    let paused = controls(
        Phase::Run,
        Some(RunState {
            paused: true,
            ..running()
        }),
        START,
    );
    assert_eq!(
        paused
            .primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .label,
        "▶ 再開"
    );
}

#[test]
fn a_finished_run_offers_no_speed_and_no_abort() {
    // 判定が出たら進まないので、押しても何も起きないボタンは出さない
    let done = controls(
        Phase::Run,
        Some(RunState {
            finished: true,
            ..running()
        }),
        START,
    );
    assert_eq!(
        done.primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .command,
        Command::BackToDesign
    );
    assert!(done.speed.is_none());
    assert!(!done.abort);
    assert_eq!(done.hint, Hint::Finished);
}

#[test]
fn the_clock_starts_at_the_mission_time() {
    // 22:00 開始で 90分経過 = 23:30
    let at = controls(
        Phase::Run,
        Some(RunState {
            t_min: Some(90),
            ..running()
        }),
        START,
    );
    assert_eq!(at.clock.map(|c| c.to_string()).as_deref(), Some("23:30"));

    // 日をまたぐ（22:00 + 180分 = 01:00）
    let next_day = controls(
        Phase::Run,
        Some(RunState {
            t_min: Some(180),
            ..running()
        }),
        START,
    );
    assert_eq!(
        next_day.clock.map(|c| c.to_string()).as_deref(),
        Some("01:00")
    );
}

#[test]
fn there_is_no_clock_before_the_first_tick() {
    // まだ回っていないのに 22:00 と出すと、動いていないのか止まっているのか分からない
    assert!(controls(Phase::Run, Some(running()), START).clock.is_none());
}

#[test]
fn the_hint_says_when_an_edit_takes_effect() {
    // 「変えたのに数字が動かない」を防ぐ（2026-08-02 利用者指定）
    assert!(
        Hint::Running.text().contains("次の計算"),
        "{}",
        Hint::Running.text()
    );
    assert!(
        Hint::Paused.text().contains("再開後"),
        "{}",
        Hint::Paused.text()
    );
    // 4つとも別の文言（同じだと状態が変わったことに気付けない）
    let mut texts = [
        Hint::Design.text(),
        Hint::Running.text(),
        Hint::Paused.text(),
        Hint::Finished.text(),
    ];
    let total = texts.len();
    texts.sort_unstable();
    let mut unique = texts.to_vec();
    unique.dedup();
    assert_eq!(unique.len(), total, "同じ文言の状態がある: {texts:?}");
}

#[test]
fn the_first_frame_of_a_run_does_not_offer_to_start_again() {
    // `Phase::Run` なのに `SimRes` が無いのは開始直後の1フレーム。ここで `Start` を押しても
    // `Phase::Run` への遷移なので実害は無い。設計中と同じ見た目になることだけ固定する
    let first = controls(Phase::Run, None, START);
    assert_eq!(
        first
            .primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .command,
        Command::Start
    );
    assert!(first.clock.is_none());
}

// =============================================================================
// 上部バーの幅
// =============================================================================

#[test]
fn every_primary_label_fits_the_fixed_width() {
    // 主ボタンは幅が固定（`ui::panels::top_bar::PRIMARY_WIDTH`）。長い文言は溢れて隣を押し、
    // egui が「同じ矩形を別のウィジェットが使った」と警告する。落ちたら幅も見直す
    for (phase, run) in [
        (Phase::Design, None),
        (Phase::Run, None),
        (Phase::Run, Some(running())),
        (
            Phase::Run,
            Some(RunState {
                paused: true,
                ..running()
            }),
        ),
        (
            Phase::Run,
            Some(RunState {
                finished: true,
                ..running()
            }),
        ),
    ] {
        let label = controls(phase, run, START)
            .primary
            .expect("詳細では必ず操作が出る（`None` は概要だけ）")
            .label;
        assert!(
            label.chars().count() <= MAX_PRIMARY_LABEL_CHARS,
            "「{label}」が長すぎる（{}文字 > {MAX_PRIMARY_LABEL_CHARS}）",
            label.chars().count()
        );
    }
}

#[test]
fn the_clock_is_always_the_same_width() {
    // 桁が変わっても幅を変えない——隣のウィジェットの矩形が動くと、egui が取り違える
    for minutes in [0, 5, 65, 12 * 60, 23 * 60 + 59] {
        let at = controls(
            Phase::Run,
            Some(RunState {
                t_min: Some(minutes),
                ..running()
            }),
            0,
        );
        let text = at.clock.expect("時刻が出ない").to_string();
        assert_eq!(text.chars().count(), 5, "{text} の桁が違う");
    }
}

// =============================================================================
// 上部バーの矩形
// =============================================================================

use bevy_egui::egui;

/// 空の区画でも同じ幅を占める（`fixed_width` の約束）。
///
/// 速度・時刻・中断は設計フェーズでは消える。幅まで消えると右隣が左へ寄り、
/// 同じ矩形に別のウィジェットが来る（egui が「同じ矩形なのにIDが違う」と警告する形）。
/// egui は画面なしで回せるので、実際に矩形を測る。
#[test]
fn an_empty_section_still_takes_its_fixed_width() {
    let ctx = egui::Context::default();
    let mut measured = (0.0, 0.0);
    let mut out = ctx.run_ui(Default::default(), |ctx| {
        egui::Area::new("probe".into()).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let left = ui.label("L").rect;
                game_app::play::ui::hud::fixed_width(ui, 88.0, |_| {});
                let right_empty = ui.label("R").rect;
                measured.0 = right_empty.min.x - left.max.x;
            });
            ui.horizontal(|ui| {
                let left = ui.label("L").rect;
                game_app::play::ui::hud::fixed_width(ui, 88.0, |ui| {
                    ui.label("x");
                });
                let right_full = ui.label("R").rect;
                measured.1 = right_full.min.x - left.max.x;
            });
        });
    });
    out.textures_delta.clear();
    let (empty, full) = measured;
    assert!(
        empty >= 88.0,
        "空の区画が幅を占めていない（隙間 {empty}px）——中身が消えると隣がずれる"
    );
    assert!(
        (empty - full).abs() < 0.01,
        "中身の有無で幅が変わっている（空 {empty}px / 中身あり {full}px）"
    );
}

// =============================================================================
// ⌘ / Ctrl とキー1つで窓を開く（検索・処理能力・負荷。docs/71 R8-2 で1本にした判断）
// =============================================================================

mod shortcut {
    use super::*;
    use bevy::input::ButtonInput;
    use bevy::input::keyboard::KeyCode;

    /// `held` を押したまま（このフレームではない）、`now` をこのフレームに押した状態
    fn keys(held: &[KeyCode], now: &[KeyCode]) -> ButtonInput<KeyCode> {
        let mut k = ButtonInput::default();
        for &key in held {
            k.press(key);
        }
        k.clear(); // 押したままにする（「このフレームに押した」を消す）
        for &key in now {
            k.press(key);
        }
        k
    }

    /// macOS は ⌘、その他は Ctrl——左右どちらでも開く（環境で覚え直させない）
    #[test]
    fn either_command_or_control_opens_it() {
        for modifier in [
            KeyCode::SuperLeft,
            KeyCode::SuperRight,
            KeyCode::ControlLeft,
            KeyCode::ControlRight,
        ] {
            assert!(
                command_shortcut(&keys(&[modifier], &[KeyCode::KeyF]), KeyCode::KeyF, false),
                "{modifier:?}+F で開かない"
            );
        }
    }

    /// 修飾キーとキーの両方が要る——キーだけで開くと、字を打てなくなる
    #[test]
    fn it_needs_both_the_modifier_and_the_key() {
        assert!(
            !command_shortcut(&keys(&[], &[KeyCode::KeyF]), KeyCode::KeyF, false),
            "F だけで開いた"
        );
        assert!(
            !command_shortcut(&keys(&[], &[KeyCode::SuperLeft]), KeyCode::KeyF, false),
            "修飾キーだけで開いた"
        );
        assert!(
            !command_shortcut(
                &keys(&[KeyCode::SuperLeft], &[KeyCode::KeyG]),
                KeyCode::KeyF,
                false
            ),
            "⌘G で ⌘F の窓が開いた"
        );
    }

    /// 押したままのキーでは開き直さない（押した1フレームだけ）
    #[test]
    fn a_held_key_does_not_open_it_again() {
        assert!(!command_shortcut(
            &keys(&[KeyCode::SuperLeft, KeyCode::KeyF], &[]),
            KeyCode::KeyF,
            false
        ));
    }

    /// ほかの窓が開いている間は開かない——確認の窓に答えている最中に割り込むと、
    /// どちらに答えているのか分からなくなる。開いている窓自身も開き直さない（打ちかけが消える）
    #[test]
    fn it_does_not_interrupt_another_window() {
        assert!(!command_shortcut(
            &keys(&[KeyCode::SuperLeft], &[KeyCode::KeyF]),
            KeyCode::KeyF,
            true
        ));
    }
}
