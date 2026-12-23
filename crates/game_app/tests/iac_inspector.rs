//! 取り込んだ値がインスペクタまで届くこと（正本に値が在るのに画面に出ない、を防ぐ）。
//! egui は通さず、画面が受け取るデータ（`inspector::iac_details` の戻り）で固定する。

use game_app::iac::build::Layout;
use game_app::iac::import_pipeline::import_template;
use game_app::play::design::document::IaCState;
use game_app::play::ui::inspector::{self, Badge, PublicAccess};
use iac_core::cfn::LogicalId;
use sim_core::catalog::Catalog;

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

/// テンプレートを取り込んで、画面が持つのと同じ状態を作る。
fn state_from(json: &str) -> (IaCState, sim_core::Graph) {
    let out = import_template(
        json,
        &catalog(),
        BOARD,
        None,
        game_app::iac::import_pipeline::Existing::Replace,
        &Default::default(),
    )
    .expect("取り込める");
    let state = IaCState {
        document: Some(out.document),
        bindings: out.board.bindings,
        losses: out.import,
        last: None,
        imported_from: Vec::new(),
        omitted: Vec::new(),
        reservations: Default::default(),
        allocator: Default::default(),
        last_merge: None,
    };
    (state, out.board.graph)
}

const EC2: &str = r#"{"Resources":{
    "Instance1":{"Type":"AWS::EC2::Instance","Properties":{
        "InstanceType":"t3.micro","Monitoring":true,"KeyName":"my-key"}}
}}"#;

/// 本番と同じ組み立てを通す（`IaCState::view_for`）。`resources()` / `resources_of()` を
/// 直に呼ぶと、本番が空の正本を渡すように戻っても落ちない。
fn rows_of(state: &IaCState, service: &str, node: sim_core::NodeId) -> Vec<inspector::PropertyRow> {
    let view = state.view_for(node);
    inspector::iac_details(service, view.props, view.bound)
        .into_iter()
        .flat_map(|g| g.instances)
        .flat_map(|i| i.rows)
        .collect()
}

#[test]
fn the_imported_values_reach_the_inspector() {
    // 本命: 落ちると「取り込めたのに見えない」に戻る
    let (state, _) = state_from(EC2);
    let node = state
        .bindings
        .owner_of(&id("Instance1"))
        .expect("置かれている");
    let rows = rows_of(&state, "ec2", node);

    let value_of = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name} の行が無い"))
            .value
            .clone()
    };
    assert_eq!(value_of("InstanceType").as_deref(), Some("t3.micro"));
    assert_eq!(value_of("Monitoring").as_deref(), Some("true"));
    assert_eq!(value_of("KeyName").as_deref(), Some("my-key"));
}

#[test]
fn a_property_that_was_not_written_shows_as_unset() {
    // 「未設定」と「マスク」を混ぜない（docs/18 §5.5）——書かれていないのは隠しているのではない
    let (state, _) = state_from(EC2);
    let node = state.bindings.owner_of(&id("Instance1")).unwrap();
    let rows = rows_of(&state, "ec2", node);

    let unwritten: Vec<&inspector::PropertyRow> = rows
        .iter()
        .filter(|r| r.name != "InstanceType" && r.name != "Monitoring" && r.name != "KeyName")
        .collect();
    assert!(!unwritten.is_empty(), "EC2の台帳は48行あるので他も出る");
    assert!(
        unwritten.iter().all(|r| r.value.is_none()),
        "書いていない値が出ている"
    );
}

#[test]
fn a_may_secret_value_is_masked_not_shown() {
    // `UserData` は秘密が混ざりうる（docs/17 §6.1）——実値が画面に届くので、効いていないと漏れる
    let (state, _) = state_from(
        r##"{"Resources":{"Instance1":{"Type":"AWS::EC2::Instance","Properties":{
            "InstanceType":"t3.micro","UserData":"#!/bin/bash export TOKEN=abcdef"}}}}"##,
    );
    let node = state.bindings.owner_of(&id("Instance1")).unwrap();
    let rows = rows_of(&state, "ec2", node);
    let user_data = rows
        .iter()
        .find(|r| r.name == "UserData")
        .expect("行が在る");

    assert!(
        user_data.badges.contains(&Badge::MayContainSecret),
        "印が無い"
    );
    let shown = user_data.value.clone().expect("値は在る（未設定ではない）");
    assert!(!shown.contains("abcdef"), "本文が出ている: {shown}");
    // 未設定と見分けが付くこと——値は在るがマスクした、と分かる形
    assert_ne!(shown, "");
}

#[test]
fn the_public_access_of_a_bucket_comes_from_the_real_values() {
    // S3 の SECURITY は門のトグルではなく4値からの導出（docs/18 §5.6）
    let (state, _) = state_from(
        r#"{"Resources":{"Bucket1":{"Type":"AWS::S3::Bucket","Properties":{
            "PublicAccessBlockConfiguration":{
                "BlockPublicAcls":true,"BlockPublicPolicy":true,
                "IgnorePublicAcls":true,"RestrictPublicBuckets":true}}}}}"#,
    );
    // 本番と同じ経路——`view_for` がバケットを見つける
    let node = state
        .bindings
        .owner_of(&id("Bucket1"))
        .expect("置かれている");
    let view = state.view_for(node);
    assert!(view.bucket.is_some(), "バケットの実値を見つけていない");
    assert_eq!(
        inspector::public_access(view.bucket),
        PublicAccess::FullyBlocked
    );

    // 値が無ければ「分からない」——開いているとは言わない
    assert_eq!(inspector::public_access(None), PublicAccess::Unknown);
}

#[test]
fn a_related_resource_shows_up_under_the_node_that_owns_the_primary() {
    // Listener / TargetGroup はノードに結ばれない（docs/17 §9-1）が、参照から辿って詳細に出る
    let (state, _) = state_from(
        r#"{"Resources":{
            "LoadBalancer1":{"Type":"AWS::ElasticLoadBalancingV2::LoadBalancer"},
            "Listener1":{"Type":"AWS::ElasticLoadBalancingV2::Listener","Properties":{
                "LoadBalancerArn":{"Ref":"LoadBalancer1"},"Port":443}}
        }}"#,
    );
    let node = state.bindings.owner_of(&id("LoadBalancer1")).unwrap();
    let view = state.view_for(node);
    let groups = inspector::iac_details("alb", view.props, view.bound);

    let listener = groups
        .iter()
        .find(|g| g.cfn_type.ends_with("::Listener"))
        .expect("Listener の節が無い");
    let with_body = listener
        .instances
        .iter()
        .find(|i| i.logical_id.is_some())
        .expect("実体のある Listener が無い（定義だけになっている）");
    assert_eq!(
        with_body
            .rows
            .iter()
            .find(|r| r.name == "Port")
            .and_then(|r| r.value.clone())
            .as_deref(),
        Some("443")
    );
}

#[test]
fn nothing_imported_still_lists_the_definitions() {
    // 取り込んでいなくても定義は並べる（`Option` を呼び側へ配らないのはこのため）
    let empty = IaCState::default();
    let rows = rows_of(&empty, "ec2", sim_core::NodeId(0));
    assert!(!rows.is_empty(), "定義まで消えた");
    assert!(rows.iter().all(|r| r.value.is_none()));
}

// =============================================================================
// ドロップを受ける条件
// =============================================================================

#[test]
fn a_drop_needs_the_section_to_be_open() {
    use game_app::play::ui::windows::import::drop_is_accepted;

    // 節を畳んでいる間は受けない——取り込みは盤面を置き換えるので、黙って盤面が消える
    assert!(!drop_is_accepted(false, true), "畳んでいるのに受けた");
    assert!(drop_is_accepted(true, true), "開いているのに受けない");
}

#[test]
fn a_drop_outside_the_sandbox_is_not_accepted() {
    use game_app::play::ui::windows::import::drop_is_accepted;

    // ミッション中は受けない（節が開いていても）——作者が組んだ初期構成が消える
    assert!(!drop_is_accepted(true, false));
    assert!(!drop_is_accepted(false, false));
}

/// 座標は見ない。macOS の winit はファイルのドラッグ中にカーソル位置を更新せず、
/// `FileDragAndDrop` 自体も座標を持たない——古い位置で判定すると全部のドロップが黙って拒否される。
/// bevy/winit が座標を配るようになったら、位置での判定へ戻せる。
#[test]
fn the_drop_event_carries_no_position() {
    let event = bevy::prelude::FileDragAndDrop::DroppedFile {
        window: bevy::prelude::Entity::PLACEHOLDER,
        path_buf: "/x.json".into(),
    };
    // 落とした位置を持つ枝が増えていないこと。増えたらここが落ちる
    match event {
        bevy::prelude::FileDragAndDrop::DroppedFile { window, path_buf } => {
            let _ = (window, path_buf);
        }
        bevy::prelude::FileDragAndDrop::HoveredFile { .. }
        | bevy::prelude::FileDragAndDrop::HoveredFileCanceled { .. } => {}
    }
}

#[test]
fn the_drop_zone_lights_up_only_while_a_file_is_held() {
    use game_app::play::ui::windows::import::{ZoneLook, zone_look};

    // 掴んでいる間だけ強調する——常に光らせると、受けないときとの区別が付かない
    assert_eq!(zone_look(true), ZoneLook::Inviting);
    assert_eq!(zone_look(false), ZoneLook::Idle);
}

// =============================================================================
// 関連は「所属」で止める（docs/34 段1）
// =============================================================================

/// 囲いを素通りすると、同じ VPC の全資源（`Rt`・関係ない Subnet・別の建物）が出て、
/// どの建物を選んでもほぼ同じ顔ぶれになる（`enclosure-demo.json` の `AppA` で確かめる）。
/// 関連欄は「辿れるもの一覧」ではなく、選択対象の直接の構成・所属を読む場所。
mod relations_stop_at_the_enclosure {
    use game_app::play::ui::inspector::related_of;
    use iac_core::cfn::LogicalId;
    use iac_core::{IaCDocument, IaCProperties};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn demo() -> IaCProperties {
        let json = std::fs::read_to_string("../../assets/fixtures/enclosure-demo.json").unwrap();
        let doc: IaCDocument = game_app::iac::import::import_cfn_template(&json)
            .expect("取り込めない")
            .document;
        doc.resources
    }

    fn names(props: &IaCProperties, bound: &[&str]) -> Vec<String> {
        let bound: Vec<LogicalId> = bound.iter().map(|s| id(s)).collect();
        let mut v: Vec<String> = related_of(props, &bound)
            .iter()
            .map(|i| i.as_str().to_string())
            .collect();
        v.sort();
        v
    }

    /// 建物の関連は「所属」だけ——自分・その Subnet・その VPC。
    #[test]
    fn a_building_shows_only_what_it_belongs_to() {
        let props = demo();
        assert_eq!(
            names(&props, &["AppA"]),
            vec!["AppA", "SubnetPrivate", "Vpc"],
            "建物の関連に、所属以外が混ざっている"
        );
    }

    /// 別の建物も、関係ない Subnet も、`Rt` も出ない（`Rt` は VPC のもの）。
    #[test]
    fn it_does_not_leak_the_rest_of_the_vpc() {
        let props = demo();
        let got = names(&props, &["WebA"]);
        for leaked in ["Rt", "SubnetEmpty", "SubnetPrivate", "AppA", "WebB"] {
            assert!(
                !got.contains(&leaked.to_string()),
                "VPC を経由して {leaked} が漏れている: {got:?}"
            );
        }
    }

    /// どの建物を選んでも同じ顔ぶれ、にならない。
    #[test]
    fn different_buildings_show_different_things() {
        let props = demo();
        assert_ne!(
            names(&props, &["AppA"]),
            names(&props, &["WebA"]),
            "別の建物を選んでも同じものが出る"
        );
    }

    /// 囲いを経由しない関連（ALB → Listener → TargetGroup）は今までどおり出る（docs/17 §9-1）。
    #[test]
    fn relations_that_do_not_pass_through_an_enclosure_still_work() {
        let json = std::fs::read_to_string("../../assets/fixtures/roundtrip/nested-secret.json")
            .expect("同梱fixtureが読めない");
        let props = game_app::iac::import::import_cfn_template(&json)
            .expect("取り込めない")
            .document
            .resources;
        let bound = vec![id("LoadBalancer2")];
        let got: Vec<String> = related_of(&props, &bound)
            .iter()
            .map(|i| i.as_str().to_string())
            .collect();
        assert!(got.len() > 1, "ALB から部品を辿れなくなっている: {got:?}");
    }

    /// 起点が囲いなら展開する——VPC を選べば配下が出る（段3の土台）。
    #[test]
    fn an_enclosure_as_the_starting_point_still_expands() {
        let props = demo();
        let got = names(&props, &["Vpc"]);
        assert!(
            got.contains(&"Rt".to_string()),
            "VPC を選んでも RouteTable が出ない（段3が成り立たない）: {got:?}"
        );
    }
}

/// 台帳に在るものを「未対応」と呼ばない（docs/34 段1）。
///
/// 関連には別のサービス（`vpc`）の型も現れるので、選んだ建物のサービスだけで台帳を引くと、
/// 実在するプロパティが全部「未対応」（`Badge::Unknown`＝台帳に無い）になる。扱えるのに
/// 「扱えません」と読める、いちばん質の悪い嘘。
#[test]
fn a_related_resource_from_another_service_is_not_called_unsupported() {
    use iac_core::cfn::{CfnValue, PropertyBag};
    use iac_core::{IaCProperties, IaCResource};

    let res = |ty: &str, kv: &[(&str, &str)]| {
        let mut r = IaCResource::new(ty);
        let mut bag = PropertyBag::new();
        for (k, v) in kv {
            bag.insert((*k).to_string(), CfnValue::reference(v).unwrap());
        }
        r.properties = Some(bag);
        r
    };
    // EC2 が Subnet に属する最小の正本（Subnet は `vpc` サービスの型）
    let mut props = IaCProperties::new();
    props
        .insert(id("Vpc"), IaCResource::new("AWS::EC2::VPC"))
        .unwrap();
    props
        .insert(id("Sub"), res("AWS::EC2::Subnet", &[("VpcId", "Vpc")]))
        .unwrap();
    props
        .insert(id("Web"), res("AWS::EC2::Instance", &[("SubnetId", "Sub")]))
        .unwrap();

    let groups = inspector::visible(
        inspector::iac_details("ec2", &props, &[id("Web")]),
        inspector::DetailScope::All,
    );
    let subnet = groups
        .iter()
        .find(|g| g.cfn_type == "AWS::EC2::Subnet")
        .expect("関連の Subnet が DETAILS に出ていない（docs/34 段1）");
    for want in ["CidrBlock", "VpcId"] {
        let row = subnet
            .instances
            .iter()
            .flat_map(|i| &i.rows)
            .find(|r| r.name == want)
            .unwrap_or_else(|| panic!("{want} の行が無い"));
        assert!(
            !row.badges.contains(&Badge::Unknown),
            "⚠️ 台帳に在る {want} を「未対応」と出している"
        );
        assert!(
            row.def.is_some(),
            "{want} の定義を引けていない（別サービスの型だから落ちている）"
        );
    }
}
