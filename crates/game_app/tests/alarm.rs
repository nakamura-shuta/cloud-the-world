//! 警報から原因の建物へ（docs/14「警報から原因ノードへの導線」）。
//!
//! 本命は、原因が建物と結び付いていることと、直すべき順に並ぶこと。

use game_app::play::simulation::alarm::{CauseKind, causes};
use iac_core::NodeBindings;
use sim_core::{Graph, NodeId, NodeStat, RegionConcurrency, ServiceRef};

/// 健全な観測。
fn ok(id: u32) -> NodeStat {
    NodeStat {
        id: NodeId(id),
        utilization: 0.4,
        overloaded: false,
        gate_open: true,
        queue_len: 0.0,
        units: None,
        bottleneck: None,
        throttled_rps: 0.0,
        in_flight: 0.0,
        warm: 0.0,
        on_demand_spillover_rps: 0.0,
        timed_out_rps: 0.0,
    }
}

/// リージョンの共有資源の観測（枠1000・予約12 → 共有プール988）。
fn pool(nodes: &[u32]) -> RegionConcurrency {
    RegionConcurrency {
        region: Some("ap-northeast-1".into()),
        account: 1000,
        reserved_total: 12,
        unreserved_pool: 988.0,
        unreserved_used: 980.0,
        provisioned_total: 0,
        allocated_total: 12,
        nodes: nodes.iter().map(|n| NodeId(*n)).collect(),
    }
}

/// `NodeId` の順にサービスを置いた盤面。
fn board(services: &[(&str, &str)]) -> Graph {
    let mut g = Graph::new();
    for (service, variant) in services {
        g.add_node(ServiceRef::new(service, variant));
    }
    g
}

// =============================================================================
// 本命: どの建物が原因か分かる
// =============================================================================

#[test]
fn an_overloaded_node_is_named_with_its_load() {
    // 「過負荷」だけでは、あと少しなのか倍要るのか分からない
    let stats = [NodeStat {
        utilization: 1.43,
        overloaded: true,
        ..ok(0)
    }];
    let g = board(&[("ec2", "t3.micro")]);
    let found = causes(&stats, &g, &NodeBindings::default(), &[]);

    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].node, NodeId(0));
    assert_eq!(found[0].name, "ec2 t3.micro");
    assert_eq!(found[0].detail, "143%");
    assert_eq!(found[0].kind, CauseKind::Overloaded);
}

#[test]
fn a_closed_gate_is_a_cause_even_without_an_overload() {
    // 門も対象（2026-08-02 利用者指定）。閉じていると他が健全でも流れない
    let stats = [NodeStat {
        gate_open: false,
        ..ok(3)
    }];
    let g = board(&[
        ("ec2", "t3.micro"),
        ("ec2", "t3.micro"),
        ("ec2", "t3.micro"),
        ("rds", "db.t3.micro"),
    ]);
    let found = causes(&stats, &g, &NodeBindings::default(), &[]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, CauseKind::GateClosed);
    assert_eq!(found[0].name, "rds db.t3.micro");
}

#[test]
fn a_piling_queue_shows_how_much_is_stuck() {
    let stats = [NodeStat {
        queue_len: 4200.0,
        ..ok(0)
    }];
    let found = causes(
        &stats,
        &board(&[("sqs", "standard")]),
        &NodeBindings::default(),
        &[],
    );
    assert_eq!(found[0].detail, "処理待ち 4200件");
    assert_eq!(found[0].kind, CauseKind::QueuePiling);
}

#[test]
fn a_healthy_board_has_no_causes() {
    // 問題が無いのに行を出すと、本当に出たときに埋もれる
    let stats = [ok(0), ok(1)];
    assert!(
        causes(
            &stats,
            &board(&[("ec2", "t3.micro"), ("s3", "standard")]),
            &NodeBindings::default(),
            &[]
        )
        .is_empty()
    );
}

#[test]
fn a_trace_of_backlog_is_not_a_cause() {
    // 浮動小数の残りかすを問題として出さない
    let stats = [NodeStat {
        queue_len: 0.4,
        ..ok(0)
    }];
    assert!(
        causes(
            &stats,
            &board(&[("sqs", "standard")]),
            &NodeBindings::default(),
            &[]
        )
        .is_empty()
    );
}

// =============================================================================
// 直すべき順
// =============================================================================

#[test]
fn a_closed_gate_comes_before_an_overload() {
    // 閉じていると他の対処が効かない——過負荷を直しても、門が閉じたままなら同じ場所で止まる
    let stats = [
        NodeStat {
            utilization: 2.0,
            overloaded: true,
            ..ok(0)
        },
        NodeStat {
            gate_open: false,
            ..ok(1)
        },
    ];
    let found = causes(
        &stats,
        &board(&[("ec2", "t3.micro"), ("rds", "db.t3.micro")]),
        &NodeBindings::default(),
        &[],
    );
    assert_eq!(found[0].kind, CauseKind::GateClosed, "{found:?}");
    assert_eq!(found[1].kind, CauseKind::Overloaded);
}

#[test]
fn the_heaviest_overload_comes_first() {
    let stats = [
        NodeStat {
            utilization: 1.1,
            overloaded: true,
            ..ok(0)
        },
        NodeStat {
            utilization: 3.5,
            overloaded: true,
            ..ok(1)
        },
        NodeStat {
            utilization: 2.0,
            overloaded: true,
            ..ok(2)
        },
    ];
    let g = board(&[
        ("ec2", "t3.micro"),
        ("ec2", "t3.micro"),
        ("ec2", "t3.micro"),
    ]);
    let order: Vec<u32> = causes(&stats, &g, &NodeBindings::default(), &[])
        .iter()
        .map(|c| c.node.0)
        .collect();
    assert_eq!(order, [1, 2, 0], "重い順でない");
}

#[test]
fn the_longest_queue_comes_first() {
    let stats = [
        NodeStat {
            queue_len: 100.0,
            ..ok(0)
        },
        NodeStat {
            queue_len: 9000.0,
            ..ok(1)
        },
    ];
    let g = board(&[("sqs", "standard"), ("sqs", "standard")]);
    let order: Vec<u32> = causes(&stats, &g, &NodeBindings::default(), &[])
        .iter()
        .map(|c| c.node.0)
        .collect();
    assert_eq!(order, [1, 0]);
}

#[test]
fn one_node_can_have_several_problems() {
    // 過負荷で、しかも門が閉じている——片方だけ直して再開すると、すぐまた止まる
    let stats = [NodeStat {
        utilization: 1.8,
        overloaded: true,
        gate_open: false,
        queue_len: 700.0,
        ..ok(0)
    }];
    let found = causes(
        &stats,
        &board(&[("sqs", "standard")]),
        &NodeBindings::default(),
        &[],
    );
    assert_eq!(found.len(), 3, "{found:?}");
    assert!(found.iter().all(|c| c.node == NodeId(0)));
}

// =============================================================================
// 押した先が分かる
// =============================================================================

#[test]
fn every_cause_points_at_a_node() {
    // 行を押したら選ぶので、どの原因にも行き先が要る
    let stats = [
        NodeStat {
            gate_open: false,
            ..ok(0)
        },
        NodeStat {
            utilization: 1.5,
            overloaded: true,
            ..ok(1)
        },
        NodeStat {
            queue_len: 50.0,
            ..ok(2)
        },
    ];
    let g = board(&[
        ("ec2", "t3.micro"),
        ("ec2", "t3.micro"),
        ("sqs", "standard"),
    ]);
    let found = causes(&stats, &g, &NodeBindings::default(), &[]);
    assert_eq!(found.len(), 3);
    for cause in &found {
        assert!(cause.on_board, "行き先が盤面に無い: {cause:?}");
        assert!(
            g.node(cause.node).is_some(),
            "行き先が盤面に無い: {cause:?}"
        );
        assert!(!cause.kind.advice().is_empty(), "対処が空: {cause:?}");
    }
}

#[test]
fn a_stat_for_a_removed_node_is_still_reported_but_not_clickable() {
    // 盤面から消えたノードの観測も落とさない（なぜ止まったか分からなくなる）。ただし押させない
    // ——押せると存在しない `NodeId` が選択に残り、カメラも寄れない
    let stats = [NodeStat {
        utilization: 1.2,
        overloaded: true,
        ..ok(99)
    }];
    let found = causes(&stats, &Graph::new(), &NodeBindings::default(), &[]);
    assert_eq!(found.len(), 1);
    assert!(!found[0].on_board, "撤去済みなのに押せる");
    assert!(
        found[0].name.contains("盤面にありません"),
        "撤去済みと分からない: {}",
        found[0].name
    );
}

#[test]
fn a_cause_on_the_board_is_clickable() {
    // 逆に、居るものは押せなければ意味が無い
    let stats = [NodeStat {
        utilization: 1.2,
        overloaded: true,
        ..ok(0)
    }];
    let found = causes(
        &stats,
        &board(&[("ec2", "t3.micro")]),
        &NodeBindings::default(),
        &[],
    );
    assert!(found[0].on_board);
    assert!(!found[0].name.contains("ありません"), "{}", found[0].name);
}

#[test]
fn only_the_nodes_that_exist_are_clickable() {
    // 混ざっていても、居るものだけが押せる
    let stats = [
        NodeStat {
            gate_open: false,
            ..ok(0)
        },
        NodeStat {
            gate_open: false,
            ..ok(7)
        },
    ];
    let g = board(&[("ec2", "t3.micro")]);
    let found = causes(&stats, &g, &NodeBindings::default(), &[]);
    assert_eq!(found.len(), 2);
    for cause in &found {
        assert_eq!(
            cause.on_board,
            g.node(cause.node).is_some(),
            "押せるかと盤面の有無が食い違う: {cause:?}"
        );
    }
}

#[test]
fn each_kind_gives_a_different_thing_to_do() {
    // 対処が同じなら種別を分ける意味が無い
    let mut advice = [
        CauseKind::GateClosed.advice(),
        CauseKind::Overloaded.advice(),
        CauseKind::QueuePiling.advice(),
    ];
    let total = advice.len();
    advice.sort_unstable();
    let mut unique = advice.to_vec();
    unique.dedup();
    assert_eq!(unique.len(), total, "対処が重複している: {advice:?}");
}

// =============================================================================
// 並行実行の枠（docs/19 §11-B・手順4）
// =============================================================================

/// 枠で弾かれている関数を名指しする。
///
/// 未予約の関数は個別上限を持たないので、共有プールまで書かないと理由にならない。
/// 分母は `unreserved_pool`（988）であってアカウント枠（1000）ではない——枠を分母にすると、
/// 他の関数が予約した12枠まで未予約側が使えるように読める。
#[test]
fn a_throttled_function_is_named_with_its_share_of_the_pool() {
    let stats = [NodeStat {
        throttled_rps: 120.0,
        in_flight: 9.0,
        ..ok(0)
    }];
    let found = causes(
        &stats,
        &board(&[("lambda", "mem-128")]),
        &NodeBindings::default(),
        &[pool(&[0])],
    );
    assert_eq!(found.len(), 1, "枠で弾かれているのに原因に出ていない");
    assert_eq!(found[0].kind, CauseKind::ConcurrencyThrottled);
    assert_eq!(found[0].name, "lambda mem-128", "どの関数か分からない");
    assert!(
        found[0].detail.contains("この関数 9"),
        "関数自身の値が出ていない: {}",
        found[0].detail
    );
    assert!(
        found[0].detail.contains("980 / 988 を使用中"),
        "共有プールの分母が unreserved_pool になっていない（枠1000と混同）: {}",
        found[0].detail
    );
    assert!(
        !found[0].detail.contains("1000"),
        "アカウント枠を分母に出している——予約したぶんまで使えるように読める: {}",
        found[0].detail
    );
    assert!(
        found[0].kind.advice().contains("予約を増やす"),
        "対処が並行実行のものになっていない: {}",
        found[0].kind.advice()
    );
}

/// 予約済みなら個別上限で話が閉じる（共有プールを持ち出さない）。
#[test]
fn a_reserved_function_is_shown_against_its_own_limit() {
    let mut graph = board(&[("lambda", "mem-128")]);
    graph.set_reserved_concurrency(NodeId(0), Some(12));
    let stats = [NodeStat {
        throttled_rps: 50.0,
        in_flight: 12.0,
        ..ok(0)
    }];
    let found = causes(&stats, &graph, &NodeBindings::default(), &[pool(&[0])]);
    assert_eq!(found[0].detail, "この関数 12 ／ 上限 12");
    assert!(
        !found[0].detail.contains("共有"),
        "予約済みなのに共有プールを持ち出している: {}",
        found[0].detail
    );
}

/// 枠は過負荷より先に出す（docs/19 §11-B）——枠で弾かれているときにタイプを上げても
/// 直らないので、「容量を増やす」へ誘導しない。門を先頭に置くのと同じ形。
#[test]
fn throttling_is_listed_before_overload_but_after_a_closed_gate() {
    let stats = [
        NodeStat {
            utilization: 1.8,
            overloaded: true,
            ..ok(0)
        },
        NodeStat {
            throttled_rps: 120.0,
            in_flight: 9.0,
            ..ok(1)
        },
        NodeStat {
            gate_open: false,
            ..ok(2)
        },
        NodeStat {
            queue_len: 5000.0,
            ..ok(3)
        },
    ];
    let found = causes(
        &stats,
        &board(&[
            ("ec2", "t3.micro"),
            ("lambda", "mem-128"),
            ("rds", "db.t3.small"),
            ("sqs", "standard"),
        ]),
        &NodeBindings::default(),
        &[pool(&[1])],
    );
    let order: Vec<CauseKind> = found.iter().map(|c| c.kind).collect();
    assert_eq!(
        order,
        vec![
            CauseKind::GateClosed,
            CauseKind::ConcurrencyThrottled,
            CauseKind::Overloaded,
            CauseKind::QueuePiling,
        ],
        "直すべき順になっていない（枠は過負荷より前・門はその前）"
    );
}

/// 小さな残りかすでは出さない（Blocked と同じ閾値 0.5）。
#[test]
fn a_tiny_amount_of_throttling_is_not_reported() {
    let stats = [NodeStat {
        throttled_rps: 0.4,
        in_flight: 1.0,
        ..ok(0)
    }];
    assert!(
        causes(
            &stats,
            &board(&[("lambda", "mem-128")]),
            &NodeBindings::default(),
            &[pool(&[0])]
        )
        .is_empty(),
        "浮動小数の残りかすで警報を出している"
    );
}

/// 同じ種別の中は重い順（枠で弾かれた量が多いほうが先）。
#[test]
fn the_worst_throttling_comes_first() {
    let stats = [
        NodeStat {
            throttled_rps: 10.0,
            in_flight: 3.0,
            ..ok(0)
        },
        NodeStat {
            throttled_rps: 900.0,
            in_flight: 9.0,
            ..ok(1)
        },
    ];
    let found = causes(
        &stats,
        &board(&[("lambda", "mem-128"), ("lambda", "mem-1024")]),
        &NodeBindings::default(),
        &[pool(&[0, 1])],
    );
    assert_eq!(found[0].node, NodeId(1), "重いほうが先に来ていない");
}

// =============================================================================
// 見出しの優先順
// =============================================================================

/// 複数の原因が同時に起きたとき、何を見出しにするか——全組合せを総当たりで見る。
///
/// 優先順が2箇所に分かれていると、原因一覧は正しいのに見出しだけが誤った対処を指す。
/// 代表例だけでは3つ同時のような組合せが抜ける。期待値は `rank()` から導かず直接書く
/// （同じ式を使うと、実装が間違っていても一致する）。
#[test]
fn the_headline_follows_the_documented_priority() {
    use game_app::play::simulation::alarm::{CauseKind, headline};
    // 原因5つで32通り（docs/22 §4.1）
    for bits in 0u8..32 {
        let (gate, throttled, timed_out, overloaded, queue) = (
            bits & 0b10000 != 0,
            bits & 0b01000 != 0,
            bits & 0b00100 != 0,
            bits & 0b00010 != 0,
            bits & 0b00001 != 0,
        );
        // 文書どおりの順を直接書く: 門 → 並行実行 → タイムアウト → 過負荷 → 滞留
        let want = if gate {
            Some(CauseKind::GateClosed)
        } else if throttled {
            Some(CauseKind::ConcurrencyThrottled)
        } else if timed_out {
            Some(CauseKind::TimedOut)
        } else if overloaded {
            Some(CauseKind::Overloaded)
        } else if queue {
            Some(CauseKind::QueuePiling)
        } else {
            None
        };
        assert_eq!(
            headline(gate, throttled, timed_out, overloaded, queue),
            want,
            "門={gate} 並行実行={throttled} タイムアウト={timed_out} 過負荷={overloaded} 滞留={queue} の見出しが違う"
        );
    }
}

/// 見出しの順は `CauseKind::rank()` から導くこと——別の順を書かない。
#[test]
fn the_headline_does_not_invent_its_own_order() {
    use game_app::play::simulation::alarm::{CauseKind, headline};
    // rank の昇順に並べ、先に来るものほど強いことを総当たりで確かめる
    let all = [
        CauseKind::GateClosed,
        CauseKind::ConcurrencyThrottled,
        CauseKind::TimedOut,
        CauseKind::Overloaded,
        CauseKind::QueuePiling,
    ];
    let flags = |k: CauseKind| -> (bool, bool, bool, bool, bool) {
        (
            k == CauseKind::GateClosed,
            k == CauseKind::ConcurrencyThrottled,
            k == CauseKind::TimedOut,
            k == CauseKind::Overloaded,
            k == CauseKind::QueuePiling,
        )
    };
    for a in all {
        for b in all {
            let (ga, ta, da, oa, qa) = flags(a);
            let (gb, tb, db, ob, qb) = flags(b);
            let got = headline(ga || gb, ta || tb, da || db, oa || ob, qa || qb);
            let want = if a.rank() <= b.rank() { a } else { b };
            assert_eq!(
                got,
                Some(want),
                "{a:?} と {b:?} が同時のとき rank に従っていない"
            );
        }
    }
}

/// 過負荷の対処は、その依頼で許されている操作だけを言う（2026-12-24 UI チェック 02）。
///
/// 置ける → 追加する／設定だけ変えられる → タイプを変える／どちらも駄目 → ほかの建物を見る
#[test]
fn the_overload_remedy_only_offers_what_the_mission_allows() {
    use game_app::play::simulation::alarm::remedy;
    let catalog = sim_core::Catalog::slice_default();
    let mission = |file: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/missions")
            .join(file);
        sim_core::Mission::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap()
    };
    let say = |file: &str, service: &str| {
        remedy(CauseKind::Overloaded, service, &mission(file), &catalog)
    };

    let add = say("mission01.ron", "ec2");
    assert!(add.contains("追加"), "{add}");
    let tune = say("mission03.ron", "cloudfront");
    assert!(
        tune.contains("タイプ") && !tune.contains("追加"),
        "置けない建物を足せと言う: {tune}"
    );
    let neither = say("mission01.ron", "rds");
    assert!(
        !neither.contains("追加") && neither.contains("この依頼では"),
        "許されていない操作を勧める: {neither}"
    );
}

/// 停止中は「プロパティ」を編集できないので、設計に戻ってからと言う
#[test]
fn remedies_in_the_properties_say_to_go_back_to_the_design() {
    for kind in [CauseKind::ConcurrencyThrottled, CauseKind::TimedOut] {
        assert!(
            kind.advice().contains("設計に戻り"),
            "停止中にできない操作を、そのまま勧める: {}",
            kind.advice()
        );
    }
}
