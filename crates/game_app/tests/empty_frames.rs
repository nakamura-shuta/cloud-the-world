//! 空の Subnet と VPC の枠が、むやみに動かないこと（docs/72 順3）。
//!
//! 空の枠には建物が無いので、席は盤面が選ぶ。選んだ席は覚えておき、問題が無い限り動かさない。
//! 覚えた席は見せ方だけのもので、設計・保存・未保存の印には現れない。
//!
//! 本番の `Update` を回し、本当に掴んで運んで確かめる。

use super::drop_forecast::{board, cell_of, fixture, grab, node, release, update};
use super::frame_census::{Census1, point_at};
use bevy::prelude::*;
use game_app::dialogs::FrontDialog;
use game_app::persistence::sandbox::SandboxSaveFile;
use game_app::play::SandboxSetup;
use game_app::play::design::city::{CityGraph, GRID_H, GRID_W, cell_to_world};
use game_app::play::design::document::IaCState;
use game_app::play::placement::subnet_move_window::PendingSubnetMove;
use game_app::play::rendering::board_view::{BoardProjection, BoardView, EmptySeats};
use game_app::play::rendering::enclosures;
use game_app::play::ui::windows::export::ExportPathInput;
use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};
use iac_core::enclosure::{EnclosureKind, enclosures_of, subnet_members};
use sim_core::NodeId;
use std::collections::BTreeMap;

type Rect = ((i32, i32), (i32, i32));

/// 空の Subnet が1つ以上ある見本
const WITH_EMPTIES: [&str; 6] = [
    "enclosure-demo",
    "showcase",
    "tight-subnets",
    "long-names-demo",
    "rds-into-subnet",
    "fargate-into-subnet",
];

/// いま出ている枠の全部
fn frames(s: &Census1) -> BTreeMap<String, Rect> {
    let w = s.hud.world();
    enclosures::current(
        w.resource::<CityGraph>(),
        w.resource::<BoardProjection>(),
        w.resource::<IaCState>(),
    )
    .into_iter()
    .map(|p| (p.id.to_string(), (p.rect.min, p.rect.max)))
    .collect()
}

/// そのうち、中身の無い Subnet の枠だけ
fn empties(s: &Census1) -> BTreeMap<String, Rect> {
    let props = s.hud.world().resource::<IaCState>().resources();
    let used = subnet_members(props);
    let empty: Vec<String> = enclosures_of(props)
        .into_iter()
        .filter(|e| e.kind == EnclosureKind::Subnet && !used.contains_key(&e.id))
        .map(|e| e.id.to_string())
        .collect();
    let mut all = frames(s);
    all.retain(|id, _| empty.contains(id));
    all
}

fn nodes(s: &Census1) -> Vec<NodeId> {
    let city = s.hud.world().resource::<CityGraph>();
    city.graph.nodes().iter().map(|n| n.id).collect()
}

/// 掴んで `to` へ運び、離す。Subnet を移すかを訊かれたら、答えずに閉じる。動いたら `true`
fn carry(s: &mut Census1, id: NodeId, to: (i32, i32)) -> bool {
    grab(s, id);
    point_at(s.hud.world_mut(), cell_to_world(to));
    update(s);
    release(s);
    let w = s.hud.world_mut();
    w.insert_resource(FrontDialog::default());
    w.insert_resource(PendingSubnetMove::default());
    update(s);
    cell_of(s, id) == to
}

/// 散らした行き先
fn scattered(k: usize) -> impl Iterator<Item = (i32, i32)> {
    (0..GRID_W)
        .flat_map(|x| (0..GRID_H).map(move |y| (x, y)))
        .filter(move |(x, y)| (x * 5 + y * 7 + k as i32) % 23 == 0)
}

/// 2つの枠の間の隙間（マス）
fn gap(a: &Rect, b: &Rect) -> i32 {
    let x = (a.0.0 - b.1.0).max(b.0.0 - a.1.0) - 1;
    let y = (a.0.1 - b.1.1).max(b.0.1 - a.1.1) - 1;
    x.max(y)
}

fn inside(r: &Rect, c: (i32, i32)) -> bool {
    (r.0.0..=r.1.0).contains(&c.0) && (r.0.1..=r.1.1).contains(&c.1)
}

/// 建物を1つ運んで元のマスへ戻し、空の枠だけがずれた盤面にする。
/// 設計は始めと同じで、違うのは覚えた席だけ
fn nudge(s: &mut Census1) {
    let start = empties(s);
    for (k, id) in nodes(s).into_iter().enumerate() {
        let home = cell_of(s, id);
        for to in scattered(k) {
            if !carry(s, id, to) || empties(s) == start {
                continue;
            }
            let mut city = s.hud.world_mut().resource_mut::<CityGraph>();
            game_app::play::project::apply_move(&mut city, id, home);
            update(s);
            if empties(s) != start {
                return;
            }
        }
    }
    panic!("前提: 空の枠を押しのけられる建物が無い");
}

/// 空の枠は、同じ VPC の建物の近くに出る。盤面の隅に置くと、親の VPC の枠がそこまで伸び、
/// 間に置いた関係の無い建物が空の枠を動かす（issue #1 §1.3）
#[test]
fn an_empty_frame_starts_next_to_its_vpcs_buildings() {
    for name in WITH_EMPTIES {
        let s = board(&fixture(name));
        let (all, empty) = (frames(&s), empties(&s));
        assert!(!empty.is_empty(), "前提: {name} に空の Subnet がある");
        let props = s.hud.world().resource::<IaCState>().resources().clone();
        let parent: BTreeMap<String, String> = enclosures_of(&props)
            .into_iter()
            .filter_map(|e| Some((e.id.to_string(), e.parent?.to_string())))
            .collect();
        for (id, r) in &empty {
            let near = all
                .iter()
                .filter(|(o, _)| *o != id && parent.get(*o) == parent.get(id))
                .map(|(_, o)| gap(o, r))
                .min()
                .unwrap_or_else(|| panic!("前提: {name} の {id} に兄弟がいる"));
            assert!(
                near <= 4,
                "{name}: 空の {id} {r:?} が兄弟から {near} マス離れている"
            );
        }
    }
}

/// 同じ VPC の空の枠は、建物の同じ側に並ぶ。建物を挟んで両側に置くと、建物をどちらへ動かしても
/// どちらかの枠を押しのける（docs/72 §8）
#[test]
fn empty_frames_of_one_vpc_stay_on_the_same_side() {
    let s = board(&fixture("tight-subnets"));
    let e: Vec<Rect> = empties(&s).into_values().collect();
    let [a, b] = e[..] else {
        panic!("前提: 空の Subnet が2つ: {e:?}");
    };
    assert_eq!(gap(&a, &b), 2, "空の枠どうしが離れている: {a:?} {b:?}");
}

/// 関係の無い建物を VPC の枠の外で動かしても、空の枠は動かない
#[test]
fn an_unrelated_building_does_not_move_the_empty_frames() {
    let mut s = board(&fixture("showcase"));
    let before = empties(&s);
    let mut tried = 0;
    for service in ["sqs", "s3", "lambda"] {
        let id = node(&s, service);
        for to in scattered(0) {
            if frames(&s).values().any(|r| inside(r, to)) || !carry(&mut s, id, to) {
                continue;
            }
            tried += 1;
            assert_eq!(empties(&s), before, "{service} を {to:?} へ運んだら動いた");
        }
    }
    assert!(tried >= 30, "運べた回数が少なすぎる: {tried}");
}

/// 建物を外しても、空の枠は動かない（空いた所へ寄っていかない）。
/// 建物を置かずに設計へ足した Subnet の枠も、同じように居座る
#[test]
fn removing_a_building_does_not_move_the_empty_frames() {
    std::thread::scope(|scope| {
        for name in WITH_EMPTIES {
            scope.spawn(move || {
                for id in nodes(&board(&fixture(name))) {
                    let mut s = board(&fixture(name));
                    add_subnet(&mut s, "AddedLater");
                    update(&mut s);
                    let before = empties(&s);
                    assert!(
                        before.contains_key("AddedLater"),
                        "前提: {name} に足した枠が出る"
                    );
                    remove(&mut s, id);
                    update(&mut s);
                    let after = empties(&s);
                    for (e, r) in &before {
                        assert_eq!(
                            after.get(e),
                            Some(r),
                            "{name}: {id:?} を外したら {e} が動いた"
                        );
                    }
                }
            });
        }
    });
}

/// 最初の VPC に、空の Subnet を1つ足す（設計だけを変える）
fn add_subnet(s: &mut Census1, name: &str) {
    use iac_core::cfn::{CfnValue, PropertyBag};
    let mut iac = s.hud.world_mut().resource_mut::<IaCState>();
    let vpc = enclosures_of(iac.resources())
        .into_iter()
        .find(|e| e.kind == EnclosureKind::Vpc)
        .expect("前提: VPC がある")
        .id;
    let mut bag = PropertyBag::new();
    bag.insert(
        "VpcId".into(),
        CfnValue::reference(vpc.as_str()).expect("参照を作れる"),
    );
    let mut subnet = iac_core::IaCResource::new("AWS::EC2::Subnet");
    subnet.properties = Some(bag);
    iac.document
        .as_mut()
        .expect("設計が在る")
        .resources
        .insert(iac_core::LogicalId::parse(name).expect("名前"), subnet)
        .expect("足せる");
}

fn remove(s: &mut Census1, id: NodeId) {
    let mut taken = bevy::ecs::system::SystemState::<(
        ResMut<CityGraph>,
        ResMut<IaCState>,
        ResMut<game_app::sim_overrides::SimOverrides>,
    )>::new(s.hud.world_mut());
    let (mut city, mut iac, mut overrides) = taken.get_mut(s.hud.world_mut()).expect("設計が在る");
    game_app::play::project::apply_remove(&mut city, &mut iac, &mut overrides, id);
}

/// 押しのけられたら、近くへずれるだけ（盤面の反対側へ飛ばない）
#[test]
fn a_pushed_frame_only_steps_aside() {
    let mut s = board(&fixture("showcase"));
    let (mut pushed, mut far) = (0, 0);
    for (k, id) in nodes(&s).into_iter().enumerate() {
        for to in scattered(k) {
            let before = empties(&s);
            if !carry(&mut s, id, to) {
                continue;
            }
            for (e, r) in empties(&s) {
                let Some(b) = before.get(&e) else { continue };
                let d = (r.0.0 - b.0.0).abs().max((r.0.1 - b.0.1).abs());
                pushed += usize::from(d > 0);
                far = far.max(d);
            }
        }
    }
    assert!(pushed > 0, "前提: 一度は押しのけている");
    assert!(far <= 10, "空の枠が {far} マス飛んだ");
}

/// 近すぎる枠の組の数——別の Subnet とは2マス、別の VPC とは1マス空ける
fn too_close(s: &Census1) -> usize {
    let props = s.hud.world().resource::<IaCState>().resources();
    let all: Vec<_> = enclosures_of(props)
        .into_iter()
        .filter_map(|e| Some((frames(s).get(&e.id.to_string()).copied()?, e)))
        .collect();
    let mut n = 0;
    for (i, (ra, a)) in all.iter().enumerate() {
        for (rb, b) in &all[i + 1..] {
            let least = match (a.kind, b.kind) {
                (EnclosureKind::Subnet, EnclosureKind::Subnet) => 2,
                (EnclosureKind::Vpc, EnclosureKind::Vpc) => 1,
                _ if a.parent.as_ref() == Some(&b.id) || b.parent.as_ref() == Some(&a.id) => {
                    continue;
                }
                _ => 0,
            };
            n += usize::from(gap(ra, rb) < least);
        }
    }
    n
}

/// 「枠が重なる」と断るのは、本当に重なるときだけ。空の枠がずれた後も、いま見えている席で判定する
#[test]
fn a_refusal_for_overlapping_frames_is_true() {
    use game_app::play::placement::{DropForecast, Verdict};
    std::thread::scope(|scope| {
        for name in ["showcase", "tight-subnets", "long-names-demo"] {
            scope.spawn(move || {
                let mut s = board(&fixture(name));
                nudge(&mut s);
                let (mut refused, mut allowed) = (0, 0);
                let now = too_close(&s);
                for (k, id) in nodes(&s).into_iter().enumerate() {
                    let home = cell_of(&s, id);
                    for to in scattered(k + 5) {
                        let seats = s
                            .hud
                            .world()
                            .resource::<BoardProjection>()
                            .empty_seats
                            .clone();
                        grab(&mut s, id);
                        point_at(s.hud.world_mut(), cell_to_world(to));
                        update(&mut s);
                        let said = match &s.hud.world().resource::<DropForecast>().now {
                            Some(f) => match &f.verdict {
                                Verdict::Refused(why) if why.contains("重なります") => true,
                                Verdict::Allowed { .. } => false,
                                _ => continue,
                            },
                            None => continue,
                        };
                        *if said { &mut refused } else { &mut allowed } += 1;
                        // 断られた移動も実際に当ててみて、枠を数える
                        let w = s.hud.world_mut();
                        w.insert_resource(game_app::play::placement::DragState(None));
                        game_app::play::project::apply_move(&mut w.resource_mut(), id, to);
                        update(&mut s);
                        assert_eq!(
                            too_close(&s) > now,
                            said,
                            "{name}: {id:?} を {to:?} へ——断る {said}"
                        );
                        let w = s.hud.world_mut();
                        game_app::play::project::apply_move(&mut w.resource_mut(), id, home);
                        w.resource_mut::<BoardProjection>().empty_seats = seats;
                        update(&mut s);
                    }
                }
                assert!(
                    allowed > 10,
                    "{name}: 動かせた {allowed} / 断られた {refused}"
                );
            });
        }
    });
}

/// 触っていない間は、何フレーム経っても動かない。覚え直しもしない（変更の印が付かない）
#[test]
fn nothing_moves_while_nobody_touches_the_board() {
    std::thread::scope(|scope| {
        for name in WITH_EMPTIES {
            scope.spawn(move || {
                let mut s = board(&fixture(name));
                for (k, id) in nodes(&s).into_iter().enumerate() {
                    for to in scattered(k).take(6) {
                        carry(&mut s, id, to);
                        let settled = frames(&s);
                        let mark = |s: &Census1| {
                            let proj = s.hud.world().resource_ref::<BoardProjection>();
                            proj.last_changed()
                        };
                        update(&mut s);
                        let marked = mark(&s);
                        for _ in 0..5 {
                            update(&mut s);
                            assert_eq!(frames(&s), settled, "{name}: 触っていないのに動いた");
                        }
                        assert_eq!(mark(&s), marked, "{name}: 触っていないのに書き直している");
                    }
                }
            });
        }
    });
}

/// 同じ始まりから同じ順に操作すれば、同じ並びになる
#[test]
fn the_same_steps_give_the_same_frames() {
    let run = || {
        let mut s = board(&fixture("showcase"));
        let mut log = vec![frames(&s)];
        for (k, id) in nodes(&s).into_iter().enumerate() {
            for to in scattered(k * 3).take(8) {
                carry(&mut s, id, to);
                log.push(frames(&s));
            }
        }
        log
    };
    let (a, b) = std::thread::scope(|scope| {
        let (a, b) = (scope.spawn(run), scope.spawn(run));
        (a.join().expect("回せる"), b.join().expect("回せる"))
    });
    assert!(a.iter().any(|f| *f != a[0]), "前提: 途中で枠が動く");
    assert_eq!(a, b);
}

/// 取り込み直すと、覚えた席を忘れる
#[test]
fn importing_again_forgets_the_seats() {
    let mut s = board(&fixture("showcase"));
    update(&mut s);
    let fresh = frames(&s);
    nudge(&mut s);
    assert_ne!(frames(&s), fresh, "前提: 席がずれている");
    s.hud.import("again", &fixture("showcase"));
    update(&mut s);
    assert_eq!(frames(&s), fresh);
}

/// 取り込んだ所からやり直しても、入り直しても、覚えた席を忘れる
#[test]
fn starting_over_forgets_the_seats() {
    let mut s = board(&fixture("showcase"));
    let fresh = frames(&s);
    nudge(&mut s);
    assert_ne!(frames(&s), fresh, "前提: 席がずれている");
    s.hud
        .world_mut()
        .resource_mut::<ExportPathInput>()
        .recover_requested = true;
    s.idle();
    update(&mut s);
    assert_eq!(frames(&s), fresh, "やり直し");

    let seats = |s: &Census1| {
        s.hud
            .world()
            .resource::<BoardProjection>()
            .empty_seats
            .clone()
    };
    assert_ne!(seats(&s), EmptySeats::default(), "前提: 席を覚えている");
    s.hud.run(game_app::play::enter_sandbox);
    assert_eq!(seats(&s), EmptySeats::default(), "入り直し");
}

/// 席がずれても、設計・保存の中身・未保存の印は変わらない。LOAD すると席を忘れる
#[test]
fn the_seats_never_reach_the_design_or_the_save() {
    let dir = std::env::temp_dir().join(format!("empty-frames-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("一時置き場を作れる");
    let at = dir.join("save.json");
    let mut s = board(&fixture("showcase"));
    s.hud
        .world_mut()
        .insert_resource(SandboxSaveFile(Some(at.clone())));
    let save = |s: &mut Census1| {
        s.hud
            .world_mut()
            .resource_mut::<SandboxSaveUi>()
            .save_requested = true;
        s.idle();
        s.idle();
        std::fs::read_to_string(&at).expect("保存できた")
    };
    let first = save(&mut s);
    let fresh = frames(&s);
    let design = s.hud.world().resource::<IaCState>().document.clone();
    assert!(
        !s.hud.world().resource::<SandboxSaveState>().unsaved,
        "前提"
    );

    nudge(&mut s);
    s.idle();
    assert_ne!(frames(&s), fresh, "前提: 席がずれている");
    let w = s.hud.world();
    assert!(
        w.resource::<IaCState>().document == design,
        "設計が変わった"
    );
    assert!(
        !w.resource::<SandboxSaveState>().unsaved,
        "席がずれただけで未保存になった"
    );
    assert_eq!(save(&mut s), first, "席が保存に混ざった");

    s.hud
        .world_mut()
        .resource_mut::<SandboxSaveUi>()
        .load_requested = true;
    s.idle();
    s.idle();
    assert_eq!(frames(&s), fresh, "LOAD しても前の席を覚えている");
    std::fs::remove_dir_all(&dir).ok();
}

/// `region` の地面を映す
fn look(s: &mut Census1, region: &str) {
    let w = s.hud.world_mut();
    *w.resource_mut::<BoardView>() = BoardView::Region(region.into());
    w.resource_mut::<SandboxSetup>().place_region = region.into();
    update(s);
    let now = s.hud.world().resource::<BoardView>().clone();
    assert_eq!(
        now,
        BoardView::Region(region.into()),
        "前提: 映す地域が変わる"
    );
}

/// いま映している地域と、別の地域
fn regions(s: &Census1) -> (String, &'static str) {
    let BoardView::Region(home) = s.hud.world().resource::<BoardView>().clone() else {
        panic!("前提: 地域を映している");
    };
    let other = if home == "us-east-1" {
        "ap-northeast-1"
    } else {
        "us-east-1"
    };
    (home, other)
}

/// 別の地域を見て戻っても、空の枠は元の所に居る
#[test]
fn looking_at_another_region_keeps_the_seats() {
    let mut s = board(&fixture("showcase"));
    nudge(&mut s);
    let before = frames(&s);
    let (home, other) = regions(&s);
    look(&mut s, other);
    assert_ne!(frames(&s), before, "前提: 別の地域では建物が無い");
    look(&mut s, &home);
    assert_eq!(frames(&s), before);
}

/// 映しただけの地域でも、席を覚える——そこで最初に Subnet を足したとき、前からある枠は動かない
#[test]
fn a_region_only_looked_at_has_its_seats_too() {
    let mut s = board(&fixture("showcase"));
    let (_, other) = regions(&s);
    look(&mut s, other);
    let before = empties(&s);
    assert!(before.len() >= 2, "前提: 空の Subnet がある");
    // 名前の順で先頭に来る——覚えていなければ、これが最初に席を選ぶ
    add_subnet(&mut s, "AAddedLater");
    update(&mut s);
    let mut after = empties(&s);
    assert!(
        after.remove("AAddedLater").is_some(),
        "前提: 足した枠が出る"
    );
    assert_eq!(after, before);
}
