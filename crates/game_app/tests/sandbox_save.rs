//! サンドボックスの作業状態の保存（docs/17 §9.6）。
//!
//! 本命は3つ:
//!
//! 1. 往復で盤面が戻る（ノード・辺・位置・リージョン・門・対応表）
//! 2. 秘密がセーブに出ていかない（`may-secret` は省き、省いたことを残す）
//! 3. 壊れたセーブから不正な状態を作らない（指し先の検査・版の検査）

use game_app::iac::import::{DroppedSecret, ImportReport};
use game_app::persistence::sandbox::{
    AppliedAs, BadEdge, CaptureError, ImportedFrom, RestoreError, SandboxSave, SavedBinding,
    SavedEdge, SavedNode, capture, restore,
};
use game_app::play::design::city::CityGraph;
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{IaCDocument, IaCResource, ImportSource, NodeBindings};
use sim_core::{NodeId, ServiceRef};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// 3ノード（うち1つは別リージョン・1つは門を閉じている）と辺2本の盤面。
fn a_board() -> CityGraph {
    let mut city = CityGraph::default();
    let alb = city.graph.add_node(ServiceRef::new("alb", "alb-small"));
    let ec2 = city.graph.add_node(ServiceRef::new("ec2", "t3.micro"));
    let s3 = city.graph.add_node_in(
        ServiceRef::new("s3", "standard"),
        Some("eu-central-1".into()),
    );
    city.graph.set_gate(ec2, false);
    city.graph.connect(alb, ec2);
    city.graph.connect(ec2, s3);
    city.pos.insert(alb, (1, 2));
    city.pos.insert(ec2, (3, 4));
    city.pos.insert(s3, (5, 6));
    city.change_count = 7;
    city.default_region = Some("ap-northeast-1".into());
    city
}

/// 指定した論理IDを持つ正本。対応表を作るなら正本も要る（整合検査を通すため）。
fn doc_with(ids: &[&str]) -> IaCDocument {
    let mut d = IaCDocument::new(ImportSource::CfnTemplate);
    for name in ids {
        d.resources
            .insert(id(name), IaCResource::new("AWS::S3::Bucket"))
            .unwrap();
    }
    d
}

fn empty_report() -> ImportReport {
    ImportReport::default()
}

// =============================================================================
// 本命1: 往復で盤面が戻る
// =============================================================================

#[test]
fn the_board_survives_a_round_trip() {
    let city = a_board();
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap().city;

    assert_eq!(back.graph.nodes().len(), 3);
    let names: Vec<String> = back
        .graph
        .nodes()
        .iter()
        .map(|n| format!("{} {}", n.service.service, n.service.variant))
        .collect();
    assert_eq!(names, ["alb alb-small", "ec2 t3.micro", "s3 standard"]);

    // 門とリージョン——落とすと、閉じた門が開いて挙動が変わる
    assert!(!back.graph.nodes()[1].gate_open, "門が開いた");
    assert_eq!(
        back.graph.nodes()[2].region.as_deref(),
        Some("eu-central-1")
    );
    assert_eq!(back.default_region.as_deref(), Some("ap-northeast-1"));
    assert_eq!(back.change_count, 7);

    // 辺は並びの添字で戻る
    let ids: Vec<NodeId> = back.graph.nodes().iter().map(|n| n.id).collect();
    assert_eq!(back.graph.edges(), &[(ids[0], ids[1]), (ids[1], ids[2])]);

    // 位置——落とすと建物が全部原点に重なる
    assert_eq!(back.pos.get(&ids[0]), Some(&(1, 2)));
    assert_eq!(back.pos.get(&ids[1]), Some(&(3, 4)));
    assert_eq!(back.pos.get(&ids[2]), Some(&(5, 6)));
}

#[test]
fn a_board_with_a_removed_node_still_round_trips() {
    // `NodeId` は撤去で歯抜けになる。`NodeId` を保存する形だと
    // 組み直しで採番がずれて対応表が別の建物を指す
    let mut city = a_board();
    let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
    city.graph.remove_node(ids[0]);
    city.pos.remove(&ids[0]);

    let mut bindings = NodeBindings::new();
    bindings.bind(ids[2], vec![id("Bucket1")]).unwrap();
    let doc = doc_with(&["Bucket1"]);

    let saved = capture(
        &city,
        Some(&doc),
        &bindings,
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap();

    assert_eq!(back.city.graph.nodes().len(), 2);
    let new_ids: Vec<NodeId> = back.city.graph.nodes().iter().map(|n| n.id).collect();
    // S3（元の3つ目）に紐づいたままであること
    assert_eq!(back.bindings.owner_of(&id("Bucket1")), Some(new_ids[1]));
    assert_eq!(back.city.pos.get(&new_ids[1]), Some(&(5, 6)));
}

#[test]
fn the_bindings_survive_a_round_trip() {
    let city = a_board();
    let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
    let mut bindings = NodeBindings::new();
    bindings.bind(ids[0], vec![id("LoadBalancer1")]).unwrap();
    bindings.bind(ids[2], vec![id("Bucket3")]).unwrap();
    let doc = doc_with(&["LoadBalancer1", "Bucket3"]);

    let saved = capture(
        &city,
        Some(&doc),
        &bindings,
        &empty_report(),
        &[],
        &[],
        9,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap();

    let new_ids: Vec<NodeId> = back.city.graph.nodes().iter().map(|n| n.id).collect();
    assert_eq!(
        back.bindings.resources_of(new_ids[0]),
        [id("LoadBalancer1")]
    );
    assert_eq!(back.bindings.resources_of(new_ids[2]), [id("Bucket3")]);
    assert!(back.bindings.resources_of(new_ids[1]).is_empty());
    assert_eq!(
        back.allocator.next_serial(),
        9,
        "採番が戻っていない（IDを再利用する）"
    );
    assert!(
        !back.allocator_migrated,
        "新しいセーブなのに移行扱いになっている"
    );
}

#[test]
fn the_file_format_round_trips_through_ron() {
    // 形式ごと往復すること——構造体の往復だけだと、RON で書けない型や
    // `#[serde(default)]` の付け忘れに気付けない
    let city = a_board();
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();

    let text = ron::ser::to_string_pretty(&saved, ron::ser::PrettyConfig::default()).unwrap();
    let parsed: SandboxSave = ron::from_str(&text).unwrap();
    assert_eq!(parsed, saved);
}

// =============================================================================
// 本命2: 秘密がセーブに出ていかない
// =============================================================================

#[test]
fn a_may_secret_value_never_reaches_the_save() {
    // 本命: `capture` を通れば必ず省かれる——省くのを呼び側の記憶に任せない
    let mut props = PropertyBag::new();
    props.insert("InstanceType".into(), CfnValue::Str("t3.micro".into()));
    props.insert("UserData".into(), CfnValue::Str("TOKEN=ひみつ".into()));
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    doc.resources
        .insert(
            id("Instance1"),
            IaCResource::with_properties("AWS::EC2::Instance", props),
        )
        .unwrap();

    let saved = capture(
        &CityGraph::default(),
        Some(&doc),
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();

    let bag = saved
        .document
        .as_ref()
        .unwrap()
        .resources
        .get(&id("Instance1"))
        .unwrap()
        .props()
        .unwrap();
    assert!(
        !bag.contains_key("UserData"),
        "秘密が混ざりうる値が保存された"
    );
    assert!(bag.contains_key("InstanceType"), "無害な値まで消えた");

    // 省いたことが残る——残らないと、ロード後に欠けたテンプレートを書き出す
    assert_eq!(saved.omitted.len(), 1);
    assert_eq!(saved.omitted[0].property, "UserData");

    // 書いた字面にも出ていない（構造体だけでは、別の欄への紛れ込みに気付けない）
    let text = ron::ser::to_string(&saved).unwrap();
    assert!(!text.contains("ひみつ"), "セーブの字面に秘密が出ている");
}

#[test]
fn the_earlier_losses_are_carried_into_the_save() {
    // ロード後も export が止まったままでなければならない
    let losses = ImportReport {
        secrets_dropped: vec![DroppedSecret {
            logical_id: id("Db1"),
            property: "MasterUserPassword".into(),
            path: None,
        }],
    };
    let saved = capture(
        &CityGraph::default(),
        None,
        &NodeBindings::new(),
        &losses,
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert!(saved.losses.blocks_export());
    assert!(restore(&saved).unwrap().losses.blocks_export());
}

#[test]
fn the_import_history_survives_in_order() {
    // A→B→C と足した正本は、Aだけ読み直しても戻らない
    let history = vec![
        ImportedFrom {
            path: "/a.json".into(),
            sha256: "aaa".into(),
            applied_as: AppliedAs::Replace,
        },
        ImportedFrom {
            path: "/b.json".into(),
            sha256: "bbb".into(),
            applied_as: AppliedAs::Merge,
        },
    ];
    let saved = capture(
        &CityGraph::default(),
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &history,
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert_eq!(restore(&saved).unwrap().imported_from, history);
}

// =============================================================================
// 本命3: 壊れたセーブから不正な状態を作らない
// =============================================================================

fn minimal_save() -> SandboxSave {
    capture(
        &CityGraph::default(),
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap()
}

#[test]
fn an_edge_to_a_missing_node_is_refused() {
    let mut save = minimal_save();
    save.nodes.push(SavedNode {
        service: "s3".into(),
        variant: "standard".into(),
        cell: (0, 0),
        gate_open: true,
        region: None,
        workload: None,
        traffic: None,
        tokens: None,
    });
    save.edges.push(SavedEdge {
        from: 0,
        to: 9,
        spec: None,
        derived: false,
    });
    assert_eq!(
        restore(&save).unwrap_err(),
        RestoreError::NodeIndexOutOfRange {
            at: "辺", index: 9
        }
    );
}

#[test]
fn a_binding_to_a_missing_node_is_refused() {
    let mut save = minimal_save();
    save.bindings.push(SavedBinding {
        node: 3,
        resources: vec![id("Bucket1")],
    });
    assert_eq!(
        restore(&save).unwrap_err(),
        RestoreError::NodeIndexOutOfRange {
            at: "対応表",
            index: 3
        }
    );
}

#[test]
fn one_resource_bound_to_two_nodes_is_refused() {
    // `NodeBindings` の検査を読み込みでも通す
    let mut save = minimal_save();
    for _ in 0..2 {
        save.nodes.push(SavedNode {
            service: "s3".into(),
            variant: "standard".into(),
            cell: (0, 0),
            gate_open: true,
            region: None,
            workload: None,
            traffic: None,
            tokens: None,
        });
    }
    for node in 0..2 {
        save.bindings.push(SavedBinding {
            node,
            resources: vec![id("Bucket1")],
        });
    }
    assert!(matches!(
        restore(&save).unwrap_err(),
        RestoreError::BindingRejected { .. }
    ));
}

#[test]
fn a_save_from_another_version_is_refused_rather_than_half_read() {
    // どちらの向きでも読まない（2026-08-06 決定・docs/25 §3）——新しい版は知らない
    // フィールドを黙って捨て、古い版はその版に無かった入力を欠く。判定は等号1つ
    for (delta, direction) in [(1, "新しい版"), (-1, "古い版")] {
        let mut save = minimal_save();
        save.version = save.version.wrapping_add_signed(delta);
        let err = restore(&save).unwrap_err();
        assert!(
            matches!(err, RestoreError::VersionMismatch { .. }),
            "{err:?}"
        );
        // どちらの向きに違うかが読めること（人がすべきことが違う）
        assert!(err.to_string().contains(direction), "{err}");
    }
}

#[test]
fn nothing_is_built_when_the_restore_stops() {
    // 半分だけ組んだ盤面を返さない。指し先の検査を全部通してから触る
    let mut save = minimal_save();
    save.nodes.push(SavedNode {
        service: "s3".into(),
        variant: "standard".into(),
        cell: (0, 0),
        gate_open: true,
        region: None,
        workload: None,
        traffic: None,
        tokens: None,
    });
    save.edges.push(SavedEdge {
        from: 0,
        to: 5,
        spec: None,
        derived: false,
    });
    assert!(restore(&save).is_err());
}

#[test]
fn an_empty_sandbox_round_trips() {
    // まだ何も置いていない状態でも壊れない
    let back = restore(&minimal_save()).unwrap();
    assert!(back.city.graph.nodes().is_empty());
    assert!(back.document.is_none());
    assert!(back.omitted.is_empty());
}

// =============================================================================
// 対応表と正本の整合
// =============================================================================

fn a_node() -> SavedNode {
    SavedNode {
        service: "s3".into(),
        variant: "standard".into(),
        cell: (0, 0),
        gate_open: true,
        region: None,
        workload: None,
        traffic: None,
        tokens: None,
    }
}

#[test]
fn a_binding_without_a_document_is_refused_on_load() {
    // 本命: 正本が無いのに対応表が在るセーブは、復元に成功してはいけない
    // （後で export が止まるとしても、本命3の契約に反する）
    let mut save = minimal_save();
    save.nodes.push(a_node());
    save.bindings.push(SavedBinding {
        node: 0,
        resources: vec![id("Bucket1")],
    });

    let err = restore(&save).unwrap_err();
    assert!(matches!(err, RestoreError::NotIntegral { .. }), "{err:?}");
}

#[test]
fn a_binding_to_a_resource_not_in_the_document_is_refused_on_load() {
    let mut save = minimal_save();
    save.nodes.push(a_node());
    save.document = Some(doc_with(&["Bucket1"]));
    save.bindings.push(SavedBinding {
        node: 0,
        resources: vec![id("Ghost")],
    });
    assert!(matches!(
        restore(&save).unwrap_err(),
        RestoreError::NotIntegral { .. }
    ));
}

#[test]
fn a_binding_to_a_node_not_on_the_board_is_refused_on_save() {
    // 保存する前にも検査する——黙って落とすと「保存した」と言いながら結び付きが消える
    let city = a_board();
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(99), vec![id("Bucket1")]).unwrap();

    let err = capture(
        &city,
        Some(&doc_with(&["Bucket1"])),
        &bindings,
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap_err();
    assert_eq!(err, CaptureError::BindingToMissingNode { node: NodeId(99) });
}

#[test]
fn a_binding_to_a_resource_not_in_the_document_is_refused_on_save() {
    let city = a_board();
    let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
    let mut bindings = NodeBindings::new();
    bindings.bind(ids[0], vec![id("Ghost")]).unwrap();

    let err = capture(
        &city,
        None,
        &bindings,
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap_err();
    assert!(matches!(err, CaptureError::NotIntegral { .. }), "{err:?}");
}

#[test]
fn an_unbound_resource_is_not_a_problem() {
    // 未配置は正常（docs/17 §9-1）——Listener も TargetGroup も盤面に置かない
    let city = a_board();
    let doc = doc_with(&["Bucket1", "Listener2"]);
    let ids: Vec<NodeId> = city.graph.nodes().iter().map(|n| n.id).collect();
    let mut bindings = NodeBindings::new();
    bindings.bind(ids[0], vec![id("Bucket1")]).unwrap();

    let saved = capture(
        &city,
        Some(&doc),
        &bindings,
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert!(restore(&saved).is_ok());
}

// =============================================================================
// 壊れた辺
// =============================================================================

#[test]
fn a_self_loop_is_refused_rather_than_dropped() {
    // 黙って落とすと、壊れたセーブを「成功」として読んで元と違う盤面になる
    let mut save = minimal_save();
    save.nodes.push(a_node());
    save.edges.push(SavedEdge {
        from: 0,
        to: 0,
        spec: None,
        derived: false,
    });
    assert_eq!(
        restore(&save).unwrap_err(),
        RestoreError::BadEdge {
            from: 0,
            to: 0,
            why: BadEdge::SelfLoop
        }
    );
}

#[test]
fn a_duplicate_edge_is_refused_rather_than_dropped() {
    let mut save = minimal_save();
    save.nodes.push(a_node());
    save.nodes.push(a_node());
    for _ in 0..2 {
        save.edges.push(SavedEdge {
            from: 0,
            to: 1,
            spec: None,
            derived: false,
        });
    }
    assert_eq!(
        restore(&save).unwrap_err(),
        RestoreError::BadEdge {
            from: 0,
            to: 1,
            why: BadEdge::Duplicate
        }
    );
}

#[test]
fn the_reverse_edge_is_not_a_duplicate() {
    // `A→B` と `B→A` は別物。向きを無視して弾かない
    let mut save = minimal_save();
    save.nodes.push(a_node());
    save.nodes.push(a_node());
    save.edges.push(SavedEdge {
        from: 0,
        to: 1,
        spec: None,
        derived: false,
    });
    save.edges.push(SavedEdge {
        from: 1,
        to: 0,
        spec: None,
        derived: false,
    });
    assert_eq!(restore(&save).unwrap().city.graph.edges().len(), 2);
}

// =============================================================================
// 指紋（取り込み元が変わったか）
// =============================================================================

#[test]
fn the_digest_changes_with_the_content() {
    use game_app::persistence::sandbox::digest_of;
    // 元ファイルが変わったら黙って復元しないための材料
    assert_ne!(digest_of(b"a"), digest_of(b"b"));
    assert_eq!(digest_of(b"a"), digest_of(b"a"));
    // 16進64桁（SHA-256）
    assert_eq!(digest_of(b"").len(), 64);
    assert!(digest_of(b"").chars().all(|c| c.is_ascii_hexdigit()));
}

#[test]
fn the_digest_is_the_real_sha256() {
    use game_app::persistence::sandbox::digest_of;
    // 空文字のSHA-256（既知の値）。自前の別物を作っていないことを見る
    assert_eq!(
        digest_of(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

// =============================================================================
// 省いた記録は保存のたびに消えない
// =============================================================================

/// `UserData`（`may-secret`）を持つ正本。
fn doc_with_user_data() -> IaCDocument {
    let mut props = PropertyBag::new();
    props.insert("InstanceType".into(), CfnValue::Str("t3.micro".into()));
    props.insert("UserData".into(), CfnValue::Str("TOKEN=ひみつ".into()));
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    doc.resources
        .insert(
            id("Instance1"),
            IaCResource::with_properties("AWS::EC2::Instance", props),
        )
        .unwrap();
    doc
}

/// 保存→復元を1回。本番と同じ引数の渡し方（前回の省略ぶんを渡す）。
fn save_and_restore(
    document: Option<&IaCDocument>,
    omitted_before: &[iac_core::OmittedForSave],
) -> game_app::persistence::sandbox::Restored {
    let saved = capture(
        &CityGraph::default(),
        document,
        &NodeBindings::new(),
        &empty_report(),
        omitted_before,
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert!(!saved.omitted.is_empty(), "省いた記録が消えた: {saved:?}");
    restore(&saved).unwrap()
}

#[test]
fn the_omissions_survive_repeated_save_and_restore() {
    // 本命: 復元した正本は値が抜けているので、走査しても何も見つからない——前回のぶんを
    // 足さないと、2回目の保存で記録が消え、欠けたテンプレートを書き出せるようになる
    let first = save_and_restore(Some(&doc_with_user_data()), &[]);
    assert_eq!(first.omitted.len(), 1, "1回目: {:?}", first.omitted);

    // 2周目——復元した（値の抜けた）正本で保存し直す
    let second = save_and_restore(first.document.as_ref(), &first.omitted);
    assert_eq!(
        second.omitted.len(),
        1,
        "2回目で消えた: {:?}",
        second.omitted
    );
    assert_eq!(second.omitted[0].property, "UserData");

    // 3周目——同じ記録が増えないこと（重複排除）
    let third = save_and_restore(second.document.as_ref(), &second.omitted);
    assert_eq!(third.omitted.len(), 1, "3回目で増えた: {:?}", third.omitted);
}

#[test]
fn the_export_stays_blocked_after_repeated_round_trips() {
    // 画面まで通す。記録が残っても書き出しが止まらなければ意味が無い
    use game_app::play::design::document::IaCState;
    use game_app::play::ui::windows::export::{Readiness, readiness};

    let mut omitted = Vec::new();
    let mut document = Some(doc_with_user_data());
    for round in 1..=3 {
        let back = save_and_restore(document.as_ref(), &omitted);
        omitted = back.omitted;
        document = back.document;

        let state = IaCState {
            document: document.clone(),
            omitted: omitted.clone(),
            reservations: Default::default(),
            allocator: Default::default(),
            ..IaCState::default()
        };
        let r = readiness(&state);
        assert!(
            matches!(r, Readiness::BlockedByOmittedFromSave { .. }),
            "{round}周目で書き出しが通った: {r:?}"
        );
    }
}

#[test]
fn the_same_place_is_not_recorded_twice() {
    // 前回のぶんと今回のぶんが同じ場所を指したら1件にする。値が手元に在るまま前回の記録を
    // 渡す経路（保存を2度する等）で起きうる。増えると「2件失った」と読める
    let doc = doc_with_user_data();
    let before = vec![iac_core::OmittedForSave {
        logical_id: id("Instance1"),
        property: "UserData".into(),
        path: None,
        why: iac_core::ledger::Sensitivity::MaySecret,
    }];
    let saved = capture(
        &CityGraph::default(),
        Some(&doc),
        &NodeBindings::new(),
        &empty_report(),
        &before,
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert_eq!(
        saved.omitted.len(),
        1,
        "同じ場所が2件になった: {:?}",
        saved.omitted
    );
}

#[test]
fn a_duplicate_is_found_even_when_it_is_not_adjacent() {
    // 並べてから重複を落とすこと。隣同士しか見ないと、今回のぶんの間に挟まれた前回のぶんが残る
    let mut props = PropertyBag::new();
    props.insert("UserData".into(), CfnValue::Str("y".into()));
    let mut doc = doc_with_user_data();
    doc.resources
        .insert(
            id("Zebra1"),
            IaCResource::with_properties("AWS::EC2::Instance", props),
        )
        .unwrap();

    // 今回のぶんは Instance1 → Zebra1 の順。前回のぶん（Instance1）は
    // 後ろに足されるので、並べないと Instance1 が2件残る
    let before = vec![iac_core::OmittedForSave {
        logical_id: id("Instance1"),
        property: "UserData".into(),
        path: None,
        why: iac_core::ledger::Sensitivity::MaySecret,
    }];
    let saved = capture(
        &CityGraph::default(),
        Some(&doc),
        &NodeBindings::new(),
        &empty_report(),
        &before,
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert_eq!(saved.omitted.len(), 2, "{:?}", saved.omitted);
}

#[test]
fn a_new_omission_is_added_to_the_earlier_ones() {
    // 別の場所を省いたら足される（重複排除で消えない）
    let mut props = PropertyBag::new();
    props.insert("UserData".into(), CfnValue::Str("x".into()));
    let mut doc = doc_with_user_data();
    doc.resources
        .insert(
            id("Instance2"),
            IaCResource::with_properties("AWS::EC2::Instance", props),
        )
        .unwrap();

    let before = vec![iac_core::OmittedForSave {
        logical_id: id("Instance9"),
        property: "UserData".into(),
        path: None,
        why: iac_core::ledger::Sensitivity::MaySecret,
    }];
    let saved = capture(
        &CityGraph::default(),
        Some(&doc),
        &NodeBindings::new(),
        &empty_report(),
        &before,
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert_eq!(saved.omitted.len(), 3, "{:?}", saved.omitted);
}

#[test]
fn importing_again_clears_the_omissions() {
    // 取り込み直すと穴が埋まる（v1の復帰の道）。
    // 新しい値が手元に来たので、セーブから戻したときの欠落はもう無い
    use game_app::play::design::document::IaCState;
    let mut state = IaCState {
        omitted: vec![iac_core::OmittedForSave {
            logical_id: id("Instance1"),
            property: "UserData".into(),
            path: None,
            why: iac_core::ledger::Sensitivity::MaySecret,
        }],
        ..IaCState::default()
    };
    // `apply` の成功経路が消すことは `architecture/project.rs` の
    // `the_omissions_are_cleared_only_when_replacing` が見る。ここは消えたら書き出せる関係だけ
    state.omitted.clear();
    assert!(
        game_app::play::ui::windows::export::readiness(&state)
            == game_app::play::ui::windows::export::Readiness::Nothing
    );
}

// =============================================================================
// 押した保存（2026-08-06 決定）——失敗を黙らない・未保存が分かる
// =============================================================================

// =============================================================================
// 読めない作業状態の退避（docs/71 R1-3）
// =============================================================================

/// 試験ごとの空のディレクトリ。本物のセーブ場所には触らない
fn sandbox_scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ctw-sandbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 元の場所以外に在るファイル（＝退避したもの）
fn set_aside_in(dir: &std::path::Path, original: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p != original)
        .collect();
    found.sort();
    found
}

#[test]
fn a_broken_sandbox_save_is_set_aside_and_the_message_says_where() {
    let dir = sandbox_scratch("set-aside");
    let path = dir.join("sandbox.ron");
    std::fs::write(&path, b"not ron at all").unwrap();

    let msg = game_app::persistence::sandbox::load_from_path(&path)
        .map(|_| ())
        .expect_err("壊れた保存を読めたことになった")
        .to_string();

    let aside = set_aside_in(&dir, &path);
    assert_eq!(aside.len(), 1, "退避したファイルが1つでない: {aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), b"not ron at all");
    assert!(!path.exists(), "原本が元の場所に残っている");
    assert!(
        msg.contains(&aside[0].display().to_string()),
        "退避した先が文に無い——人が原本を探せない: {msg}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn setting_aside_twice_keeps_both_sandbox_saves() {
    let dir = sandbox_scratch("set-aside-twice");
    let path = dir.join("sandbox.ron");
    let broken: [&[u8]; 2] = [b"broken one", b"broken two"];
    for bytes in broken {
        std::fs::write(&path, bytes).unwrap();
        let _ = game_app::persistence::sandbox::load_from_path(&path);
    }
    let kept: Vec<Vec<u8>> = set_aside_in(&dir, &path)
        .iter()
        .map(|p| std::fs::read(p).unwrap())
        .collect();
    for bytes in broken {
        assert!(
            kept.iter().any(|k| k == bytes),
            "前の退避が上書きされて消えた: {:?}",
            String::from_utf8_lossy(bytes)
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_set_aside_that_fails_says_so_and_keeps_the_original() {
    use std::os::unix::fs::PermissionsExt;
    let dir = sandbox_scratch("set-aside-fails");
    let path = dir.join("sandbox.ron");
    std::fs::write(&path, b"broken").unwrap();
    // 読めるが、同じディレクトリで名前を付け替えられない
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let precondition = std::fs::write(dir.join("probe"), b"x");

    let result = game_app::persistence::sandbox::load_from_path(&path).map(|_| ());

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        precondition.is_err(),
        "前提を作れない（読み取り専用のディレクトリへ書けた——root で走らせている？）"
    );
    let msg = result
        .expect_err("壊れた保存を読めたことになった")
        .to_string();
    assert!(
        !msg.contains("退避しました"),
        "退避できていないのに「退避しました」と言った: {msg}"
    );
    assert!(msg.contains("退避できませんでした"), "{msg}");
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"broken",
        "原本が残っていない"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 作業状態をその場で書き換えない（docs/71 R1-2）。
///
/// 原本へのハードリンクで見分ける——その場で書き換えるとリンク側も新しい中身になる。
#[test]
fn the_sandbox_save_replaces_the_file_instead_of_rewriting_it() {
    let dir = std::env::temp_dir().join(format!("ctw-sandbox-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sandbox.ron");
    std::fs::write(&path, b"OLD").unwrap();
    let link = dir.join("sandbox.link");
    std::fs::hard_link(&path, &link).unwrap();

    game_app::persistence::sandbox::write_to_path(&minimal_save(), path.clone()).expect("書けない");

    assert_ne!(
        std::fs::read(&path).unwrap(),
        b"OLD",
        "新しい中身が書かれていない"
    );
    assert_eq!(
        std::fs::read(&link).unwrap(),
        b"OLD",
        "作業状態をその場で書き換えた——途中で止まると原本ごと壊れる"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// 試験ごとの置き場（本物のセーブ場所には触らない）。毎回空にする
fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ctw-sandbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 保存の要求を1回押した世界を作って走らせる。
///
/// 置き場は試験用の場所へ差し替える（`SandboxSaveFile`）——本物のセーブ場所
/// （`directories` のデータディレクトリ）へ書くと、遊んでいる人の作業状態を壊す。
fn press_save(
    source: game_app::content::PlaySource,
    iac: game_app::play::design::document::IaCState,
) -> bevy::prelude::World {
    use bevy::prelude::*;
    use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};

    let mut world = World::new();
    world.insert_resource(source);
    world.insert_resource(CityGraph::default());
    world.insert_resource(iac);
    // 上書きも保存の材料（docs/25 §3）。無いと保存そのものが走らない
    world.insert_resource(game_app::sim_overrides::SimOverrides::default());
    // 倍率も同じ（docs/66 の決めること9）——無いと `run_save` が走らない
    world.insert_resource(game_app::play::design::load::LoadCurve::default());
    world.insert_resource(SandboxSaveState::default());
    world.insert_resource(SandboxSaveUi {
        save_requested: true,
        load_requested: false,
    });
    world.insert_resource(game_app::persistence::sandbox::SandboxSaveFile(Some(
        scratch_dir("press-save").join("sandbox.ron"),
    )));

    let mut schedule = Schedule::default();
    schedule.add_systems(game_app::play::ui::windows::save::run_save);
    schedule.run(&mut world);
    world
}

/// 対応表が盤面に居ないノードを指している状態（撤去が盤面だけを消した後の形）。
fn a_dangling_binding() -> game_app::play::design::document::IaCState {
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(0), vec![id("Bucket1")]).unwrap();
    game_app::play::design::document::IaCState {
        document: Some(doc_with(&["Bucket1"])),
        bindings,
        ..Default::default()
    }
}

/// 拒まれたら、押したその場に理由が出ること。
///
/// 壊れたまま書くと次に読めなくなるので保存しない。ただし黙らない——
/// 「押しても何も起きない」に見えると、直さないまま離れて失う。
#[test]
fn a_refused_save_says_why_where_you_pressed_it() {
    use game_app::content::PlaySource;
    use game_app::play::ui::windows::save::{Failure, SandboxSaveState};

    let world = press_save(PlaySource::Sandbox, a_dangling_binding());
    let state = world.resource::<SandboxSaveState>();

    let failure = match state.last.as_ref() {
        Some(Err(f)) => f,
        other => panic!("保存が拒まれたのに理由が残っていない（黙って失う）: {other:?}"),
    };
    assert!(
        matches!(failure, Failure::CannotCapture(_)),
        "拒んだ理由が別のものになっている: {failure}"
    );
    let why = failure.to_string();
    // 理由そのものを含む——文言を写さず、`CaptureError` の言い分から作る
    assert!(
        why.contains(&CaptureError::BindingToMissingNode { node: NodeId(0) }.to_string()),
        "何が起きたのか読めない: {why}"
    );
    // 書いていないと言い切る——「保存できません」だけだと、途中まで書かれたとも読める
    assert!(
        why.contains("保存しませんでした"),
        "書いていないことが読めない: {why}"
    );
    // 保存地点は動かさない。動かすと「変更なし」に見えて、直さないまま離れる
    assert!(
        state.saved.is_none(),
        "書けていないのに保存地点が進んでいる（未保存の印が消える）"
    );
}

/// ミッションでは保存が走らないこと。
///
/// ミッションの盤面を書くとサンドボックスのセーブが上書きされる——押した本人は気付けない。
#[test]
fn a_mission_never_writes_the_sandbox_save() {
    use game_app::content::PlaySource;
    use game_app::play::ui::windows::save::{SandboxSaveState, SandboxSaveUi};

    // 拒まれる状態を渡す——抜けていなければ `CannotCapture` が残るので、素通りが分かる
    let world = press_save(PlaySource::Mission, a_dangling_binding());

    assert!(
        world.resource::<SandboxSaveState>().last.is_none(),
        "ミッションで保存が走っている（サンドボックスのセーブを上書きする）"
    );
    assert!(
        !world.resource::<SandboxSaveUi>().save_requested,
        "要求が残っている（サンドボックスへ入った直後に勝手に保存が走る）"
    );
}

// =============================================================================
// 未保存の印
// =============================================================================

/// 入場直後の姿（空の盤面・正本なし）。
fn an_entry_state() -> SandboxSave {
    capture(
        &CityGraph::default(),
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        0,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("空の盤面は保存できる")
}

/// 入ったばかりの空の盤面は「未保存」にしない。
///
/// 何もしていないのに印が出ると、印そのものが読まれなくなる。
#[test]
fn an_untouched_sandbox_is_not_unsaved() {
    use game_app::play::ui::windows::save::is_unsaved;
    // 起点は入場直後の姿そのもの（docs/71 R1-5）
    assert!(!is_unsaved(&an_entry_state(), &Ok(an_entry_state())));
}

/// 一度も保存していないまま何か建てたら「未保存」。
#[test]
fn building_something_without_saving_is_unsaved() {
    use game_app::play::ui::windows::save::is_unsaved;
    let now = capture(
        &a_board(),
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("盤面は保存できる");
    assert!(is_unsaved(&an_entry_state(), &Ok(now)));
}

/// 保存した直後は「変更なし」、そこから変えたら「未保存」。
///
/// 判定は「いま SAVE を押したら書かれるもの」と「最後に書いた／読んだもの」の比較なので、
/// 保存する項目が増えても追随する（変更の操作ごとに印を付ける形は、付け忘れが取りこぼしになる）。
#[test]
fn the_mark_follows_what_would_be_written() {
    use game_app::play::ui::windows::save::is_unsaved;

    let saved = capture(
        &a_board(),
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("盤面は保存できる");
    // 触っていない
    assert!(
        !is_unsaved(&saved, &Ok(saved.clone())),
        "保存した直後に「未保存」が出ている"
    );

    // 移動だけ（`change_count` は数えない）でも印は出る——位置はセーブに入る
    let mut moved = a_board();
    let first = moved.graph.nodes()[0].id;
    moved.pos.insert(first, (9, 9));
    let now = capture(
        &moved,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("盤面は保存できる");
    assert!(
        is_unsaved(&saved, &Ok(now)),
        "移動が未保存として出ていない（`change_count` は移動を数えない）"
    );
}

/// 保存できない状態は「未保存」（「保存済み」に見せない）。
///
/// 押せば理由が出るが、印が消えていると押す気にならない。
#[test]
fn a_state_that_cannot_be_captured_is_unsaved() {
    use game_app::play::ui::windows::save::is_unsaved;
    let saved = an_entry_state();
    let broken = Err(CaptureError::BindingToMissingNode { node: NodeId(0) });
    assert!(is_unsaved(&saved, &broken));
    assert!(is_unsaved(&an_entry_state(), &broken));
}

/// 位置を持たないノードを原点で埋めて保存しない（docs/14 §2.4a 契約4）。
///
/// 原点へ寄せると、読み直したときに全部が同じマスに重なる。位置は置いた時点で必ず入るので、
/// 無いこと自体が内部の食い違い——止めて報せる。
#[test]
fn a_node_without_a_position_stops_the_save() {
    let mut city = a_board();
    // 位置だけを落とす（盤面には居るが `pos` に無い、という食い違い）
    let orphan = city.graph.nodes()[1].id;
    city.pos.remove(&orphan);

    let err = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect_err("位置が無いのに保存できてしまった（読み直すと重なる）");
    assert_eq!(err, CaptureError::NodeWithoutPosition { node: orphan });
    // 理由が字になっている——番号だけでは何をすればよいか分からない
    assert!(err.to_string().contains("位置"), "理由が読めない: {err}");
}

// =============================================================================
// サンドボックスの初期ネットワーク（docs/33 段2・受入5と6）
// =============================================================================

/// 種まきした構成が SAVE→LOAD で戻る（docs/33 受入6）。
///
/// 戻らないと、読み込んだ瞬間に囲いが消えて中の建物が `Loose` になる
/// （`SubnetId` は書いてあるのに指す先が無い）。
#[test]
fn the_seeded_network_survives_a_round_trip() {
    use game_app::iac::author::{SANDBOX_PRIVATE_SUBNET, SANDBOX_PUBLIC_SUBNET, SANDBOX_VPC};

    let doc = game_app::iac::author::sandbox_network();
    let saved = capture(
        &CityGraph::default(),
        Some(&doc),
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        0,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("種まきしただけの状態が保存できない");
    let back = restore(&saved).expect("読み直せない");

    let doc_back = back.document.expect("正本が戻らない");
    assert_eq!(doc_back, doc, "初期ネットワークが往復で変わる");
    // 囲いの親子まで戻る——`VpcId` の `Ref` が壊れると Subnet が VPC の外に描かれる（docs/28 §2.1）
    let all = iac_core::enclosure::enclosures_of(&doc_back.resources);
    for name in [SANDBOX_PUBLIC_SUBNET, SANDBOX_PRIVATE_SUBNET] {
        let e = all
            .iter()
            .find(|e| e.id == id(name))
            .unwrap_or_else(|| panic!("{name} が囲いに戻っていない"));
        assert_eq!(
            e.parent,
            Some(id(SANDBOX_VPC)),
            "{name} の親 VPC が往復で失われた"
        );
    }
    // 秘密として省かれない——省かれると、読み直した構成が欠ける
    assert!(
        back.omitted.is_empty(),
        "初期ネットワークが秘密として省かれた: {:?}",
        back.omitted
    );
}

/// 取り込んだら種まきした構成は消える（docs/33 受入5）。
///
/// 取り込んだ構成が正本である（`iac::import_pipeline` の既定は置き換え）——種まきを残すと、
/// 取り込んだテンプレートに勝手な VPC が混ざる。
#[test]
fn importing_replaces_the_seeded_network() {
    use game_app::iac::import_pipeline::{Existing, import_template};

    let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json").unwrap();
    // 既定は置き換え——種まきした正本を渡さずに取り込む経路そのもの
    let out = import_template(
        &json,
        &sim_core::catalog::Catalog::slice_default(),
        game_app::iac::build::Layout {
            width: 16,
            height: 9,
        },
        None,
        Existing::Replace,
        &Default::default(),
    )
    .expect("取り込めない");

    for name in ["SandboxVpc", "SandboxPublicSubnet", "SandboxPrivateSubnet"] {
        assert!(
            out.document.resources.get(&id(name)).is_none(),
            "{name} が取り込んだ正本に残っている（取り込んだ構成が正本のはず）"
        );
    }
}

/// 辺の由来が往復で残る（docs/56 §4.3）。
///
/// 落とすと、セーブを挟んだときだけ「正本から消したのに線が残る」が再発する。
/// 古いセーブは全部「手で引いた」扱い（`#[serde(default)]`）——消し過ぎるより残し過ぎるほうが安全。
#[test]
fn where_an_edge_came_from_survives_a_round_trip() {
    let mut city = a_board();
    let (alb, ec2, s3) = (NodeId(0), NodeId(1), NodeId(2));
    // 片方だけ印を付ける——両方付けると「全部 true」でも通る
    assert!(city.graph.mark_derived(alb, ec2), "前提: 辺が在る");
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap().city;
    assert!(
        back.graph.is_derived(alb, ec2),
        "⚠️ **導出の印が往復で消えている**"
    );
    assert!(
        !back.graph.is_derived(ec2, s3),
        "⚠️ **手で引いた辺に印が付いた**"
    );
}

/// トークン量が往復で残る（docs/60 §4.3・段3）。
///
/// `TrafficSource` と同じ棚——保存されるが CFn には書かれない純シム入力。
/// 崩れる変異: `capture` が `tokens` を写さない／`restore` が `set_tokens` を呼ばない。
#[test]
fn the_token_amount_survives_a_round_trip() {
    use sim_core::TokenUsage;
    let mut city = a_board();
    let (alb, ec2) = (NodeId(0), NodeId(1));
    // 片方だけ・既定と違う値にする——「全部同じ値」「既定へ倒す」実装でも通る、を避ける
    let mine = TokenUsage {
        input_per_request: 4321.0,
        output_per_request: 8765.0,
    };
    assert!(city.graph.set_tokens(ec2, Some(mine)), "前提: ノードが在る");
    assert_ne!(
        mine,
        TokenUsage::GAME_DEFAULT,
        "前提: 既定と違う値でないと、既定へ倒す実装でも通る"
    );

    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap().city;
    let node = |g: &sim_core::Graph, id| g.node(id).expect("ノードが在る").tokens;
    assert_eq!(
        node(&back.graph, ec2),
        Some(mine),
        "⚠️ **打ったトークン量が往復で消えている**"
    );
    assert_eq!(
        node(&back.graph, alb),
        None,
        "⚠️ **打っていないノードに値が付いた**（未設定と既定を混ぜている）"
    );
}

/// 壊れたトークン量の保存は読まない。
///
/// 負・NaN は「未設定」とは意味が違う（`TokenUsage::is_valid` の契約）——既定へ倒すと
/// 打った覚えのない値で動き、0 へ倒すと無料のサービスになる。`BadEdge` と同じく、
/// 壊れたものを黙って読み替えない。崩れる変異: `restore` の検査を消す。
#[test]
fn a_save_with_a_broken_token_amount_is_refused() {
    use game_app::persistence::sandbox::RestoreError;
    use sim_core::TokenUsage;
    let mut city = a_board();
    let ec2 = NodeId(1);
    assert!(city.graph.set_tokens(ec2, Some(TokenUsage::GAME_DEFAULT)));
    let mut saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    // 前提——まともな値なら読める（「何を書いても拒む」でも通る、を避ける）
    assert!(restore(&saved).is_ok(), "前提: 正しい値なら読める");

    for (input, output) in [
        (-1.0, 500.0),
        (1000.0, -0.5),
        (f64::NAN, 500.0),
        (1000.0, f64::INFINITY),
    ] {
        let broken = &mut saved.nodes[1];
        broken.tokens = Some(TokenUsage {
            input_per_request: input,
            output_per_request: output,
        });
        match restore(&saved) {
            Err(RestoreError::BadTokenUsage { node, .. }) => assert_eq!(node, 1),
            other => {
                panic!("⚠️ **壊れたトークン量（{input} / {output}）が読めてしまった**: {other:?}")
            }
        }
    }
}

// =============================================================================
// 倍率カーブ（docs/66 の決めること9・14c 段1-B）
// =============================================================================

/// SAVE すると倍率が消える、を塞ぐ（段1-B）。
///
/// 倍率は `SimOverrides` と同じ棚——この層自身が正本なので、盤面や正本から作り直せない。
#[test]
fn the_load_curve_survives_a_round_trip() {
    let city = a_board();
    let curve = sim_core::LoadScale::spike(40, 80, 5.0).unwrap();
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &curve,
        None,
    )
    .unwrap();
    let back = restore(&saved).unwrap();
    assert_eq!(back.scale, curve, "⚠️ **倍率が往復で消えている**");
    // 半開区間のまま戻ること（`at` の意味ごと戻っているか）
    assert_eq!(back.scale.at(39), 1.0);
    assert_eq!(back.scale.at(40), 5.0);
    assert_eq!(back.scale.at(80), 1.0);
}

/// 倍率を持たない保存も読める（14c 段1-B より前のセーブ）。
///
/// 無い＝ずっと ×1.0 がその頃の意味と一致するので、`#[serde(default)]` で読み、版は上げない
/// （[`SavedNode::tokens`] と同じ）。崩れる変異: `scale` の `#[serde(default)]` を外す。
#[test]
fn a_save_written_before_the_curve_existed_still_reads() {
    let city = a_board();
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    let text = ron::ser::to_string(&saved).expect("RONにできる");
    // 欄ごと消す（古いセーブには `scale:` の字が無い）。空白の入り方は ron の都合なので、
    // 書式を決め打ちせず括弧を数えて切る
    let old = {
        let at = text.find("scale:").expect("前提: 倍率の欄が書かれている");
        let mut depth = 0usize;
        let mut end = at;
        for (i, c) in text[at..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        // 直前の区切りごと落とす（`,scale:(...)` → 空）
        let head = text[..at].trim_end_matches(',');
        format!("{head}{}", &text[end..])
    };
    assert!(!old.contains("scale:"), "前提: 欄を落とせている（{old}）");
    let parsed: SandboxSave = ron::from_str(&old).expect("⚠️ **倍率の欄が無い保存が読めない**");
    assert_eq!(parsed.scale, sim_core::LoadScale::none());
    assert!(restore(&parsed).is_ok(), "⚠️ **組み直しでも落ちる**");
}

/// 壊れた倍率の保存は読まない（`BadTokenUsage` と同じ姿勢）。
///
/// serde は [`sim_core::LoadScale::new`] を通らないので、手で書き換えた負の倍率が入りうる。
/// `×1.0` や `0` へ倒すと、壊れたセーブを成功にする。崩れる変異: `restore` の `bad_point` 検査を消す。
#[test]
fn a_save_with_a_broken_load_curve_is_refused() {
    use game_app::persistence::sandbox::RestoreError;
    let city = a_board();
    let mut saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    // 前提——まともな値なら読める（「何を書いても拒む」でも通る、を避ける）
    assert!(restore(&saved).is_ok(), "前提: 正しい値なら読める");

    for bad in [-3.0, f64::NAN, f64::INFINITY] {
        // 公開APIでは作れない値なので、RON を経由して差し込む
        saved.scale = ron::from_str(&format!("(points:[(10,{bad})])")).expect("形としては読める");
        match restore(&saved) {
            Err(RestoreError::BadLoadScale { at_min, .. }) => assert_eq!(at_min, 10),
            other => panic!("⚠️ **壊れた倍率（×{bad}）が読めてしまった**: {other:?}"),
        }
    }
}

/// 順序の狂った保存は、読むときに直す。
///
/// [`sim_core::LoadScale::at`] は昇順を前提に打ち切るので、並びが狂ったまま入ると
/// 打った覚えのない倍率で走る。`new` へ通し直すので、検査と並べ替えが1本で済む。
#[test]
fn a_save_with_points_out_of_order_is_sorted_when_read() {
    let city = a_board();
    let mut saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    saved.scale = ron::from_str("(points:[(80,1.0),(40,5.0)])").expect("形としては読める");
    let back = restore(&saved).unwrap();
    assert_eq!(back.scale.points(), &[(40, 5.0), (80, 1.0)]);
    assert_eq!(
        back.scale.at(50),
        5.0,
        "⚠️ **並べ替えずに読むと ×1.0 になる**"
    );
}

/// シナリオの需要も往復する（docs/61 §5.2a）——入れないと「SAVE したのに需要だけ
/// `sandbox.ron` のまま」になる。
#[test]
fn the_scenario_demand_survives_a_round_trip() {
    use sim_core::mission::DemandPoint;
    let city = a_board();
    let curve = vec![
        DemandPoint {
            t_min: 0,
            rps: 20.0,
        },
        DemandPoint {
            t_min: 600,
            rps: 250.0,
        },
    ];
    let saved = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        Some(&curve),
    )
    .unwrap();
    assert_eq!(restore(&saved).unwrap().demand, Some(curve));
}

/// 触っていないことと、需要ゼロは別（docs/61 §5.2a）。
///
/// `None` を空の `Vec` へ丸めると、「点を全部消した」が
/// 「`sandbox.ron` のまま」に化ける——逆も同じ。
#[test]
fn an_untouched_demand_is_not_the_same_as_no_demand() {
    let city = a_board();
    let untouched = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .unwrap();
    assert_eq!(restore(&untouched).unwrap().demand, None);

    let zeroed = capture(
        &city,
        None,
        &NodeBindings::new(),
        &empty_report(),
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        Some(&[]),
    )
    .unwrap();
    assert_eq!(restore(&zeroed).unwrap().demand, Some(Vec::new()));
}

// =============================================================================
// 押してから書く・読むまで（docs/71 R3-2・まとまり A）
// =============================================================================
//
// 本物のシステム（`run_save`・`track_unsaved`・`run_load`）を `World` で回す。
// 置き場は `SandboxSaveFile` で試験用の場所へ差し替える（本物のセーブ場所には触らない）。

mod pressed {
    use super::*;
    use bevy::prelude::*;
    use game_app::content::{CatalogRes, PlaySource};
    use game_app::iac::build::Layout;
    use game_app::iac::import_pipeline::{Existing, import_template};
    use game_app::persistence::sandbox::{SandboxSaveFile, WriteError, read_save, write_to_path};
    use game_app::play::Phase;
    use game_app::play::design::document::IaCState;
    use game_app::play::design::load::LoadCurve;
    use game_app::play::ui::windows::save::{Failure, Outcome, SandboxSaveState, SandboxSaveUi};
    use game_app::sim_overrides::SimOverrides;
    use iac_core::{OmittedForSave, Sensitivity};

    /// 保存と未保存の判定に要るもの（サンドボックス・設計中）
    fn world_with(iac: IaCState, city: CityGraph, file: SandboxSaveFile) -> World {
        let mut world = World::new();
        // system の失敗を黙らせない
        world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
            bevy::ecs::error::panic,
        ));
        world.insert_resource(PlaySource::Sandbox);
        world.insert_resource(State::new(Phase::Design));
        world.insert_resource(city);
        world.insert_resource(iac);
        world.insert_resource(SimOverrides::default());
        world.insert_resource(LoadCurve::default());
        world.insert_resource(CatalogRes(sim_core::Catalog::slice_default()));
        world.insert_resource(SandboxSaveState::default());
        world.insert_resource(SandboxSaveUi::default());
        world.insert_resource(file);
        world.init_resource::<game_app::play::placement::SelectedNode>();
        world.init_resource::<game_app::play::placement::DragState>();
        world.init_resource::<game_app::play::rendering::board_view::BoardProjection>();
        world.init_resource::<game_app::play::ui::sim_section::SimOverrideTarget>();
        world.init_resource::<game_app::play::ui::sim_section::TrafficInput>();
        world.init_resource::<game_app::play::ui::sim_section::TokenInput>();
        world.init_resource::<game_app::play::placement::SelectedService>();
        world.init_resource::<game_app::play::input::wiring::LinkDrag>();
        world.init_resource::<game_app::play::input::wiring::SelectedEdge>();
        world.init_resource::<game_app::play::input::wiring::LinkHint>();
        world.init_resource::<game_app::play::project::edit::EditTarget>();
        world.init_resource::<game_app::play::ui::windows::confirm::PendingReplace>();
        world.init_resource::<game_app::dialogs::FrontDialog>();
        world
    }

    fn run<M>(
        world: &mut World,
        system: impl IntoScheduleConfigs<bevy::ecs::system::ScheduleSystem, M>,
    ) {
        let mut schedule = Schedule::default();
        schedule.add_systems(system);
        schedule.run(world);
    }

    fn earlier_omission() -> OmittedForSave {
        OmittedForSave {
            logical_id: id("Instance1"),
            property: "KeyName".into(),
            path: None,
            why: Sensitivity::MaySecret,
        }
    }

    /// 押した保存は秘匿を通して書き、前回省いた記録を引き継ぎ、保存地点を進める。
    /// その直後の未保存の判定は「変更なし」——比べる中身と書く中身が同じ組み立てを通る
    #[test]
    fn a_pressed_save_is_filtered_carries_the_omissions_and_becomes_the_saved_point() {
        let dir = scratch_dir("pressed-save");
        let path = dir.join("sandbox.ron");
        let iac = IaCState {
            document: Some(doc_with_user_data()),
            omitted: vec![earlier_omission()],
            ..IaCState::default()
        };
        let mut world = world_with(
            iac,
            CityGraph::default(),
            SandboxSaveFile(Some(path.clone())),
        );
        world.resource_mut::<SandboxSaveUi>().save_requested = true;

        run(&mut world, game_app::play::ui::windows::save::run_save);

        let text = std::fs::read_to_string(&path).expect("書いていない");
        assert!(
            !text.contains("ひみつ"),
            "may-secret の値が平文でセーブに出た"
        );
        let (saved, _) = read_save(&text).expect("読み戻せる");
        let omitted: Vec<_> = saved.omitted.iter().map(|o| o.property.as_str()).collect();
        assert!(
            omitted.contains(&"UserData") && omitted.contains(&"KeyName"),
            "省いた記録が欠けた（今回のぶんと前回のぶんの両方が要る）: {omitted:?}"
        );

        let state = world.resource::<SandboxSaveState>();
        assert_eq!(
            state.saved.as_ref(),
            Some(&saved),
            "書いた中身を保存地点にしていない"
        );
        assert_eq!(
            state.last,
            Some(Ok(Outcome::Saved {
                path: path.display().to_string()
            })),
            "書いた先を伝えていない"
        );

        run(&mut world, game_app::play::ui::windows::save::track_unsaved);
        assert!(
            !world.resource::<SandboxSaveState>().unsaved,
            "保存した直後なのに「未保存」——比べる中身と書いた中身が食い違う"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 書けなかったら、押したその場に理由を残し、保存地点は動かさない
    #[test]
    fn a_save_that_cannot_be_written_keeps_the_saved_point() {
        let mut world = world_with(
            IaCState {
                document: Some(doc_with(&["Bucket1"])),
                ..IaCState::default()
            },
            CityGraph::default(),
            SandboxSaveFile(None),
        );
        world.resource_mut::<SandboxSaveUi>().save_requested = true;

        run(&mut world, game_app::play::ui::windows::save::run_save);

        let state = world.resource::<SandboxSaveState>();
        assert!(
            matches!(
                state.last,
                Some(Err(Failure::CannotWrite(WriteError::NoPlace)))
            ),
            "書けなかった理由が残っていない: {:?}",
            state.last
        );
        assert!(state.saved.is_none(), "書けていないのに保存地点が進んだ");
    }

    /// EC2 と、並行実行を 0 に予約した Lambda を取り込んだ盤面
    fn imported_board() -> (IaCDocument, CityGraph, NodeBindings) {
        let json = r#"{"Resources":{
            "Instance1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.medium"}},
            "Fn1":{"Type":"AWS::Lambda::Function","Properties":{
                "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
                "Runtime":"python3.12","ReservedConcurrentExecutions":0}}}}"#;
        let out = import_template(
            json,
            &sim_core::Catalog::slice_default(),
            Layout {
                width: 16,
                height: 9,
            },
            None,
            Existing::Replace,
            &Default::default(),
        )
        .expect("取り込める");
        let city = CityGraph {
            graph: out.board.graph.clone(),
            pos: out.board.positions.iter().map(|(k, v)| (*k, *v)).collect(),
            change_count: 0,
            default_region: None,
        };
        (out.document, city, out.board.bindings)
    }

    /// LOAD は取り込み・編集と同じ射影を通り、採番と倍率も戻す
    #[test]
    fn loading_projects_the_document_and_restores_the_serial_and_the_curve() {
        let (document, mut city, bindings) = imported_board();
        let ec2 = bindings
            .owner_of(&id("Instance1"))
            .expect("EC2 が盤面に在る");
        let lambda = bindings.owner_of(&id("Fn1")).expect("Lambda が盤面に在る");
        // セーブの写しを正本と食い違わせる——射影し直さなければ古いまま戻る
        assert!(
            city.graph.set_variant(ec2, "t3.micro"),
            "前提: 型を変えられる"
        );
        let curve = sim_core::LoadScale::new(vec![(0, 1.0), (60, 5.0)]).unwrap();
        let save = capture(
            &city,
            Some(&document),
            &bindings,
            &empty_report(),
            &[],
            &[],
            7,
            &Default::default(),
            &curve,
            None,
        )
        .expect("保存できる");
        let dir = scratch_dir("pressed-load");
        let path = dir.join("sandbox.ron");
        write_to_path(&save, path.clone()).expect("書ける");

        // いまの盤面は空（読み込みで置き換わる）
        let mut world = world_with(
            IaCState::default(),
            CityGraph::default(),
            SandboxSaveFile(Some(path)),
        );
        world.resource_mut::<SandboxSaveUi>().load_requested = true;
        run(&mut world, game_app::play::ui::windows::save::run_load);

        let state = world.resource::<SandboxSaveState>();
        assert!(
            matches!(state.last, Some(Ok(Outcome::Loaded { .. }))),
            "{:?}",
            state.last
        );
        assert_eq!(
            state.saved.as_ref(),
            Some(&save),
            "読んだ地点が起点になっていない"
        );

        let city = world.resource::<CityGraph>();
        assert_eq!(
            city.graph.node(ec2).expect("EC2").service.variant.as_str(),
            "t3.medium",
            "読み込みが正本から型を射影し直していない（セーブの古い型のまま）"
        );
        assert_eq!(
            city.graph
                .node(lambda)
                .expect("Lambda")
                .reserved_concurrency,
            Some(0),
            "読み込みが並行実行の予約を射影していない（出入りで未予約へ戻る）"
        );
        assert_eq!(
            world.resource::<IaCState>().allocator.next_serial(),
            7,
            "採番を戻していない（出入りで ID が再利用される）"
        );
        assert_eq!(
            world.resource::<LoadCurve>().0,
            curve,
            "倍率を戻していない（LOAD するたびに倍率だけ消える）"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
