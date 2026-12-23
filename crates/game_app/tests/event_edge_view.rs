//! 発火の辺が同期の辺と違って見える（docs/41 §5-4）。
//!
//! 純関数（`rendering::traffic::edge_draw`）は別に固定してある。ここで見るのは、
//! 本番の描画システムがその判断を実際に通っているか（`dashes` だけ見ていたときは
//! 「発火の辺も実線で描く」変異が生き残った）。

use bevy::prelude::*;
use game_app::content::CatalogRes;
use game_app::play::design::city::CityGraph;
use game_app::play::rendering::traffic::{EdgeSprite, rebuild_edges};
use sim_core::{Catalog, Graph, ServiceRef};

/// 2ノードを繋いだ盤面で描画システムを1回走らせ、出た片の数を返す。
fn pieces_drawn(from: &str, to: &str) -> usize {
    let catalog = Catalog::slice_default();
    let mut graph = Graph::new();
    let a = graph.add_node(ServiceRef::new(from, variant_of(from)));
    let b = graph.add_node(ServiceRef::new(to, variant_of(to)));
    graph.connect(a, b);

    let mut pos = bevy::platform::collections::HashMap::default();
    pos.insert(a, (2, 2));
    // 遠くに置く——近いと破線が1片しか出ず、実線と見分けが付かない
    pos.insert(b, (14, 9));

    let city = CityGraph {
        graph,
        pos,
        change_count: 0,
        default_region: None,
    };

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(city)
        // 見せ方は盤面と別 Resource（docs/59 §17.4）。登録を忘れると system ごと落ちる。
        // 既定は「全部映す・射影なし」
        .init_resource::<game_app::play::rendering::board_view::BoardProjection>()
        .insert_resource(CatalogRes(catalog))
        .add_systems(Update, rebuild_edges);
    app.update();

    let mut q = app.world_mut().query::<(Entity, &EdgeSprite)>();
    q.iter(app.world()).count()
}

fn variant_of(service: &str) -> &'static str {
    match service {
        "s3" => "standard",
        "sqs" => "standard",
        "lambda" => "mem-128",
        "rds" => "db.t3.small",
        "alb" => "default",
        "ec2" => "t3.micro",
        other => panic!("変種を決めていないサービス: {other}"),
    }
}

/// 需要駆動の辺は1本の線（今までの見た目を変えない）。
#[test]
fn a_demand_edge_is_still_one_solid_line() {
    assert_eq!(pieces_drawn("alb", "ec2"), 1);
    assert_eq!(pieces_drawn("ec2", "rds"), 1);
    assert_eq!(pieces_drawn("sqs", "lambda"), 1);
}

/// 発火の辺は破線——「待っていない」ことが形で分かる。
/// 色だけに頼らない（docs/28 §4.7）ので、片の数で見る。
#[test]
fn a_fire_edge_is_drawn_broken_up() {
    let sync = pieces_drawn("ec2", "rds");
    for to in ["sqs", "lambda"] {
        let fire = pieces_drawn("s3", to);
        assert!(
            fire > sync,
            "s3 → {to} が同期の辺と同じ見た目（片 {fire} 対 {sync}）"
        );
    }
}

/// S3 が受け側のときは実線のまま——向きで意味が変わる。
#[test]
fn storage_as_a_target_is_not_a_fire_edge() {
    // CloudFront → S3（オリジン取得。リクエストが通る道）
    let catalog = Catalog::slice_default();
    let mut graph = Graph::new();
    let c = graph.add_node(ServiceRef::new("cloudfront", "basic"));
    let s = graph.add_node(ServiceRef::new("s3", "standard"));
    graph.connect(c, s);
    let mut pos = bevy::platform::collections::HashMap::default();
    pos.insert(c, (2, 2));
    pos.insert(s, (14, 9));
    let city = CityGraph {
        graph,
        pos,
        change_count: 0,
        default_region: None,
    };
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(city)
        // 見せ方の Resource は上の `pieces_drawn` と同じ理由で要る
        .init_resource::<game_app::play::rendering::board_view::BoardProjection>()
        .insert_resource(CatalogRes(catalog))
        .add_systems(Update, rebuild_edges);
    app.update();
    let mut q = app.world_mut().query::<(Entity, &EdgeSprite)>();
    assert_eq!(
        q.iter(app.world()).count(),
        1,
        "⚠️ **受け側の S3 まで破線にした**"
    );
}
