//! 結果の窓が、何が足りないか・前よりどうなったか・次に何を見るかを言うこと（2026-12-24 UI チェック 03）。

use crate::hud_frame::Hud;
use game_app::play::design::city::CityGraph;
use game_app::play::simulation::result::{conditions, next_step};
use game_app::play::simulation::run::{SimRes, tick_sim};
use sim_core::SimSummary;
use sim_core::{Mission, ServiceRef};

fn summary(hud: &Hud) -> SimSummary {
    hud.world().resource::<SimRes>().sim.summary()
}

/// 最後まで走らせる（警報で1回止まったら再開する）
fn finish(hud: &mut Hud) {
    hud.click("▶ 実行");
    for _ in 0..2 {
        let mut sim = hud.world_mut().resource_mut::<SimRes>();
        sim.paused = false;
        sim.skip_to = Some(100_000);
        hud.run(tick_sim);
    }
    assert!(
        hud.world().resource::<SimRes>().outcome.is_some(),
        "前提: 走り終えた"
    );
    // 窓の大きさが決まるまで待つ（中身の高さに合わせて数フレームかけて動く）
    hud.settle();
    hud.settle();
}

/// 依頼で許された EC2 を1棟足し、ALB と RDS につなぐ
fn add_an_ec2(hud: &mut Hud) {
    let mut city = hud.world_mut().resource_mut::<CityGraph>();
    let of = |city: &CityGraph, s: &str| {
        city.graph
            .nodes()
            .iter()
            .find(|n| n.service.service == s)
            .map(|n| n.id)
            .unwrap()
    };
    let (alb, rds) = (of(&city, "alb"), of(&city, "rds"));
    let new = city.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
    city.pos.insert(new, (1, 1));
    city.graph.connect(alb, new);
    city.graph.connect(new, rds);
    city.change_count += 3;
    hud.settle();
}

fn mission(file: &str) -> Mission {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/missions")
        .join(file);
    Mission::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// 未達を先に、実績と目標を同じ行に出す
#[test]
fn the_unmet_conditions_come_first_with_the_target() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    let sum = summary(&hud);
    hud.must_show("実行結果");
    let p95 = hud.must_show(&format!("実績 {:.0}ms ／ 目標 250ms以下", sum.p95_ms));
    let cost = hud.must_show(&format!(
        "実績 ${:.2} ／ 予算 $50.00以内",
        sum.total_cost_usd
    ));
    assert!(p95.rect.top() < cost.rect.top(), "達成した行が先に出ている");
    hud.must_show("次は、負荷が高い建物を");
    assert!(
        hud.find("前回との比較").is_none(),
        "1回目なのに前回との差を出している"
    );
}

/// 2回目は、同じ依頼の前回との差を出す
#[test]
fn the_second_run_is_compared_with_the_first() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    let before = summary(&hud);
    hud.click("設計へ戻る（SPACE）");
    add_an_ec2(&mut hud);
    finish(&mut hud);
    let now = summary(&hud);
    assert!(
        now.availability_pct > before.availability_pct,
        "前提: 改善した"
    );
    hud.must_show("前回との比較");
    hud.must_show(&format!(
        "可用性 {:.2}% → {:.2}%（",
        before.availability_pct, now.availability_pct
    ));
    hud.must_show("ポイント改善）");
    hud.must_show(&format!(
        "料金 ${:.2} → ${:.2}（",
        before.total_cost_usd, now.total_cost_usd
    ));
    hud.must_show("増加）");
    hud.must_show("変更 0回 → 3回");
}

/// 途中でやめた回は前回に数えない——最後まで走った回どうしを比べ続ける
#[test]
fn an_aborted_run_is_not_the_previous_run() {
    let mut hud = Hud::mission();
    hud.click("▶ 実行");
    hud.click("実行を終えて設計へ");
    finish(&mut hud);
    assert!(
        hud.find("前回との比較").is_none(),
        "途中でやめた回と比べている"
    );
    hud.click("設計へ戻る（SPACE）");
    hud.click("▶ 実行");
    hud.click("実行を終えて設計へ");
    finish(&mut hud);
    assert!(
        hud.find("前回との比較").is_some(),
        "途中でやめた回が、前に走り終えた回を消した"
    );
}

/// 達成したときも、★を増やす目安を残す
#[test]
fn a_cleared_run_says_how_to_earn_more_stars() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    hud.world_mut().resource_mut::<CityGraph>().change_count = 4;
    {
        let mut sim = hud.world_mut().resource_mut::<SimRes>();
        let ev = sim.outcome.as_mut().unwrap();
        ev.cleared = true;
        ev.stars = 2;
    }
    hud.settle();
    hud.must_show("達成  ★★");
    hud.must_show("変更 4回（★3つは 3回まで）");
}

/// 同じ種類の建物が並んでも、どれの料金か分かる
#[test]
fn the_cost_rows_name_each_building() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    let rows: Vec<String> = hud
        .texts()
        .into_iter()
        .filter(|t| t.contains("（ec2 t3.micro）"))
        .collect();
    let mut unique = rows.clone();
    unique.sort();
    unique.dedup();
    assert!(
        unique.len() >= 2,
        "2棟の EC2 が同じ名前で出ている: {rows:?}"
    );
}

/// 低い画面でも、戻るボタンが画面の中にある
#[test]
fn the_way_back_stays_on_a_small_screen() {
    let mut hud = Hud::mission();
    hud.screen = bevy_egui::egui::Rect::from_min_size(
        bevy_egui::egui::Pos2::ZERO,
        bevy_egui::egui::vec2(1280.0, 720.0),
    );
    finish(&mut hud);
    hud.click("設計へ戻る（SPACE）");
    add_an_ec2(&mut hud);
    finish(&mut hud);
    assert!(
        hud.is_visible("設計へ戻る（SPACE）"),
        "戻るボタンが画面の外"
    );
    assert!(hud.is_visible("実行結果"), "見出しが画面の外");
}

/// その依頼が求めていない条件は並べない——求めていないのに「達成」と出ると、できたと誤解する
#[test]
fn conditions_the_mission_does_not_ask_for_are_left_out() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    let sum = summary(&hud);
    let rows = |file: &str| -> Vec<String> {
        let m = mission(file);
        let ev = sim_core::evaluate(&sum, &m.clear, m.par_changes, 0);
        conditions(&ev, &sum, &m.clear)
            .into_iter()
            .map(|c| c.text)
            .collect()
    };
    let has = |rows: &[String], word: &str| rows.iter().any(|r| r.contains(word));
    let (m1, m3, m4) = (
        rows("mission01.ron"),
        rows("mission03.ron"),
        rows("mission04.ron"),
    );
    assert!(has(&m1, "データベース") && !has(&m1, "処理待ち"), "{m1:?}");
    assert!(!has(&m3, "データベース") && !has(&m3, "処理待ち"), "{m3:?}");
    assert!(has(&m4, "処理待ち") && !has(&m4, "データベース"), "{m4:?}");
}

/// 四捨五入で目標と同じ数字になっても、未達の行が達成に見えない
#[test]
fn a_near_miss_does_not_look_like_a_hit() {
    let mut hud = Hud::mission();
    finish(&mut hud);
    let mut sum = summary(&hud);
    let m = mission("mission01.ron");
    sum.p95_ms = 250.2;
    sum.availability_pct = 98.998;
    let ev = sim_core::evaluate(&sum, &m.clear, m.par_changes, 0);
    let rows = conditions(&ev, &sum, &m.clear);
    let all: Vec<_> = rows.iter().map(|c| c.text.as_str()).collect();
    assert!(all.iter().any(|t| t.contains("実績 250.2")), "{all:?}");
    assert!(
        !all.iter().any(|t| t.contains("実績 250ms ")),
        "未達なのに目標と同じ数字: {all:?}"
    );
    assert!(
        !all.iter().any(|t| t.contains("実績 99.00%")),
        "未達なのに目標と同じ数字: {all:?}"
    );
}

/// 次に見る場所は、足りないものに合わせる
#[test]
fn the_next_step_follows_what_is_missing() {
    let ok = sim_core::Evaluation {
        cleared: false,
        budget_ok: true,
        p95_ok: true,
        availability_ok: true,
        queues_ok: true,
        db_path_ok: true,
        stars: 0,
    };
    let say = |ev: sim_core::Evaluation| next_step(&ev).unwrap_or_default();
    let missing = [
        say(sim_core::Evaluation {
            p95_ok: false,
            ..ok.clone()
        }),
        say(sim_core::Evaluation {
            budget_ok: false,
            ..ok.clone()
        }),
        say(sim_core::Evaluation {
            queues_ok: false,
            ..ok.clone()
        }),
        say(sim_core::Evaluation {
            db_path_ok: false,
            ..ok.clone()
        }),
    ];
    let mut unique = missing.to_vec();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        unique.len(),
        missing.len(),
        "同じ案内になっている: {missing:?}"
    );
    assert!(
        next_step(&sim_core::Evaluation {
            cleared: true,
            ..ok
        })
        .is_none(),
        "達成したのに次の宿題を出している"
    );
}
