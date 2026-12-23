//! 2つの正本を1つにする（docs/17 §9.5）。
//!
//! 本命は「ぶつかったら黙って消さない」こと。同じ論理IDが2つのテンプレートに在るとき、
//! 同じものか別物かはこちらからは分からない——「たぶん同じ」で1つにすると、
//! 片方のプロパティが消える。

use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::{IaCDocument, IaCResource, ImportSource, MergeError, merge_documents};

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn bucket(name: &str) -> IaCResource {
    let mut props = PropertyBag::new();
    props.insert("BucketName".into(), CfnValue::Str(name.into()));
    IaCResource::with_properties("AWS::S3::Bucket", props)
}

/// リソースを並べたテンプレート由来の正本。
fn doc(resources: &[(&str, IaCResource)]) -> IaCDocument {
    let mut d = IaCDocument::new(ImportSource::CfnTemplate);
    for (name, res) in resources {
        d.resources.insert(id(name), res.clone()).unwrap();
    }
    d
}

// =============================================================================
// 本命: ぶつかったら止める
// =============================================================================

#[test]
fn a_different_resource_under_the_same_id_stops_the_merge() {
    // 後勝ちで上書きすると、片方のプロパティが黙って消える
    let base = doc(&[("Bucket1", bucket("あたらしい"))]);
    let incoming = doc(&[("Bucket1", bucket("ふるい"))]);

    let err = merge_documents(&base, &incoming).unwrap_err();
    assert_eq!(
        err,
        MergeError::LogicalIdCollision {
            ids: vec![id("Bucket1")]
        }
    );
    // 元テンプレートで直せと分かる言い方であること
    assert!(err.to_string().contains("名前を変えて"), "{err}");
}

#[test]
fn every_collision_is_listed_at_once() {
    // 1件ずつ返すと、直しては再実行を繰り返すことになる
    let base = doc(&[
        ("Bucket1", bucket("a")),
        ("Bucket2", bucket("b")),
        ("Bucket3", bucket("c")),
    ]);
    let incoming = doc(&[
        ("Bucket1", bucket("x")),
        ("Bucket3", bucket("z")),
        ("Bucket9", bucket("new")),
    ]);

    let MergeError::LogicalIdCollision { ids } = merge_documents(&base, &incoming).unwrap_err()
    else {
        panic!("衝突で止まっていない");
    };
    assert_eq!(ids, [id("Bucket1"), id("Bucket3")]);
}

#[test]
fn nothing_is_changed_when_the_merge_stops() {
    // 半分だけ足された正本を作らない。検査を全部通してから触る
    let base = doc(&[("Bucket1", bucket("a"))]);
    let incoming = doc(&[("Bucket9", bucket("new")), ("Bucket1", bucket("x"))]);

    assert!(merge_documents(&base, &incoming).is_err());
    assert_eq!(base.resources.len(), 1, "base が書き換わっている");
    assert!(!base.resources.contains(&id("Bucket9")));
}

// =============================================================================
// 中身が同じなら通す
// =============================================================================

#[test]
fn the_same_file_twice_is_not_a_collision() {
    // 同じファイルを2度落とす操作は自然。どちらを採っても同じなので消えるものが無い
    let base = doc(&[("Bucket1", bucket("data")), ("Bucket2", bucket("logs"))]);
    let (merged, report) = merge_documents(&base, &base).unwrap();

    assert_eq!(merged.resources.len(), 2);
    assert!(report.added.is_empty(), "{report:?}");
    assert_eq!(report.identical, [id("Bucket1"), id("Bucket2")]);
}

#[test]
fn a_new_resource_is_added_and_reported() {
    let base = doc(&[("Bucket1", bucket("data"))]);
    let incoming = doc(&[("Bucket1", bucket("data")), ("Queue2", bucket("q"))]);

    let (merged, report) = merge_documents(&base, &incoming).unwrap();
    assert_eq!(merged.resources.len(), 2);
    assert_eq!(report.added, [id("Queue2")]);
    assert_eq!(report.identical, [id("Bucket1")]);
}

#[test]
fn one_different_property_is_enough_to_collide() {
    // 完全一致だけを同じとみなす——「型が同じなら同じ」にすると、
    // プロパティの違う2つが黙って1つになる
    let mut other = PropertyBag::new();
    other.insert("BucketName".into(), CfnValue::Str("data".into()));
    other.insert("VersioningConfiguration".into(), CfnValue::Str("on".into()));

    let base = doc(&[("Bucket1", bucket("data"))]);
    let incoming = doc(&[(
        "Bucket1",
        IaCResource::with_properties("AWS::S3::Bucket", other),
    )]);
    assert!(merge_documents(&base, &incoming).is_err());
}

// =============================================================================
// リソース以外
// =============================================================================

#[test]
fn a_conflicting_section_stops_the_merge() {
    // `Parameters` / `Outputs` の中身の意味をこちらは知らないので、併合できない
    let mut base = doc(&[]);
    base.other_sections
        .insert("Parameters".into(), CfnValue::Str("A".into()));
    let mut incoming = doc(&[]);
    incoming
        .other_sections
        .insert("Parameters".into(), CfnValue::Str("B".into()));

    let err = merge_documents(&base, &incoming).unwrap_err();
    assert_eq!(
        err,
        MergeError::SectionCollision {
            keys: vec!["Parameters".into()]
        }
    );
}

#[test]
fn an_identical_section_is_fine() {
    let mut base = doc(&[]);
    base.other_sections
        .insert("Description".into(), CfnValue::Str("同じ".into()));
    let incoming = base.clone();
    assert!(merge_documents(&base, &incoming).is_ok());
}

#[test]
fn a_new_section_is_carried_over() {
    let base = doc(&[]);
    let mut incoming = doc(&[]);
    incoming
        .other_sections
        .insert("Outputs".into(), CfnValue::Str("O".into()));

    let (merged, _) = merge_documents(&base, &incoming).unwrap();
    assert_eq!(
        merged.other_sections.get("Outputs"),
        Some(&CfnValue::Str("O".into()))
    );
}

// =============================================================================
// 取り込み元
// =============================================================================

#[test]
fn a_template_and_a_live_account_do_not_merge() {
    // 混ぜるとどこから来た値かが分からなくなる——実アカウント由来はリージョンを持ち、
    // テンプレート由来は持たない
    let base = doc(&[]);
    let live = IaCDocument::new(ImportSource::LiveAccount {
        region: "ap-northeast-1".into(),
    });

    let err = merge_documents(&base, &live).unwrap_err();
    assert!(matches!(err, MergeError::SourceMismatch { .. }), "{err:?}");
}

#[test]
fn two_live_accounts_in_the_same_region_merge() {
    let region = || ImportSource::LiveAccount {
        region: "ap-northeast-1".into(),
    };
    let mut base = IaCDocument::new(region());
    base.resources.insert(id("Bucket1"), bucket("a")).unwrap();
    let mut incoming = IaCDocument::new(region());
    incoming
        .resources
        .insert(id("Bucket2"), bucket("b"))
        .unwrap();

    let (merged, report) = merge_documents(&base, &incoming).unwrap();
    assert_eq!(merged.resources.len(), 2);
    assert_eq!(report.added, [id("Bucket2")]);
}

#[test]
fn two_live_accounts_in_different_regions_do_not_merge() {
    // 同じ `LiveAccount` でもリージョンが違えば別物
    let base = IaCDocument::new(ImportSource::LiveAccount {
        region: "ap-northeast-1".into(),
    });
    let incoming = IaCDocument::new(ImportSource::LiveAccount {
        region: "eu-central-1".into(),
    });
    assert!(matches!(
        merge_documents(&base, &incoming).unwrap_err(),
        MergeError::SourceMismatch { .. }
    ));
}

// =============================================================================
// 表示
// =============================================================================

#[test]
fn a_long_collision_list_is_shortened() {
    // 大きなテンプレートだと数百件になり、全部出すと読めない
    let many: Vec<(String, IaCResource)> = (0..40)
        .map(|i| (format!("Bucket{i}"), bucket("a")))
        .collect();
    let base = doc(&many
        .iter()
        .map(|(n, r)| (n.as_str(), r.clone()))
        .collect::<Vec<_>>());
    let incoming = doc(&many
        .iter()
        .map(|(n, _)| (n.as_str(), bucket("ちがう")))
        .collect::<Vec<_>>());

    let err = merge_documents(&base, &incoming).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("ほか35件"), "{text}");
    assert!(text.contains("40"), "件数が出ていない: {text}");
}
