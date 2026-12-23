//! 前面に出ている窓は高々1つで、窓を切り替えてもポーズが化けないこと（`src/dialogs.rs`）。
//!
//! 設定と FILE を別 `Resource` で持っていた頃は、同時に開かないことを `egui::Modal` の
//! 遮断という偶然に頼り、開く前のポーズ状態も窓ごとに覚えていた。両方開けると、
//! 後から閉じたほうが古い状態へ戻す。
//!
//! egui もウィンドウも起動せず、状態遷移だけを見る。本番の `dialogs::sync_pause_with_dialog`
//! はこの `sync_pause` を呼ぶだけ（呼んでいることは番人
//! `the_pause_sync_is_one_system_over_one_front_window` が見る）。

use game_app::dialogs::{FrontDialog, FrontWindow};

/// 開いている窓は高々1つ。`active` が `Option` 1つなので、同時に開いた状態を作れない。
#[test]
fn only_one_window_can_be_in_front() {
    let mut dialog = FrontDialog::default();

    dialog.open(FrontWindow::Settings);
    assert!(dialog.is_open(FrontWindow::Settings));
    assert!(
        !dialog.is_open(FrontWindow::File),
        "設定を開いているのに FILE も開いている"
    );

    // 設定を開いたまま FILE を開く——前の窓は閉じる
    dialog.open(FrontWindow::File);
    assert!(dialog.is_open(FrontWindow::File));
    assert!(
        !dialog.is_open(FrontWindow::Settings),
        "FILE を開いたのに設定も開いたまま"
    );

    // 逆向きも見る（片方だけ差し替えを実装する、を防ぐ）
    dialog.open(FrontWindow::Settings);
    assert!(dialog.is_open(FrontWindow::Settings));
    assert!(
        !dialog.is_open(FrontWindow::File),
        "設定へ戻したのに FILE が開いたまま"
    );
}

/// 窓を切り替えても、最初に開く前のポーズ状態を失わない。
///
/// 窓ごとに覚えると、FILE は設定が止めた後の `true` を覚え、閉じたときに
/// プレイヤーは止めていないのにポーズのまま残る。
#[test]
fn switching_windows_does_not_lose_the_pause_state_from_before() {
    let mut dialog = FrontDialog::default();
    // プレイヤーは止めていない（走っている）
    let mut paused = false;

    // 設定を開いたフレーム: 元の状態を覚えて止める
    dialog.open(FrontWindow::Settings);
    dialog.sync_pause(&mut paused);
    assert!(paused, "窓を開いたのにシムが止まっていない");

    // FILE へ差し替えたフレーム: 覚え直さない（前後どちらも「窓が出ている」）
    dialog.open(FrontWindow::File);
    dialog.sync_pause(&mut paused);
    assert!(paused, "窓が出ている間にシムが動き出している");

    // 閉じたフレーム: 最初に開く前の状態へ戻る
    dialog.close();
    dialog.sync_pause(&mut paused);
    assert!(
        !paused,
        "窓を切り替えて閉じたらポーズが残った——切り替えで覚え直している\
         （プレイヤーは一度も止めていない）"
    );
}

/// プレイヤー自身のポーズを、窓を閉じたときに解除しない。
#[test]
fn a_window_does_not_resume_a_run_the_player_paused() {
    let mut dialog = FrontDialog::default();
    // プレイヤーが自分で止めている
    let mut paused = true;

    dialog.open(FrontWindow::File);
    dialog.sync_pause(&mut paused);
    assert!(paused);

    dialog.close();
    dialog.sync_pause(&mut paused);
    assert!(paused, "プレイヤーが止めていたのに、窓を閉じたら動き出した");
}

/// 閉じたら何も出ていない。入力遮断（`dialog_blocks_input`）はこれを見るので、
/// 残ると盤面をクリックできないまま戻ってこない。
#[test]
fn closing_leaves_no_window_in_front() {
    let mut dialog = FrontDialog::default();
    assert!(!dialog.any_open(), "既定で窓が出ている");

    dialog.open(FrontWindow::Settings);
    assert!(dialog.any_open());
    // 差し替えを挟んでも、閉じれば無くなる
    dialog.open(FrontWindow::File);
    dialog.close();

    assert!(!dialog.any_open(), "閉じたのに窓が出ている扱いのまま");
    assert!(!dialog.is_open(FrontWindow::Settings));
    assert!(!dialog.is_open(FrontWindow::File));
}
