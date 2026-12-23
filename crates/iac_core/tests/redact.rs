//! セーブに入れてよい正本を作る（docs/17 §6.1・§9.6）。
//!
//! 本命は「`may-secret` の値がセーブに出ていかないこと」と「省いたことが分かること」。
//! 黙って省くと、ロード後にプロパティごと欠落したテンプレートが書き出される。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::ledger::Sensitivity;
use iac_core::{IaCDocument, IaCResource, ImportSource, redact_for_save};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn res(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut bag = PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    IaCResource::with_properties(cfn_type, bag)
}

fn doc(resources: &[(&str, IaCResource)]) -> IaCDocument {
    let mut d = IaCDocument::new(ImportSource::CfnTemplate);
    for (name, r) in resources {
        d.resources.insert(id(name), r.clone()).unwrap();
    }
    d
}

fn props_of<'a>(d: &'a IaCDocument, name: &str) -> &'a PropertyBag {
    d.resources.get(&id(name)).unwrap().props().unwrap()
}

// =============================================================================
// 本命: may-secret はセーブに出ていかない
// =============================================================================

#[test]
fn a_may_secret_property_is_left_out_of_the_save() {
    // `UserData` には秘密が混ざりうるので、セーブに入れると平文で手元のファイルに残る
    let source = doc(&[(
        "Instance1",
        res(
            "AWS::EC2::Instance",
            &[
                ("InstanceType", CfnValue::Str("t3.micro".into())),
                ("UserData", CfnValue::Str("#!/bin/sh\nTOKEN=abc".into())),
            ],
        ),
    )]);

    let (saved, omitted) = redact_for_save(&source);

    let bag = props_of(&saved, "Instance1");
    assert!(!bag.contains_key("UserData"), "秘密が混ざりうる値が残った");
    // 無害なものは残る——全部落とすと盤面が復元できない
    assert_eq!(
        bag.get("InstanceType"),
        Some(&CfnValue::Str("t3.micro".into()))
    );

    assert_eq!(omitted.len(), 1);
    assert_eq!(omitted[0].logical_id, id("Instance1"));
    assert_eq!(omitted[0].property, "UserData");
    assert_eq!(omitted[0].path, None, "行ごと省いたので中の位置は無い");
    assert_eq!(omitted[0].why, Sensitivity::MaySecret);
}

#[test]
fn the_original_document_is_not_changed() {
    // 遊んでいる間は値が手元に在り、省くのは保存のときだけ。元を書き換えると、
    // その場で書き出せなくなる
    let source = doc(&[(
        "Instance1",
        res(
            "AWS::EC2::Instance",
            &[("UserData", CfnValue::Str("script".into()))],
        ),
    )]);
    let (_, _) = redact_for_save(&source);
    assert!(props_of(&source, "Instance1").contains_key("UserData"));
}

#[test]
fn a_secret_that_slipped_through_is_also_left_out() {
    // `Secret` は取り込みで捨てているはずだが、在ったら保存前に落とす（黙って書くのが最悪）
    let source = doc(&[(
        "Db1",
        res(
            "AWS::RDS::DBInstance",
            &[("MasterUserPassword", CfnValue::Str("ひみつ".into()))],
        ),
    )]);
    let (saved, omitted) = redact_for_save(&source);
    assert!(!props_of(&saved, "Db1").contains_key("MasterUserPassword"));
    assert_eq!(omitted[0].why, Sensitivity::Secret);
}

// =============================================================================
// 子だけ省く（§6.1a）
// =============================================================================

#[test]
fn only_the_sensitive_child_is_left_out() {
    // `Code` を丸ごと省くと `S3Bucket` / `S3Key` というただの参照まで消えて往復が壊れる。
    // 省くのは `.ZipFile` だけ
    let mut code = PropertyBag::new();
    code.insert("ZipFile".into(), CfnValue::Str("exports.h=()=>{}".into()));
    code.insert("S3Bucket".into(), CfnValue::Str("bucket".into()));
    code.insert("S3Key".into(), CfnValue::Str("fn.zip".into()));

    let source = doc(&[(
        "Fn1",
        res("AWS::Lambda::Function", &[("Code", CfnValue::Map(code))]),
    )]);
    let (saved, omitted) = redact_for_save(&source);

    let CfnValue::Map(kept) = props_of(&saved, "Fn1").get("Code").unwrap() else {
        panic!("Code が消えた");
    };
    assert!(!kept.contains_key("ZipFile"), "秘密が混ざりうる子が残った");
    assert_eq!(kept.get("S3Bucket"), Some(&CfnValue::Str("bucket".into())));
    assert_eq!(kept.get("S3Key"), Some(&CfnValue::Str("fn.zip".into())));

    assert_eq!(omitted.len(), 1);
    assert_eq!(omitted[0].property, "Code");
    assert!(omitted[0].path.is_some(), "中のどこかが分からない");
    assert_eq!(omitted[0].why, Sensitivity::MaySecret);
}

#[test]
fn a_child_that_is_not_there_omits_nothing() {
    // `ZipFile` を使っていない Lambda は何も省かれない＝export も止まらない
    let mut code = PropertyBag::new();
    code.insert("S3Bucket".into(), CfnValue::Str("bucket".into()));

    let source = doc(&[(
        "Fn1",
        res("AWS::Lambda::Function", &[("Code", CfnValue::Map(code))]),
    )]);
    let (_, omitted) = redact_for_save(&source);
    assert!(omitted.is_empty(), "{omitted:?}");
}

// =============================================================================
// 省かないもの
// =============================================================================

#[test]
fn a_normal_property_stays() {
    let source = doc(&[(
        "Bucket1",
        res(
            "AWS::S3::Bucket",
            &[("BucketName", CfnValue::Str("data".into()))],
        ),
    )]);
    let (saved, omitted) = redact_for_save(&source);
    assert!(omitted.is_empty());
    assert_eq!(
        props_of(&saved, "Bucket1").get("BucketName"),
        Some(&CfnValue::Str("data".into()))
    );
}

#[test]
fn an_unknown_property_stays() {
    // 感度が付いていない以上、知らないものもセーブに入る（docs/17 §4 の opaque 保持）。
    // ここを落とすと未対応リソースの往復が壊れる
    let source = doc(&[(
        "Future1",
        res(
            "AWS::SomeFuture::Service",
            &[("Whatever", CfnValue::Str("x".into()))],
        ),
    )]);
    let (saved, omitted) = redact_for_save(&source);
    assert!(omitted.is_empty());
    assert!(props_of(&saved, "Future1").contains_key("Whatever"));
}

#[test]
fn resources_without_properties_survive() {
    // `Properties` を持たないリソース（`AWS::SQS::Queue` のような既定のみ）
    let source = doc(&[("Q", IaCResource::new("AWS::SQS::Queue"))]);
    let (saved, omitted) = redact_for_save(&source);
    assert!(omitted.is_empty());
    assert!(saved.resources.contains(&id("Q")));
}

#[test]
fn every_resource_survives_redaction() {
    // リソースそのものは1つも消さない——省くのは値であって、消すと盤面の対応表
    // （`NodeBindings`）が指す先を失う
    let source = doc(&[
        (
            "Instance1",
            res(
                "AWS::EC2::Instance",
                &[("UserData", CfnValue::Str("x".into()))],
            ),
        ),
        ("Q", IaCResource::new("AWS::SQS::Queue")),
    ]);
    let (saved, _) = redact_for_save(&source);
    assert_eq!(saved.resources.len(), source.resources.len());
    for (id, _) in source.resources.iter() {
        assert!(saved.resources.contains(id), "{id} が消えた");
    }
}

// =============================================================================
// export を止める
// =============================================================================

#[test]
fn omitting_anything_blocks_the_export() {
    // 値を保存しない以上、ロード後に元の値は再出力できない——「空で上書きしない」だけでは
    // プロパティごと欠落したテンプレートが出る
    let source = doc(&[(
        "Instance1",
        res(
            "AWS::EC2::Instance",
            &[("UserData", CfnValue::Str("x".into()))],
        ),
    )]);
    let (_, omitted) = redact_for_save(&source);
    assert!(iac_core::redact::blocks_export(&omitted));
    assert!(!iac_core::redact::blocks_export(&[]));
}

#[test]
fn the_omissions_are_in_a_stable_order() {
    // 保存のたびに並びが変わると、セーブファイルの差分が読めない
    let source = doc(&[
        (
            "B1",
            res(
                "AWS::EC2::Instance",
                &[("UserData", CfnValue::Str("x".into()))],
            ),
        ),
        (
            "A1",
            res(
                "AWS::EC2::Instance",
                &[("UserData", CfnValue::Str("y".into()))],
            ),
        ),
    ]);
    let (_, omitted) = redact_for_save(&source);
    let ids: Vec<String> = omitted.iter().map(|o| o.logical_id.to_string()).collect();
    assert_eq!(ids, ["A1", "B1"]);
}

// =============================================================================
// 台帳ぜんぶを通す
// =============================================================================
//
// 個別に書き写すと、台帳に新しい感度を足したとき検査が追いつかない。
// ここは台帳を回すので、行が増えれば検査も自動で増える。

/// この行の値として置く目印。消えたかどうかが分かればよい。
fn marker() -> CfnValue {
    CfnValue::Str("これは保存されてはいけない".into())
}

#[test]
fn every_sensitive_row_in_the_ledger_is_left_out_of_the_save() {
    // `may-secret` / `secret` の行を1つずつ正本に置き、保存用から消えて報告に出ることを確かめる
    let mut checked = 0;
    for def in iac_core::ledger::all() {
        if !matches!(
            def.sensitivity,
            Sensitivity::MaySecret | Sensitivity::Secret
        ) {
            continue;
        }
        checked += 1;
        let source = doc(&[("R1", res(def.cfn_type, &[(def.name, marker())]))]);
        let (saved, omitted) = redact_for_save(&source);

        let left = saved.resources.get(&id("R1")).unwrap().props().unwrap();
        assert!(
            !left.contains_key(def.name),
            "{}.{} がセーブに残った（{:?}）",
            def.cfn_type,
            def.name,
            def.sensitivity
        );
        assert_eq!(
            omitted.len(),
            1,
            "{}.{} の報告が1件でない: {omitted:?}",
            def.cfn_type,
            def.name
        );
        assert_eq!(omitted[0].property, def.name);
        assert_eq!(omitted[0].path, None, "行単位なので中の位置は無い");
        assert_eq!(omitted[0].why, def.sensitivity);
    }
    // 対象が0件だと検査が空回りする——台帳から感度が消えたら気付きたい
    assert!(checked >= 6, "感度のある行が少なすぎる: {checked}");
}

/// 経路（`[*].A.B` / `.ZipFile`）に合う形の値を作る。
///
/// `[*]` はリスト（要素2つ——全要素が消えることを見るため）、名前は連想。末尾に目印を置く。
fn value_for_path(path: &str) -> CfnValue {
    // 末尾から組み立てる
    let mut segs: Vec<String> = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix("[*]") {
            segs.push("[*]".into());
            rest = tail;
        } else if let Some(tail) = rest.strip_prefix('.') {
            rest = tail;
        } else {
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            segs.push(rest[..end].to_string());
            rest = &rest[end..];
        }
    }
    let mut value = marker();
    for seg in segs.iter().rev() {
        value = if seg == "[*]" {
            CfnValue::List(vec![value.clone(), value])
        } else {
            let mut m = PropertyBag::new();
            m.insert(seg.clone(), value);
            // 兄弟を置く——秘密の隣にある無害な値が巻き添えで消えないこと
            m.insert("無害".into(), CfnValue::Str("のこる".into()));
            CfnValue::Map(m)
        };
    }
    value
}

#[test]
fn every_sensitive_child_path_in_the_ledger_is_left_out_of_the_save() {
    // 配列の `[*]` を通す——`Code.ZipFile` のような連想だけでは、ALB の
    // `DefaultActions[*].AuthenticateOidcConfig.ClientSecret` を検証できない
    let paths = iac_core::ledger::all_sensitive_paths();
    assert!(!paths.is_empty(), "感度のある子パスが1件も無い");

    for sp in paths {
        let source = doc(&[(
            "R1",
            res(sp.cfn_type, &[(sp.property, value_for_path(sp.path))]),
        )]);
        let (saved, omitted) = redact_for_save(&source);

        let kept = saved.resources.get(&id("R1")).unwrap().props().unwrap();
        let left = kept.get(sp.property).expect("行ごと消えてはいけない");
        assert!(
            !contains_marker(left),
            "{}.{}{} がセーブに残った",
            sp.cfn_type,
            sp.property,
            sp.path
        );
        // 兄弟は残る——丸ごと省くと往復が壊れる
        assert!(
            contains_text(left, "のこる"),
            "{}.{} の無害な兄弟まで消えた: {left:?}",
            sp.cfn_type,
            sp.property
        );
        // `[*]` なら全要素が報告される（要素2つで作ってある）
        let expected = if sp.path.contains("[*]") { 2 } else { 1 };
        assert_eq!(
            omitted.len(),
            expected,
            "{}.{}{} の報告が {expected} 件でない: {omitted:?}",
            sp.cfn_type,
            sp.property,
            sp.path
        );
        for o in &omitted {
            assert_eq!(o.property, sp.property);
            assert!(o.path.is_some(), "中のどこかが分からない: {o:?}");
            assert_eq!(o.why, sp.sensitivity);
        }
    }
}

fn contains_marker(v: &CfnValue) -> bool {
    contains_text(v, "保存されてはいけない")
}

fn contains_text(v: &CfnValue, needle: &str) -> bool {
    match v {
        CfnValue::Str(s) => s.contains(needle),
        CfnValue::List(items) => items.iter().any(|i| contains_text(i, needle)),
        CfnValue::Map(m) => m.values().any(|i| contains_text(i, needle)),
        _ => false,
    }
}

#[test]
fn the_alb_oidc_secret_is_removed_from_every_action_in_the_list() {
    // 台帳を回す検査だけだと実物の形を通っていない。ALB の `DefaultActions` は認証アクションと
    // 転送アクションが混ざる——秘密を消しても転送先が残ることを、実物に近い形で確かめる
    let mut oidc = PropertyBag::new();
    oidc.insert("Issuer".into(), CfnValue::Str("https://example.com".into()));
    oidc.insert("ClientId".into(), CfnValue::Str("public-id".into()));
    oidc.insert("ClientSecret".into(), marker());
    let mut auth = PropertyBag::new();
    auth.insert("Type".into(), CfnValue::Str("authenticate-oidc".into()));
    auth.insert("AuthenticateOidcConfig".into(), CfnValue::Map(oidc));

    let mut forward = PropertyBag::new();
    forward.insert("Type".into(), CfnValue::Str("forward".into()));
    forward.insert("TargetGroupArn".into(), CfnValue::Str("tg-1".into()));

    let source = doc(&[(
        "Listener1",
        res(
            "AWS::ElasticLoadBalancingV2::Listener",
            &[(
                "DefaultActions",
                CfnValue::List(vec![CfnValue::Map(auth), CfnValue::Map(forward)]),
            )],
        ),
    )]);
    let (saved, omitted) = redact_for_save(&source);

    let actions = saved
        .resources
        .get(&id("Listener1"))
        .unwrap()
        .props()
        .unwrap()
        .get("DefaultActions")
        .expect("行ごと消えた");
    assert!(!contains_marker(actions), "ClientSecret が残った");
    // 転送先と Issuer/ClientId は残る（秘密ではない）
    assert!(contains_text(actions, "tg-1"), "転送先まで消えた");
    assert!(contains_text(actions, "public-id"), "ClientId まで消えた");
    assert_eq!(omitted.len(), 1, "{omitted:?}");
    assert_eq!(omitted[0].why, Sensitivity::Secret);
}
