//! 処理能力の窓が、設定値と計算した値を混ぜない（2026-12-24 UI チェック 24）。
//!
//! 設定値（倍率を掛ける前）から余力を作り、負荷は計算した値（掛けた後）から出していたので、
//! 同じ建物に「余力 75%」と「高負荷 125%」が並んでいた。

use game_app::play::design::city::CityGraph;
use game_app::play::design::load::LoadCurve;
use game_app::play::simulation::run::{SimRes, tick_sim};
use game_app::play::ui::windows::capacity::CapacityWindow;
use sim_core::{LoadScale, NodeId, TrafficSource};

use crate::hud_frame::Hud;

/// S3 の処理上限（`assets/catalog.ron` の `standard`）
const LIMIT: f64 = 800.0;

fn set_rps(hud: &mut Hud, id: NodeId, rps: f64) {
    hud.world_mut()
        .resource_mut::<CityGraph>()
        .graph
        .set_traffic(id, Some(TrafficSource { rps }));
}

/// どこにもつながない S3 を1つ置き、毎秒 `rps` を入れ、総覧を開く
fn board(rps: f64, factor: f64) -> (Hud, NodeId) {
    let mut hud = Hud::sandbox_sized(1600.0, 1200.0);
    let id = {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        let id = city
            .graph
            .add_node(sim_core::ServiceRef::new("s3", "standard"));
        city.pos.insert(id, (0, 0));
        id
    };
    set_rps(&mut hud, id, rps);
    hud.world_mut().resource_mut::<LoadCurve>().0 = LoadScale::new(vec![(0, factor)]).unwrap();
    hud.world_mut().resource_mut::<CapacityWindow>().open = true;
    hud.settle();
    (hud, id)
}

/// 計算を進めて止める
fn run(hud: &mut Hud) {
    hud.click("▶ 実行");
    hud.world_mut().resource_mut::<SimRes>().skip_to = Some(10);
    hud.run(tick_sim);
    hud.world_mut().resource_mut::<SimRes>().paused = true;
    hud.settle();
}

fn says(hud: &Hud, what: &str) -> bool {
    hud.texts().iter().any(|t| t.contains(what))
}

/// 手で量を入れた建物が無くても、「入口が無い」とは言わない——需要が入る建物は別に在る
#[test]
fn without_hand_set_inputs_it_still_says_where_the_demand_enters() {
    let mut hud = Hud::sandbox_sized(1600.0, 1200.0);
    hud.world_mut().resource_mut::<CapacityWindow>().open = true;
    hud.settle();
    assert!(!says(&hud, "入口はまだ"), "{:?}", hud.texts());
    hud.must_show(
        "入力を上乗せした建物はありません（シナリオの需要は、盤面の「入口」の印の所に入ります）",
    );
}

/// 走らせる前は設定値だけ——倍率の掛かっていない数から「余力」を言わない
#[test]
fn before_running_it_shows_the_setting_and_the_limit() {
    let (hud, _) = board(200.0, 5.0);
    hud.must_show("基本の入力 200件/秒 ／ 処理上限 800件/秒");
    assert!(!says(&hud, "余力"), "{:?}", hud.texts());
}

/// 倍率で上限を超えたら、入力・上限・超えた量が同じ計算の値でそろう
#[test]
fn a_multiplied_input_is_compared_with_the_limit_it_met() {
    let (mut hud, id) = board(200.0, 5.0);
    run(&mut hud);
    hud.must_show("基本の入力 200件/秒 × 5倍 → 入力 1,000件/秒");
    hud.must_show("処理上限 800件/秒 ・ 建物の負荷 上限の125%（25%オーバー）");
    hud.must_show("入力が処理上限を毎秒200件超えています");
    assert!(!says(&hud, "余力"), "{:?}", hud.texts());
    let r = hud.world().resource::<SimRes>().last.clone().unwrap();
    let e = r.entry_flows.iter().find(|e| e.node == id).unwrap();
    assert_eq!((e.rps, e.limit_rps), (1000.0, LIMIT));
}

/// 倍率が無ければ掛け算は出さず、超えていなければ警告も出さない
#[test]
fn an_input_within_the_limit_raises_no_warning() {
    let (mut hud, _) = board(200.0, 1.0);
    run(&mut hud);
    hud.must_show("入力 200件/秒");
    hud.must_show("処理上限 800件/秒 ・ 建物の負荷 25%");
    assert!(!says(&hud, "超えています"), "{:?}", hud.texts());
    assert!(!says(&hud, "倍 →"), "{:?}", hud.texts());
}

/// 計算した後に設定を変えたら、まだ計算に入っていないと言う——古い計算の値を、
/// 新しい設定の結果のように見せない
#[test]
fn a_setting_changed_after_the_calculation_says_so() {
    let (mut hud, id) = board(200.0, 1.0);
    run(&mut hud);
    set_rps(&mut hud, id, 900.0);
    hud.settle();
    hud.must_show("基本の入力を 900件/秒 に変えました。次の計算から反映します");
    hud.must_show("入力 200件/秒");

    // 走らせてから入口にした建物は、まだ計算していない
    let late = {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        let late = city
            .graph
            .add_node(sim_core::ServiceRef::new("s3", "standard"));
        city.pos.insert(late, (1, 0));
        late
    };
    set_rps(&mut hud, late, 50.0);
    hud.settle();
    hud.must_show("基本の入力 50件/秒 ／ 処理上限 800件/秒（まだ計算していません）");
}

/// 小さい量を 0 に丸めない
#[test]
fn a_small_input_is_not_rounded_to_zero() {
    let (hud, _) = board(0.4, 1.0);
    hud.must_show("基本の入力 0.4件/秒");
}
