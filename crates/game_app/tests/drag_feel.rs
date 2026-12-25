//! 運んでいる建物と、それに付く物の見え方（docs/72 順1）。
//!
//! 本番の `Update` を丸ごと回し、本物のマウス入力で掴んで運ぶ。系統を1つずつ並べる試験では、
//! 登録の順序や「描き直す条件」の漏れ（印だけが元のマスに残る）を見つけられない。

use super::frame_census::{Census1, assert_only_drawing_was_skipped, point_at, spawn_window};
use super::hud_frame::Hud;
use bevy::prelude::*;
use bevy_egui::egui;
use game_app::play::design::city::{CityGraph, TILE_H, cell_to_world};
use game_app::play::input::gesture::UiPanels;
use game_app::play::placement::DragState;
use game_app::play::placement::carry::Held;
use game_app::play::rendering::buildings::{
    GateSprite, NodeSprite, PermissionBadge, UnconnectedBadge,
};
use game_app::play::rendering::traffic::EdgeSprite;
use sim_core::NodeId;

const LIFT: Vec2 = Vec2::new(0.0, TILE_H * 0.25);

/// `Lone` は線が無く権限も欠けた Lambda、`From` → `To` は線で結んだキュー
fn board() -> (Census1, NodeId, NodeId, NodeId) {
    let mut hud = Hud::sandbox();
    hud.import(
        "drag-feel",
        r#"{"Resources": {
            "Lone": {"Type": "AWS::Lambda::Function", "Properties": {"MemorySize": 128}},
            "From": {"Type": "AWS::SQS::Queue", "Properties": {}},
            "To": {"Type": "AWS::SQS::Queue", "Properties": {}}
        }}"#,
    );
    let (lone, from, to) = {
        let mut city = hud.world_mut().resource_mut::<CityGraph>();
        let of = |city: &CityGraph, service: &str| -> Vec<NodeId> {
            city.graph
                .nodes()
                .iter()
                .filter(|n| n.service.service == service)
                .map(|n| n.id)
                .collect()
        };
        let (lambda, queues) = (of(&city, "lambda"), of(&city, "sqs"));
        assert!(
            lambda.len() == 1 && queues.len() == 2,
            "前提: 取り込んだ建物が違う: {:?}",
            city.graph
                .nodes()
                .iter()
                .map(|n| &n.service)
                .collect::<Vec<_>>()
        );
        assert!(city.graph.connect(queues[0], queues[1]), "前提: 線を足せる");
        // 互いに離して置く——近いと、線や隣の建物が先にクリックを受ける
        for (id, cell) in [
            (lambda[0], (8, 4)),
            (queues[0], (18, 5)),
            (queues[1], (18, 13)),
        ] {
            game_app::play::project::apply_move(&mut city, id, cell);
        }
        (lambda[0], queues[0], queues[1])
    };
    spawn_window(hud.world_mut());
    (Census1::new(hud), lone, from, to)
}

fn home(s: &Census1, id: NodeId) -> Vec2 {
    cell_to_world(s.hud.world().resource::<CityGraph>().pos[&id])
}

/// `id` の足元を掴み、`by` だけ運んで1フレーム回す
pub(super) fn carry(s: &mut Census1, id: NodeId, by: Vec2) {
    let at = home(s, id) + Vec2::Y;
    point_at(s.hud.world_mut(), at);
    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .press(MouseButton::Left);
    s.idle();
    let held = |s: &Census1| {
        let drag = s.hud.world().resource::<DragState>();
        drag.0.as_ref().map(|d| (d.held.clone(), d.dragging))
    };
    assert_eq!(
        held(s),
        Some((Held::Building(id), false)),
        "前提: 押した建物を掴めていない"
    );
    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .clear();
    point_at(s.hud.world_mut(), at + by);
    s.idle();
    assert_eq!(
        held(s),
        Some((Held::Building(id), true)),
        "前提: 運んでいる状態になっていない"
    );
}

/// カーソルを左パネルの上へ動かす。窓と egui の両方が同じ所を指す
pub(super) fn over_the_left_panel(s: &mut Census1) {
    let at = Vec2::new(40.0, 450.0);
    point_at(s.hud.world_mut(), Vec2::new(at.x - 1200.0, 700.0 - at.y));
    s.hud
        .frame(vec![egui::Event::PointerMoved(egui::pos2(at.x, at.y))]);
    s.hud.run(bevy_egui::input::write_egui_wants_input_system);
    let panels = &s.hud.world().resource::<UiPanels>().0;
    assert!(
        panels.iter().any(|r| r.contains(at)),
        "前提: パネルの上に居ない: {panels:?}"
    );
}

/// `C` の付いた絵のうち、`is` に当たる1つの位置
fn place<C: Component>(s: &mut Census1, is: impl Fn(&C) -> bool) -> Vec3 {
    let world = s.hud.world_mut();
    let mut q = world.query::<(&C, &Transform)>();
    let found: Vec<Vec3> = q
        .iter(world)
        .filter(|(c, _)| is(c))
        .map(|(_, t)| t.translation)
        .collect();
    assert_eq!(found.len(), 1, "絵が1つではない: {found:?}");
    found[0]
}

/// 線 `a`→`b` の両端（片が1つの実線）
fn wire(s: &mut Census1) -> (Vec2, Vec2) {
    let world = s.hud.world_mut();
    let mut q = world.query::<(&EdgeSprite, &Transform, &Sprite)>();
    let found: Vec<_> = q
        .iter(world)
        .map(|(_, t, sprite)| {
            let half = sprite.custom_size.expect("線の長さ").x / 2.0;
            let along = (t.rotation * Vec3::X).truncate() * half;
            let c = t.translation.truncate();
            (c - along, c + along)
        })
        .collect();
    assert_eq!(found.len(), 1, "線が1本ではない: {found:?}");
    found[0]
}

/// 未接続の印・権限の印・門は、運んでいる建物と一緒に動く。
///
/// 残ると、建物の居ないマスに印だけが浮く。
#[test]
fn the_marks_travel_with_the_building_being_carried() {
    let (mut s, lone, _, _) = board();
    let all = |s: &mut Census1| {
        [
            ("建物", place::<NodeSprite>(s, |c| c.0 == lone)),
            ("未接続の印", place::<UnconnectedBadge>(s, |c| c.0 == lone)),
            ("権限の印", place::<PermissionBadge>(s, |c| c.0 == lone)),
            ("門", place::<GateSprite>(s, |c| c.0 == lone)),
        ]
    };
    let before = all(&mut s);
    let by = Vec2::new(70.5, 41.0);
    carry(&mut s, lone, by);
    let after = all(&mut s);
    // ずれた物は全部並べる——1つ目で止めると、残りの取り残しが見えない
    let left: Vec<_> = before
        .iter()
        .zip(&after)
        .map(|((what, b), (_, a))| (*what, (*a - *b).truncate()))
        .filter(|(_, moved)| (*moved - (by + LIFT)).length() >= 1e-2)
        .collect();
    assert!(left.is_empty(), "{} 動くはずが違う: {left:?}", by + LIFT);
    // 前後の重なりは建物どうしの中で保つ——印は自分の建物より手前
    let building = after[0].1.z;
    for (what, at) in &after[1..] {
        assert!(at.z > building, "{what}が運んでいる建物の後ろに回った");
    }
    assert_only_drawing_was_skipped();
}

/// 線の端は、運んでいる建物に付いたまま動く。相手の側の端は動かない。
/// やめて元のマスへ滑って戻る間（docs/72 順4）も付いたままで、着いたら元の線に戻る。
#[test]
fn the_wire_stays_attached_to_the_building_being_carried() {
    let (mut s, _, from, to) = board();
    let (start, end) = (home(&s, from), home(&s, to));
    let (a, b) = wire(&mut s);
    assert!(
        (a - start).length() < 1e-2 && (b - end).length() < 1e-2,
        "前提: 線は建物どうしを結んでいる"
    );
    let by = Vec2::new(-33.0, 58.5);
    carry(&mut s, from, by);
    let (a, b) = wire(&mut s);
    assert!(
        (a - (start + by + LIFT)).length() < 1e-2,
        "線の端が {a} に残った（建物は {}）",
        start + by + LIFT
    );
    assert!(
        (b - end).length() < 1e-2,
        "動かしていない側の端が動いた: {b}"
    );
    let still = place::<NodeSprite>(&mut s, |c| c.0 == to).truncate();
    assert_eq!(still, end, "運んでいない建物まで動いた");

    // 掴みを捨てると元へ戻る
    s.hud.world_mut().insert_resource(DragState(None));
    s.idle();
    s.after(50);
    let (a, _) = wire(&mut s);
    let at = place::<NodeSprite>(&mut s, |c| c.0 == from).truncate();
    assert!((at - start).length() > 1.0, "前提: まだ戻る途中");
    assert!(
        (a - at).length() < 1e-2,
        "戻る途中の建物 {at} から線 {a} が離れた"
    );
    s.after(100);
    let (a, _) = wire(&mut s);
    assert!((a - start).length() < 1e-2, "やめたのに線が戻らない: {a}");
}

/// 運んでいる建物は、どの建物よりも手前に描く——奥のマスから手前へ運ぶと、他の建物の後ろへ隠れてしまう。
/// マスまで滑る間（docs/72 順4）も同じ。着いたら、ふだんの奥行きに戻る。
#[test]
fn the_building_being_carried_is_drawn_in_front_of_the_others() {
    let (mut s, lone, from, to) = board();
    carry(&mut s, lone, Vec2::new(30.0, 0.0));
    let held = place::<NodeSprite>(&mut s, |c| c.0 == lone).z;
    for other in [from, to] {
        // 盤面のいちばん手前のマスへ置き直しても負けない
        s.hud
            .world_mut()
            .resource_mut::<CityGraph>()
            .pos
            .insert(other, (31, 17));
        s.idle();
        let z = place::<NodeSprite>(&mut s, |c| c.0 == other).z;
        assert!(
            held > z,
            "運んでいる建物（{held}）が他の建物（{z}）の後ろに隠れる"
        );
    }
    s.hud.world_mut().insert_resource(DragState(None));
    s.idle();
    s.after(50);
    assert_eq!(place::<NodeSprite>(&mut s, |c| c.0 == lone).z, held);
    s.after(100);
    assert!(place::<NodeSprite>(&mut s, |c| c.0 == lone).z < held);
}

/// パネルの上で離したら、運ぶのをやめて元のマスへ戻る（docs/72 順1）。
///
/// カーソルがパネルの上にある間、掴みの系統は走らない（クリックを盤面へ通さないため）。そこで離すと
/// 「離した」を見る人がおらず、建物が宙に浮いたまま残り、次に地面を押したときに勝手に動く。
#[test]
fn letting_go_over_a_panel_puts_the_building_back() {
    let (mut s, lone, _, _) = board();
    let start = home(&s, lone);
    let cell = s.hud.world().resource::<CityGraph>().pos[&lone];
    carry(&mut s, lone, Vec2::new(-60.0, 20.0));

    // カーソルを左パネルの上へ
    over_the_left_panel(&mut s);
    s.idle();
    assert!(
        s.hud.world().resource::<DragState>().0.is_some(),
        "押している間は、パネルの上を通っても掴んだまま"
    );

    s.hud
        .world_mut()
        .resource_mut::<ButtonInput<MouseButton>>()
        .release(MouseButton::Left);
    s.idle();
    assert!(
        s.hud.world().resource::<DragState>().0.is_none(),
        "離したのに掴んだまま"
    );
    s.after(150);
    let at = place::<NodeSprite>(&mut s, |c| c.0 == lone).truncate();
    assert_eq!(at, start, "建物が宙に残った");
    assert_eq!(s.hud.world().resource::<CityGraph>().pos[&lone], cell);
}
