//! 操作していないフレームの数え上げ（docs/71 R4-0）。
//!
//! 何も操作しないフレームを回し、次の3つを数える:
//! - 設計状態（`CityGraph`・`IaCState`・`SimOverrides`・`MissionRes`）が変更扱いになった回数
//! - 配線（`rendering::traffic::EdgeSprite`）を作り直した回数
//! - 未保存の判定（`ui::windows::save::track_unsaved`）を回した回数——サンドボックスでは回るたびに
//!   保存用のデータ（`capture_now`）を組み立てる
//!
//! 数え上げの道具は、R4-1 の試験（何もしないフレームは静か・編集したフレームは拾う・
//! 地域の切り替えで配線を作り直す）でも使う。
//!
//! 測定（`frame_census`）は既定では回さない（`#[ignore]`）。前後で回して比べる:
//! `cargo test -p game_app --test play_ui frame_census -- --ignored --nocapture`
//!
//! 本番の `Update` を毎フレーム回す。土台（`Hud`）は `PostUpdate` を回さないので、配線と
//! `PostUpdate` の連鎖（取り込み・書き出し・読み直し・保存・読み込み・未保存の判定）は
//! 同じ系統を使い続ける自前のスケジュールで回す（毎回作り直すと前回の実行の記録が消え、
//! 毎回「変わった」と出る）。

use super::hud_frame::Hud;
use bevy::ecs::schedule::Schedule;
use bevy::prelude::*;
use game_app::content::MissionRes;
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::rendering::traffic::EdgeSprite;
use game_app::sim_overrides::SimOverrides;
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Resource, Default, Debug, Clone, Copy, PartialEq)]
struct Census {
    frames: u32,
    city: u32,
    iac: u32,
    overrides: u32,
    mission: u32,
    edges_rebuilt: u32,
    unsaved_checks: u32,
}

fn count(
    city: Res<CityGraph>,
    iac: Res<IaCState>,
    overrides: Res<SimOverrides>,
    mission: Option<Res<MissionRes>>,
    added: Query<(), Added<EdgeSprite>>,
    mut c: ResMut<Census>,
) {
    c.frames += 1;
    c.city += u32::from(city.is_changed());
    c.iac += u32::from(iac.is_changed());
    c.overrides += u32::from(overrides.is_changed());
    c.mission += u32::from(mission.is_some_and(|m| m.is_changed()));
    c.edges_rebuilt += u32::from(!added.is_empty());
}

/// 回れずに飛ばした系統の名前（試験は並んで走るので、全部の試験のぶんが混ざる）
static SKIPPED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// 画面なしでは回れない系統——どれも gizmo で描くだけで、設計を書かない
const DRAW_ONLY: [&str; 2] = [
    "game_app::play::input::wiring::draw_wiring_overlay",
    "game_app::play::rendering::traffic::draw_bottleneck_marks",
];

fn skipped(error: bevy::ecs::error::BevyError, ctx: bevy::ecs::error::ErrorContext) {
    let _ = error;
    let name = format!("{}", ctx.name());
    eprintln!("SKIPPED {name}");
    SKIPPED
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(name);
}

/// 飛ばしてよいのは描くだけの系統だけ——設計を書く系統が飛ばされていたら、数えた 0 は嘘になる
pub(crate) fn assert_only_drawing_was_skipped() {
    let skipped = SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let unexpected: Vec<_> = skipped
        .iter()
        .filter(|n| !DRAW_ONLY.contains(&n.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "描くだけではない系統が回れずに飛ばされた: {unexpected:?}"
    );
}

/// 土台の1フレーム（`hud::ui` を描く）に続けて、配線・未保存の判定・数え上げを回す
pub(crate) struct Census1 {
    pub(crate) hud: Hud,
    schedule: Schedule,
}

impl Census1 {
    pub(crate) fn new(hud: Hud) -> Self {
        let mut schedule = Schedule::default();
        schedule.add_systems(
            (
                game_app::play::rendering::traffic::rebuild_edges,
                // 本番の `PostUpdate` の連鎖（mod.rs と同じ並び）——設計を書ける系統が混ざる
                (
                    game_app::play::ui::windows::import::run_import,
                    game_app::play::ui::windows::export::run_export,
                    game_app::play::ui::windows::import::run_recover,
                    game_app::play::ui::windows::save::run_save,
                    game_app::play::ui::windows::save::run_load,
                    game_app::play::ui::windows::save::track_unsaved,
                )
                    .chain(),
                count,
            )
                .chain(),
        );
        let mut me = Self { hud, schedule };
        me.hud.world_mut().init_resource::<Census>();
        // 本番の `Update` を回すのに要るが、土台には無い入力まわりの資源（何も押していない状態）
        let world = me.hud.world_mut();
        world.init_resource::<bevy_egui::input::EguiWantsInput>();
        world.init_resource::<ButtonInput<KeyCode>>();
        world.init_resource::<ButtonInput<MouseButton>>();
        // 回れない系統は飛ばし、名前を出す（gizmo など、画面なしでは要る資源が無い）。
        // 設計を書ける系統が飛ばされていないことは、出た名前で確かめる
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(skipped));
        // 起動直後は何もかもが「変わった」なので、落ち着くまで回してから数え始める
        for _ in 0..5 {
            me.idle();
        }
        me
    }

    pub(crate) fn idle(&mut self) -> Duration {
        let start = Instant::now();
        self.hud.world_mut().run_schedule(Update);
        self.hud.frame(vec![]);
        self.schedule.run(self.hud.world_mut());
        start.elapsed()
    }

    /// 対照: `Update` と数え上げの側は回し、HUD だけ描かない（変更の出どころを切り分ける）
    fn measure_without_hud(&mut self, n: u32) -> (Census, Duration) {
        *self.hud.world_mut().resource_mut::<Census>() = Census::default();
        let checks = self.checks();
        let start = Instant::now();
        for _ in 0..n {
            self.hud.world_mut().run_schedule(Update);
            self.schedule.run(self.hud.world_mut());
        }
        let per_frame = start.elapsed() / n;
        (self.finish(checks), per_frame)
    }

    /// 何もしないフレームを `n` 回回し、その間の数え上げと1フレームの平均時間を返す
    fn measure(&mut self, n: u32) -> (Census, Duration) {
        *self.hud.world_mut().resource_mut::<Census>() = Census::default();
        let checks = self.checks();
        let total: Duration = (0..n).map(|_| self.idle()).sum();
        (self.finish(checks), total / n)
    }

    /// `ms` ミリ秒たった1フレームを回す（この盤面の時計は、手で進めたときだけ進む）
    pub fn after(&mut self, ms: u64) {
        self.hud
            .world_mut()
            .resource_mut::<Time>()
            .advance_by(Duration::from_millis(ms));
        self.idle();
    }

    /// 本番の未保存の判定が中身を組み立てた回数（`ui::windows::save::UnsavedChecks`）
    fn checks(&self) -> u64 {
        self.hud
            .world()
            .resource::<game_app::play::ui::windows::save::UnsavedChecks>()
            .0
    }

    fn finish(&self, checks_before: u64) -> Census {
        let mut c = *self.hud.world().resource::<Census>();
        c.unsaved_checks = u32::try_from(self.checks() - checks_before).expect("回数");
        c
    }
}

fn report(label: &str, (c, per_frame): (Census, Duration)) {
    eprintln!(
        "CENSUS {label}: frames={} | CityGraph={} IaCState={} SimOverrides={} MissionRes={} | 配線の作り直し={} | 未保存の判定={} | {:.2} ms/frame",
        c.frames,
        c.city,
        c.iac,
        c.overrides,
        c.mission,
        c.edges_rebuilt,
        c.unsaved_checks,
        per_frame.as_secs_f64() * 1000.0,
    );
}

/// `n` 個の SQS キューだけのテンプレート（線は後から盤面へ足す）
fn queues(n: usize) -> String {
    let body: Vec<String> = (0..n)
        .map(|i| format!(r#""Queue{i}": {{"Type": "AWS::SQS::Queue", "Properties": {{}}}}"#))
        .collect();
    format!(r#"{{"Resources": {{{}}}}}"#, body.join(","))
}

const FRAMES: u32 = 30;

#[test]
#[ignore = "測定（docs/71 R4-0）。--ignored で回す"]
fn frame_census() {
    // 対照: 数え上げが死んでいないこと——建物を動かしたフレームは数える
    // （変更の印だけでは配線を作り直さない——R4-2 で中身が同じなら作り直さなくなった）
    let mut probe = Census1::new(Hud::sandbox());
    probe.measure(1);
    {
        let city = probe.hud.world().resource::<CityGraph>();
        let (a, _) = city.graph.edges()[0];
        let cell = city.pos[&a];
        game_app::play::project::apply_move(
            &mut probe.hud.world_mut().resource_mut::<CityGraph>(),
            a,
            (cell.0 - 4, cell.1 - 4),
        );
    }
    let (c, _) = probe.measure(1);
    assert!(
        c.city >= 1 && c.edges_rebuilt >= 1 && c.unsaved_checks >= 1,
        "数え上げが変更を拾っていない: {c:?}"
    );

    // 1. 設計中・何も選ばない
    let mut s = Census1::new(Hud::sandbox());
    let nodes = s.hud.world().resource::<CityGraph>().graph.nodes().len();
    report(
        &format!("設計中・選択なし（M1 {nodes}棟）"),
        s.measure(FRAMES),
    );

    // 2. 設計中・建物を選んでインスペクタを開いている
    let node = s.hud.world().resource::<CityGraph>().graph.nodes()[0].id;
    s.hud.select(Some(node));
    s.idle();
    report("設計中・建物を選択", s.measure(FRAMES));

    // 2b. 対照: 同じ盤面で HUD を描かない
    report("対照・HUD を描かない", s.measure_without_hud(FRAMES));

    // 3. 走らせて一時停止
    s.hud.click("▶ 実行");
    s.hud.click("∥ 一時停止");
    s.idle();
    report("一時停止中", s.measure(FRAMES));

    // 4. 建物の数を増やす（フレーム時間の目安。debug ビルド・画面なし）
    for n in [30, 100] {
        let mut h = Hud::sandbox();
        h.import(&format!("census-{n}"), &queues(n));
        // 線のある盤面にする（配線の作り直しを数えるため）。取り込みの規則は通さず、盤面へ直に足す
        {
            let mut city = h.world_mut().resource_mut::<CityGraph>();
            let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
            for w in ids.windows(2) {
                assert!(city.graph.connect(w[0], w[1]), "前提: 線を足せる");
            }
        }
        let mut c = Census1::new(h);
        let nodes = c.hud.world().resource::<CityGraph>().graph.nodes().len();
        let edges = c.hud.world().resource::<CityGraph>().graph.edges().len();
        report(
            &format!("設計中・選択なし（{nodes}棟・線{edges}本）"),
            c.measure(FRAMES),
        );
    }
}

fn wires(hud: &mut Hud) -> usize {
    let world = hud.world_mut();
    world
        .query_filtered::<(), With<EdgeSprite>>()
        .iter(world)
        .count()
}

/// 建物の絵と門のうち、隠れていないものの数
fn visible_sprites(hud: &mut Hud) -> usize {
    use game_app::play::rendering::buildings::GateSprite;
    use game_app::play::rendering::buildings::NodeSprite;
    let world = hud.world_mut();
    let nodes = world
        .query_filtered::<&Visibility, With<NodeSprite>>()
        .iter(world)
        .filter(|v| **v != Visibility::Hidden)
        .count();
    let gates = world
        .query_filtered::<&Visibility, With<GateSprite>>()
        .iter(world)
        .filter(|v| **v != Visibility::Hidden)
        .count();
    nodes + gates
}

fn quiet(c: Census) -> bool {
    c.city == 0
        && c.iac == 0
        && c.overrides == 0
        && c.mission == 0
        && c.edges_rebuilt == 0
        // 未保存の判定も、材料が変わらなければ組み立てない（R4-3）
        && c.unsaved_checks == 0
}

/// 何もしないフレームでは、設計状態を変更扱いにせず、配線も作り直さない（docs/71 R4-1）。
///
/// 可変参照を取っただけで Bevy は「変わった」と記録する。描くだけのフレームで取ると、
/// 盤面を見て描き直す系統（配線・建物の絵・バッジ）が毎フレーム全部作り直す（R4-0 で30/30）
#[test]
fn doing_nothing_marks_no_design_change_and_rebuilds_no_wires() {
    let mut s = Census1::new(Hud::sandbox());
    assert!(wires(&mut s.hud) > 0, "前提: 線のある盤面");
    let (c, _) = s.measure(10);
    assert!(quiet(c), "設計中・選択なし: {c:?}");

    let node = s.hud.world().resource::<CityGraph>().graph.nodes()[0].id;
    s.hud.select(Some(node));
    s.idle();
    let (c, _) = s.measure(10);
    assert!(quiet(c), "設計中・建物を選択: {c:?}");

    s.hud.click("▶ 実行");
    s.hud.click("∥ 一時停止");
    s.idle();
    let (c, _) = s.measure(10);
    assert!(quiet(c), "一時停止中: {c:?}");
    assert_only_drawing_was_skipped();
}

/// 実際に盤面を編集したフレームは変更扱いになる——静かにしたせいで本物の変更まで
/// 見落とさないこと。編集が済んだら、また静かに戻る。
///
/// 門の開け閉めは外観だけの変更なので、線の中身は変わらず、配線は作り直さない（R4-2）
#[test]
fn a_gate_change_is_noticed_but_keeps_the_wires() {
    let mut s = Census1::new(Hud::sandbox());
    let id = {
        let city = s.hud.world().resource::<CityGraph>();
        city.graph
            .nodes()
            .iter()
            .find(|n| n.service.service != "s3" && n.gate_open)
            .expect("前提: 門のある建物が在る")
            .id
    };
    s.hud.select(Some(id));
    s.hud.toggle("セキュリティ");
    s.idle();
    s.measure(3);

    let wires_before = wires(&mut s.hud);
    s.hud.click_exact("門を閉じる");
    let (c, _) = s.measure(1);
    assert!(
        !s.hud
            .world()
            .resource::<CityGraph>()
            .graph
            .node(id)
            .expect("建物")
            .gate_open,
        "前提: 門が閉じた"
    );
    assert_eq!(c.city, 1, "門を閉じた盤面の変更を拾っていない: {c:?}");
    assert_eq!(
        c.edges_rebuilt, 0,
        "門を閉じただけ（外観だけの変更）で配線を作り直した: {c:?}"
    );
    assert_eq!(wires(&mut s.hud), wires_before, "門を閉じたら線が消えた");

    let (c, _) = s.measure(5);
    assert!(quiet(c), "編集の後、静かに戻らない: {c:?}");
    assert_only_drawing_was_skipped();
}

/// 正本を編集したフレームは、正本が変更扱いになる（欄で型を打ち直して Enter）
#[test]
fn a_document_edit_is_noticed() {
    let mut s = Census1::new(crate::hud_apply::imported());
    // この盤面には線が無いので、型の打ち直し（外観だけの変更）で配線を作り直さないことを
    // 見られるよう、Web1 から線を1本足す（取り込みの規則は通さず、盤面へ直に足す）
    {
        let web1 = s.hud.node_of("Web1");
        let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
        let other = city
            .graph
            .nodes()
            .iter()
            .map(|n| n.id)
            .find(|id| *id != web1)
            .expect("前提: 建物が2つ以上ある");
        assert!(city.graph.connect(web1, other), "前提: 線を足せる");
    }
    s.measure(2);
    assert!(wires(&mut s.hud) > 0, "前提: 線のある盤面");
    crate::hud_apply::open_web1_properties(&mut s.hud);
    s.idle();
    s.measure(3);

    let field = crate::hud_apply::in_right(&s.hud, |t| t == "t3.micro").rect;
    crate::hud_apply::retype_field(&mut s.hud, field, "t3.small");
    let (c, _) = s.measure(1);
    assert!(
        crate::hud_apply::web1_prop(&s.hud, "InstanceType").is_some_and(|v| v.contains("t3.small")),
        "前提: 正本に入った"
    );
    assert_eq!(c.iac, 1, "正本の編集を拾っていない: {c:?}");
    assert_eq!(c.city, 1, "型が変わった盤面の変更を拾っていない: {c:?}");
    assert_eq!(
        c.edges_rebuilt, 0,
        "型を変えただけ（外観だけの変更）で配線を作り直した: {c:?}"
    );

    let (c, _) = s.measure(5);
    assert!(quiet(c), "編集の後、静かに戻らない: {c:?}");
    assert_only_drawing_was_skipped();
}

/// 線の片の位置（並びは問わない）
fn wire_centers(hud: &mut Hud) -> Vec<(i64, i64)> {
    let world = hud.world_mut();
    let mut out: Vec<_> = world
        .query_filtered::<&Transform, With<EdgeSprite>>()
        .iter(world)
        .map(|t| {
            (
                t.translation.x.round() as i64,
                t.translation.y.round() as i64,
            )
        })
        .collect();
    out.sort();
    out
}

/// 建物を動かすと、その線を作り直して新しい位置に引く（R4-2）——外観の変更では作り直さないが、
/// 線の端が動く変更では作り直す
#[test]
fn moving_a_building_redraws_its_wires() {
    let mut s = Census1::new(Hud::sandbox());
    let (node, cell) = {
        let city = s.hud.world().resource::<CityGraph>();
        let (a, _) = city.graph.edges()[0];
        (a, city.pos[&a])
    };
    let before = wire_centers(&mut s.hud);
    s.measure(2);

    game_app::play::project::apply_move(
        &mut s.hud.world_mut().resource_mut::<CityGraph>(),
        node,
        (cell.0 - 4, cell.1 - 4),
    );
    let (c, _) = s.measure(1);
    assert_eq!(c.city, 1, "前提: 盤面が変わった: {c:?}");
    assert_eq!(
        c.edges_rebuilt, 1,
        "建物を動かしたのに配線を作り直していない: {c:?}"
    );
    assert_ne!(
        wire_centers(&mut s.hud),
        before,
        "建物を動かしたのに、線が前の位置のまま"
    );
    assert_only_drawing_was_skipped();
}

/// 線が外から消えたら、中身が同じでも描き直す——前回の中身だけを覚えて比べると、
/// シーンの片付けなどで消えた線を「同じだから」と描かないままになる
#[test]
fn wires_cleared_from_outside_are_drawn_again() {
    let mut s = Census1::new(Hud::sandbox());
    let here = wires(&mut s.hud);
    assert!(here > 0, "前提: 線のある盤面");
    {
        let world = s.hud.world_mut();
        let ids: Vec<Entity> = world
            .query_filtered::<Entity, With<EdgeSprite>>()
            .iter(world)
            .collect();
        for e in ids {
            world.despawn(e);
        }
        world.resource_mut::<CityGraph>().set_changed();
    }
    assert_eq!(wires(&mut s.hud), 0, "前提: 線を消した");
    s.measure(1);
    assert_eq!(wires(&mut s.hud), here, "消えた線を描き直していない");
}

/// 見ている地域を切り替えると、設計は変わらないが配線は作り直す——配線は「どれを映すか」で
/// 決まるので、盤面が変わったときだけ作り直すと、切り替えた後も前の地域の線が残る
#[test]
fn switching_the_view_redraws_the_wires_without_touching_the_design() {
    let mut s = Census1::new(Hud::sandbox());
    let here = wires(&mut s.hud);
    assert!(here > 0, "前提: 線のある盤面");
    let shown_here = visible_sprites(&mut s.hud);
    assert!(shown_here > 0, "前提: 建物の絵が見えている");
    let other = {
        let world = s.hud.world();
        let from = world
            .resource::<game_app::play::SandboxSetup>()
            .place_region
            .clone();
        world
            .resource::<game_app::content::CatalogRes>()
            .0
            .regions
            .iter()
            .map(|r| r.id.clone())
            .find(|id| *id != from)
            .expect("前提: 地域が2つ以上ある")
    };
    let home = s
        .hud
        .world()
        .resource::<game_app::play::SandboxSetup>()
        .place_region
        .clone();

    s.hud
        .world_mut()
        .resource_mut::<game_app::play::SandboxSetup>()
        .place_region = other.clone();
    *s.hud
        .world_mut()
        .resource_mut::<game_app::play::rendering::board_view::BoardView>() =
        game_app::play::rendering::board_view::BoardView::Region(other);
    let (c, _) = s.measure(3);
    assert_eq!(
        (c.city, c.iac, c.overrides, c.mission),
        (0, 0, 0, 0),
        "地域を切り替えただけで設計が変更扱いになった: {c:?}"
    );
    assert_eq!(
        wires(&mut s.hud),
        0,
        "建物の無い地域へ切り替えたのに、前の地域の線が残っている"
    );
    assert_eq!(
        visible_sprites(&mut s.hud),
        0,
        "建物の無い地域へ切り替えたのに、前の地域の建物の絵や門が見えている"
    );

    s.hud
        .world_mut()
        .resource_mut::<game_app::play::SandboxSetup>()
        .place_region = home.clone();
    *s.hud
        .world_mut()
        .resource_mut::<game_app::play::rendering::board_view::BoardView>() =
        game_app::play::rendering::board_view::BoardView::Region(home);
    s.measure(3);
    assert_eq!(wires(&mut s.hud), here, "元の地域へ戻しても線が戻らない");
    assert_eq!(
        visible_sprites(&mut s.hud),
        shown_here,
        "元の地域へ戻しても建物の絵や門が見えない"
    );
    assert_only_drawing_was_skipped();
}

/// 線も Role も無い Lambda 1つ（未接続のバッジと権限のバッジが両方出る）
const LONE_FUNCTION: &str = r#"{"Resources": {"Fn1": {"Type": "AWS::Lambda::Function",
  "Properties": {"Runtime": "python3.12", "Handler": "index.handler"}}}}"#;

/// 建物 `node` の絵・門・未接続のバッジ・権限のバッジの位置（無いものは `None`）
fn placed_at(hud: &mut Hud, node: sim_core::NodeId) -> [Option<Vec2>; 4] {
    use game_app::play::rendering::buildings::GateSprite;
    use game_app::play::rendering::buildings::{NodeSprite, PermissionBadge, UnconnectedBadge};
    let world = hud.world_mut();
    let sprite = world
        .query::<(&NodeSprite, &Transform)>()
        .iter(world)
        .find(|(m, _)| m.0 == node)
        .map(|(_, t)| t.translation.truncate());
    let gate = world
        .query::<(&GateSprite, &Transform)>()
        .iter(world)
        .find(|(m, _)| m.0 == node)
        .map(|(_, t)| t.translation.truncate());
    let badge = world
        .query::<(&UnconnectedBadge, &Transform)>()
        .iter(world)
        .find(|(m, _)| m.0 == node)
        .map(|(_, t)| t.translation.truncate());
    let permission = world
        .query::<(&PermissionBadge, &Transform)>()
        .iter(world)
        .find(|(m, _)| m.0 == node)
        .map(|(_, t)| t.translation.truncate());
    [sprite, gate, badge, permission]
}

/// 移動を確認しているあいだは、設計を変えずに仮の移動先へ描き、取り消すと戻す。
///
/// 仮の移動先は映し方（`BoardProjection::pending_move`）だけが持ち、盤面は変わらない。
/// 盤面が変わったときだけ描き直すと、確認中も建物が元のマスに残る（R4-1 で静かにした後に要る条件）
#[test]
fn a_pending_move_redraws_the_building_without_touching_the_design() {
    use game_app::play::placement::subnet_move_window::{PendingMove, PendingSubnetMove};
    let mut h = Hud::sandbox();
    h.import("lone", LONE_FUNCTION);
    let mut s = Census1::new(h);
    let (node, cell) = {
        let city = s.hud.world().resource::<CityGraph>();
        let n = city.graph.nodes()[0].id;
        (n, city.pos[&n])
    };
    let before = placed_at(&mut s.hud, node);
    assert!(
        before.iter().all(Option::is_some),
        "前提: 絵・門・未接続のバッジ・権限のバッジが在る: {before:?}"
    );
    let to_cell = (cell.0 + 3, cell.1 + 2);
    let id = iac_core::LogicalId::parse("Fn1").expect("論理ID");
    s.hud.world_mut().resource_mut::<PendingSubnetMove>().0 = Some(PendingMove {
        node,
        to_cell,
        mv: iac_core::subnet_move::Move {
            logical_id: id.clone(),
            from: None,
            to: id,
        },
    });
    let (c, _) = s.measure(2);
    assert_eq!(
        (c.city, c.iac, c.overrides, c.mission),
        (0, 0, 0, 0),
        "確認待ちにしただけで設計が変更扱いになった: {c:?}"
    );
    let during = placed_at(&mut s.hud, node);
    for (what, (b, d)) in ["建物の絵", "門", "未接続のバッジ", "権限のバッジ"]
        .iter()
        .zip(before.iter().zip(during.iter()))
    {
        assert_ne!(b, d, "確認中なのに{what}が元のマスに残っている");
    }

    s.hud.world_mut().resource_mut::<PendingSubnetMove>().0 = None;
    s.measure(2);
    // 滑って戻る（docs/72 順4）
    s.after(150);
    assert_eq!(
        placed_at(&mut s.hud, node),
        before,
        "取り消したのに元のマスへ戻らない"
    );
    assert_only_drawing_was_skipped();
}

fn unsaved(hud: &Hud) -> bool {
    hud.world()
        .resource::<game_app::play::ui::windows::save::SandboxSaveState>()
        .unsaved
}

/// 比べる材料のどれか1つだけを変えても、そのフレームで判定し直して印が点き、戻すと消える
/// （docs/71 R4-3）——材料が変わったときだけ判定するので、変わったかを見る条件から1つ漏れると、
/// それだけ変えたときに印が点かない（F5 と同じ漏れ方）
#[test]
fn each_input_alone_relights_the_unsaved_mark() {
    use game_app::content::MissionRes;
    use game_app::play::design::load::LoadCurve;
    let mut s = Census1::new(Hud::sandbox());
    s.measure(2);
    assert!(!unsaved(&s.hud), "前提: 入ったままは未保存ではない");
    assert!(
        s.hud.world().get_resource::<MissionRes>().is_some(),
        "前提: 需要が在る"
    );

    // 変えて1フレーム: 判定し直して点く。続くフレームは静か。戻して1フレーム: 消える
    let step =
        |s: &mut Census1, what: &str, change: &dyn Fn(&mut World), back: &dyn Fn(&mut World)| {
            change(s.hud.world_mut());
            let (c, _) = s.measure(1);
            assert!(
                c.unsaved_checks >= 1,
                "{what}を変えたのに判定し直していない: {c:?}"
            );
            assert!(
                unsaved(&s.hud),
                "{what}だけを変えたのに未保存の印が点かない"
            );
            let (c, _) = s.measure(3);
            assert_eq!(
                c.unsaved_checks, 0,
                "{what}を変えた後、何もしないのに判定し続けた: {c:?}"
            );
            back(s.hud.world_mut());
            s.measure(1);
            assert!(!unsaved(&s.hud), "{what}を戻したのに未保存の印が消えない");
        };
    // 盤面だけ: 建物を1マス動かす（正本は変わらない）
    let (node, cell) = {
        let city = s.hud.world().resource::<CityGraph>();
        let n = city.graph.nodes()[0].id;
        (n, city.pos[&n])
    };
    step(
        &mut s,
        "盤面",
        &|w| {
            game_app::play::project::apply_move(
                &mut w.resource_mut::<CityGraph>(),
                node,
                (cell.0 - 4, cell.1 - 4),
            )
        },
        &|w| game_app::play::project::apply_move(&mut w.resource_mut::<CityGraph>(), node, cell),
    );
    // 正本だけ: 取り込みの記録を1件足す（盤面は変わらない）
    step(
        &mut s,
        "正本",
        &|w| {
            w.resource_mut::<game_app::play::design::document::IaCState>()
                .imported_from
                .push(game_app::persistence::sandbox::ImportedFrom {
                    path: "census.yaml".into(),
                    sha256: "0".repeat(64),
                    applied_as: game_app::persistence::sandbox::AppliedAs::Merge,
                })
        },
        &|w| {
            w.resource_mut::<game_app::play::design::document::IaCState>()
                .imported_from
                .pop();
        },
    );
    step(
        &mut s,
        "倍率",
        &|w| {
            w.resource_mut::<LoadCurve>().0 =
                sim_core::load::LoadScale::new(vec![(0, 2.0)]).expect("倍率")
        },
        &|w| w.resource_mut::<LoadCurve>().0 = Default::default(),
    );
    step(
        &mut s,
        "需要",
        &|w| {
            w.resource_mut::<MissionRes>()
                .0
                .demand
                .push(sim_core::mission::DemandPoint {
                    t_min: 999,
                    rps: 7.0,
                })
        },
        &|w| {
            w.resource_mut::<MissionRes>().0.demand.pop();
        },
    );
    step(
        &mut s,
        "シム側の上書き",
        &|w| {
            w.resource_mut::<game_app::sim_overrides::SimOverrides>()
                .set_variant(
                    iac_core::LogicalId::parse("Web1").expect("論理ID"),
                    "t3.large",
                )
        },
        &|w| {
            w.resource_mut::<game_app::sim_overrides::SimOverrides>()
                .clear()
        },
    );
}

/// 起点が書き換わったら判定し直す——入場し直し（`SaveReset`）や保存・読み込みは
/// 盤面を変えずに起点だけを変える。自分以外が書いた起点の変化を見落とすと、古い印が残る
#[test]
fn a_new_baseline_clears_the_mark_without_touching_the_design() {
    use game_app::play::design::load::LoadCurve;
    let mut s = Census1::new(Hud::sandbox());
    s.measure(2);
    s.hud.world_mut().resource_mut::<LoadCurve>().0 =
        sim_core::load::LoadScale::new(vec![(0, 2.0)]).expect("倍率");
    s.measure(2);
    assert!(unsaved(&s.hud), "前提: 倍率を変えて未保存になった");

    // 入場し直したときと同じく、起点を空にする（次の判定で「いまの姿」が起点になる）
    s.hud
        .world_mut()
        .resource_mut::<game_app::play::ui::windows::save::SandboxSaveState>()
        .entry = None;
    let (c, _) = s.measure(1);
    assert!(
        c.unsaved_checks >= 1,
        "起点が変わったのに判定し直していない: {c:?}"
    );
    assert!(!unsaved(&s.hud), "起点を取り直したのに未保存の印が残った");
}

// =============================================================================
// ドラッグとドロップの時間（issue #1・docs/14 §1 の順位19）
// =============================================================================

/// VPC 1つに Subnet 4つ（2つは空）、`n` 棟のうち半分を EC2 として2つの Subnet へ、残りを外の SQS に置く。
///
/// 空の Subnet を入れるのが要点——席探し（`rendering::enclosures`）は空の枠があるときだけ走る。
fn network_board(n: usize, empty: usize) -> String {
    let mut r = vec![
        r#""Vpc": {"Type": "AWS::EC2::VPC", "Properties": {"CidrBlock": "10.0.0.0/16"}}"#
            .to_owned(),
    ];
    let subnet = |name: String, i: usize| {
        format!(
            r#""{name}": {{"Type": "AWS::EC2::Subnet", "Properties": {{"VpcId": {{"Ref": "Vpc"}}, "CidrBlock": "10.0.{i}.0/24"}}}}"#
        )
    };
    r.extend((0..2).map(|i| subnet(format!("Used{i}"), i)));
    r.extend((0..empty).map(|i| subnet(format!("Empty{i}"), 10 + i)));
    for i in 0..n / 2 {
        r.push(format!(
            r#""Web{i}": {{"Type": "AWS::EC2::Instance", "Properties": {{"InstanceType": "t3.micro", "SubnetId": {{"Ref": "Used{}"}}}}}}"#,
            i % 2
        ));
    }
    r.extend(
        (0..n - n / 2)
            .map(|i| format!(r#""Queue{i}": {{"Type": "AWS::SQS::Queue", "Properties": {{}}}}"#)),
    );
    format!(r#"{{"Resources": {{{}}}}}"#, r.join(","))
}

/// 中央値・p95・p99・最大（ミリ秒）と、60fps の1フレーム（16.67ms）を超えた数
fn spread(label: &str, mut v: Vec<Duration>) {
    v.sort();
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize].as_secs_f64() * 1000.0;
    let over = v.iter().filter(|d| d.as_secs_f64() > 1.0 / 60.0).count();
    eprintln!(
        "SPREAD {label}: n={} | 中央値={:.2} p95={:.2} p99={:.2} 最大={:.2} ms | 16.67ms超={over}",
        v.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0),
    );
}

/// 盤面全体が映る窓とカメラ。カーソルは `point` で動かす
pub(crate) fn spawn_window(world: &mut World) {
    world.spawn(Window {
        resolution: bevy::window::WindowResolution::new(2400, 1400),
        ..default()
    });
    let mut camera = Camera::default();
    camera.computed.target_info = Some(bevy::camera::RenderTargetInfo {
        physical_size: UVec2::new(2400, 1400),
        scale_factor: 1.0,
    });
    camera.computed.clip_from_view =
        bevy::math::proj::orthographic(-1200.0, 1200.0, -700.0, 700.0, -1000.0, 1000.0);
    world.spawn((Camera2d, camera, GlobalTransform::default()));
}

fn point(world: &mut World, cell: (i32, i32)) {
    point_at(world, game_app::play::design::city::cell_to_world(cell));
}

/// カーソルをワールドの `at` に合わせる（[`spawn_window`] の窓とカメラで）
pub(crate) fn point_at(world: &mut World, at: Vec2) {
    let mut q = world.query::<&mut Window>();
    q.single_mut(world)
        .expect("窓が1つ")
        .set_cursor_position(Some(Vec2::new(at.x + 1200.0, 700.0 - at.y)));
}

pub(crate) fn press(world: &mut World, down: bool) {
    let mut b = world.resource_mut::<ButtonInput<MouseButton>>();
    b.clear();
    if down {
        b.press(MouseButton::Left);
        b.clear();
    } else {
        b.release(MouseButton::Left);
    }
}

#[test]
#[ignore = "測定（issue #1）。--ignored で回す"]
fn drag_census() {
    use game_app::play::design::city::{GRID_H, GRID_W, cell_to_world};
    use game_app::play::placement::{DragInfo, DragState, DropForecast, forecast_drop};
    use game_app::play::rendering::{board_view::BoardProjection, enclosures};

    // 最後の2つは線あり——運んでいる建物の線は、動くたびに引き直す
    for (n, empty, wired) in [
        (10, 0, false),
        (10, 2, false),
        (30, 0, false),
        (30, 2, false),
        (100, 0, false),
        (100, 2, false),
        (30, 2, true),
        (100, 2, true),
    ] {
        let mut h = Hud::sandbox();
        h.import(&format!("drag-{n}-{empty}"), &network_board(n, empty));
        if wired {
            let mut city = h.world_mut().resource_mut::<CityGraph>();
            let ids: Vec<_> = city.graph.nodes().iter().map(|n| n.id).collect();
            for w in ids.windows(2) {
                assert!(city.graph.connect(w[0], w[1]), "前提: 線を足せる");
            }
        }
        spawn_window(h.world_mut());
        let mut s = Census1::new(h);
        let lines = if wired { "・線あり" } else { "" };
        let name = format!("{n}棟・空のSubnet {empty}{lines}");
        let nodes = s.hud.world().resource::<CityGraph>().graph.nodes().len();
        assert_eq!(nodes, n, "前提: 全部取り込めた");

        spread(
            &format!("{name}・無操作"),
            (0..60).map(|_| s.idle()).collect(),
        );

        // 枠の導出1回ぶん（描く側・名前・可否の判定がそれぞれ呼ぶ）
        let one: Vec<Duration> = (0..30)
            .map(|_| {
                let w = s.hud.world();
                let t = Instant::now();
                std::hint::black_box(enclosures::current(
                    w.resource::<CityGraph>(),
                    w.resource::<BoardProjection>(),
                    w.resource::<IaCState>(),
                ));
                t.elapsed()
            })
            .collect();
        spread(&format!("{name}・枠の導出1回"), one);

        // EC2 を掴んで、盤面を斜めに撫でる
        let (node, home) = {
            let c = s.hud.world().resource::<CityGraph>();
            let id = c
                .graph
                .nodes()
                .iter()
                .find(|x| x.service.service == "ec2")
                .expect("EC2 が在る")
                .id;
            (id, c.pos[&id])
        };
        // 枠なら名前、建物1棟なら `None`
        let grab_it = |s: &mut Census1, frame: Option<&str>| {
            let w = s.hud.world_mut();
            let grabbed = match frame {
                Some(name) => {
                    let mut d = DragInfo::frame(
                        w.resource::<CityGraph>(),
                        w.resource::<BoardProjection>(),
                        w.resource::<IaCState>(),
                        &iac_core::LogicalId::parse(name).unwrap(),
                        Vec2::ZERO,
                    )
                    .expect("前提: 枠が見えている");
                    d.press_world = cell_to_world(d.home);
                    d
                }
                None => {
                    let at = cell_to_world(home);
                    DragInfo::building(node, home, at, at)
                }
            };
            w.insert_resource(DragState(Some(grabbed)));
            press(w, true);
        };
        let grab = |s: &mut Census1| grab_it(s, None);
        let path: Vec<(i32, i32)> = (0..120)
            .map(|i| ((i * 5) % GRID_W, (i * 7 / 5) % GRID_H))
            .collect();
        // 建物1棟を最後にする——下の「判定」と「離したフレーム」が、続きから測る
        for frame in [Some("Used0"), Some("Vpc"), None] {
            let who = frame.map_or("建物1棟".to_owned(), |f| format!("枠 {f} ごと"));
            grab_it(&mut s, frame);
            *s.hud.world_mut().resource_mut::<Census>() = Census::default();
            let (mut red, mut hovered) = (0, 0);
            let drag: Vec<Duration> = path
                .iter()
                .map(|&c| {
                    point(s.hud.world_mut(), c);
                    let t = s.idle();
                    let w = s.hud.world();
                    red += usize::from(w.resource::<DropForecast>().is_refused());
                    hovered += usize::from(
                        w.resource::<DragState>().0.as_ref().and_then(|d| d.hover) == Some(c),
                    );
                    t
                })
                .collect();
            assert!(hovered > 100, "カーソルを追えていない: {hovered}/120");
            let c = *s.hud.world().resource::<Census>();
            spread(
                &format!(
                    "{name}・{who}・毎フレーム別のマスへドラッグ中（赤 {red}/120・配線の作り直し {}）",
                    c.edges_rebuilt
                ),
                drag,
            );

            // 上は毎フレーム別のマスへ飛ぶ道筋（いちばん重い）。ふだんは、1マスの中で何フレームも動かす
            let within: Vec<Duration> = (0..60)
                .map(|i| {
                    let at = cell_to_world(path[7]) + Vec2::new((i % 12) as f32 - 6.0, 0.0);
                    point_at(s.hud.world_mut(), at);
                    s.idle()
                })
                .skip(1)
                .collect();
            spread(&format!("{name}・{who}・同じマスの中でドラッグ中"), within);
        }

        // 可否の判定1回ぶん
        let judge: Vec<Duration> = path
            .iter()
            .take(40)
            .map(|&c| {
                if let Some(d) = s.hud.world_mut().resource_mut::<DragState>().0.as_mut() {
                    d.hover = Some(c);
                }
                let t = Instant::now();
                s.hud.run(forecast_drop);
                t.elapsed()
            })
            .collect();
        spread(&format!("{name}・可否の判定1回"), judge);

        // 離したフレーム。元のマスへ戻してから次を試す（確認の窓が開いたら捨てる）
        let mut moved = 0;
        let drops: Vec<Duration> = path
            .iter()
            .take(40)
            .map(|&c| {
                grab(&mut s);
                point(s.hud.world_mut(), c);
                s.idle();
                press(s.hud.world_mut(), false);
                let t = s.idle();
                press(s.hud.world_mut(), false);
                let w = s.hud.world_mut();
                moved += usize::from(w.resource::<CityGraph>().pos[&node] != home);
                w.insert_resource(game_app::dialogs::FrontDialog::default());
                w.insert_resource(
                    game_app::play::placement::subnet_move_window::PendingSubnetMove::default(),
                );
                game_app::play::project::apply_move(&mut w.resource_mut::<CityGraph>(), node, home);
                s.idle();
                t
            })
            .collect();
        spread(
            &format!("{name}・離したフレーム（移った {moved}/40）"),
            drops,
        );
    }
    assert_only_drawing_was_skipped();
}
