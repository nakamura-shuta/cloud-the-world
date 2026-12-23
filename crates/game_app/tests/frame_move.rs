//! 枠ごとの移動（docs/72 §13）。
//!
//! Subnet と VPC の枠を、中の建物と空の枠ごと運ぶ。本番の `Update` を回し、離す前の予告と、離した後の
//! 盤面を突き合わせる。

use super::arrange::{Cells, Frames, cells, design, frames, told, unsaved};
use super::drop_forecast::{board, fixture, release, update};
use super::frame_census::{Census1, point_at, press, spawn_window};
use super::hud_frame::Hud;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::play::Phase;
use game_app::play::design::city::{CityGraph, GRID_H, GRID_W, TILE_H, cell_to_world};
use game_app::play::design::document::IaCState;
use game_app::play::input::camera_pan::BoardClick;
use game_app::play::input::frame_grip::FrameLabels;
use game_app::play::placement::carry::Held;
use game_app::play::placement::{DragInfo, DragState, DropForecast, Verdict};
use game_app::play::project::apply_move;
use game_app::play::rendering::board_view::{BoardProjection, BoardView, EmptySeats};
use game_app::play::rendering::buildings::NodeSprite;
use game_app::play::rendering::enclosures::EnclosureSprite;
use iac_core::LogicalId;
use sim_core::NodeId;
use std::collections::BTreeMap;

type Cell = (i32, i32);

/// VPC 2つ。`A` は EC2 2つの Subnet・空の Subnet・ALB、`B` は EC2 1つ。外に RDS
const TWO_VPCS: &str = r#"{"Resources": {
    "VpcA": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.0.0.0/16"}},
    "UsedA": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "VpcA"}, "CidrBlock": "10.0.1.0/24"}},
    "EmptyA": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "VpcA"}, "CidrBlock": "10.0.2.0/24"}},
    "WebA": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "UsedA"}}},
    "WebA2": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "UsedA"}}},
    "Alb": {"Type": "AWS::ElasticLoadBalancingV2::LoadBalancer", "Properties": {"Type": "application", "Subnets": [{"Ref": "UsedA"}, {"Ref": "EmptyA"}]}},
    "VpcB": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.1.0.0/16"}},
    "UsedB": {"Type": "AWS::EC2::Subnet", "Properties": {"VpcId": {"Ref": "VpcB"}, "CidrBlock": "10.1.1.0/24"}},
    "WebB": {"Type": "AWS::EC2::Instance", "Properties": {"InstanceType": "t3.micro", "SubnetId": {"Ref": "UsedB"}}},
    "Db": {"Type": "AWS::RDS::DBInstance", "Properties": {"DBInstanceClass": "db.t3.small", "Engine": "mysql"}}
}}"#;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn owner(s: &Census1, name: &str) -> NodeId {
    let iac = s.hud.world().resource::<IaCState>();
    let found = iac.bindings.owner_of(&id(name));
    found.unwrap_or_else(|| panic!("前提: {name} が盤面に居る"))
}

fn put(s: &mut Census1, at: &[(&str, Cell)]) {
    for (name, cell) in at {
        let node = owner(s, name);
        apply_move(
            &mut s.hud.world_mut().resource_mut::<CityGraph>(),
            node,
            *cell,
        );
    }
    update(s);
}

const HOMES: [(&str, Cell); 5] = [
    ("WebA", (8, 7)),
    ("WebA2", (10, 8)),
    ("Alb", (12, 7)),
    ("WebB", (24, 12)),
    ("Db", (2, 16)),
];

fn two_vpcs() -> Census1 {
    let mut s = board(TWO_VPCS);
    put(&mut s, &HOMES);
    s
}

/// 掴む点。どこを掴んでも、動く量は同じになる
const GRIP: Cell = (15, 9);

/// 枠 `name` を掴む
fn grab(s: &mut Census1, name: &str) {
    let w = s.hud.world_mut();
    let grabbed = DragInfo::frame(
        w.resource::<CityGraph>(),
        w.resource::<BoardProjection>(),
        w.resource::<IaCState>(),
        &id(name),
        cell_to_world(GRIP),
    );
    let grabbed = grabbed.unwrap_or_else(|| panic!("前提: 枠 {name} が見えている"));
    w.insert_resource(DragState(Some(grabbed)));
    press(w, true);
}

/// 掴んだものを `by` マスだけ動かした所で止め、予告を読む
fn carry(s: &mut Census1, by: Cell) -> Verdict {
    point_at(s.hud.world_mut(), cell_to_world(shifted(GRIP, by)));
    update(s);
    let now = s.hud.world().resource::<DropForecast>().now.clone();
    now.expect("予告が出ている").verdict
}

fn shifted(c: Cell, by: Cell) -> Cell {
    (c.0 + by.0, c.1 + by.1)
}

const GOES: Verdict = Verdict::Allowed { note: None };

/// `who` の建物と `with` の枠だけが、同じだけ動いた
#[track_caller]
fn assert_moved(before: &(Cells, Frames), s: &Census1, who: &[&str], with: &[&str], by: Cell) {
    let mut cells_after = before.0.clone();
    for name in who {
        let cell = cells_after.get_mut(&owner(s, name)).unwrap();
        *cell = shifted(*cell, by);
    }
    assert_eq!(cells(s), cells_after, "動くはずの建物だけが動いていない");
    let now = frames(s);
    for name in with {
        let (min, max) = before.1[*name];
        assert_eq!(
            now[*name],
            (shifted(min, by), shifted(max, by)),
            "{name} の枠が、中と同じだけ動いていない"
        );
    }
}

/// Subnet を運ぶと、属する建物が並びを保って動く。所属・正本・配線・変更回数・上書きは変わらない
#[test]
fn a_subnet_carries_the_buildings_that_belong_to_it() {
    let mut s = two_vpcs();
    let (before, facts) = ((cells(&s), frames(&s)), design(&s));
    let by = (1, -3);
    grab(&mut s, "UsedA");
    assert_eq!(carry(&mut s, by), GOES);
    assert_eq!(cells(&s), before.0, "離す前に設計が動いた");
    release(&mut s);
    assert_moved(&before, &s, &["WebA", "WebA2"], &["UsedA"], by);
    assert_eq!(design(&s), facts, "位置のほかが変わった");
    assert!(
        unsaved(&s) || {
            s.idle();
            unsaved(&s)
        },
        "動かしたのに未保存にならない"
    );
}

/// VPC を運ぶと、Subnet・空の枠・Subnet に属さない建物まで、並びを保って動く
#[test]
fn a_vpc_carries_its_subnets_empty_frames_and_buildings() {
    let mut s = two_vpcs();
    let (before, facts) = ((cells(&s), frames(&s)), design(&s));
    let by = (3, 5);
    grab(&mut s, "VpcA");
    assert_eq!(carry(&mut s, by), GOES);
    release(&mut s);
    let all = ["UsedA", "EmptyA", "VpcA"];
    assert_moved(&before, &s, &["WebA", "WebA2", "Alb"], &all, by);
    assert_eq!(design(&s), facts, "位置のほかが変わった");
    // 空の枠の席は設計に無い——離した後に選び直して、元へ戻ったりずれたりしない
    let settled = frames(&s);
    for _ in 0..3 {
        s.idle();
    }
    assert_eq!(frames(&s), settled, "離した後に枠が動いた");
}

/// 1つでも動かせなければ、理由を先に出し、離しても何も動かさない（docs/72 §13.4）
#[test]
fn a_frame_that_cannot_move_whole_does_not_move_at_all() {
    let far = (2, 16);
    for (why, frame, db, by) in [
        ("盤面の外", "VpcA", far, (-9, 0)),
        ("GLOBAL の帯", "UsedA", far, (0, -9)),
        // `WebA2` の行き先だけがふさがっている
        ("建物があります", "UsedA", (10, 12), (0, 4)),
        ("重なります", "VpcA", far, (10, 4)),
        // `UsedA` の行き先の、どの建物にも当たらない所に居る
        ("よその建物を囲みます", "UsedA", (9, 12), (0, 5)),
        // 空の枠 `EmptyA` の行き先に居る。空の枠だけを別の所へずらして通さない
        (
            "EmptyA の枠がよその建物を囲みます",
            "VpcA",
            (18, 13),
            (3, 5),
        ),
        // 隣の VPC に触れるだけ。空の枠が先に当たる向きでも、相手の名前を言う
        ("VpcB", "VpcA", far, (4, 5)),
        ("建物が1つもありません", "EmptyA", far, (0, 1)),
    ] {
        let mut s = two_vpcs();
        put(&mut s, &[("Db", db)]);
        let before = (cells(&s), frames(&s));
        grab(&mut s, frame);
        let Verdict::Refused(said) = carry(&mut s, by) else {
            panic!("{why}: {frame} を {by:?} 動かせてしまう");
        };
        assert!(said.contains(why), "「{why}」のはずが「{said}」");
        release(&mut s);
        assert_eq!((cells(&s), frames(&s)), before, "{why}: 断ったのに動いた");
        assert_eq!(told(&s), Some(said), "離した後の理由が、予告と違う");
    }
}

/// 断らないもの: 一緒に動く建物が居たマスと、動かす前から囲んでいたよその建物。
/// 後のほうを断ると、重なった盤面から抜け出せない。
#[test]
fn a_frame_is_not_stopped_by_what_was_already_so() {
    for (frame, db, by) in [
        // `WebA2` が、`WebA` の居たマスへ来る
        ("UsedA", (2, 16), (-2, -1)),
        // `Db` は、動かす前も後も `UsedA` の枠の中に見える
        ("UsedA", (9, 7), (-1, 0)),
    ] {
        let mut s = two_vpcs();
        put(&mut s, &[("Db", db)]);
        grab(&mut s, frame);
        assert_eq!(carry(&mut s, by), GOES, "{frame} を {by:?}");
    }
}

/// 予告で「動かせる」なら、枠も建物も空の枠も同じだけ動く。「断る」なら何も動かない。
///
/// 枠のある見本の全部の枠を、4マス以内の全部の行き先へ運ぶ。
#[test]
fn every_frame_moves_whole_or_not_at_all() {
    let samples = [
        "showcase",
        "two-vpcs-demo",
        "enclosure-demo",
        "tight-subnets",
        "long-names-demo",
        "rds-into-subnet",
    ];
    let counts: Vec<[usize; 2]> = std::thread::scope(|scope| {
        let runs: Vec<_> = samples
            .iter()
            .map(|name| scope.spawn(move || carry_every_frame(name)))
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    });
    let [goes, refused] = counts
        .iter()
        .fold([0, 0], |a, b| [a[0] + b[0], a[1] + b[1]]);
    assert!(
        goes > 100 && refused > 100,
        "片方の答えしか見ていない: 動く {goes}・断る {refused}"
    );
}

fn put_back(s: &mut Census1, at: &Cells, seats: &EmptySeats) {
    let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
    for (node, cell) in at {
        apply_move(&mut city, *node, *cell);
    }
    let mut proj = s.hud.world_mut().resource_mut::<BoardProjection>();
    proj.empty_seats = seats.clone();
    // 着地の途中を残さない——次に掴むと、見えている所から運び始める
    proj.landing = None;
    update(s);
}

/// 動いた数と、断られた数
fn carry_every_frame(name: &str) -> [usize; 2] {
    let mut s = board(&fixture(name));
    let before = (cells(&s), frames(&s));
    let seats = s
        .hud
        .world()
        .resource::<BoardProjection>()
        .empty_seats
        .clone();
    let mut seen = [0, 0];
    for frame in before.1.keys() {
        for by in (-4..=4).flat_map(|x| (-4..=4).map(move |y| (x, y))) {
            if by == (0, 0) {
                continue;
            }
            grab(&mut s, frame);
            let load = {
                let drag = s.hud.world().resource::<DragState>();
                drag.0.as_ref().unwrap().load.clone()
            };
            let said = carry(&mut s, by);
            release(&mut s);
            let mut expect = before.clone();
            if said == GOES {
                seen[0] += 1;
                for node in load.nodes.keys() {
                    let cell = expect.0.get_mut(node).unwrap();
                    *cell = shifted(*cell, by);
                }
            } else {
                seen[1] += 1;
                assert!(
                    matches!(said, Verdict::Refused(_)),
                    "{name}/{frame}: {said:?}"
                );
                assert_eq!(
                    frames(&s),
                    before.1,
                    "{name}/{frame} {by:?}: 断ったのに枠が動いた"
                );
            }
            assert_eq!(
                cells(&s),
                expect.0,
                "{name}/{frame} {by:?}: {said:?}（動く前 {:?}）",
                before.0
            );
            if said == GOES {
                let now = frames(&s);
                for f in &load.frames {
                    // 盤面の縁では余白だけが削れる
                    let (min, max) = before.1[f.as_str()];
                    let clipped = (min.0.min(min.1) == 0)
                        || max.0 == GRID_W - 1
                        || max.1 == GRID_H - 1
                        || now[f.as_str()].0.0.min(now[f.as_str()].0.1) == 0
                        || now[f.as_str()].1.0 == GRID_W - 1
                        || now[f.as_str()].1.1 == GRID_H - 1;
                    assert!(
                        clipped || now[f.as_str()] == (shifted(min, by), shifted(max, by)),
                        "{name}/{frame} {by:?}: {f} の枠が一緒に動いていない"
                    );
                }
            }
            put_back(&mut s, &before.0, &seats);
            assert_eq!(frames(&s), before.1, "前提: 元へ戻した");
        }
    }
    seen
}

// ---- 名札を掴む（docs/72 §13.3）----

/// 窓と egui の画面の大きさをそろえた盤面。名札は egui が描いた所を、窓のカーソルで押す
fn on_screen() -> Census1 {
    let mut hud = Hud::sandbox_sized(2400.0, 1400.0);
    hud.import("frame-move", TWO_VPCS);
    spawn_window(hud.world_mut());
    let world = hud.world_mut();
    for mut p in world.query::<&mut Projection>().iter_mut(world) {
        if let Projection::Orthographic(o) = &mut *p {
            o.area = Rect::new(-1200.0, -700.0, 1200.0, 700.0);
        }
    }
    let mut s = Census1::new(hud);
    put(&mut s, &HOMES);
    s.idle();
    s.idle();
    s
}

/// 名札の真ん中（画面の座標）
fn label(s: &Census1, name: &str) -> Vec2 {
    let labels = &s.hud.world().resource::<FrameLabels>().0;
    let found = labels.iter().find(|(l, _)| l.as_str() == name);
    found
        .unwrap_or_else(|| panic!("{name} の名札が無い: {labels:?}"))
        .1
        .center()
}

fn point_px(s: &mut Census1, at: Vec2) {
    point_at(s.hud.world_mut(), Vec2::new(at.x - 1200.0, 700.0 - at.y));
}

fn button(s: &mut Census1, down: bool) {
    let mut b = s.hud.world_mut().resource_mut::<ButtonInput<MouseButton>>();
    b.clear();
    if down {
        b.press(MouseButton::Left);
    } else {
        b.release(MouseButton::Left);
    }
    s.idle();
    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
}

/// `from` を押して `by`（画面の px）だけ運ぶ。離さない
fn drag_px(s: &mut Census1, from: Vec2, by: Vec2) {
    point_px(s, from);
    s.idle();
    button(s, true);
    point_px(s, from + by);
    s.idle();
}

/// マス `by` ぶんの、画面での動き
fn px(by: Cell) -> Vec2 {
    let world = cell_to_world(by) - cell_to_world((0, 0));
    Vec2::new(world.x, -world.y)
}

fn camera(s: &mut Census1) -> Vec3 {
    let w = s.hud.world_mut();
    let mut q = w.query_filtered::<&Transform, With<Camera2d>>();
    q.single(w).unwrap().translation
}

fn held(s: &Census1) -> Option<Held> {
    let drag = s.hud.world().resource::<DragState>();
    drag.0.as_ref().map(|d| d.held.clone())
}

#[test]
fn dragging_a_label_moves_the_frame_and_not_the_board() {
    let mut s = on_screen();
    let (before, eye) = ((cells(&s), frames(&s)), camera(&mut s));
    let (by, at) = ((1, -3), label(&s, "UsedA"));
    drag_px(&mut s, at, px(by));
    assert_eq!(held(&s), Some(Held::Frame(id("UsedA"))));
    button(&mut s, false);
    assert_moved(&before, &s, &["WebA", "WebA2"], &["UsedA"], by);
    assert_eq!(camera(&mut s), eye, "枠と一緒に盤面まで動いた");
    assert_eq!(held(&s), None);
}

/// 動かさずに離したら、名札が無いのと同じ——下のマスのクリックになる
#[test]
fn clicking_a_label_clicks_the_cell_beneath_it() {
    let mut s = on_screen();
    let before = cells(&s);
    let at = label(&s, "VpcA");
    drag_px(&mut s, at, Vec2::X * 3.0);
    assert_eq!(held(&s), None, "まだ動かしていない");
    button(&mut s, false);
    assert_eq!(
        s.hud.world().resource::<BoardClick>().0,
        Some(at + Vec2::X * 3.0)
    );
    assert_eq!(cells(&s), before);
}

/// 名札に建物の絵が重なっていたら、建物を掴む（いままでと同じ）
#[test]
fn a_building_under_a_label_is_grabbed_first() {
    let mut s = on_screen();
    let at = label(&s, "VpcA");
    let world = Vec2::new(at.x - 1200.0, 700.0 - at.y);
    // 名札のすぐ下のマスに置くと、絵が名札に掛かる
    let cell = (0..GRID_W)
        .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
        .filter(|c| cell_to_world(*c).y < world.y - 2.0)
        .min_by_key(|c| cell_to_world(*c).distance(world) as i32)
        .unwrap();
    put(&mut s, &[("Db", cell)]);
    s.idle();
    assert_eq!(label(&s, "VpcA"), at, "前提: 名札は動いていない");
    drag_px(&mut s, at, px((0, -3)));
    let tall = owner(&s, "Db");
    assert_eq!(held(&s), Some(Held::Building(tall)));
}

/// 設計の最中だけ掴める。走らせている間は、名札の上でも盤面が動く
#[test]
fn a_label_pans_the_board_while_the_simulation_runs() {
    let mut s = on_screen();
    let (before, eye) = (cells(&s), camera(&mut s));
    let w = s.hud.world_mut();
    w.resource_mut::<NextState<Phase>>().set(Phase::Run);
    w.run_schedule(StateTransition);
    s.idle();
    let at = label(&s, "UsedA");
    drag_px(&mut s, at, px((1, 2)));
    assert_eq!(held(&s), None);
    assert_ne!(camera(&mut s), eye, "盤面が動かない");
    button(&mut s, false);
    assert_eq!(cells(&s), before);
}

/// 掴めるところでだけ、カーソルが掴む形になる
#[test]
fn the_cursor_shows_where_a_frame_can_be_grabbed() {
    let icon = |s: &mut Census1| {
        s.idle();
        s.hud.frame(vec![]).platform_output.cursor_icon
    };
    let mut s = on_screen();
    let at = label(&s, "UsedA");
    point_px(&mut s, at);
    assert_eq!(icon(&mut s), egui::CursorIcon::Grab, "名札の上");
    drag_px(&mut s, at, px((1, -3)));
    assert_eq!(icon(&mut s), egui::CursorIcon::Grabbing, "運んでいる");
    button(&mut s, false);
    point_at(s.hud.world_mut(), cell_to_world((2, 2)));
    assert_eq!(icon(&mut s), egui::CursorIcon::Default, "空き地");
}

/// 名札の上でも、egui はポインタを受けない——受けると、盤面の系統が全部止まって掴めない
#[test]
fn a_label_does_not_take_the_pointer() {
    let mut s = on_screen();
    let at = label(&s, "UsedA");
    let mut layer = |at: Vec2| {
        let at = egui::pos2(at.x, at.y);
        s.hud.hover_at(at);
        s.hud.ctx.layer_id_at(at)
    };
    assert_eq!(layer(at), layer(at + Vec2::Y * 60.0), "空き地と違う答え");
}

/// 名札を描かなくなったら、その跡地では掴めない
#[test]
fn a_label_that_is_gone_cannot_be_grabbed() {
    let mut s = on_screen();
    assert!(
        !s.hud.world().resource::<FrameLabels>().0.is_empty(),
        "前提"
    );
    let w = s.hud.world_mut();
    w.insert_resource(BoardView::Unset);
    // 土台の1フレームは見ている地域を選び直すので、描く系統だけを回す
    let mut draw = Schedule::default();
    draw.add_systems(game_app::play::rendering::enclosures::draw_enclosure_labels);
    draw.run(w);
    assert!(s.hud.world().resource::<FrameLabels>().0.is_empty());
}

// ---- 運んでいる間と、離した後の絵（docs/72 §13.1）----

/// 運んでいるものを、置いてあるものより浮かせる高さ
const LIFT: Vec2 = Vec2::new(0.0, TILE_H * 0.25);

/// 盤面に見えているもの。位置はどれもワールドの座標
#[derive(Clone, Debug)]
struct Look {
    buildings: BTreeMap<String, Vec3>,
    labels: BTreeMap<String, Vec2>,
    /// 枠の線の真ん中（行き先の縁取りは除く）
    lines: Vec<Vec2>,
}

const WHITE: Color = Color::srgb(1.0, 1.0, 1.0);
const RED: Color = Color::srgb(0.90, 0.47, 0.43);

/// 枠の線の、真ん中と色
fn all_lines(s: &mut Census1) -> Vec<(Vec2, Color)> {
    let w = s.hud.world_mut();
    let mut q = w.query_filtered::<(&Transform, &Sprite), With<EnclosureSprite>>();
    q.iter(w)
        .map(|(t, sprite)| (t.translation.truncate(), sprite.color))
        .collect()
}

fn look(s: &mut Census1) -> Look {
    let lines = all_lines(s).into_iter();
    let lines = lines.filter(|(_, c)| *c != WHITE && *c != RED);
    let names = HOMES.map(|(name, _)| (owner(s, name), name.to_owned()));
    let labels = &s.hud.world().resource::<FrameLabels>().0;
    let labels = labels.iter().map(|(id, r)| {
        let at = r.center();
        (id.to_string(), Vec2::new(at.x - 1200.0, 700.0 - at.y))
    });
    let (labels, lines) = (labels.collect(), lines.map(|(at, _)| at).collect());
    let w = s.hud.world_mut();
    let mut q = w.query::<(&NodeSprite, &Transform)>();
    let at: BTreeMap<NodeId, Vec3> = q.iter(w).map(|(n, t)| (n.0, t.translation)).collect();
    Look {
        buildings: names.into_iter().map(|(id, n)| (n, at[&id])).collect(),
        labels,
        lines,
    }
}

/// 枠の4つの角
fn outline_of((min, max): (Cell, Cell)) -> [Vec2; 4] {
    let corner = |x: i32, y: i32| (cell_to_world((x - 1, y - 1)) + cell_to_world((x, y))) / 2.0;
    let (r, b) = (max.0 + 1, max.1 + 1);
    [
        corner(min.0, min.1),
        corner(r, min.1),
        corner(r, b),
        corner(min.0, b),
    ]
}

impl Look {
    /// `who` の建物と `with` の枠（いま `at` にある）だけを `by` ずらした絵
    fn shifted(&self, who: &[&str], with: &[&str], at: &Frames, by: Vec2) -> Self {
        let mut to = self.clone();
        for name in who {
            *to.buildings.get_mut(*name).unwrap() += by.extend(0.0);
        }
        for name in with {
            *to.labels.get_mut(*name).unwrap() += by;
            let c = outline_of(at[*name]);
            for (line, was) in to.lines.iter_mut().zip(&self.lines) {
                let on = |i: usize| {
                    let (a, b) = (c[i], c[(i + 1) % 4]);
                    (a.distance(*was) + b.distance(*was) - a.distance(b)).abs() < 0.01
                };
                if (0..4).any(on) {
                    *line = *was + by;
                }
            }
        }
        to
    }

    #[track_caller]
    fn assert_is(&self, want: &Look, what: &str) {
        let near = |a: Vec2, b: Vec2| a.distance(b) < 0.2;
        for (name, at) in &want.buildings {
            let now = self.buildings[name];
            let (now, at) = (now.truncate(), at.truncate());
            assert!(near(now, at), "{what}: 建物 {name} が {now}（{at} のはず）");
        }
        for (name, at) in &want.labels {
            let now = self.labels[name];
            assert!(
                near(now, *at),
                "{what}: 名札 {name} が {now}（{at} のはず）"
            );
        }
        let (now, want) = (&self.lines, &want.lines);
        assert_eq!(now.len(), want.len(), "{what}: 枠の線の数");
        let lost: Vec<_> = want
            .iter()
            .filter(|at| !now.iter().any(|n| near(*n, **at)))
            .collect();
        assert!(lost.is_empty(), "{what}: 枠の線が無い所 {lost:?}");
    }
}

/// 進めた時計は次のフレームでも同じだけ進む。止めないと、掴み直す間に着地が終わる
fn stop_the_clock(s: &mut Census1) {
    let mut time = s.hud.world_mut().resource_mut::<Time>();
    time.advance_by(std::time::Duration::ZERO);
}

/// 運ぶ枠と、一緒に動く建物・枠
const LOADS: [(&str, &[&str], &[&str]); 2] = [
    ("UsedA", &["WebA", "WebA2"], &["UsedA"]),
    (
        "VpcA",
        &["WebA", "WebA2", "Alb"],
        &["VpcA", "UsedA", "EmptyA"],
    ),
];

/// 運んでいる間、枠・名札・建物がひとかたまりでカーソルに付いてくる。よその物は動かない
#[test]
fn the_load_travels_with_the_pointer_in_one_piece() {
    for (frame, who, with) in LOADS {
        let mut s = on_screen();
        let (rest, at) = (look(&mut s), frames(&s));
        // マスの幅の倍数ではない——マスごとに飛ぶのではなく、カーソルに付いてくる
        let by = Vec2::new(37.0, -23.0);
        let from = label(&s, frame);
        drag_px(&mut s, from, by);
        let now = look(&mut s);
        let off = Vec2::new(by.x, -by.y) + LIFT;
        now.assert_is(&rest.shifted(who, with, &at, off), frame);

        // 荷物はほかの建物より手前。荷物どうしの前後は変わらない
        let z = |name: &str| now.buildings[name].z;
        assert!(z("WebA2") > z("WebA"), "{frame}: 荷物の前後が変わった");
        for other in ["WebB", "Db"] {
            assert!(z("WebA") > z(other), "{frame}: {other} の後ろへ隠れる");
        }
    }
}

/// 下りる場所を、枠の大きさで縁取る。動かせるなら白、断られるなら赤
#[test]
fn the_landing_place_is_outlined_at_the_size_of_the_frame() {
    for (frame, by, color) in [
        ("UsedA", (1, -3), WHITE),
        // 足元のマスが元の枠の中。元の枠を「入る先」として光らせない
        ("UsedA", (-1, 0), WHITE),
        ("VpcA", (3, 5), WHITE),
        ("VpcA", (10, 4), RED),
        // 余白が盤面の縁で削れる
        ("VpcA", (-7, 0), WHITE),
    ] {
        let mut s = on_screen();
        let (min, max) = frames(&s)[frame];
        let from = label(&s, frame);
        drag_px(&mut s, from, px(by));
        let min = shifted(min, by);
        let c = outline_of(((min.0.max(0), min.1.max(0)), shifted(max, by)));
        let marks: Vec<_> = all_lines(&mut s)
            .into_iter()
            .filter(|(_, c)| *c == WHITE || *c == RED)
            .collect();
        assert_eq!(marks.len(), 4, "{frame} {by:?}: {marks:?}");
        for i in 0..4 {
            let mid = (c[i] + c[(i + 1) % 4]) / 2.0;
            assert!(
                marks
                    .iter()
                    .any(|(at, is)| at.distance(mid) < 0.2 && *is == color),
                "{frame} {by:?}: {mid} に {color:?} の線が無い: {marks:?}"
            );
        }
    }
}

/// 離した所から、枠と建物が一緒に滑って着く。断られたら、一緒に元へ戻る
#[test]
fn the_load_glides_home_in_one_piece() {
    let empty: (&str, &[&str], &[&str]) = ("EmptyA", &[], &["EmptyA"]);
    for ((frame, who, with), by) in [
        // どちらも、残る空の枠を押しのけない行き先
        (LOADS[0], (-1, -3)),
        (LOADS[1], (3, 5)),
        (LOADS[1], (10, 4)),
        (empty, (0, 1)),
    ] {
        let mut s = on_screen();
        let from = label(&s, frame);
        // マスの真ん中から少し外して離す
        drag_px(&mut s, from, px(by) + Vec2::new(5.0, 3.0));
        let carried = look(&mut s);
        button(&mut s, false);
        let let_go = look(&mut s);
        s.after(40);
        let halfway = look(&mut s);
        s.after(1000);
        s.idle();
        let (rest, at) = (look(&mut s), frames(&s));

        let what = format!("{frame} {by:?}");
        let off = |l: &Look| l.labels[frame] - rest.labels[frame];
        // 離した瞬間は、運んでいたときに見えていた所のまま（親の VPC だけは、もう伸び縮みしている）
        let jump = let_go.labels[frame] - carried.labels[frame];
        assert!(jump.length() < 0.2, "{what}: 離した瞬間に {jump} 跳ねた");
        let (start, mid) = (off(&let_go).length(), off(&halfway).length());
        assert!(0.5 < mid && mid < start - 0.5, "{what}: {start} → {mid}");
        for l in [&let_go, &halfway] {
            l.assert_is(&rest.shifted(who, with, &at, off(l)), &what);
        }
    }
}

/// 着地の途中で掴み直すと、見えている所から運び始める
#[test]
fn a_frame_grabbed_while_landing_starts_where_it_is_seen() {
    let (frame, who, with) = LOADS[0];
    let mut s = on_screen();
    let from = label(&s, frame);
    drag_px(&mut s, from, px((1, -3)) + Vec2::X * 12.0);
    button(&mut s, false);
    s.after(20);
    stop_the_clock(&mut s);
    let (seen, from) = (look(&mut s), label(&s, frame));
    let off = {
        let at = cell_to_world(shifted((8, 7), (1, -3)));
        seen.buildings["WebA"].truncate() - at
    };
    assert!(off.length() > 1.0, "前提: まだ着地の途中");
    drag_px(&mut s, from, Vec2::X * 7.0);
    let now = look(&mut s);
    for name in who {
        let moved = (now.buildings[*name] - seen.buildings[*name]).truncate();
        assert!(moved.distance(Vec2::X * 7.0 + LIFT) < 0.2, "{name} {moved}");
    }
    let moved = now.labels[with[0]] - seen.labels[with[0]];
    assert!(moved.distance(Vec2::X * 7.0 + LIFT) < 0.2, "名札 {moved}");
}

/// 1棟だけが着地の途中のときに枠を掴んでも、止まっていた残りは跳ねない
#[test]
fn a_building_still_landing_does_not_shift_the_rest_of_the_frame() {
    let mut s = on_screen();
    let foot = cell_to_world((8, 7));
    let from = Vec2::new(foot.x + 1200.0, 700.0 - foot.y - 2.0);
    drag_px(&mut s, from, px((0, 1)) + Vec2::X * 12.0);
    assert_eq!(held(&s), Some(Held::Building(owner(&s, "WebA"))), "前提");
    button(&mut s, false);
    s.after(20);
    stop_the_clock(&mut s);
    let (seen, from) = (look(&mut s), label(&s, "UsedA"));
    drag_px(&mut s, from, Vec2::X * 7.0);
    let moved = look(&mut s).buildings["WebA2"] - seen.buildings["WebA2"];
    let moved = moved.truncate();
    assert!(moved.distance(Vec2::X * 7.0 + LIFT) < 0.2, "{moved}");
}

/// 動かせない理由は、カーソルのそばに出す。大きい枠では、中の建物の足元は離れすぎている
#[test]
fn the_reason_is_told_beside_the_pointer() {
    let mut s = on_screen();
    let (from, by) = (label(&s, "VpcA"), px((10, 4)));
    drag_px(&mut s, from, by);
    // egui は、初めて出す字を1フレームは測るだけで描かない
    s.idle();
    let said = s.hud.must_show("重なります").rect;
    let pointer = from + by;
    let far = said.distance_to_pos(egui::pos2(pointer.x, pointer.y));
    assert!(far < 48.0, "カーソルから {far}px 離れている: {said:?}");
}
