//! 外からリクエストが入る建物の印（docs/61 §3.4）。
//!
//! 流れは建物どうしの線の上に出るので、外から来る所は印が無いと盤面から読めない。
//! 本番の `Update` と描画を回し、画面に出た字と矢印で確かめる。

use super::frame_census::{Census1, spawn_window};
use super::hud_frame::{Drawn, Hud};
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::content::MissionRes;
use game_app::play::design::city::{CityGraph, TILE_H, cell_to_world};
use game_app::play::design::load::LoadCurve;
use game_app::play::input::frame_grip::FrameLabels;
use game_app::play::rendering::board_view::BoardView;
use game_app::play::simulation::run::SimRes;
use sim_core::mission::DemandPoint;
use sim_core::{LoadScale, NodeId, ServiceRef, TrafficSource};

type Cell = (i32, i32);

/// 窓と egui の画面の大きさをそろえて回し始める
fn show(mut hud: Hud) -> Census1 {
    spawn_window(hud.world_mut());
    let world = hud.world_mut();
    for mut p in world.query::<&mut Projection>().iter_mut(world) {
        if let Projection::Orthographic(o) = &mut *p {
            o.area = Rect::new(-1200.0, -700.0, 1200.0, 700.0);
        }
    }
    let mut s = Census1::new(hud);
    s.idle();
    s
}

/// サンドボックスに `services` を置く。需要は毎秒 100 件から 300 件まで上がる
fn board(services: &[(&str, &str, Cell)]) -> (Census1, Vec<NodeId>) {
    let mut hud = Hud::sandbox_sized(2400.0, 1400.0);
    let ids = {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        // 土台の盤面には、はじめから M1 の建物が居る
        for id in city.graph.nodes().iter().map(|n| n.id).collect::<Vec<_>>() {
            city.graph.remove_node(id);
            city.pos.remove(&id);
        }
        let mut put = |(service, variant, cell): &(&str, &str, Cell)| {
            let id = city.graph.add_node(ServiceRef::new(service, variant));
            city.pos.insert(id, *cell);
            id
        };
        services.iter().map(&mut put).collect()
    };
    hud.world_mut().resource_mut::<MissionRes>().0.demand = vec![
        DemandPoint {
            t_min: 0,
            rps: 100.0,
        },
        DemandPoint {
            t_min: 720,
            rps: 300.0,
        },
    ];
    (show(hud), ids)
}

fn set_rps(s: &mut Census1, id: NodeId, rps: f64) {
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    city.graph.set_traffic(id, Some(TrafficSource { rps }));
}

fn set_factor(s: &mut Census1, factor: f64) {
    s.hud.world_mut().resource_mut::<LoadCurve>().0 = LoadScale::new(vec![(0, factor)]).unwrap();
}

/// 盤面を変えた後に描く。egui は、新しく出たものの1フレーム目を測るだけに使う
fn redraw(s: &mut Census1) {
    s.idle();
    s.idle();
}

/// `t` 分まで走らせて止める
fn run_to(s: &mut Census1, t: u32) {
    s.hud.click("▶ 実行");
    s.hud.world_mut().resource_mut::<SimRes>().skip_to = Some(t);
    s.idle();
    s.hud.world_mut().resource_mut::<SimRes>().paused = true;
    s.idle();
}

/// 盤面に出ている入口の印
fn marks(s: &Census1) -> Vec<Drawn> {
    let drawn = s.hud.drawn().into_iter();
    drawn.filter(|d| d.text.starts_with("入口 ")).collect()
}

fn words(s: &Census1) -> Vec<String> {
    marks(s).into_iter().map(|d| d.text).collect()
}

/// ワールドの点の、画面での位置
fn px(at: Vec2) -> egui::Pos2 {
    egui::pos2(at.x + 1200.0, 700.0 - at.y)
}

fn foot(s: &Census1, id: NodeId) -> egui::Pos2 {
    px(cell_to_world(
        s.hud.world().resource::<CityGraph>().pos[&id],
    ))
}

/// 印が建物の真上に在るか
fn is_over(mark: &Drawn, foot: egui::Pos2) -> bool {
    let above = foot.y - mark.rect.bottom();
    (mark.rect.center().x - foot.x).abs() < 1.0 && (TILE_H / 2.0..150.0).contains(&above)
}

// ---- どの建物に出るか ----

/// ミッションの需要が入る建物に出る。ほかの建物には出ない
#[test]
fn the_building_that_takes_the_scenario_demand_is_marked() {
    let s = show(Hud::mission_sized(2400.0, 1400.0));
    let city = s.hud.world().resource::<CityGraph>();
    let alb = city
        .graph
        .nodes()
        .iter()
        .find(|n| n.service.service == "alb");
    let alb = alb.expect("前提: ALB が在る").id;
    let seen = marks(&s);
    assert_eq!(words(&s), ["入口 最大 400件/秒"]);
    assert!(is_over(&seen[0], foot(&s, alb)), "ALB の上に無い: {seen:?}");
}

/// CDN が在れば、需要は LB ではなく CDN に入る——印もそちらへ移る
#[test]
fn a_cdn_takes_the_mark_away_from_the_load_balancer() {
    let (mut s, _) = board(&[("alb", "default", (8, 8))]);
    assert_eq!(words(&s), ["入口 最大 300件/秒"]);
    let cdn = {
        let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
        let id = city.graph.add_node(ServiceRef::new("cloudfront", "basic"));
        city.pos.insert(id, (12, 8));
        id
    };
    redraw(&mut s);
    let seen = marks(&s);
    assert_eq!(words(&s), ["入口 最大 300件/秒"]);
    let world = s.hud.world();
    let proj = world.resource::<game_app::play::rendering::board_view::BoardProjection>();
    let (at, _) = proj
        .drawn_at(world.resource::<CityGraph>(), cdn)
        .expect("前提: CDN が見えている");
    assert!(is_over(&seen[0], px(at)), "CDN の上に無い: {seen:?}");
}

/// 需要は受ける建物で等分なので、印の量も等分
#[test]
fn two_load_balancers_share_the_demand() {
    let (s, _) = board(&[("alb", "default", (6, 6)), ("alb", "default", (14, 6))]);
    assert_eq!(words(&s), ["入口 最大 150件/秒", "入口 最大 150件/秒"]);
}

/// 手で量を入れた建物にも出る。需要が入る建物なら、需要に足した量
#[test]
fn an_entrance_set_by_hand_is_marked_with_its_own_amount() {
    let (mut s, ids) = board(&[
        ("alb", "default", (6, 6)),
        ("s3", "standard", (14, 6)),
        ("ec2", "t3.micro", (6, 12)),
    ]);
    assert_eq!(words(&s), ["入口 最大 300件/秒"], "S3 はまだ入口ではない");
    set_rps(&mut s, ids[1], 120.0);
    redraw(&mut s);
    assert_eq!(words(&s), ["入口 最大 300件/秒", "入口 120件/秒"]);
    assert!(is_over(&marks(&s)[1], foot(&s, ids[1])));
    set_rps(&mut s, ids[0], 50.0);
    redraw(&mut s);
    assert_eq!(words(&s), ["入口 最大 350件/秒", "入口 120件/秒"]);
}

/// 受け口の無い建物に量が残っていても（手で書いた保存など）、入口とは言わない
#[test]
fn a_building_that_cannot_take_outside_requests_is_never_marked() {
    let (mut s, ids) = board(&[("ec2", "t3.micro", (6, 6))]);
    set_rps(&mut s, ids[0], 50.0);
    redraw(&mut s);
    assert_eq!(words(&s), [""; 0]);
}

/// 配るものは、単位が違う
#[test]
fn an_event_source_is_marked_in_its_own_unit() {
    let (mut s, ids) = board(&[("eventbridge", "rule", (6, 6))]);
    set_rps(&mut s, ids[0], 5.0);
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    city.graph.set_hand_events_enabled(ids[0], true);
    redraw(&mut s);
    assert_eq!(words(&s), ["入口 5出来事/秒"]);
}

/// 需要が 0 のシナリオでは、LB が在っても何も入らない
#[test]
fn no_demand_means_no_mark() {
    let (mut s, _) = board(&[("alb", "default", (6, 6))]);
    assert_eq!(words(&s).len(), 1, "前提: 需要が在れば出る");
    s.hud
        .world_mut()
        .resource_mut::<MissionRes>()
        .0
        .demand
        .clear();
    redraw(&mut s);
    assert_eq!(words(&s), [""; 0]);
}

/// 映していない建物の印を出さない
#[test]
fn a_building_that_is_not_shown_has_no_mark() {
    let (mut s, ids) = board(&[("alb", "default", (6, 6)), ("alb", "default", (14, 6))]);
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    city.graph.set_region(ids[1], Some("us-east-1".into()));
    redraw(&mut s);
    let seen = marks(&s);
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(is_over(&seen[0], foot(&s, ids[0])));
    // 量は、映していない1つも数えた等分のまま
    assert_eq!(seen[0].text, "入口 最大 150件/秒");
    s.hud.world_mut().insert_resource(BoardView::Overview);
    redraw(&mut s);
    assert_eq!(words(&s), [""; 0], "概要には建物が居ない");
}

// ---- 量 ----

/// 走っている間は、倍率を掛けた、いま入っている量。合計は計算の要求量と合う
#[test]
fn while_running_the_mark_says_what_comes_in_now() {
    let (mut s, ids) = board(&[("alb", "default", (6, 6)), ("s3", "standard", (14, 6))]);
    set_rps(&mut s, ids[1], 120.0);
    set_factor(&mut s, 5.0);
    run_to(&mut s, 10);
    let world = s.hud.world();
    let last = world.resource::<SimRes>().last.clone();
    let last = last.expect("前提: 計算が進んだ");
    let demand = game_app::play::simulation::observed::quantity(last.demand_rps);
    assert_eq!(
        words(&s),
        [format!("入口 {demand}件/秒"), "入口 600件/秒".to_owned()]
    );
    assert!((last.demand_rps + 600.0 - last.requested_rps).abs() < 1e-9);
}

/// 走らせる前は、倍率を掛ける前の量だと断る。断らないと、走らせた途端に数が変わる
#[test]
fn before_running_a_scaled_amount_is_said_to_be_unscaled() {
    let (mut s, ids) = board(&[("s3", "standard", (6, 6))]);
    set_rps(&mut s, ids[0], 120.0);
    set_factor(&mut s, 5.0);
    redraw(&mut s);
    assert_eq!(words(&s), ["入口 120件/秒（倍率を掛ける前）"]);
}

// ---- 見え方 ----

/// 矢印が、字から建物へ向かって降りる
#[test]
fn an_arrow_leads_from_the_words_into_the_building() {
    let (s, ids) = board(&[("alb", "default", (6, 6))]);
    let (mark, foot) = (marks(&s).remove(0), foot(&s, ids[0]));
    let shapes = &s.hud.last.as_ref().unwrap().shapes;
    let heads: Vec<_> = shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Path(p) if p.closed && p.points.len() == 3 => Some(p.points.clone()),
            _ => None,
        })
        .filter(|p| p.iter().all(|at| (at.x - foot.x).abs() < 20.0))
        .collect();
    assert_eq!(heads.len(), 1, "矢印の先が1つではない: {heads:?}");
    let tip = heads[0].iter().map(|at| at.y).fold(f32::MIN, f32::max);
    let base = heads[0].iter().map(|at| at.y).fold(f32::MAX, f32::min);
    assert!(
        mark.rect.bottom() < base && base < tip && tip < foot.y,
        "字 {:?} → 矢印 {base}〜{tip} → 足元 {}",
        mark.rect,
        foot.y
    );
    // 下向き: 先は1点、付け根は2点
    let at_tip = heads[0].iter().filter(|at| at.y > base + 1.0).count();
    assert_eq!(at_tip, 1, "{heads:?}");
}

fn rect_of(r: &Rect) -> egui::Rect {
    egui::Rect::from_min_max(egui::pos2(r.min.x, r.min.y), egui::pos2(r.max.x, r.max.y))
}

/// 隣どうしの入口の字が重ならない
#[test]
fn marks_do_not_cover_each_other() {
    let alb = |cell| ("alb", "default", cell);
    let (s, _) = board(&[alb((8, 8)), alb((9, 8)), alb((8, 9))]);
    let seen = marks(&s);
    assert_eq!(seen.len(), 3, "{seen:?}");
    for (i, a) in seen.iter().enumerate() {
        for b in &seen[i + 1..] {
            assert!(!a.rect.intersects(b.rect), "{a:?} と {b:?} が重なる");
        }
    }
}

/// 枠の名前に重ならない——名前は掴んで運ぶ所なので、隠すと掴めない
#[test]
fn a_mark_does_not_cover_a_frame_name() {
    let mut hud = Hud::sandbox_sized(2400.0, 1400.0);
    hud.import(
        "entrance-marks",
        r#"{"Resources": {
            "Vpc": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.0.0.0/16"}},
            "Sub": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "Vpc"}, "CidrBlock": "10.0.1.0/24"}},
            "Web": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "Sub"}}},
            "Alb": {"Type": "AWS::ElasticLoadBalancingV2::LoadBalancer", "Properties": {}}
        }}"#,
    );
    let (web, alb) = (hud.node_of("Web"), hud.node_of("Alb"));
    let mut s = show(hud);
    let put = |s: &mut Census1, id, cell| {
        let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
        game_app::play::project::apply_move(&mut city, id, cell);
        redraw(s);
    };
    put(&mut s, web, (10, 10));
    // 枠のまわりのどこに居ても重ならない。よけたことも確かめる（ぶつからない所だけでは何も見ていない）
    let mut lifted = 0;
    for x in 4..17 {
        for y in 4..17 {
            put(&mut s, alb, (x, y));
            let mark = marks(&s).remove(0);
            let names = &s.hud.world().resource::<FrameLabels>().0;
            assert!(!names.is_empty(), "前提: 枠の名前が出ている");
            for (id, r) in names {
                let r = rect_of(r);
                assert!(
                    !mark.rect.intersects(r),
                    "ALB が ({x}, {y}) のとき、印 {:?} が {id:?} の名前 {r:?} に重なる",
                    mark.rect
                );
            }
            let above = foot(&s, alb).y - mark.rect.bottom();
            lifted += u32::from(above > 70.0);
        }
    }
    assert!(
        lifted > 0,
        "一度もよけていない——名前とぶつかる所を試せていない"
    );
}

/// パネルの前へ出ない（位置を動かさず切る）
#[test]
fn marks_are_cut_off_at_the_panels() {
    let (s, _) = board(&[("alb", "default", (6, 6))]);
    let mark = marks(&s).remove(0);
    let panels = s.hud.recorded_panels();
    assert!(!panels.is_empty(), "前提: パネルが出ている");
    for p in panels {
        assert!(
            !mark.clip.shrink(1.0).intersects(p),
            "切る範囲 {:?} がパネル {p:?} に掛かる",
            mark.clip
        );
    }
}

/// 印の上でも、盤面を押せる
#[test]
fn a_mark_does_not_take_the_pointer() {
    let (mut s, _) = board(&[("alb", "default", (6, 6))]);
    let at = marks(&s).remove(0).rect.center();
    let mut layer = |at: egui::Pos2| {
        s.hud.hover_at(at);
        s.hud.ctx.layer_id_at(at)
    };
    assert_eq!(
        layer(at),
        layer(at + egui::vec2(300.0, 0.0)),
        "空き地と違う"
    );
}

/// 運んでいる建物に付いて動く——元のマスに残すと、何も無い所が入口に見える
#[test]
fn the_mark_goes_with_a_building_being_carried() {
    let (mut s, ids) = board(&[("alb", "default", (6, 6))]);
    let before = marks(&s).remove(0).rect.center();
    let by = Vec2::new(200.0, -60.0);
    super::drag_feel::carry(&mut s, ids[0], by);
    let after = marks(&s).remove(0).rect.center();
    let moved = after - before;
    // 持ち上げているぶん、少し上に出る
    assert!(
        (moved.x - by.x).abs() < 1.0 && (moved.y + by.y).abs() <= TILE_H,
        "建物は {by} 運んだのに、印は {moved:?}"
    );
}
