//! FILE の窓・書き出し・保存（docs/71 R3-2 まとまり F1）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、押した結果を
//! 本番の系統（`run_export`・`run_save`・`run_load`）まで通して見る。

use super::hud_frame::Hud;
use game_app::dialogs::FrontWindow;
use game_app::persistence::sandbox::SandboxSaveFile;
use game_app::play::design::document::IaCState;
use game_app::play::ui::windows::export::{ExportPathInput, ExportState, run_export};
use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi, run_save};
use iac_core::OmittedForSave;
use iac_core::cfn::LogicalId;
use iac_core::ledger::Sensitivity;

/// この試験専用の作業場（前回の残骸を先に消す）
fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join("cloud-universe-hud-file");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::remove_file(&path).ok();
    path
}

/// FILE を開き、書き出しの節を開く
fn open_export(hud: &mut Hud) {
    hud.open(FrontWindow::File);
    hud.toggle("設計図を書き出す");
    // 節の下の方（保存先と「書き出す」）は窓の中のスクロールの下にある
    let inside = hud.must_show("設計図を書き出す").rect.center();
    hud.scroll(inside, -3000.0);
    assert!(
        hud.drawn()
            .iter()
            .any(|d| d.text == "書き出す" && d.clip.contains_rect(d.rect)),
        "前提: 書き出しの節が開き、「書き出す」まで送れた: {:?}",
        hud.texts()
    );
}

// =============================================================================
// 書き出し（`the_hud_draws_the_export_section`・
// `the_export_reaches_missions_while_the_import_stays_closed` の置き換え）
// =============================================================================

/// FILE の窓から書き出しまで届く——窓の書き出しの節で「書き出す」を押すと、
/// 本番の書き出しの系統がその保存先へ書く
#[test]
fn pressing_export_in_the_file_window_writes_the_template() {
    let out = scratch("pressed.json");
    let mut hud = Hud::sandbox();
    open_export(&mut hud);
    hud.world_mut().resource_mut::<ExportPathInput>().path = out.display().to_string();
    hud.settle();
    hud.click_exact("書き出す");
    assert!(
        hud.world().resource::<ExportPathInput>().requested,
        "「書き出す」を押したのに書き出しを頼んでいない"
    );
    hud.run(run_export);
    assert!(
        matches!(hud.world().resource::<ExportState>().0, Some(Ok(_))),
        "書き出せていない: {:?}",
        hud.world().resource::<ExportState>().0
    );
    let written = std::fs::read_to_string(&out).expect("保存先に書かれている");
    assert!(
        written.contains("DBInstance4"),
        "書いた中身が盤面の正本でない"
    );
}

/// ミッションでも FILE から書き出しに届き、取り込みは黙って消さず理由を出す（docs/20 §1.8）
#[test]
fn a_mission_reaches_the_export_and_says_why_the_import_is_closed() {
    let mut hud = Hud::mission();
    assert!(
        hud.is_visible("ファイル"),
        "ミッションに FILE ボタンが無い——書き出しに辿り着けない: {:?}",
        hud.texts()
    );
    hud.click("ファイル");
    assert!(
        hud.world()
            .resource::<game_app::dialogs::FrontDialog>()
            .is_open(FrontWindow::File),
        "FILE ボタンを押しても窓が開かない"
    );
    assert!(
        hud.is_visible("設計図を書き出す"),
        "ミッションで書き出しの節が無い"
    );
    assert!(
        hud.is_visible("取り込みはサンドボックスだけ"),
        "ミッションで取り込みを閉じた理由を出していない: {:?}",
        hud.texts()
    );
    assert!(
        hud.find("設計図を取り込む").is_none(),
        "ミッションで取り込みの節が出ている（依頼の初期構成を置き換えてしまう）"
    );
}

// =============================================================================
// 書き出せるか（`the_export_readiness_is_counted_from_the_diagnostics` の置き換え）
// =============================================================================

/// 書き出せるかは左パネルにだけ出し、診断から数える（docs/14 の 14b ⓒ）。
///
/// インスペクタの枠にも同じ見出しが通るので、見出しに混ぜると建物を選んだときにも出る。
/// セーブで省いた値があれば、左パネルの行も FILE の「書き出す」も同じく止まる
#[test]
fn the_export_line_is_on_the_left_only_and_agrees_with_the_export_button() {
    let mut hud = Hud::sandbox();
    assert!(
        hud.is_visible("書き出せます"),
        "左パネルに書き出せるかが出ていない"
    );
    let node = hud.node_of("DBInstance4");
    hud.select(Some(node));
    let inspector = hud
        .panel_fills()
        .into_iter()
        .find(|r| r.max.x >= hud.screen.max.x - 1.0 && r.min.x > 0.0)
        .expect("前提: インスペクタが開いた");
    assert!(
        !hud.is_visible_in("書き出せ", inspector),
        "インスペクタにも書き出せるかが出ている（建物を選ぶたびに出る）"
    );
    hud.select(None);

    hud.world_mut()
        .resource_mut::<IaCState>()
        .omitted
        .push(OmittedForSave {
            logical_id: LogicalId::parse("DBInstance4").expect("論理ID"),
            property: "MasterUserPassword".into(),
            path: None,
            why: Sensitivity::MaySecret,
        });
    hud.settle();
    assert!(
        hud.is_visible("書き出せません（1 件）"),
        "省いた値があるのに、左パネルが書き出せると言っている: {:?}",
        hud.texts()
    );
    // 押せない「書き出す」は、押しても頼まない
    open_export(&mut hud);
    hud.click_exact("書き出す");
    assert!(
        !hud.world().resource::<ExportPathInput>().requested,
        "左パネルは止めているのに、書き出しを頼めた"
    );
}

// =============================================================================
// 保存（`the_failed_save_is_reported_where_you_pressed_it`・
// `the_save_and_load_are_reachable_as_commands` の置き換え）
// =============================================================================

/// 保存は FILE の窓から押せ、結果は押したその場に出る——書けなければ理由を、書けたら置き場を
#[test]
fn the_save_result_is_shown_where_you_pressed_save() {
    // 置き場が無い（試験の既定）——書けずに止まる
    let mut hud = Hud::sandbox();
    hud.open(FrontWindow::File);
    hud.click("盤面を保存");
    assert!(
        hud.world().resource::<SandboxSaveUi>().save_requested,
        "「盤面を保存」を押したのに保存を頼んでいない"
    );
    hud.run(run_save);
    assert!(
        hud.is_visible("保存できませんでした"),
        "保存の失敗を押した場所に出していない: {:?}",
        hud.texts()
    );
    assert!(
        hud.world().resource::<SandboxSaveState>().saved.is_none(),
        "書けていないのに保存地点を進めた"
    );

    // 置き場がある——書けて、その置き場を出す
    let at = scratch("sandbox.ron");
    hud.world_mut()
        .insert_resource(SandboxSaveFile(Some(at.clone())));
    hud.click("盤面を保存");
    hud.run(run_save);
    assert!(at.exists(), "保存先に書いていない");
    assert!(
        hud.is_visible("sandbox.ron"),
        "保存できた置き場を押した場所に出していない: {:?}",
        hud.texts()
    );
}

/// 読み込みも FILE の窓から押せる
#[test]
fn the_load_is_reachable_from_the_file_window() {
    let mut hud = Hud::sandbox();
    hud.open(FrontWindow::File);
    hud.click("盤面を戻す");
    assert!(
        hud.world().resource::<SandboxSaveUi>().load_requested,
        "「盤面を戻す」を押したのに読み込みを頼んでいない"
    );
}

/// 件数の見出しは書き出しの話をしない——見出しはインスペクタの枠にも通る（docs/14 の 14b ⓒ）
#[test]
fn the_diagnostics_heading_never_talks_about_the_export() {
    use game_app::play::diagnostics::{Diagnostic, DiagnosticCode, Scope, heading};
    let blocked = Diagnostic {
        code: DiagnosticCode::ExportBlockedByOmitted,
        scope: Scope::Global,
        message: "試験".into(),
        source: "試験",
    };
    let h = heading(&[&blocked]);
    assert!(!h.is_empty(), "前提: 見出しが出る");
    assert!(
        !h.contains("書き出"),
        "見出しに書き出しの話が入っている: {h}"
    );
}
