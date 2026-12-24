//! ミッション中の左パネル（2026-12-24 UI チェック 6・10）——依頼 → 達成条件 → 現在の問題 →
//! 建物の一覧 → 書き出しに関する注意、の順に読めること。

use crate::hud_frame::Hud;
use game_app::play::design::city::CityGraph;
use game_app::play::simulation::observed::{self, Observed};
use game_app::play::simulation::run::{SimRes, tick_sim};

const TITLE: &str = "夜間にアクセスが集中する通販サイト";
const DB_LINE: &str = "DBInstance4 は DB subnet group を指していません";
const AWS_NOTE: &str = "AWS で使うときの注意 1件";
const GOAL_PROBLEM: &str = "達成条件を満たせません 1件";

/// DB へ向かう線を1本切る（達成を妨げる問題を1件作る）
fn cut_a_line_to_the_db(hud: &mut Hud) {
    let mut city = hud.world_mut().resource_mut::<CityGraph>();
    let db = (city.graph.nodes().iter())
        .find(|n| n.service.service == "rds")
        .expect("前提: RDS がある")
        .id;
    let from = (city.graph.edges().iter())
        .find(|(_, to)| *to == db)
        .expect("前提: DB への線がある")
        .0;
    city.graph.disconnect(from, db);
    hud.settle();
}

fn says(hud: &Hud, text: &str) -> bool {
    hud.texts().iter().any(|t| t == text)
}

/// 見えている字の上端。見えていなければ落とす
fn top_of(hud: &Hud, text: &str) -> f32 {
    assert!(
        hud.is_visible(text),
        "「{text}」が見えない: {:?}",
        hud.texts()
    );
    (hud.drawn().iter())
        .filter(|d| d.text.contains(text) && d.rect.min.x < 320.0)
        .map(|d| d.rect.min.y)
        .fold(f32::MAX, f32::min)
}

/// 依頼・達成条件・現在の問題・建物の一覧・書き出しの順に並ぶ
#[test]
fn a_mission_reads_from_the_request_to_the_export() {
    let mut hud = Hud::mission();
    cut_a_line_to_the_db(&mut hud);
    let order = [
        TITLE,
        "達成条件",
        "データベースを通らず終わるリクエストが0件",
        GOAL_PROBLEM,
        "サービス",
        "ファイルに書き出せます",
        AWS_NOTE,
    ];
    let at: Vec<f32> = order.iter().map(|t| top_of(&hud, t)).collect();
    assert!(
        at.is_sorted_by(|a, b| a < b),
        "並びが違う: {:?}",
        order.iter().zip(&at).collect::<Vec<_>>()
    );
    // 道具の並び（ファイル・検索など）は書き出しの注意のそば
    let file = top_of(&hud, "ファイル");
    assert!(top_of(&hud, "サービス") < file && file < top_of(&hud, AWS_NOTE));

    // 一覧を下まで送っても、依頼・達成条件・問題・書き出しは残る
    hud.scroll(egui_pos(150.0, 600.0), -5000.0);
    for text in [
        TITLE,
        "達成条件",
        GOAL_PROBLEM,
        "ファイルに書き出せます",
        AWS_NOTE,
    ] {
        assert!(
            hud.is_visible(text),
            "「{text}」が送られて消えた: {:?}",
            hud.texts()
        );
    }
}

fn egui_pos(x: f32, y: f32) -> bevy_egui::egui::Pos2 {
    bevy_egui::egui::pos2(x, y)
}

/// AWS で使うときだけの注意は、ミッションでは件数だけを出し、開くと中身が読める。
/// 達成を妨げる問題は畳まない
#[test]
fn a_note_for_real_aws_does_not_stand_in_front_of_the_request() {
    let mut hud = Hud::mission();
    assert!(
        !hud.is_visible(DB_LINE),
        "始めた人に、書き出しの問題を先に見せている"
    );
    hud.toggle(AWS_NOTE);
    assert!(
        hud.is_visible(DB_LINE),
        "開いても中身が出ない: {:?}",
        hud.texts()
    );

    cut_a_line_to_the_db(&mut hud);
    assert!(hud.is_visible(GOAL_PROBLEM));
    assert!(
        hud.is_visible("データベース") || hud.is_visible("DB"),
        "達成を妨げる問題の中身が畳まれている"
    );

    // サンドボックスは実物の設計が目的なので、最初から開いている
    let hud = Hud::sandbox();
    assert!(
        hud.is_visible(DB_LINE),
        "サンドボックスで注意の中身が隠れた"
    );
}

/// 低い画面では依頼と達成条件もいっしょに送る——固定すると、建物の一覧が潰れて選べない
#[test]
fn a_short_screen_still_reaches_the_buildings() {
    let mut hud = Hud::mission_sized(1280.0, 420.0);
    cut_a_line_to_the_db(&mut hud);
    assert!(hud.is_visible(GOAL_PROBLEM), "問題の見出しが見えない");
    hud.scroll(egui_pos(150.0, 220.0), -120.0);
    let list = (hud.drawn().into_iter())
        .find(|d| d.text == TITLE || d.text == "サービス" || d.text == "需要")
        .expect("一覧が描かれている");
    assert!(
        list.clip.height() >= 80.0,
        "送れる欄が {}px しか無い",
        list.clip.height()
    );
    for _ in 0..60 {
        if hud.is_visible("Amazon SQS") {
            return;
        }
        hud.scroll(egui_pos(150.0, 220.0), -60.0);
    }
    panic!("建物の一覧まで送れない: {:?}", hud.texts());
}

fn tick(hud: &mut Hud, t_min: u32) {
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(t_min);
    hud.run(tick_sim);
}

/// 走っていないのに数字を出さない（`the_observed_panel_asks_the_sim_state_not_just_the_option` の置き換え）
/// ——設定の誤りで1度も計算していないのに「可用性 100%」と緑で出ていたことがある
#[test]
fn numbers_appear_only_after_something_was_calculated() {
    for make in [
        Hud::mission_sized as fn(f32, f32) -> Hud,
        Hud::sandbox_sized,
    ] {
        let mut hud = make(1600.0, 2400.0);
        assert!(hud.find("可用性 ").is_none(), "走らせる前に数字が出ている");

        // 前の計算の残りが在っても、止まっているあいだは出さない
        hud.click("▶ 実行");
        tick(&mut hud, 30);
        {
            let mut sim = hud.world_mut().resource_mut::<SimRes>();
            sim.config_problems = vec!["予約の合計が枠を超えています（試験）".into()];
        }
        hud.settle();
        hud.must_show("構成エラー: 予約の合計が枠を超えています（試験）");
        for number in ["可用性 ", "料金の内訳", "累計 $"] {
            assert!(
                hud.find(number).is_none(),
                "計算していないのに「{number}」が出ている: {:?}",
                hud.texts()
            );
        }
    }
    let mut hud = Hud::mission();
    hud.must_show("走らせていません");
    hud.click("▶ 実行");
    hud.world_mut().resource_mut::<SimRes>().config_problems = vec!["試験".into()];
    hud.settle();
    hud.must_show("設定の誤りで走っていません");
}

/// 走行中の数字は `observed` の言い方で出る（`the_observed_lines_come_from_the_pure_functions` の置き換え）
#[test]
fn the_running_numbers_are_worded_in_one_place() {
    for sandbox in [false, true] {
        let mut hud = if sandbox {
            Hud::sandbox_sized(1600.0, 2400.0)
        } else {
            Hud::mission_sized(1600.0, 2400.0)
        };
        hud.click("▶ 実行");
        tick(&mut hud, 30);
        {
            let mut sim = hud.world_mut().resource_mut::<SimRes>();
            sim.paused = true;
            let last = sim.last.as_mut().expect("前提: 計算した");
            (last.backlog_total, last.backlog_settled) = (250.0, 150.0);
        }
        hud.settle();
        let clear = (hud.world())
            .resource::<game_app::content::MissionRes>()
            .0
            .clear
            .clone();
        let sim = hud.world().resource::<SimRes>();
        let o = Observed::of(&sim.sim.summary(), sim.last.as_ref());
        let lines = if sandbox {
            vec![observed::availability_only(&o), observed::latency_only(&o)]
        } else {
            vec![
                observed::availability_line(&o, clear.availability_pct),
                observed::latency_line(&o, clear.p95_ms),
            ]
        };
        for line in lines.into_iter().chain(observed::backlog_line(&o)) {
            assert!(says(&hud, &line), "「{line}」が無い: {:?}", hud.texts());
        }
        assert!(says(&hud, "料金の内訳"), "{:?}", hud.texts());
        assert!(says(&hud, "今回の予測結果"), "{:?}", hud.texts());
    }
}

/// 料金は、使った額・予算・終了時の見込みを別々に言う（UI チェック 09）
#[test]
fn the_cost_tells_the_spent_from_the_forecast() {
    let mut hud = Hud::mission_sized(1600.0, 2400.0);
    hud.click("▶ 実行");
    tick(&mut hud, 30);
    hud.world_mut().resource_mut::<SimRes>().paused = true;
    hud.settle();
    let budget = hud
        .world()
        .resource::<game_app::content::MissionRes>()
        .0
        .clear
        .budget_usd;
    hud.must_show("料金 累計 $");
    hud.must_show(&format!("／ 予算 ${budget:.2}"));
    hud.must_show("終了時の見込み 約$");
    // 予算を小さくすると、もう超えたことだけを言う
    (hud.world_mut())
        .resource_mut::<game_app::content::MissionRes>()
        .0
        .clear
        .budget_usd = 0.0001;
    hud.settle();
    hud.must_show("予算を超えました");
    for old in ["landing", "heading over", "OVER BUDGET", "cost $"] {
        assert!(hud.find(old).is_none(), "英語の「{old}」が残っている");
    }
}

/// 同じ重さの診断は、どの場所でも同じ色で出る（docs/24 §8）
#[test]
fn a_diagnostic_has_the_same_color_wherever_it_stands() {
    use game_app::play::diagnostics::Severity;
    use game_app::play::diagnostics::style::DiagnosticStyle;
    let DiagnosticStyle::Colored(affects) = DiagnosticStyle::of(Severity::Affects) else {
        panic!("前提: Affects は色を持つ");
    };
    let mut hud = Hud::sandbox();
    cut_a_line_to_the_db(&mut hud);
    let db = hud.node_of("DBInstance4");
    hud.select(Some(db));
    let of = |text: &str| -> Vec<_> {
        (hud.drawn().into_iter())
            .filter(|d| d.text.contains(text))
            .map(|d| d.color)
            .collect()
    };
    assert_eq!(
        of(DB_LINE),
        [affects; 2],
        "書き出しのそばとインスペクタで色が違う"
    );
    assert!(
        !of("達成条件は満たせません").is_empty(),
        "前提: 先頭の枠に1件ある"
    );
    assert!(of("達成条件は満たせません").iter().all(|c| *c == affects));
}
