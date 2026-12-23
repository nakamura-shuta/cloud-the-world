//! 往復契約（[docs/17](../../../docs/history/17-roundtrip-contract.md)）の fixture を固定する。
//!
//! 固定するのは「契約の各条項に対応する具体例が在る」ことと「その具体例が条項どおりの
//! 中身を持つ」こと。契約を文章だけにすると、「未知プロパティを落とさない」の
//! 落とさない対象が決まらない。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const DOC: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/history/17-roundtrip-contract.md"
));

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fixtures/roundtrip")
}

/// ファイル名 → 中身（JSONとして読めたもの）。
fn fixtures() -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(fixture_dir()).expect("fixture ディレクトリが無い") {
        let path = entry.expect("entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .expect("file name")
            .to_string();
        let text = std::fs::read_to_string(&path).expect("読めない");
        let value: serde_json::Value = serde_json::from_str(&text)
            .unwrap_or_else(|e| panic!("{name}: JSONとして壊れている: {e}"));
        out.insert(name, value);
    }
    out
}

/// docs/17 §8 の表に挙がっている fixture ファイル名。
fn names_listed_in_the_doc() -> Vec<String> {
    DOC.lines()
        .filter(|l| l.starts_with('|'))
        .filter_map(|l| {
            let cell = l.split('|').nth(1)?.trim();
            let name = cell.strip_prefix('`')?.strip_suffix('`')?;
            name.ends_with(".json").then(|| name.to_string())
        })
        .collect()
}

/// 「妥当な CloudFormation」とは言っていない——`unknown-props.json` は架空のリソース型
/// `AWS::SomeFuture::Service` をわざと含む（§4）。見るのはテンプレートの形
/// （トップがオブジェクト・Resources が在る・各リソースに Type）まで。
#[test]
fn every_fixture_has_the_shape_of_a_template() {
    let f = fixtures();
    assert!(f.len() >= 6, "fixture が少なすぎる（{}件）", f.len());
    for (name, v) in &f {
        let obj = v
            .as_object()
            .unwrap_or_else(|| panic!("{name}: トップがオブジェクトでない"));
        let resources = obj
            .get("Resources")
            .unwrap_or_else(|| panic!("{name}: Resources が無い"))
            .as_object()
            .unwrap_or_else(|| panic!("{name}: Resources がオブジェクトでない"));
        assert!(!resources.is_empty(), "{name}: Resources が空");
        for (logical_id, r) in resources {
            assert!(
                r.get("Type")
                    .and_then(|t| t.as_str())
                    .is_some_and(|t| t.starts_with("AWS::")),
                "{name}/{logical_id}: Type が無いか AWS:: で始まらない"
            );
        }
    }
}

#[test]
fn the_contract_and_the_fixture_set_do_not_drift_apart() {
    // 文章と実物がずれると、「条項に対応する例がある」という主張が嘘になる
    let on_disk: Vec<String> = fixtures().keys().cloned().collect();
    let mut in_doc = names_listed_in_the_doc();
    in_doc.sort();
    in_doc.dedup();
    assert_eq!(
        in_doc, on_disk,
        "docs/17 §8 の表と assets/fixtures/roundtrip/ の中身が食い違っている"
    );
}

#[test]
fn the_reference_fixture_actually_contains_the_three_kinds_of_link() {
    // §5 は Ref / GetAtt / DependsOn を第一級データにすると決めている。
    // 例が1つも無いと、実装したとき何を守ればよいか分からない
    let text = serde_json::to_string(&fixtures()["refs.json"]).expect("serialize");
    for needle in ["\"Ref\"", "\"Fn::GetAtt\"", "\"DependsOn\""] {
        assert!(text.contains(needle), "refs.json に {needle} が無い");
    }
}

#[test]
fn the_unknown_property_fixture_has_both_an_unknown_property_and_an_unknown_resource_type() {
    // §4 の「未対応は常態」——プロパティ単位とリソース型単位の両方で起きる。
    // 「非SQSなら未知」では実在の AWS::RDS::* に差し替えても通るので、架空の値を直接固定する
    let v = &fixtures()["unknown-props.json"];
    let resources = v["Resources"].as_object().expect("Resources");
    let types: Vec<&str> = resources
        .values()
        .filter_map(|r| r["Type"].as_str())
        .collect();
    assert!(
        types.contains(&"AWS::SomeFuture::Service"),
        "架空のリソース型の例が無い: {types:?}"
    );
    let sqs = resources
        .values()
        .find(|r| r["Type"] == "AWS::SQS::Queue")
        .expect("SQSの例");
    let props = sqs["Properties"].as_object().expect("Properties");
    assert!(
        props.contains_key("SomePropertyWeDoNotKnowYet"),
        "台帳に無いプロパティの例が無い: {:?}",
        props.keys().collect::<Vec<_>>()
    );
}

#[test]
fn the_secret_fixture_pairs_a_secret_body_with_a_reference() {
    // §6 の線引き——本文は捨てる / 参照は保持する。片方しか無いと区別を検証できない
    let v = &fixtures()["secret.json"];
    let db = v["Resources"]["Db"]["Properties"]
        .as_object()
        .expect("Db の Properties");
    assert!(
        db.contains_key("MasterUserPassword"),
        "捨てるべき秘密の本文が例に無い"
    );
    assert!(
        db.get("KmsKeyId").is_some_and(|k| k.get("Ref").is_some()),
        "保持すべき参照が例に無い"
    );
}

#[test]
fn the_defaults_fixture_really_omits_everything_it_can() {
    // §3 の「未指定の既定値を書き足さない」——書かれていない状態の例が要る。
    // Properties ごと無いケースと、空オブジェクトのケースの両方
    let resources = fixtures()["defaults-omitted.json"]["Resources"]
        .as_object()
        .expect("Resources")
        .clone();
    let has_no_properties = resources.values().any(|r| r.get("Properties").is_none());
    let has_empty_properties = resources.values().any(|r| {
        r.get("Properties")
            .and_then(|p| p.as_object())
            .is_some_and(|p| p.is_empty())
    });
    assert!(has_no_properties, "Properties ごと無い例が要る");
    assert!(
        has_empty_properties,
        "Properties が空オブジェクトの例が要る"
    );
}

#[test]
fn the_nested_fixture_covers_what_normalisation_has_to_handle() {
    // §3 の正規化規則が相手にするもの——深いネスト・配列・空配列・数値の文字列表記。
    // 空配列は「未指定と同一視しない」と決めた対象なので、例が無いと検証できない
    let props = fixtures()["nested.json"]["Resources"]["Lb"]["Properties"]
        .as_object()
        .expect("Lb の Properties")
        .clone();
    assert!(
        props
            .get("SecurityGroups")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.is_empty()),
        "空配列の例が無い"
    );
    assert!(
        props
            .get("Tags")
            .and_then(|v| v.as_array())
            .is_some_and(|a| a.len() >= 2),
        "順序を保証しない配列（Tags）の例が無い"
    );
    // 文字列型なのに数値に見える値。`LoadBalancerAttributes[].Value` はスキーマ上文字列で、
    // `"60"` を `60` へ正規化してはいけない（§3 の型変換は既知の数値型に限る）
    let attrs = props["LoadBalancerAttributes"]
        .as_array()
        .expect("attributes");
    assert!(
        attrs.iter().any(|a| a["Value"]
            .as_str()
            .is_some_and(|v| v.parse::<i64>().is_ok())),
        "文字列型なのに数値に見える値の例が無い"
    );
    assert!(
        attrs.iter().all(|a| a["Value"].is_string()),
        "この fixture の Value は全て文字列でなければならない（数値化されている）"
    );
}

/// `Resources` 以外のトップレベルキー。契約が「残り全部」なので、例も全種そろえる。
const ENVELOPE_SECTIONS: [&str; 9] = [
    "AWSTemplateFormatVersion",
    "Description",
    "Metadata",
    "Parameters",
    "Mappings",
    "Conditions",
    "Transform",
    "Rules",
    "Outputs",
];

/// `Type` / `Properties` / `DependsOn` 以外のリソースキー。
const RESOURCE_ATTRIBUTES: [&str; 6] = [
    "Condition",
    "Metadata",
    "CreationPolicy",
    "UpdatePolicy",
    "DeletionPolicy",
    "UpdateReplacePolicy",
];

#[test]
fn the_envelope_fixture_covers_every_layer_outside_resources() {
    // §5.1 の中核——Resources だけでは T1 を満たせない。
    //
    // 等値で比較する——「含む」だと fixture からキーを消しても通る（Transform / Rules /
    // UpdateReplacePolicy の漏れを実際に見逃した）。追加で落ちたら docs/17 §8 の表も直す合図
    let v = &fixtures()["template-envelope.json"];

    let mut sections: Vec<&str> = v
        .as_object()
        .expect("トップがオブジェクト")
        .keys()
        .map(|k| k.as_str())
        .filter(|k| *k != "Resources")
        .collect();
    sections.sort_unstable();
    let mut expected = ENVELOPE_SECTIONS.to_vec();
    expected.sort_unstable();
    assert_eq!(
        sections, expected,
        "Resources 以外のトップレベルキーが契約（§5.1「残り全部」）の例と食い違っている"
    );

    let resources = v["Resources"].as_object().expect("Resources");
    let mut attributes: Vec<&str> = resources
        .values()
        .filter_map(|r| r.as_object())
        .flat_map(|r| r.keys())
        .map(|k| k.as_str())
        .filter(|k| !matches!(*k, "Type" | "Properties" | "DependsOn"))
        .collect();
    attributes.sort_unstable();
    attributes.dedup();
    let mut expected_attrs = RESOURCE_ATTRIBUTES.to_vec();
    expected_attrs.sort_unstable();
    assert_eq!(
        attributes, expected_attrs,
        "リソース属性が契約（§5.1「残り全部」）の例と食い違っている"
    );
}

#[test]
fn the_envelope_fixture_has_a_reference_that_points_at_a_parameter() {
    // Parameters を宛先とする Ref は、外枠を保持しないと壊れる代表例（ほかの Ref は全てリソース宛て）
    let v = &fixtures()["template-envelope.json"];
    let target = v["Resources"]["Queue"]["Properties"]["MessageRetentionPeriod"]
        .get("Ref")
        .and_then(|r| r.as_str());
    assert_eq!(
        target,
        Some("QueueRetention"),
        "Parameter を宛先とする Ref が無い"
    );
    assert!(
        v["Parameters"].get("QueueRetention").is_some(),
        "Ref の宛先 Parameter が定義されていない（参照が宙に浮いている）"
    );
}

#[test]
fn the_numbers_fixture_covers_what_a_number_holder_has_to_survive() {
    // docs/18 §3.5——数値を `Int(i64)`/`Float(f64)` に分けると壊れるものを例で押さえる。
    // 保証するのは意味上の一致（`1.50` ≡ `1.5`）で、字面の一致ではない。
    // 文字列の存在確認では、値が別のキーへ移っても型が変わっても通るので、位置と JSON の型まで見る
    let props = fixtures()["numbers.json"]["Resources"]["Queue"]["Properties"]
        .as_object()
        .expect("Queue の Properties")
        .clone();

    // 数値であるべきもの——位置と型を固定する
    for (key, why) in [
        (
            "MessageRetentionPeriod",
            "既知スキーマの整数（型変換が許される側）",
        ),
        ("UnknownTrailingZero", "末尾ゼロ（f64を通すと 1.5 になる）"),
        (
            "UnknownNegativeZero",
            "負のゼロ（f64では 0 と等しいが字面は違う）",
        ),
        ("UnknownExponent", "指数表記"),
        ("UnknownBigInteger", "i64に収まらない整数"),
        ("UnknownBinaryUnfriendly", "二進で正確に表せない小数"),
    ] {
        let v = props
            .get(key)
            .unwrap_or_else(|| panic!("numbers.json に {key} が無い（{why}）"));
        assert!(
            v.is_number(),
            "{key} は数値でなければならない（{why}）: {v}"
        );
    }

    // 数値に見える文字列は文字列のまま（docs/17 §3——型変換は既知の数値型に限る）
    let looks_numeric = props
        .get("UnknownNumericLookingString")
        .expect("UnknownNumericLookingString が無い");
    assert!(
        looks_numeric.is_string(),
        "数値に見える文字列が数値になっている（型を変えてはいけない）: {looks_numeric}"
    );
    assert!(
        looks_numeric
            .as_str()
            .is_some_and(|s| s.parse::<i64>().is_ok()),
        "「数値に見える」例になっていない: {looks_numeric}"
    );

    // ネストの中の数値——リストにもマップにも来る
    let nested = props.get("UnknownNested").expect("UnknownNested が無い");
    assert!(
        nested["list"]
            .as_array()
            .is_some_and(|a| a.len() >= 3 && a.iter().all(serde_json::Value::is_number)),
        "リストの中の数値の例が無い: {nested}"
    );
    assert!(
        nested["map"]
            .as_object()
            .is_some_and(|m| !m.is_empty() && m.values().all(serde_json::Value::is_number)),
        "マップの中の数値の例が無い: {nested}"
    );

    // 字面が残るかは保証しない。ただし fixture の側に末尾ゼロ・指数表記が書いてあることは
    // 確かめる——崩れると「壊れうる形」を用意した意味が消える
    let raw = std::fs::read_to_string(fixture_dir().join("numbers.json")).expect("読めない");
    for lexeme in ["1.50", "1e3", "1E-7"] {
        assert!(
            raw.contains(lexeme),
            "numbers.json のソースに {lexeme} が無い"
        );
    }
}

#[test]
fn no_fixture_carries_a_real_looking_credential() {
    // fixture はリポジトリに入る。本物に見える秘密を置かない（秘密を保存しない原則を自分で破る）
    for (name, v) in fixtures() {
        let text = serde_json::to_string(&v).expect("serialize");
        for needle in ["AKIA", "aws_secret_access_key", "-----BEGIN"] {
            assert!(
                !text.contains(needle),
                "{name}: 本物に見える資格情報らしき文字列 {needle} がある"
            );
        }
    }
}
