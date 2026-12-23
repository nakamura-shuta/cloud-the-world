//! B3: 正本・対応表・採番・依存検証・イベント辺（docs/18 §3.4・§5.2・§5.3、docs/17 §9.2）。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::deps::{DeferReason, DepDeferred};
use iac_core::{
    BindError, CfnValue, DepViolation, EventBinding, EventTarget, IaCProperties, IaCResource,
    IntegrityProblem, LogicalId, LogicalIdAllocator, NodeBinding, NodeBindings, PropertyBag, deps,
    model, prefix_for,
};
use sim_core::NodeId;

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn ids(list: &[&str]) -> BTreeSet<LogicalId> {
    list.iter().map(|s| id(s)).collect()
}

fn queue(props: &[(&str, CfnValue)]) -> PropertyBag {
    props
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

// =============================================================================
// 採番（docs/17 §9.2）
// =============================================================================

#[test]
fn the_prefix_comes_from_the_resource_type_not_the_service() {
    // サービスIDを接頭辞にすると alb の3リソースが `Alb5 Alb6 Alb7` になる
    assert_eq!(
        prefix_for("AWS::ElasticLoadBalancingV2::TargetGroup"),
        Some("TargetGroup")
    );
    assert_eq!(prefix_for("AWS::EC2::Instance"), Some("Instance"));
    assert_eq!(prefix_for("AWS::SQS::Queue"), Some("Queue"));

    // 推測で名前をでっち上げない
    for bad in [
        "",
        "AWS::EC2::",
        "::EC2::Instance",
        "AWS::EC2::My-Thing",
        "AWS::EC2::1Thing",
        "::",
        // 短縮形は拒否する。呼び出し側は常に本物の CFn 型を持っているので、
        // 通すと打ち間違いが静かに成立する
        "Instance",
        "Queue",
    ] {
        assert_eq!(prefix_for(bad), None, "{bad:?} から接頭辞を作ってしまった");
    }
    // 2段の型は実在する（カスタムリソース）
    assert_eq!(prefix_for("Custom::MyThing"), Some("MyThing"));
}

#[test]
fn the_generated_ids_match_what_the_contract_documents() {
    // docs/17 §9.2 の例と実装がずれていないこと——台帳のリソース型の代表を並べて、
    // ドキュメントに書いた字面そのものを固定する
    let mut alloc = LogicalIdAllocator::new();
    let got = alloc
        .allocate(
            &[
                "AWS::EC2::Instance",
                "AWS::SQS::Queue",
                "AWS::S3::Bucket",
                "AWS::Lambda::Function",
                "AWS::RDS::DBInstance",
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
            ],
            &BTreeSet::new(),
        )
        .unwrap();
    let names: Vec<&str> = got.iter().map(|i| i.as_str()).collect();
    assert_eq!(
        names,
        [
            "Instance1",
            "Queue2",
            "Bucket3",
            "Function4",
            "DBInstance5",
            "LoadBalancer6",
        ],
        "docs/17 §9.2 の例と食い違っている"
    );
}

#[test]
fn one_node_worth_of_ids_is_allocated_all_at_once() {
    // ALB を1つ置くと3つ要る（docs/17 §9.2）
    let mut alloc = LogicalIdAllocator::new();
    let got = alloc
        .allocate(
            &[
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                "AWS::ElasticLoadBalancingV2::Listener",
            ],
            &BTreeSet::new(),
        )
        .unwrap();
    assert_eq!(
        got,
        vec![id("LoadBalancer1"), id("TargetGroup2"), id("Listener3")]
    );
    // 連番は全体で1つ——次のノードは4から
    assert_eq!(alloc.next_serial(), 4);
    let next = alloc
        .allocate(&["AWS::SQS::Queue"], &BTreeSet::new())
        .unwrap();
    assert_eq!(next, vec![id("Queue4")]);
}

#[test]
fn the_same_type_twice_in_one_node_gets_two_ids() {
    // Listener が2つある ALB。同じ呼び出しの中で出した分も避ける
    let mut alloc = LogicalIdAllocator::new();
    let got = alloc
        .allocate(
            &[
                "AWS::ElasticLoadBalancingV2::Listener",
                "AWS::ElasticLoadBalancingV2::Listener",
            ],
            &BTreeSet::new(),
        )
        .unwrap();
    assert_eq!(got, vec![id("Listener1"), id("Listener2")]);
}

#[test]
fn two_prefixes_can_produce_the_same_id_within_one_call() {
    // 接頭辞と連番の連結は一意とは限らない——`"A1" + 1` と `"A" + 11` はどちらも `A11`。
    // 連番が単調に増えるだけでは足りず、この呼び出しで出した分も避ける必要がある。
    //
    // 11個ぶんの型を並べて、1つ目（接頭辞 `A1`・連番1）と11個目（接頭辞 `A`・連番11）を
    // ぶつける。避けていなければ同じIDが2つ出る
    let mut types = vec!["AWS::X::A1"];
    types.extend(std::iter::repeat_n("AWS::X::B", 9));
    types.push("AWS::X::A");

    let mut alloc = LogicalIdAllocator::new();
    let got = alloc.allocate(&types, &BTreeSet::new()).unwrap();

    let unique: BTreeSet<&LogicalId> = got.iter().collect();
    assert_eq!(unique.len(), got.len(), "同じIDが2つ出た: {got:?}");
    assert_eq!(got[0], id("A11"));
    assert_eq!(got[10], id("A12"), "ぶつかった番号を飛ばしていない");
}

#[test]
fn a_failed_allocation_consumes_nothing() {
    // 途中で失敗して番号だけ進んだ半分のノードを残さない
    let mut alloc = LogicalIdAllocator::new();
    let err = alloc
        .allocate(
            &["AWS::SQS::Queue", "AWS::EC2::My-Broken-Type"],
            &BTreeSet::new(),
        )
        .unwrap_err();
    assert!(matches!(err, iac_core::AllocError::UnusableCfnType { .. }));
    assert_eq!(alloc.next_serial(), 1, "失敗したのに番号が進んでいる");
    // やり直せば1から出る
    let got = alloc
        .allocate(&["AWS::SQS::Queue"], &BTreeSet::new())
        .unwrap();
    assert_eq!(got, vec![id("Queue1")]);
}

#[test]
fn an_imported_id_is_stepped_over_not_overwritten() {
    // 取り込んだテンプレートに既に `Queue1` が在る場合（docs/17 §9.2）
    let mut alloc = LogicalIdAllocator::new();
    let taken = ids(&["Queue1", "Queue2", "MyBucket"]);
    let got = alloc.allocate(&["AWS::SQS::Queue"], &taken).unwrap();
    assert_eq!(got, vec![id("Queue3")]);
    // 進めた後の値を持つので巻き戻らない
    assert_eq!(alloc.next_serial(), 4);
    let again = alloc.allocate(&["AWS::SQS::Queue"], &taken).unwrap();
    assert_eq!(again, vec![id("Queue4")]);
}

#[test]
fn a_deleted_id_never_comes_back() {
    // `Queue1` `Queue2` を作って `Queue2` を消しても、次は `Queue3`
    let mut alloc = LogicalIdAllocator::new();
    let first = alloc
        .allocate(&["AWS::SQS::Queue", "AWS::SQS::Queue"], &BTreeSet::new())
        .unwrap();
    assert_eq!(first, vec![id("Queue1"), id("Queue2")]);

    let mut live = ids(&["Queue1"]); // Queue2 を消した
    let next = alloc.allocate(&["AWS::SQS::Queue"], &live).unwrap();
    assert_eq!(next, vec![id("Queue3")], "削除したIDが再利用された");
    live.insert(id("Queue3"));
}

#[test]
fn an_old_save_without_a_serial_derives_one_from_the_ids_it_has() {
    // 移行（docs/17 §9.2）。末尾数字の最大値 + 1
    let existing = ids(&["Ec2Instance3", "Queue7", "MyBucket"]);
    let alloc = LogicalIdAllocator::migrate_from_existing(existing.iter());
    assert_eq!(
        alloc.next_serial(),
        8,
        "末尾が数字でないIDを数えたか、最大値を取り違えた"
    );

    // IDが1つも無ければ 1 から
    let empty = LogicalIdAllocator::migrate_from_existing(std::iter::empty());
    assert_eq!(empty.next_serial(), 1);

    // 末尾が数字のIDが1つも無い場合も 1 から
    let none = ids(&["MyBucket", "WebServer"]);
    assert_eq!(
        LogicalIdAllocator::migrate_from_existing(none.iter()).next_serial(),
        1
    );

    // 復元できないことを言うための文言が在る（docs/17 §7 の規律）
    assert!(LogicalIdAllocator::migration_warning().contains("再利用"));
}

#[test]
fn the_serial_survives_a_save_and_load() {
    let mut alloc = LogicalIdAllocator::new();
    alloc
        .allocate(&["AWS::SQS::Queue", "AWS::EC2::Instance"], &BTreeSet::new())
        .unwrap();
    let text = serde_json::to_string(&alloc).unwrap();
    let back: LogicalIdAllocator = serde_json::from_str(&text).unwrap();
    assert_eq!(back, alloc);
    assert_eq!(back.next_serial(), 3);
}

// =============================================================================
// 正本（docs/18 §3.4）
// =============================================================================

fn resource(cfn_type: &str, props: PropertyBag) -> IaCResource {
    IaCResource::with_properties(cfn_type, props)
}

#[test]
fn two_listeners_do_not_collide() {
    // これが `Node.props` をやめた理由（docs/18 §3.4）——`"Listener.Port"` 形式だと
    // 2つ目が1つ目を潰す
    let mut props = IaCProperties::new();
    for (lid, port) in [("Listener1", "80"), ("Listener2", "443")] {
        props
            .insert(
                id(lid),
                resource(
                    "AWS::ElasticLoadBalancingV2::Listener",
                    queue(&[("Port", CfnValue::num(port).unwrap())]),
                ),
            )
            .unwrap();
    }
    assert_eq!(props.len(), 2);
    assert_eq!(
        props.get(&id("Listener1")).unwrap().props().unwrap()["Port"],
        CfnValue::num("80").unwrap()
    );
    assert_eq!(
        props.get(&id("Listener2")).unwrap().props().unwrap()["Port"],
        CfnValue::num("443").unwrap()
    );
}

#[test]
fn inserting_over_an_existing_id_is_refused() {
    // `LogicalId` は安定キー。知らずに上書きするのは別のリソースを消すのと同じ
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Queue1"),
            resource("AWS::SQS::Queue", PropertyBag::new()),
        )
        .unwrap();
    let err = props
        .insert(
            id("Queue1"),
            resource("AWS::S3::Bucket", PropertyBag::new()),
        )
        .unwrap_err();
    assert_eq!(err, id("Queue1"));
    // 元のものが残っている
    assert_eq!(
        props.get(&id("Queue1")).unwrap().cfn_type,
        "AWS::SQS::Queue"
    );
}

#[test]
fn the_ids_feed_straight_back_into_the_allocator() {
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Queue1"),
            resource("AWS::SQS::Queue", PropertyBag::new()),
        )
        .unwrap();
    let mut alloc = LogicalIdAllocator::new();
    let got = alloc.allocate(&["AWS::SQS::Queue"], &props.ids()).unwrap();
    assert_eq!(got, vec![id("Queue2")], "既存IDを避けていない");
}

// =============================================================================
// 対応表（docs/17 §5）
// =============================================================================

#[test]
fn a_node_owns_only_its_primary_resource() {
    // ALB の4リソースを詰め込まない（docs/17 §9-1）。Listener / TargetGroup は共有されうるので、
    // この表には載せない
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("LoadBalancer1")]).unwrap();

    assert_eq!(bindings.resources_of(NodeId(1)), [id("LoadBalancer1")]);
    assert_eq!(bindings.owner_of(&id("LoadBalancer1")), Some(NodeId(1)));
    // 関連リソースは所有されない——参照から辿る（`relation::derive_references`）
    assert_eq!(bindings.owner_of(&id("Listener2")), None);
    assert_eq!(bindings.owner_of(&id("TargetGroup4")), None);
    // 盤面に無いサービスも同じ（docs/18 §5.3）
    assert_eq!(bindings.owner_of(&id("Topic9")), None);
    assert!(bindings.resources_of(NodeId(2)).is_empty());

    // 形としては複数持てる（主リソースが複数になる構成に備えて `Vec` のまま）
    bindings
        .bind(NodeId(2), vec![id("Function5"), id("Function6")])
        .unwrap();
    assert_eq!(bindings.resources_of(NodeId(2)).len(), 2);
}

#[test]
fn a_resource_cannot_belong_to_two_nodes() {
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("Queue1")]).unwrap();

    let err = bindings
        .bind(NodeId(2), vec![id("Bucket2"), id("Queue1")])
        .unwrap_err();
    assert_eq!(
        err,
        BindError::ResourceAlreadyBound {
            id: id("Queue1"),
            node: NodeId(1)
        }
    );
    // 1つも入っていない——半分だけ結ばれたノードを残さない
    assert!(bindings.resources_of(NodeId(2)).is_empty());
    assert_eq!(bindings.owner_of(&id("Bucket2")), None);
}

#[test]
fn binding_the_same_node_twice_is_refused() {
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("Queue1")]).unwrap();
    assert_eq!(
        bindings.bind(NodeId(1), vec![id("Queue2")]).unwrap_err(),
        BindError::NodeAlreadyBound { node: NodeId(1) }
    );
    assert_eq!(bindings.resources_of(NodeId(1)), [id("Queue1")]);
}

#[test]
fn the_same_resource_twice_in_one_bind_is_refused() {
    let mut bindings = NodeBindings::new();
    assert_eq!(
        bindings
            .bind(NodeId(1), vec![id("Queue1"), id("Queue1")])
            .unwrap_err(),
        BindError::DuplicateInSameNode { id: id("Queue1") }
    );
    assert!(bindings.is_empty());
}

#[test]
fn unbinding_returns_the_ids_but_they_are_not_reusable() {
    let mut bindings = NodeBindings::new();
    bindings
        .bind(NodeId(1), vec![id("Queue1"), id("Bucket2")])
        .unwrap();
    let freed = bindings.unbind(NodeId(1)).unwrap();
    assert_eq!(freed, vec![id("Queue1"), id("Bucket2")]);
    assert_eq!(bindings.owner_of(&id("Queue1")), None);
    assert!(bindings.is_empty());

    // 採番は前へしか進まない（docs/17 §9.2）——外したIDを `taken` から外しても戻らない
    let mut alloc = LogicalIdAllocator::migrate_from_existing(freed.iter());
    assert_eq!(alloc.next_serial(), 3);
    assert_eq!(
        alloc
            .allocate(&["AWS::SQS::Queue"], &BTreeSet::new())
            .unwrap(),
        vec![id("Queue3")]
    );
}

#[test]
fn a_broken_save_cannot_produce_a_contradictory_binding_table() {
    // 読み込みでも `bind` と同じ検査を通す
    let good = vec![
        NodeBinding {
            node: NodeId(1),
            resources: vec![id("Queue1")],
        },
        NodeBinding {
            node: NodeId(2),
            resources: vec![id("Bucket2")],
        },
    ];
    let text = serde_json::to_string(&good).unwrap();
    let loaded: NodeBindings = serde_json::from_str(&text).unwrap();
    assert_eq!(loaded.owner_of(&id("Queue1")), Some(NodeId(1)));

    // 同じリソースが2ノードに書かれたセーブ
    let bad = serde_json::to_string(&vec![
        NodeBinding {
            node: NodeId(1),
            resources: vec![id("Queue1")],
        },
        NodeBinding {
            node: NodeId(2),
            resources: vec![id("Queue1")],
        },
    ])
    .unwrap();
    assert!(
        serde_json::from_str::<NodeBindings>(&bad).is_err(),
        "矛盾した対応表を読み込んでしまった"
    );
}

#[test]
fn the_binding_table_survives_a_save_and_load() {
    let mut bindings = NodeBindings::new();
    bindings
        .bind(NodeId(2), vec![id("LoadBalancer1"), id("Listener2")])
        .unwrap();
    bindings.bind(NodeId(1), vec![id("Queue3")]).unwrap();
    let text = serde_json::to_string(&bindings).unwrap();
    let back: NodeBindings = serde_json::from_str(&text).unwrap();
    assert_eq!(back, bindings);
    // 順序も保つ（リソースの並びは割り当て順）
    assert_eq!(
        back.resources_of(NodeId(2)),
        [id("LoadBalancer1"), id("Listener2")]
    );
}

// =============================================================================
// 依存検証（docs/18 §5.2）
// =============================================================================

#[test]
fn a_fifo_queue_must_be_named_dot_fifo() {
    let bad = queue(&[
        ("FifoQueue", CfnValue::Bool(true)),
        ("QueueName", CfnValue::Str("orders".to_string())),
    ]);
    assert_eq!(
        deps::check("AWS::SQS::Queue", &bad).violations,
        vec![DepViolation::FifoNameSuffix {
            name: "orders".to_string()
        }]
    );

    let good = queue(&[
        ("FifoQueue", CfnValue::Bool(true)),
        ("QueueName", CfnValue::Str("orders.fifo".to_string())),
    ]);
    assert!(deps::check("AWS::SQS::Queue", &good).is_clean());

    // 名前が未指定なのは合法——CFn が自動で付ける
    let unnamed = queue(&[("FifoQueue", CfnValue::Bool(true))]);
    assert!(deps::check("AWS::SQS::Queue", &unnamed).is_clean());

    // 標準キューは `.fifo` を要求されない
    let standard = queue(&[
        ("FifoQueue", CfnValue::Bool(false)),
        ("QueueName", CfnValue::Str("orders".to_string())),
    ]);
    assert!(deps::check("AWS::SQS::Queue", &standard).is_clean());
}

#[test]
fn fifo_only_properties_need_a_fifo_queue() {
    for property in [
        "ContentBasedDeduplication",
        "DeduplicationScope",
        "FifoThroughputLimit",
    ] {
        // `false` と「書かれていない」は直し方が違うので別々に報告する
        let explicit_false = queue(&[
            ("FifoQueue", CfnValue::Bool(false)),
            (property, CfnValue::Bool(true)),
        ]);
        assert_eq!(
            deps::check("AWS::SQS::Queue", &explicit_false).violations,
            vec![DepViolation::FifoOnlyProperty { property }],
            "{property}: FifoQueue=false を見逃した"
        );

        let unset = queue(&[(property, CfnValue::Bool(true))]);
        assert_eq!(
            deps::check("AWS::SQS::Queue", &unset).violations,
            vec![DepViolation::FifoQueueUnset { property }],
            "{property}: FifoQueue 未指定を見逃した"
        );

        let ok = queue(&[
            ("FifoQueue", CfnValue::Bool(true)),
            (property, CfnValue::Bool(true)),
        ]);
        assert!(
            deps::check("AWS::SQS::Queue", &ok).is_clean(),
            "{property}: 正しい構成を拒否した"
        );
    }
}

#[test]
fn every_violation_is_reported_not_just_the_first() {
    // 直したらまた別のエラーが出る、を繰り返させない
    let props = queue(&[
        ("FifoQueue", CfnValue::Bool(true)),
        ("QueueName", CfnValue::Str("orders".to_string())),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
    ]);
    let found = deps::check("AWS::SQS::Queue", &props);
    assert_eq!(
        found.violations.len(),
        1,
        "FIFO専用プロパティを誤検出した: {found:?}"
    );

    let two = queue(&[
        ("QueueName", CfnValue::Str("orders".to_string())),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
        ("FifoThroughputLimit", CfnValue::Str("perQueue".to_string())),
    ]);
    assert_eq!(deps::check("AWS::SQS::Queue", &two).violations.len(), 2);
}

#[test]
fn a_reference_expression_is_not_a_violation() {
    // 有効な CFn——FIFO かどうかはデプロイ時のパラメータで決まる。違反にすると、
    // 参照式を第一級で保持する設計（docs/17 §5）と正面から衝突する
    let by_ref = queue(&[
        ("FifoQueue", CfnValue::reference("UseFifo").unwrap()),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
    ]);
    let report = deps::check("AWS::SQS::Queue", &by_ref);
    assert!(
        report.violations.is_empty(),
        "参照式を違反にした: {:?}",
        report.violations
    );
    // 黙って通すのとも違う——判定できなかったことは残す
    assert_eq!(
        report.deferred,
        vec![DepDeferred {
            property: "ContentBasedDeduplication",
            reason: DeferReason::DecidedAtDeployTime { by: "FifoQueue" },
        }]
    );
    assert!(!report.is_clean(), "保留が在るのに「問題なし」になっている");

    // 名前の規則も判定できない（FIFOかどうかが決まらないので）
    let with_name = queue(&[
        ("FifoQueue", CfnValue::reference("UseFifo").unwrap()),
        ("QueueName", CfnValue::Str("orders".to_string())),
    ]);
    let report = deps::check("AWS::SQS::Queue", &with_name);
    assert!(report.violations.is_empty(), "参照式なのに名前を違反にした");
    assert_eq!(report.deferred.len(), 1);

    // 名前の側が参照式でも綴りは分からない
    let name_by_expr = queue(&[
        ("FifoQueue", CfnValue::Bool(true)),
        ("QueueName", CfnValue::reference("QueueNameParam").unwrap()),
    ]);
    let report = deps::check("AWS::SQS::Queue", &name_by_expr);
    assert!(report.violations.is_empty());
    assert_eq!(
        report.deferred,
        vec![DepDeferred {
            property: "QueueName",
            reason: DeferReason::DecidedAtDeployTime { by: "QueueName" },
        }]
    );
}

#[test]
fn a_boolean_written_as_a_string_still_decides() {
    // docs/17 §3: 既知スキーマで真偽型と確定した箇所は `"true"` ≡ `true`。
    // 保留にすると、実際には壊れている構成を見逃す
    let bad = queue(&[
        ("FifoQueue", CfnValue::Str("false".to_string())),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
    ]);
    let report = deps::check("AWS::SQS::Queue", &bad);
    assert_eq!(
        report.violations,
        vec![DepViolation::FifoOnlyProperty {
            property: "ContentBasedDeduplication"
        }],
        "文字列の false を判定できていない"
    );
    assert!(report.deferred.is_empty());

    let good = queue(&[
        ("FifoQueue", CfnValue::Str("TRUE".to_string())),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
    ]);
    assert!(deps::check("AWS::SQS::Queue", &good).is_clean());
}

#[test]
fn an_unreadable_shape_is_deferred_not_waved_through() {
    // 真偽値の位置に数値。型の話なので依存検証の担当ではないが、
    // 勝手に false とみなすと FIFO専用プロパティを誤って弾く
    let odd = queue(&[
        ("FifoQueue", CfnValue::num("1").unwrap()),
        (
            "DeduplicationScope",
            CfnValue::Str("messageGroup".to_string()),
        ),
    ]);
    let report = deps::check("AWS::SQS::Queue", &odd);
    assert!(report.violations.is_empty());
    assert_eq!(
        report.deferred,
        vec![DepDeferred {
            property: "DeduplicationScope",
            reason: DeferReason::UnexpectedShape { of: "FifoQueue" },
        }]
    );
}

// =============================================================================
// 正本と対応表の整合（B4の受入条件）
// =============================================================================

#[test]
fn a_binding_that_points_at_nothing_is_found() {
    // `bind` は正本を知らないので存在しないIDも受け付ける（器としてはそれでよい）。
    // ずれたまま確定させないために、読み込み・保存・ノード作成で通す
    let mut props = IaCProperties::new();
    props
        .insert(
            id("Queue1"),
            resource("AWS::SQS::Queue", PropertyBag::new()),
        )
        .unwrap();
    let mut bindings = NodeBindings::new();
    bindings
        .bind(NodeId(1), vec![id("Queue1"), id("Ghost9")])
        .unwrap();

    assert_eq!(
        model::check_integrity(&props, &bindings, false),
        vec![IntegrityProblem::DanglingBinding {
            node: NodeId(1),
            id: id("Ghost9")
        }]
    );
    // 実体を足せば消える
    props
        .insert(
            id("Ghost9"),
            resource("AWS::SQS::Queue", PropertyBag::new()),
        )
        .unwrap();
    assert!(model::check_integrity(&props, &bindings, false).is_empty());
}

#[test]
fn a_shared_resource_is_unplaced_not_lost() {
    // 主リソース以外は結ばれないのが正常（docs/17 §9-1）。
    // `UnboundResource` は「消失」ではなく「未配置」——値は在り、export にも出る
    let mut props = IaCProperties::new();
    props
        .insert(
            id("LoadBalancer1"),
            resource(
                "AWS::ElasticLoadBalancingV2::LoadBalancer",
                PropertyBag::new(),
            ),
        )
        .unwrap();
    props
        .insert(
            id("TargetGroup4"),
            resource(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                queue(&[("Port", CfnValue::num("8080").unwrap())]),
            ),
        )
        .unwrap();
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("LoadBalancer1")]).unwrap();

    // 整合検査は通る（dangling は無い）
    assert!(model::check_integrity(&props, &bindings, false).is_empty());
    // 未配置として数えれば出るが、それは問題の報告ではなく状態の説明
    assert_eq!(
        model::check_integrity(&props, &bindings, true),
        vec![IntegrityProblem::UnboundResource {
            id: id("TargetGroup4")
        }]
    );
    // 値は残っている——「消えた」わけではない
    assert_eq!(
        props.get(&id("TargetGroup4")).unwrap().props().unwrap()["Port"],
        CfnValue::num("8080").unwrap()
    );
    assert!(
        IntegrityProblem::UnboundResource {
            id: id("TargetGroup4")
        }
        .to_string()
        .contains("未配置"),
        "「消失」と読める文言になっている"
    );
}

#[test]
fn an_unbound_resource_is_only_a_problem_when_asked() {
    // import 直後や、盤面に無いサービスは普通にこうなるので既定では言わない
    let mut props = IaCProperties::new();
    for lid in ["Queue1", "Topic2"] {
        props
            .insert(id(lid), resource("AWS::SQS::Queue", PropertyBag::new()))
            .unwrap();
    }
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("Queue1")]).unwrap();

    assert!(model::check_integrity(&props, &bindings, false).is_empty());
    assert_eq!(
        model::check_integrity(&props, &bindings, true),
        vec![IntegrityProblem::UnboundResource { id: id("Topic2") }]
    );
}

#[test]
fn a_type_without_rules_is_left_alone() {
    // 根拠のない依存を書かない（docs/18 §5.2）。台帳の判断で出たものだけ
    let props = queue(&[("BucketName", CfnValue::Str("x".to_string()))]);
    assert!(deps::check("AWS::S3::Bucket", &props).is_clean());
    assert!(deps::check("AWS::EC2::Instance", &props).is_clean());
    // 空の袋も通る
    assert!(deps::check("AWS::SQS::Queue", &PropertyBag::new()).is_clean());

    // SQS の規則が他の型へ漏れていない——同じ名前のプロパティを持つ型が出てきたときに、
    // 実物より厳しい検証をかけてしまう
    let looks_like_a_queue = queue(&[
        ("FifoQueue", CfnValue::Bool(true)),
        ("QueueName", CfnValue::Str("not-a-queue".to_string())),
        ("ContentBasedDeduplication", CfnValue::Bool(true)),
    ]);
    assert!(
        deps::check("AWS::S3::Bucket", &looks_like_a_queue).is_clean(),
        "SQSの規則が別の型に適用されている"
    );
    assert!(
        !deps::check("AWS::SQS::Queue", &looks_like_a_queue).is_clean(),
        "同じ内容をSQSに与えたら違反が出るはず（このテスト自体が無意味になっていないか）"
    );
}

// =============================================================================
// イベント辺（docs/18 §5.3）
// =============================================================================

#[test]
fn an_event_can_point_at_something_the_board_does_not_have() {
    // 宛先は盤面に無いもの（スタック外の ARN など）でもよい。`NodeId` を要求すると保持できずに落ちる
    let to_sns = EventBinding {
        from: id("Bucket1"),
        to: EventTarget::Unresolved(CfnValue::Str(
            "arn:aws:sns:us-east-1:123456789012:alerts".to_string(),
        )),
        event_types: vec!["s3:ObjectCreated:*".to_string()],
        filter: None,
    };
    let text = serde_json::to_string(&to_sns).unwrap();
    assert_eq!(
        serde_json::from_str::<EventBinding>(&text).unwrap(),
        to_sns,
        "スタック外への通知が往復で壊れた"
    );

    // 参照式のままでも持てる
    let by_ref = EventBinding {
        from: id("Bucket1"),
        to: EventTarget::Unresolved(CfnValue::reference("AlertTopic").unwrap()),
        event_types: vec!["s3:ObjectRemoved:*".to_string()],
        filter: None,
    };
    assert_eq!(by_ref.to.clone(), by_ref.to);
}

#[test]
fn an_event_to_a_resource_resolves_through_the_binding_table() {
    // 盤面ノードへの解決は `NodeBinding` を引いて行う（docs/18 §5.3）
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(7), vec![id("Function2")]).unwrap();

    let mut filter = BTreeMap::new();
    filter.insert("Prefix".to_string(), CfnValue::Str("uploads/".to_string()));
    let binding = EventBinding {
        from: id("Bucket1"),
        to: EventTarget::Resource(id("Function2")),
        event_types: vec!["s3:ObjectCreated:Put".to_string()],
        filter: Some(CfnValue::Map(filter)),
    };

    let EventTarget::Resource(target) = &binding.to else {
        panic!("宛先がリソースとして持てていない")
    };
    assert_eq!(bindings.owner_of(target), Some(NodeId(7)));

    // 対応が無ければ辺にしない（詳細に出すだけ）——落とすのとは違う
    let orphan = EventTarget::Resource(id("Topic9"));
    let EventTarget::Resource(t) = &orphan else {
        unreachable!()
    };
    assert_eq!(bindings.owner_of(t), None);

    // filter は保持される（畳むと絞り込みが消える）
    let text = serde_json::to_string(&binding).unwrap();
    assert_eq!(
        serde_json::from_str::<EventBinding>(&text).unwrap(),
        binding
    );
}
