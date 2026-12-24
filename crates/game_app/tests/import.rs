//! C1: CFnテンプレート → `IaCDocument`（docs/17 §9.1 段階1）。
//!
//! `assets/fixtures/roundtrip/` が入口（docs/17 §8）。固定するのは取り込みで何を落とさないか
//! ——docs/17 §4・§5.1・§6 の契約。

use std::collections::BTreeMap;

use game_app::iac::import::{ImportError, ImportReport, import_cfn_template, value_to_cfn};
use iac_core::cfn::{CfnExpr, CfnValue, LogicalId, PropertyBag};
use iac_core::{DependsOn, ImportSource, ReferenceTarget, derive_references};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../../assets/fixtures/roundtrip/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|e| panic!("{name}.json が読めない: {e}"))
}

fn import(name: &str) -> (iac_core::IaCDocument, ImportReport) {
    let r = import_cfn_template(&fixture(name))
        .unwrap_or_else(|e| panic!("{name}.json を取り込めない: {e}"));
    (r.document, r.report)
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

// =============================================================================
// 基本
// =============================================================================

#[test]
fn every_fixture_can_be_imported() {
    // すべて通る。1つでも落ちるなら契約の側かパーサの側が足りない
    for name in [
        "minimal",
        "refs",
        "unknown-props",
        "secret",
        "defaults-omitted",
        "nested",
        "template-envelope",
        "numbers",
        "nested-secret",
    ] {
        let (doc, _) = import(name);
        assert!(!doc.resources.is_empty(), "{name}: リソースが空");
        assert_eq!(doc.source, ImportSource::CfnTemplate);
    }
}

#[test]
fn the_smallest_template_round_trips_its_shape() {
    let (doc, report) = import("minimal");
    assert!(report.is_lossless());
    assert_eq!(doc.resources.len(), 1);
    let q = doc.resources.get(&id("Queue")).expect("Queue");
    assert_eq!(q.cfn_type, "AWS::SQS::Queue");
    assert!(q.props().is_some());
    assert_eq!(q.depends_on, DependsOn::Unset);
    assert!(q.other_attributes.is_empty());
    // `Resources` 以外は opaque で持つ
    assert!(doc.other_sections.contains_key("AWSTemplateFormatVersion"));
    assert!(doc.other_sections.contains_key("Description"));
    assert!(!doc.other_sections.contains_key("Resources"));
}

// =============================================================================
// 落とさない（docs/17 §4・§5.1）
// =============================================================================

#[test]
fn the_sections_outside_resources_are_all_kept() {
    // 列挙で数え上げると漏れる（Transform / Rules を漏らした）
    let (doc, _) = import("template-envelope");
    let kept: Vec<&str> = doc.other_sections.keys().map(|s| s.as_str()).collect();
    for key in [
        "AWSTemplateFormatVersion",
        "Description",
        "Metadata",
        "Parameters",
        "Mappings",
        "Conditions",
        "Transform",
        "Rules",
        "Outputs",
    ] {
        assert!(kept.contains(&key), "{key} が落ちている: {kept:?}");
    }
}

#[test]
fn the_resource_attributes_outside_type_and_properties_are_all_kept() {
    let (doc, _) = import("template-envelope");
    let queue = doc.resources.get(&id("Queue")).expect("Queue");
    let attrs: Vec<&str> = queue.other_attributes.keys().map(|s| s.as_str()).collect();
    assert!(attrs.contains(&"DeletionPolicy"));
    assert!(attrs.contains(&"UpdateReplacePolicy"));
    assert!(attrs.contains(&"Metadata"));

    let bucket = doc.resources.get(&id("ProdOnlyBucket")).expect("Bucket");
    assert!(bucket.other_attributes.contains_key("Condition"));

    let asg = doc.resources.get(&id("Workers")).expect("Workers");
    assert!(asg.other_attributes.contains_key("CreationPolicy"));
    assert!(asg.other_attributes.contains_key("UpdatePolicy"));
}

#[test]
fn an_unknown_property_and_an_unknown_resource_type_both_survive() {
    // docs/17 §4: 未対応は常態。落とすと取り込んだ構成が静かに劣化する
    let (doc, report) = import("unknown-props");
    assert!(report.is_lossless());

    let q = doc.resources.get(&id("Queue")).expect("Queue");
    assert!(
        q.props()
            .unwrap()
            .contains_key("SomePropertyWeDoNotKnowYet"),
        "台帳に無いプロパティが落ちている"
    );
    let unknown = doc
        .resources
        .get(&id("UnsupportedResource"))
        .expect("台帳に無いリソース型が落ちている");
    assert_eq!(unknown.cfn_type, "AWS::SomeFuture::Service");
    assert!(!unknown.props().unwrap().is_empty());
}

#[test]
fn the_references_keep_their_shape_at_any_depth() {
    // docs/17 §5: 参照は解決しない。ネストの内側でも式のまま
    let (doc, _) = import("refs");
    let f = doc.resources.get(&id("Fn")).expect("Fn");
    let props = f.props().unwrap();

    // `Code.S3Bucket` の `Ref`（ネストの内側）
    let CfnValue::Map(code) = &props["Code"] else {
        panic!("Code がマップでない")
    };
    assert!(
        matches!(&code["S3Bucket"], CfnValue::Expr(e) if matches!(e.as_ref(), CfnExpr::Ref(_))),
        "ネストの内側の Ref が値に潰れている"
    );

    let CfnValue::Expr(role) = &props["Role"] else {
        panic!("Role が式でない")
    };
    assert!(matches!(role.as_ref(), CfnExpr::GetAtt { .. }));

    // 経路つきで導出できる（§9-1）
    let refs = derive_references(&doc.resources);
    let paths: Vec<&str> = refs
        .iter()
        .filter(|r| r.from_logical_id == id("Fn"))
        .map(|r| r.property_path.as_str())
        .collect();
    assert!(
        paths.contains(&"Code.S3Bucket"),
        "経路が取れていない: {paths:?}"
    );
}

#[test]
fn a_parameter_reference_stays_unresolved() {
    // docs/17 §5.1: `Ref` の参照先が Parameter だと、持っていないと export で未解決になる
    let (doc, _) = import("template-envelope");
    let refs = derive_references(&doc.resources);
    let to_param = refs
        .iter()
        .find(|r| matches!(&r.to, ReferenceTarget::Unresolved(n) if n.as_str() == "QueueRetention"))
        .expect("Parameter 宛ての参照が見つからない");
    assert!(!to_param.property_path.is_empty());
    // Parameters 自体も持っているので、export で解決できる
    assert!(doc.other_sections.contains_key("Parameters"));
}

#[test]
fn an_unknown_intrinsic_is_kept_whole() {
    // docs/17 §4: 解釈できない組み込み関数もそのまま持つ
    let v: serde_json::Value = serde_json::from_str(
        r#"{"Fn::If": ["IsProd", {"Ref": "ProdBucket"}, {"Ref": "DevBucket"}]}"#,
    )
    .unwrap();
    let cfn = value_to_cfn(&v, "test").unwrap();
    let CfnValue::Expr(e) = &cfn else {
        panic!("式として持てていない: {cfn:?}")
    };
    let CfnExpr::Other(inner) = e.as_ref() else {
        panic!("Other になっていない")
    };
    let names: Vec<String> = inner
        .references()
        .iter()
        .filter_map(|r| match r {
            iac_core::Reference::Name(n) => Some(n.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(names, ["ProdBucket", "DevBucket"]);
}

#[test]
fn a_number_keeps_its_letter() {
    // docs/18 §3.5: `arbitrary_precision` が効いていないと `1.50` が `1.5` になる
    let (doc, _) = import("numbers");
    let q = doc.resources.get(&id("Queue")).expect("Queue");
    let props = q.props().unwrap();
    let CfnValue::Num(n) = &props["UnknownTrailingZero"] else {
        panic!("数値として持てていない")
    };
    assert_eq!(
        n.as_str(),
        "1.50",
        "f64 を経由して字面が書き換わっている（arbitrary_precision が効いていない）"
    );

    // 数値に見える文字列は文字列のまま
    assert!(matches!(
        &props["UnknownNumericLookingString"],
        CfnValue::Str(s) if s == "60"
    ));

    let CfnValue::Num(big) = &props["UnknownBigInteger"] else {
        panic!("巨大整数が数値でない")
    };
    assert!(big.as_str().len() > 19, "巨大整数が丸められている");
}

// =============================================================================
// 未指定と空を区別する
// =============================================================================

#[test]
fn no_properties_is_not_the_same_as_empty_properties() {
    // 同一視すると、元に無かった `Properties: {}` を書き足すことになる
    let absent = import_cfn_template(r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue"}}}"#)
        .unwrap()
        .document;
    let empty =
        import_cfn_template(r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue","Properties":{}}}}"#)
            .unwrap()
            .document;

    assert_eq!(absent.resources.get(&id("Q")).unwrap().properties, None);
    assert_eq!(
        empty.resources.get(&id("Q")).unwrap().properties,
        Some(PropertyBag::new())
    );
    assert_ne!(absent.resources, empty.resources, "2つが同じになっている");
}

#[test]
fn depends_on_keeps_which_way_it_was_written() {
    // `"A"` と `["A"]` は書き方が違う。片方に正規化すると往復で別物になる
    let one = import_cfn_template(
        r#"{"Resources":{"A":{"Type":"AWS::SQS::Queue"},"B":{"Type":"AWS::SQS::Queue","DependsOn":"A"}}}"#,
    )
    .unwrap()
    .document;
    assert_eq!(
        one.resources.get(&id("B")).unwrap().depends_on,
        DependsOn::One("A".to_string())
    );

    let many = import_cfn_template(
        r#"{"Resources":{"A":{"Type":"AWS::SQS::Queue"},"B":{"Type":"AWS::SQS::Queue","DependsOn":["A"]}}}"#,
    )
    .unwrap()
    .document;
    assert_eq!(
        many.resources.get(&id("B")).unwrap().depends_on,
        DependsOn::Many(vec!["A".to_string()])
    );
    assert_ne!(
        one.resources.get(&id("B")).unwrap().depends_on,
        many.resources.get(&id("B")).unwrap().depends_on
    );

    // 想定外の形も落とさない
    let odd = import_cfn_template(
        r#"{"Resources":{"B":{"Type":"AWS::SQS::Queue","DependsOn":{"Ref":"X"}}}}"#,
    )
    .unwrap()
    .document;
    assert!(matches!(
        odd.resources.get(&id("B")).unwrap().depends_on,
        DependsOn::Other(_)
    ));

    // fixture の実データでも読めている
    let (doc, _) = import("refs");
    assert!(!doc.resources.get(&id("Fn")).unwrap().depends_on.is_unset());
}

// =============================================================================
// 秘密（docs/17 §6）
// =============================================================================

#[test]
fn a_secret_body_is_dropped_reported_and_blocks_export() {
    let (doc, report) = import("secret");
    let db = doc.resources.get(&id("Db")).expect("Db");
    let props = db.props().unwrap();

    assert!(
        !props.contains_key("MasterUserPassword"),
        "秘密の本文を保持してしまった"
    );
    // 参照は持つ（docs/17 §6）
    assert!(props.contains_key("KmsKeyId"), "秘密への参照まで捨てている");
    assert!(props.contains_key("Engine"));

    // 黙って成功にしない
    assert!(!report.is_lossless());
    assert_eq!(report.secrets_dropped.len(), 1);
    assert_eq!(report.secrets_dropped[0].logical_id, id("Db"));
    assert_eq!(report.secrets_dropped[0].property, "MasterUserPassword");
    // export を止める（欠けたテンプレートを書き出さない）
    assert!(report.blocks_export());
}

#[test]
fn a_secret_nested_in_a_list_is_dropped_without_taking_its_siblings() {
    // 行を丸ごと落とすと転送先やリダイレクト設定まで消える（docs/17 §6.1a）。
    // `Listener.DefaultActions` は保持し、`ClientSecret` だけを落とす
    let (doc, report) = import("nested-secret");
    let listener = doc.resources.get(&id("Listener1")).expect("Listener1");
    let props = listener.props().unwrap();

    let CfnValue::List(actions) = &props["DefaultActions"] else {
        panic!("DefaultActions がリストでない")
    };
    assert_eq!(actions.len(), 2, "アクションが落ちている");

    let CfnValue::Map(first) = &actions[0] else {
        panic!("アクションがマップでない")
    };
    let CfnValue::Map(oidc) = &first["AuthenticateOidcConfig"] else {
        panic!("OIDC設定が無い")
    };
    assert!(
        !oidc.contains_key("ClientSecret"),
        "ネストした秘密の本文を保持してしまった"
    );
    for keep in [
        "Issuer",
        "ClientId",
        "AuthorizationEndpoint",
        "TokenEndpoint",
        "UserInfoEndpoint",
    ] {
        assert!(oidc.contains_key(keep), "{keep} まで落としている");
    }
    assert!(first.contains_key("Type"));
    assert!(first.contains_key("Order"));
    let CfnValue::Map(second) = &actions[1] else {
        panic!("2つ目のアクションが無い")
    };
    assert!(second.contains_key("TargetGroupArn"), "転送先が消えた");

    // どこを落としたかまで報告する
    assert_eq!(
        report.secrets_dropped.len(),
        1,
        "{:?}",
        report.secrets_dropped
    );
    let dropped = &report.secrets_dropped[0];
    assert_eq!(dropped.logical_id, id("Listener1"));
    assert_eq!(dropped.property, "DefaultActions");
    assert_eq!(
        dropped.path.as_deref(),
        Some("[0].AuthenticateOidcConfig.ClientSecret"),
        "どこを落としたか分からない"
    );
    assert!(report.blocks_export());
}

#[test]
fn a_may_secret_child_is_kept_at_import() {
    // docs/17 §6.1: `may-secret` は保持する（セーブに入れないのは別の規律）。
    // Lambdaの `Code.ZipFile` は「秘密が混ざりうる」であって「秘密そのもの」ではない
    let (doc, report) = import("nested-secret");
    let worker = doc.resources.get(&id("Worker4")).expect("Worker4");
    let CfnValue::Map(code) = &worker.props().unwrap()["Code"] else {
        panic!("Code がマップでない")
    };
    assert!(
        code.contains_key("ZipFile"),
        "may-secret を秘密として落としている"
    );
    // 報告されるのは秘密の本文だけ
    assert!(
        report
            .secrets_dropped
            .iter()
            .all(|d| d.logical_id != id("Worker4")),
        "may-secret を落としたと報告している"
    );
}

#[test]
fn a_template_without_resources_is_refused() {
    // `Resources` は CFn で唯一の必須セクション。無いまま通すと、元が壊れていたのか
    // こちらが読み落としたのかが区別できない
    let err = import_cfn_template(r#"{"AWSTemplateFormatVersion":"2010-09-09"}"#)
        .expect_err("Resources 無しを受け付けてしまった");
    assert!(
        matches!(err, ImportError::MissingResources),
        "理由が違う: {err}"
    );

    // 空の `Resources` は在るので通す（テンプレートとしては合法）
    let empty = import_cfn_template(r#"{"Resources":{}}"#).expect("空の Resources は合法");
    assert!(empty.document.resources.is_empty());
}

#[test]
fn a_template_without_secrets_does_not_block_export() {
    for name in ["minimal", "refs", "nested", "template-envelope"] {
        let (_, report) = import(name);
        assert!(
            !report.blocks_export(),
            "{name} が理由なく export を止めている"
        );
    }
}

// =============================================================================
// 壊れた入力は静かに通さない
// =============================================================================

#[test]
fn a_broken_template_is_refused_with_a_reason() {
    type Check = fn(&ImportError) -> bool;
    let cases: &[(&str, Check)] = &[
        ("not json at all", |e| {
            matches!(e, ImportError::NotJson { .. })
        }),
        ("[1,2,3]", |e| matches!(e, ImportError::NotATemplate)),
        (r#"{"Resources": 1}"#, |e| {
            matches!(e, ImportError::ResourcesNotAnObject)
        }),
        (r#"{"Resources":{"Q":1}}"#, |e| {
            matches!(e, ImportError::ResourceNotAnObject { .. })
        }),
        (r#"{"Resources":{"Q":{}}}"#, |e| {
            matches!(e, ImportError::ResourceTypeMissing { .. })
        }),
        (
            r#"{"Resources":{"My-Q":{"Type":"AWS::SQS::Queue"}}}"#,
            |e| matches!(e, ImportError::BadLogicalId { .. }),
        ),
        (
            r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue","Properties":[]}}}"#,
            |e| matches!(e, ImportError::PropertiesNotAnObject { .. }),
        ),
    ];
    for (json, want) in cases {
        let err = import_cfn_template(json)
            .err()
            .unwrap_or_else(|| panic!("受け付けてしまった: {json}"));
        assert!(want(&err), "理由が違う: {json} → {err}");
    }
}

#[test]
fn a_number_the_container_cannot_hold_is_refused_not_saturated() {
    // docs/17 §7.1: 静かに間違えるより、うるさく断る
    let json = r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue","Properties":{"X":1e99999999999999999999}}}}"#;
    let err = import_cfn_template(json).expect_err("受け付けてしまった");
    assert!(
        matches!(err, ImportError::BadNumber { .. }),
        "理由が違う: {err}"
    );
}

// =============================================================================
// 変換経路が1本であること
// =============================================================================

#[test]
fn known_and_unknown_properties_go_through_the_same_conversion() {
    // 既知プロパティと opaque 部分で数値・型の扱いが分かれないこと。
    // 同じ形の値を、台帳に在る名前と無い名前で入れて同じ結果になるか見る
    let json = r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue","Properties":{
        "DelaySeconds": 1.50,
        "NotInTheLedger": 1.50,
        "KnownRef": {"Ref": "Other"},
        "UnknownRef": {"Ref": "Other"}
    }},"Other":{"Type":"AWS::SQS::Queue"}}}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let props = doc.resources.get(&id("Q")).unwrap().props().unwrap();

    assert_eq!(
        props["DelaySeconds"], props["NotInTheLedger"],
        "台帳に在るかどうかで数値の扱いが分かれている"
    );
    assert_eq!(
        props["KnownRef"], props["UnknownRef"],
        "台帳に在るかどうかで参照の扱いが分かれている"
    );
    let (CfnValue::Num(a), CfnValue::Num(b)) = (&props["DelaySeconds"], &props["NotInTheLedger"])
    else {
        panic!("数値でない")
    };
    assert_eq!(a.as_str(), b.as_str());
    assert_eq!(a.as_str(), "1.50");
}

#[test]
fn a_map_that_merely_looks_like_an_intrinsic_is_not_one() {
    // `{"Ref": ...}` は1キーのオブジェクトのときだけ組み込み関数
    let v: serde_json::Value = serde_json::from_str(r#"{"Ref": "X", "Other": 1}"#).unwrap();
    let cfn = value_to_cfn(&v, "test").unwrap();
    assert!(
        matches!(cfn, CfnValue::Map(_)),
        "2キーのオブジェクトを組み込み関数にしている"
    );

    // `Fn::` で始まらない1キーのオブジェクトも普通のマップ
    let v: serde_json::Value = serde_json::from_str(r#"{"Variables": {"A": "1"}}"#).unwrap();
    assert!(matches!(
        value_to_cfn(&v, "test").unwrap(),
        CfnValue::Map(_)
    ));

    // 並び順に頼らない。組み込み関数のキーが先頭に来る組み合わせでも、
    // 1キーでなければ組み込み関数にしない——さもないと同居するキーが消える
    for json in [
        r#"{"Ref": "X", "Zzz": 1}"#,
        r#"{"Fn::Sub": "x", "Zzz": 1}"#,
        r#"{"Fn::GetAtt": ["A","B"], "Zzz": 1}"#,
        r#"{"Fn::If": [1,2,3], "Zzz": 1}"#,
    ] {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        let cfn = value_to_cfn(&v, "test").unwrap();
        let CfnValue::Map(m) = &cfn else {
            panic!("2キーのオブジェクトを組み込み関数にしている: {json} → {cfn:?}")
        };
        assert_eq!(m.len(), 2, "同居するキーが消えた: {json}");
        assert!(m.contains_key("Zzz"), "同居するキーが消えた: {json}");
    }
}

#[test]
fn the_short_form_of_get_att_is_read_the_same_way() {
    let long: serde_json::Value =
        serde_json::from_str(r#"{"Fn::GetAtt": ["Queue1", "Arn"]}"#).unwrap();
    let short: serde_json::Value = serde_json::from_str(r#"{"Fn::GetAtt": "Queue1.Arn"}"#).unwrap();
    assert_eq!(
        value_to_cfn(&long, "a").unwrap(),
        value_to_cfn(&short, "b").unwrap(),
        "短縮形と配列形で結果が違う"
    );

    // 属性名に `.` が入る形（入れ子スタック）は最初の `.` で切る
    let nested: serde_json::Value =
        serde_json::from_str(r#"{"Fn::GetAtt": "Stack1.Outputs.Url"}"#).unwrap();
    let CfnValue::Expr(e) = value_to_cfn(&nested, "c").unwrap() else {
        panic!("式でない")
    };
    let CfnExpr::GetAtt {
        logical_id,
        attribute,
    } = e.as_ref()
    else {
        panic!("GetAtt でない: {e:?}")
    };
    assert_eq!(logical_id.as_str(), "Stack1");
    assert_eq!(attribute, "Outputs.Url");
}

#[test]
fn a_sub_with_variables_keeps_both_halves() {
    let v: serde_json::Value = serde_json::from_str(
        r#"{"Fn::Sub": ["s3://${bucket}/${AWS::Region}", {"bucket": {"Ref": "B"}}]}"#,
    )
    .unwrap();
    let CfnValue::Expr(e) = value_to_cfn(&v, "t").unwrap() else {
        panic!("式でない")
    };
    let CfnExpr::Sub { template, vars } = e.as_ref() else {
        panic!("Sub でない")
    };
    assert!(template.contains("${bucket}"));
    assert_eq!(vars.len(), 1);
    assert!(vars.contains_key("bucket"));

    // 壊れた形は落とさず `Other`
    let broken: serde_json::Value = serde_json::from_str(r#"{"Fn::Sub": 1}"#).unwrap();
    let CfnValue::Expr(e) = value_to_cfn(&broken, "t").unwrap() else {
        panic!("式でない")
    };
    assert!(matches!(e.as_ref(), CfnExpr::Other(_)));
}

// =============================================================================
// イベント辺と通常参照の二重表示
// =============================================================================

#[test]
fn a_notification_target_appears_once_as_a_reference_and_is_not_also_an_edge() {
    // `NotificationConfiguration` の中の `Ref` はプロパティの参照でもあるので導出結果に
    // 現れる。イベント辺は別の器（`EventBinding`）なので、両方から描くと同じ関係が2本になる。
    // 固定するのは、導出結果に1本しか出ないことと、`EventBinding` を導出結果から作らないこと
    let json = r#"{"Resources":{
        "Bucket1":{"Type":"AWS::S3::Bucket","Properties":{
            "NotificationConfiguration":{"LambdaConfigurations":[
                {"Event":"s3:ObjectCreated:*","Function":{"Fn::GetAtt":["Function2","Arn"]}}
            ]}
        }},
        "Function2":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let doc = import_cfn_template(json).unwrap().document;
    let refs = derive_references(&doc.resources);

    let to_fn: Vec<_> = refs
        .iter()
        .filter(|r| r.to == ReferenceTarget::Resource(id("Function2")))
        .collect();
    assert_eq!(to_fn.len(), 1, "同じ関係が2本出ている: {to_fn:?}");
    assert_eq!(
        to_fn[0].property_path, "NotificationConfiguration.LambdaConfigurations[0].Function",
        "経路が畳まれている"
    );

    // 取り込みは `EventBinding` を暗黙に作らない（作ると参照と辺の両方から描く）。
    // 通知設定はプロパティとして残る
    assert!(
        doc.resources
            .get(&id("Bucket1"))
            .unwrap()
            .props()
            .unwrap()
            .contains_key("NotificationConfiguration"),
        "通知設定はプロパティとして保持されている"
    );
}

// =============================================================================
// 経路を表示に残す
// =============================================================================

#[test]
fn the_path_and_kind_survive_for_display() {
    // どのプロパティ経由で関連しているかを画面で説明できること
    let (doc, _) = import("refs");
    let refs = derive_references(&doc.resources);
    let described: BTreeMap<&str, (&str, bool)> = refs
        .iter()
        .filter(|r| r.from_logical_id == id("Fn"))
        .map(|r| {
            (
                r.property_path.as_str(),
                (
                    match &r.to {
                        ReferenceTarget::Resource(_) => "resource",
                        ReferenceTarget::Unresolved(_) => "unresolved",
                    },
                    matches!(r.kind, iac_core::ReferenceKind::GetAtt { .. }),
                ),
            )
        })
        .collect();
    assert_eq!(described.get("Code.S3Bucket"), Some(&("resource", false)));
    assert_eq!(described.get("Role"), Some(&("resource", true)));
}

// =============================================================================
// docs/68 段1 論点4 の実測
// =============================================================================

/// `EventPattern.resources` の `Fn::GetAtt` で `Alarm → Rule` を拾えるか
/// （[docs/68](../../../docs/68-cloudwatch.md) §2 ① 段1 論点4）。
///
/// 盤面の辺ではなく正本の参照を見る——そこが立たなければ、辺も往復も作れない。
/// `Alarm` 側は相手を指さず規則の側が選ぶ（docs/68 §1.5.6）ので、参照の向きは `Rule → Alarm`。
/// `AlarmActions` は別経路で、ここでは使わない。
#[test]
fn an_event_rule_reaches_the_alarm_through_the_event_pattern() {
    let json = std::fs::read_to_string("../../assets/fixtures/cloudwatch-alarm-rule.json")
        .expect("cloudwatch-alarm-rule.json が読めない");
    let r = import_cfn_template(&json).expect("取り込めない");
    let doc = r.document;

    assert_eq!(
        doc.resources
            .get(&id("HighErrors"))
            .expect("Alarm")
            .cfn_type,
        "AWS::CloudWatch::Alarm"
    );

    let refs = derive_references(&doc.resources);
    let from_rule: BTreeMap<&str, (&str, &str)> = refs
        .iter()
        .filter(|r| r.from_logical_id == id("OnAlarm"))
        .map(|r| {
            (
                r.property_path.as_str(),
                (
                    match &r.to {
                        ReferenceTarget::Resource(t) => t.as_str(),
                        ReferenceTarget::Unresolved(n) => n.as_str(),
                    },
                    match &r.kind {
                        iac_core::ReferenceKind::Ref => "Ref",
                        iac_core::ReferenceKind::GetAtt { .. } => "GetAtt",
                    },
                ),
            )
        })
        .collect();

    // 入れ子（Map → List → 式）の奥でも拾える
    assert_eq!(
        from_rule.get("EventPattern.resources[0]"),
        Some(&("HighErrors", "GetAtt")),
        "規則から Alarm への参照が取れていない: {from_rule:?}"
    );
    assert_eq!(
        from_rule.get("Targets[0].Arn"),
        Some(&("Responder", "GetAtt")),
        "規則から関数への参照が取れていない: {from_rule:?}"
    );
}

/// 論点4 の往復——取り込んで書き出すと、`EventPattern` の中の `Fn::GetAtt` がそのまま出る
/// （docs/68 §2 ① 段1 論点4）。
#[test]
fn the_alarm_reference_inside_the_event_pattern_survives_a_round_trip() {
    use game_app::iac::export::{ExportSource, export_cfn_template};

    let json = std::fs::read_to_string("../../assets/fixtures/cloudwatch-alarm-rule.json")
        .expect("cloudwatch-alarm-rule.json が読めない");
    let r = import_cfn_template(&json).expect("取り込めない");
    assert!(
        r.report.is_lossless(),
        "取り込みで失っている: {:?}",
        r.report
    );
    let out = export_cfn_template(&r.document, ExportSource::TemplateOnly, &r.report)
        .expect("書き出せない");

    let before: serde_json::Value = serde_json::from_str(&json).expect("元が JSON でない");
    let after: serde_json::Value = serde_json::from_str(&out.json).expect("出力が JSON でない");

    let pick = |v: &serde_json::Value| {
        v["Resources"]["OnAlarm"]["Properties"]["EventPattern"]["resources"].clone()
    };
    assert_eq!(pick(&after), pick(&before), "EventPattern の中身が変わった");
    assert_eq!(
        after["Resources"]["HighErrors"]["Type"],
        serde_json::json!("AWS::CloudWatch::Alarm")
    );
}
