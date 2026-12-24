//! 入口とトークン量の欄は、いつも盤面の値から作られている（2026-12-24 UI チェック 32〜34）。
//!
//! 欄に前の値が残ると、次に押した1回で盤面へ書き戻る——捨てたはずの値が戻り、気付けない。

use game_app::dialogs::FrontWindow;
use game_app::persistence::sandbox::SandboxSaveFile;
use game_app::play::design::load::LoadDraft;
use game_app::play::ui::windows::export::ExportPathInput;
use game_app::play::ui::windows::import::{ImportPathInput, run_import, run_recover};
use game_app::play::ui::windows::save::{
    SandboxSaveState, SandboxSaveUi, run_load, run_save, track_unsaved,
};
use sim_core::TokenUsage;

use crate::hud_apply::{field_right_of, field_text_right_of, imported, on_board, overwrite};
use crate::hud_frame::Hud;

/// 入口の量の欄の名前
const RPS: &str = "毎秒のリクエスト数";
/// 需要が入る建物に、初めて量を足すときの確定
const SET: &str = "入力を上乗せ";
/// 入口が在るときの確定
const UPDATE: &str = "入力を更新";

fn scratch(name: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("cloud-universe-hud-inputs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn select(hud: &mut Hud, logical: &str) {
    hud.select(None);
    let node = hud.node_of(logical);
    hud.select(Some(node));
}

/// `Alb1` を選び、入口の欄を開く
fn open_the_entrance(hud: &mut Hud) {
    select(hud, "Alb1");
    if hud.find(RPS).is_none() {
        hud.toggle("想定の入口");
    }
}

fn rps_of(hud: &Hud) -> Option<f64> {
    on_board(hud, hud.node_of("Alb1")).traffic.map(|t| t.rps)
}

fn tokens_of(hud: &Hud) -> Option<TokenUsage> {
    on_board(hud, hud.node_of("Profile1")).tokens
}

fn default_input() -> String {
    TokenUsage::GAME_DEFAULT.input_per_request.to_string()
}

fn unsaved(hud: &mut Hud) -> bool {
    hud.run(track_unsaved);
    hud.world().resource::<SandboxSaveState>().unsaved
}

/// 取り込んだ盤面を保存した直後
fn saved(name: &str) -> Hud {
    let mut hud = imported();
    let at = scratch(&format!("{name}.ron"));
    hud.world_mut().insert_resource(SandboxSaveFile(Some(at)));
    hud.world_mut()
        .resource_mut::<SandboxSaveUi>()
        .save_requested = true;
    hud.run(run_save);
    assert!(!unsaved(&mut hud), "前提: 保存した直後");
    hud
}

/// 盤面を丸ごと置き換える3つの道
#[derive(Debug, Clone, Copy)]
enum Route {
    Load,
    Import,
    Recover,
}

const ROUTES: [Route; 3] = [Route::Load, Route::Import, Route::Recover];

/// 「保存せずに…」と答えて、保存したときと同じ盤面へ置き換える
fn discard_and_replace(hud: &mut Hud, route: Route) {
    hud.run(track_unsaved);
    hud.open(FrontWindow::File);
    fn go(hud: &mut Hud, route: Route) {
        match route {
            Route::Load => hud.run(run_load),
            Route::Import => hud.run(run_import),
            Route::Recover => hud.run(run_recover),
        }
    }
    let yes = match route {
        Route::Load => {
            hud.world_mut()
                .resource_mut::<SandboxSaveUi>()
                .load_requested = true;
            "保存せずに読み込む"
        }
        Route::Import => {
            let path = scratch(&format!("{:?}.json", std::thread::current().id()));
            std::fs::write(&path, crate::hud_inspector::TEMPLATE).unwrap();
            hud.world_mut().resource_mut::<ImportPathInput>().requested = Some(path);
            "保存せずに取り込む"
        }
        Route::Recover => {
            hud.world_mut()
                .resource_mut::<ExportPathInput>()
                .recover_requested = true;
            "保存せずに読み直す"
        }
    };
    go(hud, route);
    if hud.find(yes).is_some() {
        hud.click(yes);
        go(hud, route);
    }
    hud.world_mut()
        .resource_mut::<game_app::dialogs::FrontDialog>()
        .close();
    hud.settle();
}

/// 需要が入る建物では、そう言う。押すボタンも、足すことが分かる字（docs/61 §3.4）。
///
/// 「入口に設定していません」と「入口にする」だけだと、もう入口なのに、そうでないように読める。
#[test]
fn a_building_that_takes_the_demand_says_so_and_offers_to_add_to_it() {
    let mut hud = imported();
    let peak = hud.world().resource::<game_app::content::MissionRes>();
    let peak = peak.0.demand.iter().map(|d| d.rps).fold(0.0, f64::max);
    open_the_entrance(&mut hud);
    hud.must_show(&format!(
        "シナリオの需要がここに入ります（最大 {peak}件/秒）"
    ));
    let none = "入口に設定していません";
    assert!(hud.find(none).is_none(), "{:?}", hud.texts());
    assert!(hud.find("入口にする").is_none());

    let field = field_right_of(&hud, RPS);
    overwrite(&mut hud, field, "77");
    hud.click_exact(SET);
    assert_eq!(rps_of(&hud), Some(77.0));
    // 需要と、足したぶんを別々に言う
    hud.must_show(&format!(
        "シナリオの需要がここに入ります（最大 {peak}件/秒）"
    ));
    hud.must_show("上乗せ: 77件/秒");
    hud.must_show(UPDATE);
    // 足したぶんを外しても入口のままなので、「入口の設定を解除」とは言わない
    assert!(hud.find("入口の設定を解除").is_none());
    hud.click_exact("上乗せを解除");
    assert_eq!(rps_of(&hud), None);
    hud.must_show(SET);
}

/// 需要が来ない建物は、いままでどおり「入口にする」。CDN を足すと、LB もこちらに変わる
#[test]
fn a_building_without_the_demand_still_offers_to_become_an_entrance() {
    let mut hud = imported();
    hud.world_mut()
        .resource_mut::<game_app::play::design::city::CityGraph>()
        .graph
        .add_node(sim_core::ServiceRef::new("cloudfront", "basic"));
    open_the_entrance(&mut hud);
    assert!(!hud.texts().iter().any(|t| t.contains("需要がここに")));
    hud.must_show("入口に設定していません");
    let field = field_right_of(&hud, RPS);
    overwrite(&mut hud, field, "77");
    hud.click_exact("入口にする");
    hud.must_show("基本の入力: 77件/秒");
    hud.must_show("入口の設定を解除");
}

/// 置き換えた後の入口の欄は、新しい盤面の値——前に決めた値は残らない
#[test]
fn replacing_the_board_refreshes_the_entrance_field() {
    for route in ROUTES {
        let mut hud = saved(&format!("rps-{route:?}"));
        open_the_entrance(&mut hud);
        let field = field_right_of(&hud, RPS);
        overwrite(&mut hud, field, "77");
        hud.click_exact(SET);
        assert_eq!(rps_of(&hud), Some(77.0), "前提: 77 が入った");

        discard_and_replace(&mut hud, route);
        assert_eq!(rps_of(&hud), None, "前提: {route:?} で盤面が戻った");
        open_the_entrance(&mut hud);
        assert_eq!(
            field_text_right_of(&hud, RPS),
            "",
            "{route:?}: 捨てた値が欄に残っている"
        );
    }
}

/// 置き換えた後のトークン量も同じ。欄を移るだけで前の値が入ることもない
#[test]
fn replacing_the_board_refreshes_the_token_fields() {
    for route in ROUTES {
        let mut hud = saved(&format!("tokens-{route:?}"));
        select(&mut hud, "Profile1");
        let field = field_right_of(&hud, "入力");
        overwrite(&mut hud, field, "900");
        hud.click_exact("決定");
        assert_eq!(tokens_of(&hud).map(|t| t.input_per_request), Some(900.0));

        discard_and_replace(&mut hud, route);
        assert_eq!(tokens_of(&hud), None, "前提: {route:?} で盤面が戻った");
        select(&mut hud, "Profile1");
        assert_eq!(
            field_text_right_of(&hud, "入力"),
            default_input(),
            "{route:?}: 捨てた値が欄に残っている"
        );
        for name in ["入力", "出力"] {
            let at = field_right_of(&hud, name).center();
            hud.click_at(at);
        }
        assert_eq!(
            tokens_of(&hud),
            None,
            "{route:?}: 欄を移っただけで値が入った"
        );
    }
}

/// 確定していない字も、置き換えた盤面へは持ち込まない（盤面の値が前後で同じでも）
#[test]
fn text_that_was_never_applied_does_not_survive_a_replacement() {
    for route in ROUTES {
        let mut hud = saved(&format!("typed-{route:?}"));
        open_the_entrance(&mut hud);
        let field = field_right_of(&hud, RPS);
        overwrite(&mut hud, field, "55");
        assert_eq!(field_text_right_of(&hud, RPS), "55", "前提: 打ちかけ");
        discard_and_replace(&mut hud, route);
        open_the_entrance(&mut hud);
        assert_eq!(
            field_text_right_of(&hud, RPS),
            "",
            "{route:?}: 打ちかけの字が残っている"
        );
    }
}

/// ⚡ の窓で `Alb1` の量を `text` にして適用する
fn apply_from_the_load_window(hud: &mut Hud, text: &str) {
    let alb = hud.node_of("Alb1");
    hud.click("⚡");
    {
        let mut draft = hud.world_mut().resource_mut::<LoadDraft>();
        let entry = draft
            .entries
            .iter_mut()
            .find(|(id, _)| *id == alb)
            .expect("前提: ⚡ に Alb1 の行がある");
        entry.1 = text.into();
    }
    hud.click_exact("まとめて適用");
}

/// ⚡ で変えた量は、開いたままの右パネルの欄にも出る——古い数字のまま押すと、⚡ の変更が戻る
#[test]
fn the_load_window_updates_the_field_on_the_right() {
    let mut hud = imported();
    open_the_entrance(&mut hud);
    let field = field_right_of(&hud, RPS);
    overwrite(&mut hud, field, "77");
    hud.click_exact(SET);

    apply_from_the_load_window(&mut hud, "123");
    assert_eq!(rps_of(&hud), Some(123.0), "前提: ⚡ で 123 になった");
    assert_eq!(field_text_right_of(&hud, RPS), "123", "欄だけ古い");
    hud.click_exact(UPDATE);
    assert_eq!(rps_of(&hud), Some(123.0), "押しただけで前の値に戻った");

    apply_from_the_load_window(&mut hud, "");
    assert_eq!(rps_of(&hud), None, "前提: ⚡ で入口を外した");
    assert_eq!(field_text_right_of(&hud, RPS), "", "外したのに数字が残る");
}

/// 打っている途中の字は、描き直しても消えない
#[test]
fn typing_is_not_interrupted() {
    let mut hud = imported();
    open_the_entrance(&mut hud);
    let field = field_right_of(&hud, RPS);
    overwrite(&mut hud, field, "12");
    hud.settle();
    assert_eq!(field_text_right_of(&hud, RPS), "12");
}

/// トークン量は、数字を変えずに欄を移るだけなら何も決めない——未保存にもならない
#[test]
fn moving_between_the_token_fields_changes_nothing() {
    let mut hud = saved("focus");
    select(&mut hud, "Profile1");
    for name in ["入力", "出力", "入力"] {
        let at = field_right_of(&hud, name).center();
        hud.click_at(at);
    }
    assert_eq!(tokens_of(&hud), None, "触っただけで値が入った");
    assert!(!unsaved(&mut hud), "触っただけで未保存になった");

    // 数字を変えたら、欄を移った所で決まる
    let field = field_right_of(&hud, "入力");
    overwrite(&mut hud, field, "900");
    let next = field_right_of(&hud, "出力").center();
    hud.click_at(next);
    assert_eq!(tokens_of(&hud).map(|t| t.input_per_request), Some(900.0));
    assert!(unsaved(&mut hud));
}

/// 初期値と同じ数でも、「決定」を押せば自分で決めた値になる（初期値が変わっても動かない）
#[test]
fn the_button_can_fix_the_default_numbers() {
    let mut hud = imported();
    select(&mut hud, "Profile1");
    hud.click_exact("決定");
    assert_eq!(tokens_of(&hud), Some(TokenUsage::GAME_DEFAULT));
}
