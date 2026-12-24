//! 止まっているときの窓が、理由・いまの状態・次にすることを分けて言うこと（2026-12-24 UI チェック 02）。

use crate::hud_frame::Hud;
use game_app::play::design::city::{CityGraph, sync_sim_graph};
use game_app::play::simulation::alarm::CauseKind;
use game_app::play::simulation::run::{SimRes, tick_sim};

fn sim(hud: &Hud) -> &SimRes {
    hud.world().resource::<SimRes>()
}

fn says(hud: &Hud, text: &str) -> bool {
    hud.texts().iter().any(|t| t == text)
}

fn skip_to(hud: &mut Hud, t_min: u32) {
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(t_min);
    hud.run(tick_sim);
}

fn run_until_the_alarm(hud: &mut Hud, want: CauseKind) {
    hud.click("▶ 実行");
    skip_to(hud, 100_000);
    assert_eq!(sim(hud).alarm_kind, Some(want), "前提: 警報で止まった");
}

/// 種類が `service` の建物すべての門を開け閉めし、本番と同じく走行中のシムへも渡す
fn set_gates(hud: &mut Hud, service: &str, open: bool) {
    use bevy::prelude::{Res, ResMut};
    let mut city = hud.world_mut().resource_mut::<CityGraph>();
    let ids: Vec<_> = city
        .graph
        .nodes()
        .iter()
        .filter(|n| n.service.service == service)
        .map(|n| n.id)
        .collect();
    assert!(!ids.is_empty(), "前提: {service} がある");
    for id in ids {
        city.graph.set_gate(id, open);
    }
    hud.run(|city: Res<CityGraph>, mut sim: Option<ResMut<SimRes>>| {
        sync_sim_graph(&city, sim.as_deref_mut());
    });
    hud.settle();
}

/// 手で止めただけなら警報と言わない
#[test]
fn a_manual_pause_is_not_an_alarm() {
    let mut hud = Hud::mission();
    hud.click("▶ 実行");
    hud.click("∥ 一時停止");
    assert!(sim(&hud).paused, "前提: 止まった");
    assert!(says(&hud, "一時停止中"), "{:?}", hud.texts());
    assert!(!says(&hud, "警報"), "手で止めただけなのに警報と出ている");
}

/// 門を開けた後に「閉じています」と「開いています」を同時に言わない。再開した後の手動停止にも残さない
#[test]
fn opening_the_gates_leaves_no_contradiction() {
    let mut hud = Hud::mission();
    set_gates(&mut hud, "ec2", false);
    run_until_the_alarm(&mut hud, CauseKind::GateClosed);
    hud.must_show("停止した理由");
    hud.must_show("閉じている門: 2か所");

    set_gates(&mut hud, "ec2", true);
    hud.must_show("すべて開きました");
    let still: Vec<String> = hud
        .texts()
        .into_iter()
        .filter(|t| t.contains("門が閉じています") || t.contains("バー）が閉じています"))
        .collect();
    assert!(still.is_empty(), "開けたのに閉じていると言う: {still:?}");
    // 直しても、再開するまで結果は分からない
    hud.must_show("結果を確認");

    hud.click("▶ 再開");
    skip_to(&mut hud, 200);
    hud.click("∥ 一時停止");
    assert!(says(&hud, "一時停止中"), "{:?}", hud.texts());
    assert!(!says(&hud, "警報"), "前の警報が、手で止めた窓に残っている");
}

/// 処理が追いつかないときは、この依頼でできる操作を言う
#[test]
fn an_overload_says_what_to_do_in_this_mission() {
    let mut hud = Hud::mission();
    run_until_the_alarm(&mut hud, CauseKind::Overloaded);
    hud.must_show("左の一覧から Amazon EC2 を追加し、前後の建物と線でつなぎます");
    assert!(
        hud.find("左クリックで容量").is_none(),
        "どこを押すのか分からない案内が残っている"
    );
}

/// 作れない設定で止まっているときは、再開を勧めない（再開しても同じところで止まる）
#[test]
fn an_impossible_setting_is_not_a_pause() {
    let mut hud = Hud::sandbox();
    hud.click("▶ 実行");
    {
        let mut sim = hud.world_mut().resource_mut::<SimRes>();
        sim.paused = true;
        sim.config_problems = vec!["予約の合計が上限を超えています".into()];
    }
    hud.settle();
    assert!(says(&hud, "実行できません"), "{:?}", hud.texts());
    assert!(!says(&hud, "一時停止中"));
    assert!(!says(&hud, "警報"));
}
