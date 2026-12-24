//! 負荷の窓・倍率・需要カーブ・左パネルの入り先（docs/71 R3-2 まとまり F5）。
//!
//! 本物の `hud::ui` を窓なしで描き（[`super::hud_frame::Hud`]）、⚡ の窓で「まとめて適用」を
//! 押した結果（盤面の入口・倍率・需要）、走らせたシムが受け取った需要、左パネルの需要カーブの
//! 棒の高さを見る。
//!
//! 試験の土台はサンドボックスの資産を読めず、埋め込みの M1 で入る——中身が同じなので、
//! 違いは「サンドボックスかどうか」だけになる

use super::hud_frame::Hud;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::content::MissionRes;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::design::city::CityGraph;
use game_app::play::design::load::{LoadCurve, LoadDraft, effective};
use game_app::play::simulation::run::SimRes;
use sim_core::{LoadScale, NodeId, TrafficSource};

fn draft(hud: &mut Hud) -> Mut<'_, LoadDraft> {
    hud.world_mut().resource_mut::<LoadDraft>()
}

fn traffic(hud: &Hud, id: NodeId) -> Option<f64> {
    hud.world()
        .resource::<CityGraph>()
        .graph
        .node(id)
        .and_then(|n| n.traffic)
        .map(|t| t.rps)
}

fn curve(hud: &Hud) -> LoadScale {
    hud.world().resource::<LoadCurve>().0.clone()
}

fn load_is_open(hud: &Hud) -> bool {
    hud.world()
        .resource::<FrontDialog>()
        .is_open(FrontWindow::Load)
}

/// 左パネルの ⚡ を押して負荷の窓を開く（窓は開くときに盤面から打ちかけを作る）
fn open_the_load_window(hud: &mut Hud) {
    hud.click("⚡");
    assert!(load_is_open(hud), "⚡ で負荷の窓が開かない");
    hud.must_show("まとめて適用");
}

// =============================================================================
// 窓は当てたいものを返すだけで、当てるのは1箇所・全部か無しか
// （`the_load_window_does_not_write_the_board` の置き換え）
// =============================================================================

/// 「まとめて適用」は、1つでも読めなければ何も当てない——入口も倍率も需要も元のまま、
/// 窓も開いたまま理由を出す。全部読めれば、入口・倍率・需要をまとめて当てて閉じる
#[test]
fn the_load_window_applies_everything_or_nothing() {
    let mut hud = Hud::sandbox();
    open_the_load_window(&mut hud);
    let entry = draft(&mut hud)
        .entries
        .first()
        .expect("前提: 入口を持てる建物がある")
        .0;
    let traffic_before = traffic(&hud, entry);
    let demand_before = hud.world().resource::<MissionRes>().0.demand.clone();
    assert_ne!(traffic_before, Some(250.0), "前提: まだ 250 ではない");

    {
        let mut d = draft(&mut hud);
        d.entries[0].1 = "250".into();
        d.demand = vec![("0".into(), "10".into()), ("600".into(), "20".into())];
        // 倍率の点だけ読めない
        d.points = vec![("600".into(), "二倍".into())];
    }
    hud.click_exact("まとめて適用");
    assert!(
        hud.is_visible("倍率は0以上の数で入力してください"),
        "読めない理由を出していない: {:?}",
        hud.texts()
    );
    assert!(load_is_open(&hud), "読めないのに窓を閉じた");
    assert_eq!(
        traffic(&hud, entry),
        traffic_before,
        "1つ読めないのに入口だけ当てた（途中まで当たった盤面が残る）"
    );
    assert!(curve(&hud).is_identity(), "1つ読めないのに倍率を当てた");
    assert_eq!(
        hud.world().resource::<MissionRes>().0.demand,
        demand_before,
        "1つ読めないのに需要を当てた"
    );

    draft(&mut hud).points = vec![("600".into(), "2".into())];
    // 直すと理由の行が消えて、ボタンの位置が変わる
    hud.settle();
    hud.click_exact("まとめて適用");
    assert!(!load_is_open(&hud), "当てたのに窓が閉じない");
    assert_eq!(traffic(&hud, entry), Some(250.0), "入口が当たっていない");
    assert_eq!(
        curve(&hud),
        LoadScale::new(vec![(600, 2.0)]).unwrap(),
        "倍率が当たっていない（「まとめて適用」で倍率だけ落ちる）"
    );
    let demand: Vec<(u32, f64)> = hud
        .world()
        .resource::<MissionRes>()
        .0
        .demand
        .iter()
        .map(|d| (d.t_min, d.rps))
        .collect();
    assert_eq!(demand, vec![(0, 10.0), (600, 20.0)], "需要が当たっていない");
}

// =============================================================================
// 倍率はサンドボックスでだけ効く（`the_load_scale_only_bites_in_the_sandbox` の置き換え）
// =============================================================================

/// ミッションの負荷の窓には倍率の節を出さない（打てるのに効かない欄を作らない）
#[test]
fn the_scale_section_shows_only_in_the_sandbox() {
    let mut sandbox = Hud::sandbox();
    open_the_load_window(&mut sandbox);
    assert!(
        sandbox.is_visible("倍率（時刻で変わる）"),
        "サンドボックスに倍率の節が無い: {:?}",
        sandbox.texts()
    );
    let mut mission = Hud::mission();
    open_the_load_window(&mut mission);
    assert!(
        mission.find("倍率（時刻で変わる）").is_none(),
        "ミッションに倍率の節を出している（打っても効かない）"
    );
}

/// `make` で入り、倍率 `scale` を置いて 600 分目の手前まで走らせ、そこでの時刻と需要
/// （シムが受け取ったもの）を返す。
/// 警報の自動停止は済んだことにする——倍率が高いほど早く止まり、別の時刻を比べてしまう
fn demand_the_run_got(make: fn() -> Hud, scale: LoadScale) -> (u32, f64) {
    let mut hud = make();
    hud.world_mut().resource_mut::<LoadCurve>().0 = scale;
    hud.click("▶ 実行");
    {
        let mut s = hud.world_mut().resource_mut::<SimRes>();
        s.alarm_fired = true;
        s.skip_to = Some(600);
    }
    hud.run(game_app::play::simulation::run::tick_sim);
    let r = hud
        .world()
        .resource::<SimRes>()
        .last
        .clone()
        .expect("走った");
    assert!(r.demand_rps > 0.0, "前提: 需要がある時刻を見ている");
    (r.t_min, r.demand_rps)
}

/// 倍率はサンドボックスの走行にだけ効く——ミッションで効かせると、負荷を下げて評価条件を
/// 回避できる（作者が書いた需要は作者のもの）
#[test]
fn the_scale_bites_the_run_only_in_the_sandbox() {
    let x5 = || LoadScale::new(vec![(0, 5.0)]).unwrap();
    let (t, plain) = demand_the_run_got(Hud::sandbox, LoadScale::none());
    let (t5, scaled) = demand_the_run_got(Hud::sandbox, x5());
    assert_eq!(t5, t, "前提: 同じ時刻まで走った");
    assert!(
        (scaled / plain - 5.0).abs() < 1e-6,
        "サンドボックスで倍率が走行に効いていない: {plain} → {scaled}"
    );
    let (t, plain) = demand_the_run_got(Hud::mission, LoadScale::none());
    let (t5, scaled) = demand_the_run_got(Hud::mission, x5());
    assert_eq!(t5, t, "前提: 同じ時刻まで走った");
    assert_eq!(scaled, plain, "ミッションで倍率が走行に効いている");
}

// =============================================================================
// 需要カーブは、シムと同じ入口の合計・同じ倍率の判断で描く
// （`simulation.rs` の `the_demand_curve_adds_the_entrances_from_the_same_definition` と、
//  `the_load_scale_only_bites_in_the_sandbox` の「絵も同じ判断を通る」の置き換え）
// =============================================================================

/// 需要カーブの地（292×46・暗い緑）
const CURVE_GROUND: egui::Color32 = egui::Color32::from_rgb(28, 32, 28);

/// 左パネルの需要カーブの棒の高さ（左から順に）
fn curve_bars(hud: &Hud) -> Vec<f32> {
    let rects = hud.filled_rects();
    let ground = rects
        .iter()
        .find(|(r, c)| *c == CURVE_GROUND && (r.width() - 292.0).abs() < 0.5)
        .unwrap_or_else(|| panic!("需要カーブが描かれていない: {:?}", hud.texts()))
        .0;
    let mut bars: Vec<egui::Rect> = rects
        .iter()
        .filter(|(r, c)| *c != CURVE_GROUND && ground.contains_rect(*r))
        .map(|(r, _)| *r)
        .collect();
    bars.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
    bars.iter().map(|r| r.height()).collect()
}

/// 本番と同じ純関数で、`scale` のときに描くはずの棒の高さ
fn bars_from_the_pure_functions(hud: &Hud, scale: &LoadScale) -> Vec<f32> {
    let m = &hud.world().resource::<MissionRes>().0;
    let injected = sim_core::injected_total(
        &hud.world().resource::<CityGraph>().graph,
        &hud.world().resource::<game_app::content::CatalogRes>().0,
    );
    let peak = game_app::play::ui::hud::curve_peak(m, injected, scale);
    (0..48u64)
        .map(|i| {
            let t = (m.duration_min as u64 * i / 48) as u32;
            (game_app::play::ui::hud::curve_rps(m, injected, scale, t) / peak) as f32 * (46.0 - 4.0)
        })
        .collect()
}

fn assert_same_bars(got: &[f32], want: &[f32], why: &str) {
    assert_eq!(got.len(), want.len(), "{why}: 棒の数が違う");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert!((g - w).abs() < 0.01, "{why}: {i} 本目の高さ {g} ≠ {w}");
    }
}

/// 入口を持てる建物に `rps`、入口を持てない建物（DB）に大きな量を置く。
/// シムは前者だけを足す（`sim_core::injected_total`）
fn set_entrances(hud: &mut Hud, rps: f64) -> f64 {
    let (entry, db) = {
        let g = &hud.world().resource::<CityGraph>().graph;
        let find = |s: &str| {
            g.nodes()
                .iter()
                .find(|n| n.service.service == s)
                .unwrap_or_else(|| panic!("前提: {s} がある"))
                .id
        };
        (find("alb"), find("rds"))
    };
    {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        city.graph.set_traffic(entry, Some(TrafficSource { rps }));
        city.graph
            .set_traffic(db, Some(TrafficSource { rps: 999.0 }));
    }
    hud.settle();
    let total = sim_core::injected_total(
        &hud.world().resource::<CityGraph>().graph,
        &hud.world().resource::<game_app::content::CatalogRes>().0,
    );
    assert_eq!(total, rps, "前提: シムは入口を持てない建物の量を足さない");
    total
}

/// 需要カーブは、シムと同じ定義で足した入口と、走行と同じ倍率の判断で描く——
/// 画面が別の数え方をすると、グラフと数字が食い違ったまま気付けない
#[test]
fn the_demand_curve_draws_what_the_simulation_counts() {
    let step = LoadScale::new(vec![(0, 1.0), (600, 3.0)]).unwrap();

    let mut sandbox = Hud::sandbox();
    let total = set_entrances(&mut sandbox, 120.0);
    sandbox.world_mut().resource_mut::<LoadCurve>().0 = step.clone();
    sandbox.settle();
    sandbox.must_show(&format!("+ 入口 {total:.0}件/秒"));
    sandbox.must_show("× 倍率こみ（最大 ×3.0）");
    let want = bars_from_the_pure_functions(&sandbox, &effective(&LoadCurve(step.clone()), true));
    assert_same_bars(&curve_bars(&sandbox), &want, "サンドボックスの需要カーブ");

    let mut mission = Hud::mission();
    set_entrances(&mut mission, 120.0);
    mission.world_mut().resource_mut::<LoadCurve>().0 = step;
    mission.settle();
    assert!(
        mission.find("× 倍率こみ").is_none(),
        "ミッションの需要カーブに倍率を掛けている（走行は等倍）"
    );
    let want = bars_from_the_pure_functions(&mission, &LoadScale::none());
    assert_same_bars(&curve_bars(&mission), &want, "ミッションの需要カーブ");
}

// =============================================================================
// 左パネルに入り先を選ぶ欄を戻さない（`the_left_panel_has_no_subnet_chooser` の置き換え）
// =============================================================================

/// 左パネルに建物の入り先（Subnet）を選ぶ欄を出さない——入り先は落としたマスが決める
/// （docs/36 段4）。欄を出すと二重の入口になり、画面の名前と実際に入る先が食い違う
#[test]
fn the_left_panel_offers_no_subnet_to_place_into() {
    let hud = Hud::sandbox_sized(1600.0, 2400.0);
    hud.must_show("サービス");
    let offenders: Vec<String> = hud
        .drawn()
        .into_iter()
        .filter(|d| d.rect.max.x <= 321.0)
        .map(|d| d.text)
        .filter(|t| t.contains("SUBNET") || t.contains("入り先"))
        .collect();
    assert!(
        offenders.is_empty(),
        "左パネルに入り先を選ぶ欄が戻っている: {offenders:?}"
    );
}

// =============================================================================
// どの建物の・どの欄の話かが、その場で分かる（2026-12-24 UI チェック 25・28・29・30）
// =============================================================================

const TWO_BUCKETS: &str = r#"{"Resources":{
    "Assets":{"Type":"AWS::S3::Bucket"},
    "Logs":{"Type":"AWS::S3::Bucket"}
}}"#;

fn with_two_buckets() -> Hud {
    let mut hud = Hud::sandbox();
    hud.import("buckets", TWO_BUCKETS);
    open_the_load_window(&mut hud);
    hud
}

fn type_entry(hud: &mut Hud, logical: &str, text: &str) {
    let node = hud.node_of(logical);
    draft(hud)
        .entries
        .iter_mut()
        .find(|(id, _)| *id == node)
        .unwrap_or_else(|| panic!("前提: ⚡ に {logical} の行がある"))
        .1 = text.into();
    hud.settle();
}

/// 同じサービス・同じタイプが並んでも、どの建物に入れるのかを言う
#[test]
fn every_entrance_row_says_which_building_it_is() {
    let hud = with_two_buckets();
    hud.must_show("Assets（s3 standard）");
    hud.must_show("Logs（s3 standard）");

    // ミッションの最初の建物も、論理IDで呼ぶ
    let mut hud = Hud::mission();
    open_the_load_window(&mut hud);
    let rows = draft(&mut hud).entries.clone();
    assert!(!rows.is_empty(), "前提: 入口を持てる建物がある");
    let texts = hud.texts();
    for (id, _) in rows {
        let named = hud
            .world()
            .resource::<game_app::play::design::document::IaCState>()
            .bindings
            .resources_of(id)
            .first()
            .map(|l| format!("{l}（"))
            .expect("前提: 正本に結ばれている");
        assert!(
            texts.iter().any(|t| t.starts_with(&named)),
            "{named} の行が無い: {texts:?}"
        );
    }
}

/// 合計は小さい量も出し、読めない欄があれば数字の代わりにそう言う
#[test]
fn the_total_keeps_small_amounts_and_admits_unreadable_fields() {
    let mut hud = with_two_buckets();
    type_entry(&mut hud, "Logs", "0.4");
    hud.must_show("合計 0.4件/秒");
    type_entry(&mut hud, "Assets", "たくさん");
    hud.must_show("合計を計算できません（入力エラー1件）");
}

/// 直す欄のすぐ下で理由を言い、直したら消える
#[test]
fn an_error_is_told_at_its_field_and_goes_away_when_fixed() {
    let mut hud = with_two_buckets();
    type_entry(&mut hud, "Assets", "0");
    type_entry(&mut hud, "Logs", "10");
    let why = "0より大きい数にしてください。入力を止めるには空欄にします";
    assert!(hud.find(why).is_none(), "打っている途中は叱らない");
    hud.click_exact("まとめて適用");
    assert!(load_is_open(&hud));
    let told = hud.must_show(&format!("Assets の入力は、{why}")).rect;
    let (row, next) = (
        hud.must_show("Assets（s3 standard）").rect,
        hud.must_show("Logs（s3 standard）").rect,
    );
    assert!(
        row.max.y <= told.min.y && told.max.y <= next.min.y,
        "直す欄のすぐ下にない: {row:?} {told:?} {next:?}"
    );
    hud.must_show("入力エラーが1件あります");

    type_entry(&mut hud, "Assets", "5");
    assert!(hud.find(why).is_none(), "直したのに残っている");
    assert!(hud.find("入力エラーが").is_none());
    hud.click_exact("まとめて適用");
    assert!(!load_is_open(&hud));
    let (a, l) = (hud.node_of("Assets"), hud.node_of("Logs"));
    assert_eq!(
        (traffic(&hud, a), traffic(&hud, l)),
        (Some(5.0), Some(10.0))
    );
}

/// 時刻と倍率は、どちらをどう直すのかを分けて言う
#[test]
fn a_point_says_whether_the_time_or_the_factor_is_wrong() {
    let mut hud = with_two_buckets();
    draft(&mut hud).points = vec![("9:00".into(), "2".into()), ("600".into(), "-1".into())];
    draft(&mut hud).demand = vec![("朝".into(), "10".into())];
    hud.settle();
    hud.click_exact("まとめて適用");
    let mut seen = hud.texts();
    let bottom = hud.must_show("入力エラーが3件あります").rect;
    hud.scroll(egui::pos2(bottom.center().x, bottom.min.y - 60.0), -2000.0);
    seen.extend(hud.texts());
    let count = |what: &str| {
        let all: std::collections::BTreeSet<&String> =
            seen.iter().filter(|t| t.contains(what)).collect();
        all.len()
    };
    assert_eq!(
        count("時刻は分で入力してください（例: 9:00 は 540）"),
        1,
        "{seen:?}"
    );
    assert_eq!(count("倍率は0以上の数で入力してください（例: 5）"), 1);
}

/// 直す欄が隠れていたら、そこまで送る——下に短い件数だけ出ても、どこを直すのか分からない
#[test]
fn a_hidden_error_is_scrolled_into_view() {
    let mut hud = Hud::sandbox_sized(1280.0, 720.0);
    let many: Vec<String> = (0..30)
        .map(|i| format!(r#""Bucket{i:02}":{{"Type":"AWS::S3::Bucket"}}"#))
        .collect();
    hud.import(
        "many",
        &format!(r#"{{"Resources":{{{}}}}}"#, many.join(",")),
    );
    open_the_load_window(&mut hud);
    draft(&mut hud).points = vec![("600".into(), "二倍".into())];
    hud.settle();
    let why = "倍率は0以上の数で入力してください";
    hud.click_exact("まとめて適用");
    hud.settle();
    assert!(hud.is_visible(why), "{:?}", hud.texts());
}

/// 急増のボタンは何が足されるかを先に言い、いまの設定を消さない。同じ時刻になったら、
/// 後のほうを黙って勝たせず、どちらかを消すよう言う
#[test]
fn adding_a_surge_keeps_the_settings_and_reports_a_clash() {
    let mut hud = with_two_buckets();
    draft(&mut hud).points = vec![("40".into(), "2".into())];
    hud.settle();
    let bottom = hud.must_show("まとめて適用").rect;
    hud.scroll(egui::pos2(bottom.center().x, bottom.min.y - 60.0), -2000.0);
    hud.click("負荷の急増を追加（40分に5倍、80分に1倍）");
    let points = draft(&mut hud).points.clone();
    let at = |t: &str, x: &str| (t.to_string(), x.to_string());
    assert_eq!(points, [at("40", "2"), at("40", "5"), at("80", "1")]);
    hud.settle();
    hud.must_show("40分の設定が重複しています。どちらかを削除してください");
    hud.click_exact("まとめて適用");
    assert!(load_is_open(&hud) && curve(&hud).is_identity());
}
