//! 離す前の予告と、離した結果が同じになること（docs/72 順2）。
//!
//! 本番の `Update` を回し、予告を読んでから本当に離して（押して）突き合わせる。予告と確定が別々に
//! 判定すると、「赤いのに置ける」「何も出ていないのに断られる」が起きる。

use super::frame_census::{Census1, point_at, press, spawn_window};
use super::hud_frame::Hud;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::dialogs::{FrontDialog, FrontWindow};
use game_app::play::Phase;
use game_app::play::design::city::{CityGraph, GRID_H, GRID_W, cell_to_world};
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::notice::{NoticeStyle, Notices, Topic};
use game_app::play::placement::subnet_move_window::PendingSubnetMove;
use game_app::play::placement::{
    DragInfo, DragState, DropForecast, Forecast, GhostAim, SelectedService, Verdict,
};
use game_app::play::rendering::board_view::BoardProjection;
use game_app::play::rendering::enclosures;
use sim_core::{NodeId, ServiceRef};
use std::collections::BTreeSet;

/// どの VPC にも入っていない RDS と、VPC の中の EC2
const LOOSE_DB: &str = r#"{"Resources": {
    "Vpc": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.0.0.0/16"}},
    "SubnetA": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "Vpc"}, "CidrBlock": "10.0.1.0/24"}},
    "SubnetC": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "Vpc"}, "CidrBlock": "10.0.3.0/24"}},
    "WebA": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "SubnetA"}}},
    "WebC": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "SubnetC"}}},
    "Db": {"Type": "AWS::RDS::DBInstance", "Properties": {"DBInstanceClass": "db.t3.small", "Engine": "mysql"}}
}}"#;

/// 盤面の外（どのマスにも当たらない、窓の中の点）
const NOWHERE: Vec2 = Vec2::new(-1100.0, 600.0);

pub(super) fn fixture(name: &str) -> String {
    let path = format!(
        "{}/../../assets/fixtures/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

pub(super) fn board(template: &str) -> Census1 {
    let mut hud = Hud::sandbox();
    hud.import("drop-forecast", template);
    spawn_window(hud.world_mut());
    Census1::new(hud)
}

/// 本番の `Update` だけを1回（窓は描かない——総当たりを短く済ませる）
pub(super) fn update(s: &mut Census1) {
    s.hud.world_mut().run_schedule(Update);
}

fn forecast(s: &Census1) -> Option<Forecast> {
    s.hud.world().resource::<DropForecast>().now.clone()
}

fn told(s: &Census1) -> Option<String> {
    let notices = s.hud.world().resource::<Notices>();
    notices.get(Topic::Board).map(|n| n.text.clone())
}

fn window_open(s: &Census1) -> bool {
    s.hud.world().resource::<FrontDialog>().any_open()
}

pub(super) fn cell_of(s: &Census1, id: NodeId) -> (i32, i32) {
    s.hud.world().resource::<CityGraph>().pos[&id]
}

/// 見えているマス（Global は帯の上）
fn seen_at(s: &Census1, id: NodeId) -> (i32, i32) {
    let w = s.hud.world();
    w.resource::<BoardProjection>()
        .display_pos(w.resource::<CityGraph>(), id)
        .expect("盤面に居る")
}

/// `id` の足元を掴んだところから始める
pub(super) fn grab(s: &mut Census1, id: NodeId) {
    let at = cell_to_world(seen_at(s, id));
    let from_cell = cell_of(s, id);
    s.hud.world_mut().insert_resource(DragState(Some(DragInfo {
        id,
        from_cell,
        press_world: at,
        foot: at,
        pointer: at,
        dragging: false,
        hover: None,
    })));
    press(s.hud.world_mut(), true);
}

pub(super) fn release(s: &mut Census1) {
    press(s.hud.world_mut(), false);
    update(s);
    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
}

fn post_stale(s: &mut Census1) {
    s.hud.world_mut().resource_mut::<Notices>().post(
        Topic::Board,
        NoticeStyle::Failure,
        "前の赤字",
    );
}

pub(super) fn node(s: &Census1, service: &str) -> NodeId {
    let city = s.hud.world().resource::<CityGraph>();
    let found: Vec<_> = city
        .graph
        .nodes()
        .iter()
        .filter(|n| n.service.service == service)
        .map(|n| n.id)
        .collect();
    *found
        .first()
        .unwrap_or_else(|| panic!("前提: {service} が盤面に居る"))
}

/// 運んで離す: 予告したとおりのことが起きる。
///
/// 3つの盤面の全部の建物を、散らしたマス・他の建物の上・`GLOBAL` 帯・盤面の外・元の場所へ運ぶ。
/// 起きうる答えが全部1回は出たことも確かめる（出ていないと、何も比べていないのに通る）。
#[test]
fn letting_go_does_what_the_forecast_said() {
    let boards = [
        ("showcase", fixture("showcase")),
        ("two-vpcs-demo", fixture("two-vpcs-demo")),
        ("loose-db", LOOSE_DB.to_owned()),
    ];
    let seen: Vec<Seen> = std::thread::scope(|scope| {
        let runs: Vec<_> = boards
            .iter()
            .map(|(name, template)| scope.spawn(move || carry_everywhere(name, template)))
            .collect();
        runs.into_iter()
            .map(|r| r.join().expect("盤面を回せる"))
            .collect()
    });
    let wrong: Vec<&String> = seen.iter().flat_map(|s| &s.wrong).collect();
    assert!(
        wrong.is_empty(),
        "{} 件ずれた:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(6)
            .map(|w| w.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let sum = |of: fn(&Seen) -> usize| seen.iter().map(of).sum::<usize>();
    let counts = [
        ("元の場所", sum(|s| s.homes)),
        ("そのまま", sum(|s| s.allowed)),
        ("注意つき", sum(|s| s.notes)),
        ("窓で訊く", sum(|s| s.asks)),
    ];
    assert!(
        counts.iter().all(|(_, n)| *n > 0),
        "一度も出ていない答えがある: {counts:?}"
    );
    let reasons: BTreeSet<&String> = seen.iter().flat_map(|s| &s.reasons).collect();
    for part in [
        "建物があります",
        "GLOBAL の帯には置けません",
        "GLOBAL の帯に並びます",
        "盤面の外",
        "重なります",
        "複数の Subnet",
    ] {
        assert!(
            reasons.iter().any(|r| r.contains(part)),
            "「{part}」の理由が一度も出ていない: {reasons:#?}"
        );
    }
}

/// 総当たりで出た答えの数と、予告とずれたもの
#[derive(Default)]
struct Seen {
    homes: usize,
    allowed: usize,
    notes: usize,
    asks: usize,
    reasons: BTreeSet<String>,
    wrong: Vec<String>,
}

fn carry_everywhere(name: &str, template: &str) -> Seen {
    let mut seen = Seen::default();
    {
        let mut s = board(template);
        let ids: Vec<NodeId> = {
            let city = s.hud.world().resource::<CityGraph>();
            city.graph.nodes().iter().map(|n| n.id).collect()
        };
        assert!(ids.len() >= 3, "前提: {name} の建物が少なすぎる");
        for (k, &id) in ids.iter().enumerate() {
            let (home, shown_home) = (cell_of(&s, id), seen_at(&s, id));
            let other = ids
                .iter()
                .find(|o| **o != id)
                .map(|o| seen_at(&s, *o))
                .expect("他の建物");
            let mut targets: Vec<Vec2> = (0..GRID_W)
                .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
                .filter(|(x, y)| (x * 5 + y * 7 + k as i32) % 19 == 0)
                .map(cell_to_world)
                .collect();
            targets.extend([
                cell_to_world(other),
                cell_to_world((20, -2)),
                NOWHERE,
                cell_to_world(shown_home) + Vec2::new(8.0, 0.0),
            ]);
            for at in targets {
                post_stale(&mut s);
                grab(&mut s, id);
                point_at(s.hud.world_mut(), at);
                update(&mut s);
                let said = forecast(&s);
                // 落ちる先の枠は、動かす前の盤面から引いておく
                let landed = said.as_ref().and_then(|f| f.at).and_then(|c| {
                    let w = s.hud.world();
                    let shown = enclosures::current(
                        w.resource::<CityGraph>(),
                        w.resource::<BoardProjection>(),
                        w.resource::<IaCState>(),
                    );
                    enclosures::subnet_at(&shown, c).map(|p| p.id.clone())
                });
                release(&mut s);

                let got = (cell_of(&s, id), window_open(&s), told(&s));
                let want = match said.as_ref().map(|f| (f.at, &f.verdict)) {
                    Some((_, Verdict::Home)) => {
                        seen.homes += 1;
                        (home, false, None)
                    }
                    Some((Some(to), Verdict::Allowed { note })) => {
                        seen.allowed += 1;
                        seen.notes += usize::from(note.is_some());
                        (to, false, note.clone())
                    }
                    Some((_, Verdict::Asks(_))) => {
                        seen.asks += 1;
                        (home, true, None)
                    }
                    Some((_, Verdict::Refused(why))) => {
                        seen.reasons.insert(why.clone());
                        (home, false, Some(why.clone()))
                    }
                    other => {
                        seen.wrong
                            .push(format!("{name} {id:?} → {at}: 予告が無い（{other:?}）"));
                        continue;
                    }
                };
                if got != want {
                    seen.wrong.push(format!(
                        "{name} {id:?} → {at}: 予告 {said:?}\n    期待 {want:?}\n    結果 {got:?}"
                    ));
                }
                // 確認の窓が訊く行き先は、離す前に見えていた枠
                let world = s.hud.world_mut();
                if let Some(p) = &world.resource::<PendingSubnetMove>().0
                    && Some(&p.mv.to) != landed.as_ref()
                {
                    seen.wrong.push(format!(
                        "{name} {id:?} → {at}: 見えていた枠 {landed:?} と違う行き先を訊いた: {:?}",
                        p.mv.to
                    ));
                }

                world.insert_resource(FrontDialog::default());
                world.insert_resource(PendingSubnetMove::default());
                world.insert_resource(
                    game_app::play::placement::place_into_window::PendingSubnetWindow::default(),
                );
                game_app::play::project::apply_move(
                    &mut world.resource_mut::<CityGraph>(),
                    id,
                    home,
                );
            }
        }
    }
    seen
}

/// 最後に動かしたのと同じフレームで離しても、離した所へ下りる（1つ前のマスではない）
#[test]
fn letting_go_uses_where_the_cursor_is_now() {
    let mut s = board(&fixture("showcase"));
    let sqs = node(&s, "sqs");
    grab(&mut s, sqs);
    point_at(s.hud.world_mut(), cell_to_world((28, 16)));
    update(&mut s);
    point_at(s.hud.world_mut(), cell_to_world((30, 16)));
    release(&mut s);
    assert_eq!(cell_of(&s, sqs), (30, 16));
}

/// 掴んで `at`（ワールド）へ運び、窓も描く
fn carry_to(s: &mut Census1, id: NodeId, at: Vec2) {
    grab(s, id);
    point_at(s.hud.world_mut(), at);
    s.idle();
    s.idle();
}

/// 理由は、離す前に盤面の上へ出る。離したら消える。
#[test]
fn the_reason_is_on_the_board_before_letting_go() {
    let mut s = board(&fixture("showcase"));
    let (sqs, s3) = (node(&s, "sqs"), node(&s, "s3"));
    let taken = cell_to_world(seen_at(&s, s3));
    carry_to(&mut s, sqs, taken);
    let label = s.hud.must_show("建物があります");
    assert!(
        s.hud.is_visible("建物があります"),
        "理由が隠れている: {label:?}"
    );

    // 字の層がカーソルを受けると、運んでいる途中で掴みの系統が止まる
    s.hud
        .frame(vec![egui::Event::PointerMoved(label.rect.center())]);
    assert_eq!(
        s.hud.ctx.layer_id_at(label.rect.center()).map(|l| l.order),
        Some(egui::Order::Background),
        "予告の字がカーソルを受けている"
    );

    // 窓が出る所では、訊かれることを言う
    let ec2 = node(&s, "ec2");
    let other_subnet = {
        let w = s.hud.world();
        let (city, iac) = (w.resource::<CityGraph>(), w.resource::<IaCState>());
        let proj = w.resource::<BoardProjection>();
        let here = seen_at(&s, ec2);
        let shown = enclosures::current(city, proj, iac);
        let from = enclosures::subnet_at(&shown, here).map(|p| p.id.clone());
        (0..GRID_W)
            .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
            .find(|c| {
                proj.node_at(city, *c).is_none()
                    && enclosures::subnet_at(&shown, *c)
                        .is_some_and(|p| Some(&p.id) != from.as_ref())
            })
            .expect("前提: 別の Subnet の空きマス")
    };
    s.hud.world_mut().insert_resource(DragState::default());
    carry_to(&mut s, ec2, cell_to_world(other_subnet));
    let Some(Forecast {
        verdict: Verdict::Asks(what),
        ..
    }) = forecast(&s)
    else {
        panic!("別の Subnet なのに訊かれない: {:?}", forecast(&s));
    };
    assert!(s.hud.is_visible(what), "訊かれることが出ていない");

    s.hud.world_mut().insert_resource(DragState::default());
    s.idle();
    s.idle();
    assert!(forecast(&s).is_none(), "運んでいないのに予告が残っている");
    assert!(!s.hud.is_visible(what), "運んでいないのに字が残っている");
}

/// `at` のマスの4辺に引かれた線の色（枠の線は別のマスにもあるので、中心で絞る）
fn outline(s: &mut Census1, at: (i32, i32)) -> Vec<[u8; 3]> {
    let center = cell_to_world(at);
    let world = s.hud.world_mut();
    let mut q = world.query_filtered::<(&Transform, &Sprite), With<enclosures::EnclosureSprite>>();
    q.iter(world)
        // 菱形の辺の中点は、中心から横16・縦8
        .filter(|(t, _)| {
            let d = (t.translation.truncate() - center).abs();
            (d - Vec2::new(16.0, 8.0)).length() < 0.5
        })
        .map(|(_, sprite)| {
            let c = sprite.color.to_srgba().to_u8_array();
            [c[0], c[1], c[2]]
        })
        .collect()
}

/// 下りるマスを縁取る——置けるなら白、断られるなら赤。建物はカーソルに付いて滑らかに動くので、
/// 縁取りが無いとどのマスへ下りるかが見えない。
#[test]
fn the_landing_cell_is_outlined() {
    let mut s = board(&fixture("showcase"));
    let (sqs, s3) = (node(&s, "sqs"), node(&s, "s3"));
    let taken = seen_at(&s, s3);
    let free = (30, 16);
    carry_to(&mut s, sqs, cell_to_world(free));
    assert!(
        matches!(
            forecast(&s),
            Some(Forecast { at: Some(c), verdict: Verdict::Allowed { note: None } }) if c == free
        ),
        "前提: 空いた地面: {:?}",
        forecast(&s)
    );
    assert_eq!(outline(&mut s, free), vec![[255, 255, 255]; 4]);

    point_at(s.hud.world_mut(), cell_to_world(taken));
    s.idle();
    assert!(outline(&mut s, free).is_empty(), "前のマスの縁取りが残った");
    let red = outline(&mut s, taken);
    assert!(
        red.len() == 4 && red.iter().all(|[r, g, b]| *r > 200 && *g < 140 && *b < 140),
        "断られるマスが赤くない: {red:?}"
    );
}

/// カーソルが盤面を離れたら、戻ることを離す前に言う（窓の外・パネルの上）。
///
/// 掴みの系統は、カーソルがパネルの上にある間は走らない。最後に指していたマスの答えを出し続けると、
/// 「置ける」と言いながら元へ戻す。
#[test]
fn leaving_the_board_says_the_building_goes_back() {
    let mut s = board(&fixture("showcase"));
    let sqs = node(&s, "sqs");
    let home = cell_of(&s, sqs);
    let off = |s: &Census1| {
        matches!(
            forecast(s),
            Some(Forecast { at: None, verdict: Verdict::Refused(why) }) if why.contains("盤面の外")
        )
    };

    // 窓の外
    carry_to(&mut s, sqs, cell_to_world((30, 16)));
    assert!(!off(&s));
    let world = s.hud.world_mut();
    let mut q = world.query::<&mut Window>();
    q.single_mut(world).unwrap().set_cursor_position(None);
    update(&mut s);
    assert!(off(&s), "窓の外なのに: {:?}", forecast(&s));
    release(&mut s);
    assert_eq!(cell_of(&s, sqs), home);
    assert!(
        told(&s).is_some_and(|t| t.contains("盤面の外")),
        "黙って戻した"
    );

    // パネルの上
    s.hud.world_mut().resource_mut::<Notices>().clear_all();
    carry_to(&mut s, sqs, cell_to_world((30, 16)));
    assert!(!off(&s));
    s.hud
        .frame(vec![egui::Event::PointerMoved(egui::pos2(40.0, 450.0))]);
    s.hud.run(bevy_egui::input::write_egui_wants_input_system);
    update(&mut s);
    assert!(off(&s), "パネルの上なのに: {:?}", forecast(&s));
    release(&mut s);
    assert_eq!(cell_of(&s, sqs), home);
    assert!(
        told(&s).is_some_and(|t| t.contains("盤面の外")),
        "黙って戻した"
    );
}

/// 走り出したら、運ぶのをやめて元の場所へ戻す。走行中は動かせないので、予告も出さない。
#[test]
fn starting_the_run_puts_the_building_down() {
    let mut s = board(&fixture("showcase"));
    let sqs = node(&s, "sqs");
    let home = cell_of(&s, sqs);
    carry_to(&mut s, sqs, cell_to_world((30, 16)));
    assert!(forecast(&s).is_some(), "前提: 運んでいる");
    s.hud
        .world_mut()
        .resource_mut::<NextState<Phase>>()
        .set(Phase::Run);
    s.hud.world_mut().run_schedule(StateTransition);
    update(&mut s);
    assert!(s.hud.world().resource::<DragState>().0.is_none());
    update(&mut s);
    assert!(forecast(&s).is_none(), "{:?}", forecast(&s));
    assert_eq!(cell_of(&s, sqs), home);
}

/// 同じマスを指している間は判定し直さない——100棟では、判定が1フレームの時間のほとんどを占める
/// （docs/72 §3）。盤面か設計が変わったら、同じマスでもやり直す。
#[test]
fn the_same_cell_is_judged_only_once() {
    let mut s = board(&fixture("showcase"));
    let sqs = node(&s, "sqs");
    let at = cell_to_world((30, 16));
    carry_to(&mut s, sqs, at);
    let mark = Some(Forecast {
        at: Some((30, 16)),
        verdict: Verdict::Refused("目印".into()),
    });
    let marked = |s: &mut Census1| {
        s.hud.world_mut().resource_mut::<DropForecast>().now = mark.clone();
    };

    marked(&mut s);
    for dx in 1..6 {
        point_at(s.hud.world_mut(), at + Vec2::new(dx as f32, 0.0));
        s.idle();
    }
    assert_eq!(forecast(&s), mark, "マスの中で動かしただけで判定し直した");

    point_at(s.hud.world_mut(), cell_to_world((29, 16)));
    s.idle();
    assert_ne!(forecast(&s), mark, "別のマスなのに前の答えのまま");

    for (what, touch) in [
        (
            "盤面",
            (|w: &mut World| w.resource_mut::<CityGraph>().set_changed()) as fn(&mut World),
        ),
        ("設計", |w| w.resource_mut::<IaCState>().set_changed()),
    ] {
        s.idle();
        marked(&mut s);
        touch(s.hud.world_mut());
        s.idle();
        assert_ne!(forecast(&s), mark, "{what}が変わったのに前の答えのまま");
    }
}

/// 所属しないままの移動だけ、そう言う（docs/52 §3.4）。
///
/// 掴んで移す道は単一の `SubnetId` 前提なので、Group 経由で属す種類を VPC の中へ動かしても正本には
/// 何も書かれない。黙って動くと、入ったように見える。関係ない移動でも出すと、本物の拒否が埋もれる。
#[test]
fn only_a_loose_database_is_told_it_did_not_join_the_vpc() {
    /// `service` を、VPC の中で Subnet の外（帯）か、VPC の外へ運んだときの答え
    fn into(template: &str, service: &str, band: bool) -> Verdict {
        let mut s = board(template);
        let id = node(&s, service);
        let cell = {
            let w = s.hud.world();
            let (city, iac) = (w.resource::<CityGraph>(), w.resource::<IaCState>());
            let proj = w.resource::<BoardProjection>();
            let shown = enclosures::current(city, proj, iac);
            let all = iac_core::enclosure::enclosures_of(iac.resources());
            (0..GRID_W)
                .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
                .filter(|c| proj.node_at(city, *c).is_none())
                .find(|c| match enclosures::drop_target(&shown, &all, *c) {
                    enclosures::DropTarget::Band { .. } => band,
                    enclosures::DropTarget::Outside => !band,
                    enclosures::DropTarget::Subnet(_) => false,
                })
                .expect("前提: 狙う種類の空きマスがある")
        };
        carry_to(&mut s, id, cell_to_world(cell));
        forecast(&s).expect("予告が出ている").verdict
    }
    let grouped = fixture("rds-into-subnet");
    let showcase = fixture("showcase");

    let told = into(LOOSE_DB, "rds", true);
    assert!(
        matches!(&told, Verdict::Allowed { note: Some(n) } if n.contains("VPC には入っていません")),
        "入っていないことを言わない: {told:?}"
    );
    for (what, got) in [
        ("VPC の外へ動かした RDS", into(LOOSE_DB, "rds", false)),
        ("もう属している RDS", into(&grouped, "rds", true)),
        ("Subnet に属さない種類（S3）", into(&showcase, "s3", true)),
    ] {
        assert_eq!(got, Verdict::Allowed { note: None }, "{what}");
    }
}

/// 新しく置く: 予告したとおりのことが起きる。
///
/// 種類ごとに、答えと場所（Subnet の枠・帯・VPC の外）の組が違うマスを1つずつ選んで本当に押し、
/// 名前の窓に答えるところまで回す。断られるマスでは名前を訊かない——打たせてから断ると、打った名前が
/// 無駄になる。
#[test]
fn clicking_does_what_the_forecast_said() {
    let template = fixture("two-vpcs-demo");
    let counts: Vec<[usize; 3]> = std::thread::scope(|scope| {
        let runs: Vec<_> = PLACED
            .iter()
            .map(|service| scope.spawn(|| click_each_kind(&template, service)))
            .collect();
        runs.into_iter()
            .map(|r| r.join().expect("種類ごとに回せる"))
            .collect()
    });
    for (k, what) in ["置く", "窓で訊く", "断る"].into_iter().enumerate() {
        assert!(
            counts.iter().map(|c| c[k]).sum::<usize>() > 0,
            "一度も試していない答えがある: {what}（{counts:?}）"
        );
    }
}

const PLACED: [&str; 4] = ["ec2", "rds", "s3", "lambda"];

/// 土台のサンドボックスは、置ける種類が EC2 だけなので広げて、`service` を選んでおく
pub(super) fn armed(template: &str, service: &str) -> Census1 {
    let mut s = board(template);
    let world = s.hud.world_mut();
    let sref = {
        let catalog = world.resource::<game_app::content::CatalogRes>();
        let def = catalog.0.service(service).expect("カタログに在る");
        ServiceRef::new(&def.id, &def.default_variant().id)
    };
    world
        .resource_mut::<game_app::content::MissionRes>()
        .0
        .placeable = PLACED.map(String::from).to_vec();
    world.resource_mut::<SelectedService>().0 = Some(sref);
    s
}

/// 盤面の `cell` を本当にクリックする（押す・離すを別のフレームで）
pub(super) fn click(s: &mut Census1, cell: (i32, i32)) {
    point_at(s.hud.world_mut(), cell_to_world(cell));
    s.idle();
    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    s.idle();
    press(s.hud.world_mut(), false);
    s.idle();
    press(s.hud.world_mut(), false);
    s.idle();
}

/// 答え（0 置く・1 窓・2 断る）と場所の組ごとに1マスずつ押す。返すのは試した数
fn click_each_kind(template: &str, service: &str) -> [usize; 3] {
    let kind = |v: &Verdict| match v {
        Verdict::Allowed { .. } => 0,
        Verdict::Asks(_) => 1,
        Verdict::Refused(_) => 2,
        Verdict::Home => panic!("置くときに元の場所は無い"),
    };
    let mut picks: std::collections::BTreeMap<(usize, usize), ((i32, i32), Verdict)> =
        Default::default();
    let mut s = armed(template, service);
    let (shown, all) = {
        let w = s.hud.world();
        let iac = w.resource::<IaCState>();
        (
            enclosures::current(
                w.resource::<CityGraph>(),
                w.resource::<BoardProjection>(),
                iac,
            ),
            iac_core::enclosure::enclosures_of(iac.resources()),
        )
    };
    for (x, y) in (0..GRID_W).flat_map(|x| (0..GRID_H).map(move |y| (x, y))) {
        point_at(s.hud.world_mut(), cell_to_world((x, y)));
        update(&mut s);
        if s.hud.world().resource::<GhostAim>().0 != Some((x, y)) {
            continue;
        }
        let f = forecast(&s).unwrap_or_else(|| panic!("{service} ({x},{y}): 予告が無い"));
        assert_eq!(f.at, Some((x, y)));
        let zone = match enclosures::drop_target(&shown, &all, (x, y)) {
            enclosures::DropTarget::Subnet(_) => 0,
            enclosures::DropTarget::Band { .. } => 1,
            enclosures::DropTarget::Outside => 2,
        };
        picks
            .entry((kind(&f.verdict), zone))
            .or_insert(((x, y), f.verdict));
    }
    let zones: BTreeSet<usize> = picks.keys().map(|(_, z)| *z).collect();
    assert_eq!(zones.len(), 3, "前提: {service} を3種類の場所で試せる");

    let mut tried = [0; 3];
    for (cell, verdict) in picks.into_values() {
        tried[kind(&verdict)] += 1;
        let what = format!("{service} を {cell:?} へ（{verdict:?}）");
        let mut s = armed(template, service);
        let before = s.hud.world().resource::<CityGraph>().graph.nodes().len();
        click(&mut s, cell);

        let is_open =
            |s: &Census1, w: FrontWindow| s.hud.world().resource::<FrontDialog>().is_open(w);
        let count = |s: &Census1| s.hud.world().resource::<CityGraph>().graph.nodes().len();
        if let Verdict::Refused(why) = &verdict {
            assert!(!window_open(&s), "{what}: 断るのに名前を訊いた");
            assert_eq!(told(&s).as_ref(), Some(why), "{what}");
            assert!(
                s.hud.world().resource::<SelectedService>().0.is_some(),
                "{what}: 選び直しになった"
            );
            assert_eq!(count(&s), before, "{what}");
            continue;
        }
        assert!(
            is_open(&s, FrontWindow::NameForPlacement),
            "{what}: 名前を訊かない（{:?}）",
            told(&s)
        );
        s.hud.click("決定");
        s.idle();
        let choosing = is_open(&s, FrontWindow::ChooseSubnetForPlacement);
        if matches!(verdict, Verdict::Asks(_)) {
            assert!(choosing, "{what}: Subnet を訊かない（{:?}）", told(&s));
            assert_eq!(count(&s), before, "{what}: 訊く前に置いた");
        } else {
            assert!(!choosing, "{what}: 言っていない窓が出た");
            assert_eq!(told(&s), None, "{what}");
            assert_eq!(count(&s), before + 1, "{what}: 置けていない");
            let city = s.hud.world().resource::<CityGraph>();
            assert!(city.pos.values().any(|c| *c == cell), "{what}: 別のマス");
        }
    }
    tried
}

/// `GLOBAL` の帯を押したら、置けない理由を言う（黙ると、押し損ねたように見える）
#[test]
fn clicking_the_global_strip_says_why_nothing_happened() {
    let mut s = armed(&fixture("two-vpcs-demo"), "ec2");
    click(&mut s, (6, -2));
    assert!(!window_open(&s));
    assert!(
        told(&s).is_some_and(|t| t.contains("GLOBAL の帯には置けません")),
        "黙っている: {:?}",
        told(&s)
    );
}
