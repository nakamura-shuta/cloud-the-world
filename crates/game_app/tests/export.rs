//! C3: `IaCDocument` → CFnテンプレート（docs/17 §9.1 段階C3）。
//!
//! 守るのは fixture の往復——取り込んで書き出して取り込み直したとき、正本が同じであること
//! （docs/17 §3 の「意味上の一致」を、文字列ではなく器の同値で見る）。
//!
//! 文字列一致は見ない。キー順・空白・`Fn::GetAtt` の書き方は元と違って当たり前で、
//! それを条件にすると往復が原理的に成立しない（docs/17 §3）。

use game_app::iac::export::{
    ExportError, ExportReport, ExportSource, RESERVED_ATTRIBUTES, cfn_to_value, export_cfn_template,
};
use game_app::iac::import::{ImportReport, import_cfn_template};
use iac_core::cfn::{CfnExpr, CfnValue, LogicalId, NumLexeme, PropertyBag, RefName};
use iac_core::{
    DependsOn, IaCDocument, IaCProperties, IaCResource, ImportSource, IntegrityProblem,
    NodeBindings, ledger,
};
use sim_core::NodeId;

/// 秘密を落としていない fixture（＝そのまま書き出せるもの）。
const CLEAN: [&str; 7] = [
    "minimal",
    "refs",
    "unknown-props",
    "defaults-omitted",
    "nested",
    "template-envelope",
    "numbers",
];

/// 秘密の本文を含む fixture は T1 の対象外（docs/17 §3.2）——本文を捨てる以上、出力は入力と一致しない。
const WITH_SECRETS: [&str; 2] = ["secret", "nested-secret"];

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/../../assets/fixtures/roundtrip/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|e| panic!("{name}.json が読めない: {e}"))
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn import(name: &str) -> (IaCDocument, ImportReport) {
    let r = import_cfn_template(&fixture(name))
        .unwrap_or_else(|e| panic!("{name}.json を取り込めない: {e}"));
    (r.document, r.report)
}

/// 何も失っていない正本を、テンプレート単体として書き出す。
fn export(doc: &IaCDocument) -> Result<(String, ExportReport), ExportError> {
    export_cfn_template(doc, ExportSource::TemplateOnly, &ImportReport::default())
        .map(|e| (e.json, e.report))
}

// =============================================================================
// 往復（docs/17 §3・T1）
// =============================================================================

#[test]
fn every_clean_fixture_survives_a_round_trip() {
    for name in CLEAN {
        let (doc, report) = import(name);
        assert!(report.is_lossless(), "{name}: 取り込みで失っている");

        let (json, out) = export(&doc).unwrap_or_else(|e| panic!("{name}: 書き出せない: {e}"));
        assert!(
            out.is_complete(),
            "{name}: CFnテンプレート由来に readOnly は在りえない（docs/17 §2）が {:?}",
            out.read_only_omitted
        );

        let again = import_cfn_template(&json)
            .unwrap_or_else(|e| panic!("{name}: 書き出したものを取り込み直せない: {e}"));
        assert_eq!(
            again.document, doc,
            "{name}: 往復で正本が変わった\n--- 書き出し ---\n{json}"
        );
        assert!(again.report.is_lossless(), "{name}: 2周目で失っている");
    }
}

#[test]
fn a_second_export_is_byte_for_byte_the_same() {
    // 書き出しは決まった形でなければ、差分もレビューも読めない。
    // `serde_json` のオブジェクトは辞書順なので、同じ正本からは同じ字面が出る
    for name in CLEAN {
        let (doc, _) = import(name);
        let (first, _) = export(&doc).unwrap();
        let round = import_cfn_template(&first).unwrap().document;
        let (second, _) = export(&round).unwrap();
        assert_eq!(first, second, "{name}: 2度目の書き出しが違う");
    }
}

// =============================================================================
// 書き足さない・落とさない
// =============================================================================

#[test]
fn an_unspecified_properties_block_is_not_written_back_as_empty() {
    // 未指定と空は別（docs/17 §3・§5.1）。`{}` を書き足すと「元に無かったものを書いた」ことになり、
    // 差分が出て往復が壊れる
    let mut props = IaCProperties::new();
    props
        .insert(id("Unset"), IaCResource::new("AWS::SQS::Queue"))
        .unwrap();
    props
        .insert(
            id("Empty"),
            IaCResource::with_properties("AWS::SQS::Queue", PropertyBag::new()),
        )
        .unwrap();
    let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
    doc.resources = props;

    let (json, _) = export(&doc).unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let resources = &v["Resources"];
    assert!(
        resources["Unset"].get("Properties").is_none(),
        "未指定なのに Properties を書き足した:\n{json}"
    );
    assert_eq!(
        resources["Empty"]["Properties"],
        serde_json::json!({}),
        "空の Properties が消えた:\n{json}"
    );
}

#[test]
fn depends_on_keeps_which_way_it_was_written() {
    // CFnは `"A"` とも `["A"]` とも書ける。片方に正規化すると元と違うテンプレートになる
    let cases = [
        (DependsOn::Unset, None),
        (DependsOn::One("A".into()), Some(serde_json::json!("A"))),
        (
            DependsOn::Many(vec!["A".into()]),
            Some(serde_json::json!(["A"])),
        ),
        (
            DependsOn::Many(vec!["A".into(), "B".into()]),
            Some(serde_json::json!(["A", "B"])),
        ),
    ];
    for (input, want) in cases {
        let mut res = IaCResource::new("AWS::SQS::Queue");
        res.depends_on = input.clone();
        let mut doc = IaCDocument::new(ImportSource::CfnTemplate);
        doc.resources.insert(id("Q"), res).unwrap();

        let (json, _) = export(&doc).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            v["Resources"]["Q"].get("DependsOn"),
            want.as_ref(),
            "{input:?}\n{json}"
        );
    }
}

#[test]
fn everything_outside_resources_comes_back() {
    // `Parameters` が落ちると、そこを指す `Ref` が未解決になる（docs/17 §5.1）
    let (doc, _) = import("template-envelope");
    let (json, _) = export(&doc).unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();

    for key in doc.other_sections.keys() {
        assert!(v.get(key).is_some(), "{key} が書き出しから落ちた:\n{json}");
    }
    assert!(
        doc.other_sections.len() >= 3,
        "外枠が3つ以上ある fixture でなければこの検査に意味が無い"
    );
}

#[test]
fn a_number_keeps_its_letter() {
    // `1.50` を `1.5` にしない（docs/18 §3.5）。`f64` を経由した瞬間に壊れる。
    // 有効桁も指数の大きさも、`f64` に入らない値がそのまま残ること
    for raw in [
        "1.50",
        "0",
        "0.0",
        "-1",
        "1e+10",
        "100000000000000000000",
        "1.7976931348623159e+309",
    ] {
        let v = cfn_to_value(&CfnValue::Num(NumLexeme::parse(raw).unwrap()), "t").unwrap();
        assert_eq!(v.to_string(), raw, "{raw} の字面が変わった");
    }
}

#[test]
fn the_json_canonical_forms_are_pinned_not_assumed() {
    // `serde_json` は取り込みの時点で指数の書き方を正規化する（`Number::to_string`）ので、書き出し側を
    // 直しても意味が無い。値は変わらないので損失ではないが、「字面をそのまま」と言い切れない
    // 箇所なので、実際の形を固定しておく。`-0` は serde_json 1.0.157 から字面のまま残る
    // （それまでは `0` になっていた。依存の更新で形が変わったら、ここが落ちて知らせる）
    for (raw, canonical) in [("-0", "-0"), ("1E10", "1e+10"), ("1e10", "1e+10")] {
        let imported = import_cfn_template(&format!(
            r#"{{"Resources":{{"Q":{{"Type":"AWS::SQS::Queue","Properties":{{"N":{raw}}}}}}}}}"#
        ))
        .unwrap()
        .document;
        let (json, _) = export(&imported).unwrap();
        assert!(
            json.contains(&format!("\"N\": {canonical}")),
            "{raw} → {canonical} のはずが:\n{json}"
        );
        // 正規形は不動点——2周目で更に変わらないことが往復の条件
        assert_eq!(
            import_cfn_template(&json).unwrap().document,
            imported,
            "{raw}"
        );
    }
}

#[test]
fn the_numbers_fixture_survives_a_round_trip() {
    let (doc, _) = import("numbers");
    let (json, _) = export(&doc).unwrap();
    assert_eq!(
        import_cfn_template(&json).unwrap().document,
        doc,
        "\n{json}"
    );
}

#[test]
fn an_unknown_intrinsic_comes_back_in_its_original_shape() {
    // 解釈できなかった `Fn::*` を組み立て直さない（docs/17 §4）
    let inner = CfnValue::Map(
        [(
            "Fn::Join".to_string(),
            CfnValue::List(vec![
                CfnValue::Str("-".into()),
                CfnValue::List(vec![CfnValue::Str("a".into())]),
            ]),
        )]
        .into_iter()
        .collect(),
    );
    let v = cfn_to_value(&CfnValue::Expr(Box::new(CfnExpr::Other(inner))), "t").unwrap();
    assert_eq!(v, serde_json::json!({"Fn::Join": ["-", ["a"]]}));
}

#[test]
fn a_sub_without_variables_does_not_grow_an_empty_table() {
    // `{"Fn::Sub": "..."}` を `["...", {}]` にすると形が変わる
    let plain = cfn_to_value(
        &CfnValue::Expr(Box::new(CfnExpr::Sub {
            template: "${A}".into(),
            vars: Default::default(),
        })),
        "t",
    )
    .unwrap();
    assert_eq!(plain, serde_json::json!({"Fn::Sub": "${A}"}));

    let with_vars = cfn_to_value(
        &CfnValue::Expr(Box::new(CfnExpr::Sub {
            template: "${A}".into(),
            vars: [("A".to_string(), CfnValue::Str("x".into()))]
                .into_iter()
                .collect(),
        })),
        "t",
    )
    .unwrap();
    assert_eq!(
        with_vars,
        serde_json::json!({"Fn::Sub": ["${A}", {"A": "x"}]})
    );
}

#[test]
fn a_get_att_is_written_in_the_array_form() {
    // 取り込みは `"A.B"` の短縮形も受けるが、どちらだったかは持っていない。
    // docs/17 §3 は参照式を構造として比較するので、正規形をひとつ決める
    let v = cfn_to_value(
        &CfnValue::Expr(Box::new(CfnExpr::GetAtt {
            logical_id: id("Queue1"),
            attribute: "Arn".into(),
        })),
        "t",
    )
    .unwrap();
    assert_eq!(v, serde_json::json!({"Fn::GetAtt": ["Queue1", "Arn"]}));

    // 短縮形で取り込んだものも、書き出し→取り込みで同じ器になる
    let short = import_cfn_template(
        r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue"},
            "F":{"Type":"AWS::Lambda::Function","Properties":{"Role":{"Fn::GetAtt":"Q.Arn"}}}}}"#,
    )
    .unwrap()
    .document;
    let (json, _) = export(&short).unwrap();
    assert_eq!(import_cfn_template(&json).unwrap().document, short);
}

#[test]
fn a_parameter_reference_is_written_back_unresolved() {
    // 物理IDへ解決しない（docs/17 §3・§5）
    let v = cfn_to_value(
        &CfnValue::Expr(Box::new(CfnExpr::Ref(
            RefName::parse("AWS::AccountId").unwrap(),
        ))),
        "t",
    )
    .unwrap();
    assert_eq!(v, serde_json::json!({"Ref": "AWS::AccountId"}));
}

// =============================================================================
// readOnly は出さない（docs/17 §2）
// =============================================================================

#[test]
fn a_read_only_property_is_left_out_and_reported() {
    // 実ID・ARN・状態は入力ではない。書き戻すとテンプレートが壊れる。
    // 黙って落とさない——契約であっても報告する（docs/17 §7）
    let read_only = ledger::all()
        .iter()
        .find(|d| d.flags.read_only)
        .expect("台帳に readOnly が61行ある");

    let mut bag = PropertyBag::new();
    bag.insert(read_only.name.to_string(), CfnValue::Str("arn:...".into()));
    bag.insert("KeepMe".to_string(), CfnValue::Str("x".into()));
    let mut doc = IaCDocument::new(ImportSource::LiveAccount {
        region: "ap-northeast-1".into(),
    });
    doc.resources
        .insert(
            id("R"),
            IaCResource::with_properties(read_only.cfn_type, bag),
        )
        .unwrap();

    let (json, report) = export(&doc).unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let props = &v["Resources"]["R"]["Properties"];
    assert!(
        props.get(read_only.name).is_none(),
        "{} を書き戻した:\n{json}",
        read_only.name
    );
    assert_eq!(props["KeepMe"], serde_json::json!("x"), "巻き添えで消えた");
    assert_eq!(report.read_only_omitted.len(), 1);
    assert_eq!(report.read_only_omitted[0].property, read_only.name);
    assert!(
        !report.is_complete(),
        "出さなかったのに「完全」と言っている"
    );
}

#[test]
fn the_schema_flag_and_our_judgement_agree_on_read_only() {
    // 書き出しはスキーマの `read_only` を見る。台帳の `State::ImportOnly` はこちらの判断で、
    // 2つがずれたら「持っているのに出さない」か「出すべきでないものを出す」のどちらかが起きる
    let mut disagree = Vec::new();
    for d in ledger::all() {
        if d.flags.read_only != (d.state == iac_core::State::ImportOnly) {
            disagree.push((d.cfn_type, d.name, d.flags.read_only, d.state));
        }
    }
    assert!(disagree.is_empty(), "{disagree:?}");
    // 件数は、気付かないうちに増減していないかを見る補助（本命は上の `disagree`。ElastiCache の
    // `Port` を同名の子 `/properties/RedisEndpoint/Port` に釣られて ImportOnly にしていたのを、
    // `disagree` が実際に捕まえた）。数を合わせるだけの更新にしない——型を足したなら増えて当然、
    // それ以外で動いたら理由を確かめる（AWS 側のスキーマ更新で増えたこともある）
    assert_eq!(
        ledger::all().iter().filter(|d| d.flags.read_only).count(),
        143,
        "readOnly の件数が変わった（docs/17 §2 の前提）"
    );
}

// =============================================================================
// 止める境界
// =============================================================================

#[test]
fn a_template_only_export_needs_no_bindings() {
    // 対応表が無いのだから食い違いようがない。ここで対応表を要求すると、
    // 取り込んだテンプレートをそのまま書き戻すことすらできなくなる
    for name in CLEAN {
        let (doc, _) = import(name);
        assert!(export(&doc).is_ok(), "{name}");
    }
}

#[test]
fn a_game_state_export_stops_on_a_dangling_binding() {
    // 盤面が指すリソースが正本に無い＝盤面が嘘をついている。
    // そのまま書き出すと、プレイヤーが見ていたものと違うテンプレートが出る
    let (doc, _) = import("minimal");
    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![id("NotHere")]).unwrap();

    let err = export_cfn_template(
        &doc,
        ExportSource::GameState(&bindings),
        &ImportReport::default(),
    )
    .expect_err("止まっていない");
    let ExportError::BlockedByDanglingBinding { problems } = err else {
        panic!("理由が違う: {err}");
    };
    assert_eq!(
        problems,
        [IntegrityProblem::DanglingBinding {
            node: NodeId(1),
            id: id("NotHere"),
        }]
    );
}

#[test]
fn a_game_state_export_does_not_stop_on_an_unplaced_resource() {
    // 未配置は正常な状態（docs/17 §9-1）。Listener も TargetGroup も盤面に置かないし、
    // SNS のように盤面に無いサービスもある。ここで止めると、実物に近い構成ほど書き出せなくなる
    let (doc, _) = import("refs");
    let first = doc.resources.iter().next().map(|(k, _)| k.clone()).unwrap();
    assert!(
        doc.resources.len() > 1,
        "1つでも結ばずに残るリソースが要る fixture"
    );

    let mut bindings = NodeBindings::new();
    bindings.bind(NodeId(1), vec![first]).unwrap();

    assert!(
        export_cfn_template(
            &doc,
            ExportSource::GameState(&bindings),
            &ImportReport::default()
        )
        .is_ok(),
        "未配置で止まった"
    );
}

#[test]
fn an_empty_binding_table_is_still_checked() {
    // 対応表が空でも `GameState` として通す。`TemplateOnly` と同じ結果になるが、
    // 入口を分けてあること自体が「渡し忘れ」を型で潰している
    let (doc, _) = import("minimal");
    let empty = NodeBindings::new();
    assert!(
        export_cfn_template(
            &doc,
            ExportSource::GameState(&empty),
            &ImportReport::default()
        )
        .is_ok()
    );
}

#[test]
fn a_document_that_lost_a_secret_cannot_be_exported() {
    // T1 不成立の例（docs/17 §3.2）。本文を捨てた以上、出力は入力と一致しない。
    // 黙って出すと「欠けた IaC」が本物として扱われる
    for name in WITH_SECRETS {
        let (doc, report) = import(name);
        assert!(report.blocks_export(), "{name}: 秘密を落としていない");

        let err = export_cfn_template(&doc, ExportSource::TemplateOnly, &report)
            .expect_err(&format!("{name}: 止まっていない"));
        let ExportError::BlockedBySecretLoss { losses } = err else {
            panic!("{name}: 理由が違う: {err}");
        };
        // 何を失ったかを添えて止める。「書き出せません」だけでは、元テンプレートを読み直すべきか
        // 値を入れ直すべきか分からない
        assert_eq!(losses, report.secrets_dropped, "{name}");
        assert!(!losses.is_empty(), "{name}");
    }
}

#[test]
fn the_secret_gate_applies_to_the_game_state_path_too() {
    // 入口が2つあるので、片方だけ番人を置くと抜け道になる
    let (doc, report) = import("secret");
    for source in [
        ExportSource::TemplateOnly,
        ExportSource::GameState(&NodeBindings::new()),
    ] {
        let err = export_cfn_template(&doc, source, &report).expect_err("止まっていない");
        assert!(
            matches!(err, ExportError::BlockedBySecretLoss { .. }),
            "{err}"
        );
    }
}

#[test]
fn a_resources_key_in_the_envelope_is_refused() {
    // 正本と二重になる。どちらを出すか黙って選ばない
    let mut doc = IaCDocument::new(ImportSource::InGame);
    doc.other_sections
        .insert("Resources".to_string(), CfnValue::Map(Default::default()));
    assert_eq!(
        export(&doc).unwrap_err(),
        ExportError::ReservedSection {
            key: "Resources".into()
        }
    );
}

#[test]
fn a_reserved_attribute_on_a_resource_is_refused() {
    // 正本側の値を黙って上書きさせない。`Type` を入れればリソース型が差し替わり、`Properties` を
    // 入れれば `readOnly` の除外も秘密の扱いも素通りする。取り込み経路では混入しないが、
    // セーブ復元やゲーム内作成では作れてしまう
    for key in ["Type", "Properties", "DependsOn"] {
        let mut res = IaCResource::with_properties("AWS::SQS::Queue", {
            let mut bag = PropertyBag::new();
            bag.insert("QueueName".to_string(), CfnValue::Str("real".into()));
            bag
        });
        res.other_attributes
            .insert(key.to_string(), CfnValue::Str("なりすまし".into()));
        let mut doc = IaCDocument::new(ImportSource::InGame);
        doc.resources.insert(id("Q"), res).unwrap();

        assert_eq!(
            export(&doc).unwrap_err(),
            ExportError::ReservedAttribute {
                logical_id: id("Q"),
                key: key.to_string(),
            },
            "{key} が素通りした"
        );
    }
}

#[test]
fn a_reserved_attribute_is_refused_even_when_it_would_not_overwrite() {
    // `Properties` が未指定なら上書きは起きないが、二重に持っていること自体が誤り。
    // 「上書きされる並びのときだけ止める」形にすると、正本が空かどうかで通ったり通らなかったりする
    let mut res = IaCResource::new("AWS::SQS::Queue");
    assert!(res.props().is_none(), "Properties は未指定である前提");
    res.other_attributes
        .insert("Properties".to_string(), CfnValue::Map(Default::default()));
    let mut doc = IaCDocument::new(ImportSource::InGame);
    doc.resources.insert(id("Q"), res).unwrap();

    assert!(matches!(
        export(&doc).unwrap_err(),
        ExportError::ReservedAttribute { .. }
    ));
}

#[test]
fn the_import_side_takes_the_same_three_keys_apart() {
    // 両側で同じ3つでなければならない。取り込みが取り分けるキーが減ると、
    // 減ったぶんが `other_attributes` に落ちて、書き出しの上書き経路になる
    let doc = import_cfn_template(
        r#"{"Resources":{"Q":{"Type":"AWS::SQS::Queue","Properties":{"QueueName":"x"},
            "DependsOn":"P","Metadata":{"m":1}},"P":{"Type":"AWS::SQS::Queue"}}}"#,
    )
    .unwrap()
    .document;
    let q = doc.resources.get(&id("Q")).unwrap();

    for key in RESERVED_ATTRIBUTES {
        assert!(
            !q.other_attributes.contains_key(key),
            "{key} が other_attributes に落ちている（書き出しで上書きの入口になる）"
        );
    }
    // 取り分けた先に実際に入っていることも見る（3つとも空振りしていない）
    assert_eq!(q.cfn_type, "AWS::SQS::Queue");
    assert!(q.props().is_some());
    assert_eq!(q.depends_on, DependsOn::One("P".into()));
    // 予約でない属性は `other_attributes` に残る
    assert!(q.other_attributes.contains_key("Metadata"));
    // そして往復する
    let (json, _) = export(&doc).unwrap();
    assert_eq!(import_cfn_template(&json).unwrap().document, doc);
}

#[test]
fn an_empty_document_still_writes_the_resources_section() {
    // `Resources` は CFn で唯一の必須セクション。出さないと取り込み直せない
    let doc = IaCDocument::new(ImportSource::InGame);
    let (json, _) = export(&doc).unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["Resources"], serde_json::json!({}));
    assert!(
        import_cfn_template(&json).is_ok(),
        "取り込み直せない:\n{json}"
    );
}

// =============================================================================
// VPC の中へ置いた RDS が、書き出した字面に出る（docs/52 §10）
// =============================================================================

/// 置いてから書き出すまでを1本で見る（docs/52 段3の受入条件）。
///
/// 正本に入っていることは `author` 側の番人が見ているが、`GameState` の突き合わせを通り
/// JSON の字面になるまでは見ていない。Group はどのノードにも結ばれていないので、
/// 突き合わせ（`check_integrity`）が「持ち主のいないリソース」として弾けば、置けたのに書き出せない。
#[test]
fn a_database_placed_in_a_vpc_reaches_the_written_template() {
    use game_app::iac::author::{GROUP_DESCRIPTION, Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use sim_core::catalog::ServiceRef;

    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();
    let subnets = vec![
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    let placed = place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Group {
            existing: None,
            subnets: &subnets,
        },
        &Default::default(),
    )
    .expect("置ける");
    let db = placed.logical_id;

    // 盤面と突き合わせて書き出す（画面が通る経路）——`TemplateOnly` ではない
    let out = export_cfn_template(
        doc.as_ref().expect("正本"),
        ExportSource::GameState(&bindings),
        &ImportReport::default(),
    )
    .expect("書き出せない（結ばれていない Group で止まっていないか？）");
    let v: serde_json::Value = serde_json::from_str(&out.json).expect("JSON");

    // RDS は Group を `Ref` で指す——生の文字列に潰れていない
    let name = &v["Resources"][db.to_string()]["Properties"]["DBSubnetGroupName"];
    let group_id = name["Ref"]
        .as_str()
        .expect("`Ref` ではない: {name}")
        .to_string();

    // 指した先が同じテンプレートの中に在る
    let group = &v["Resources"][&group_id];
    assert_eq!(
        group["Type"], "AWS::RDS::DBSubnetGroup",
        "指した先が Group ではない:\n{}",
        out.json
    );
    // 選んだ Subnet が2つとも入る
    let ids = group["Properties"]["SubnetIds"]
        .as_array()
        .expect("SubnetIds が配列でない");
    assert_eq!(ids.len(), 2, "選んだ数と違う: {ids:?}");
    // 説明は固定文——利用者に文言を考えさせない（docs/52 §3.3.1）
    assert_eq!(
        group["Properties"]["DBSubnetGroupDescription"], GROUP_DESCRIPTION,
        "説明の固定文が変わった"
    );

    // 宙に浮いた参照として報告されない——Group は正本に在る
    assert!(
        !out.report.dangling_references.iter().any(|d| d.from == db),
        "RDS の参照が宙に浮いていると報告された: {:?}",
        out.report.dangling_references
    );
    // 取り込み直せる（往復の入口に戻れる）
    assert!(
        import_cfn_template(&out.json).is_ok(),
        "書き出したものを取り込み直せない:\n{}",
        out.json
    );
}

// =============================================================================
// VPC の中へ置いた Lambda が、書き出した字面に出る（docs/53）
// =============================================================================

/// RDS と同じ道に乗るが、書き先の形が違う（docs/53 §3）。
///
/// 見るのは3つ——入れ子になっていること／Subnet と Security Group が両方入っていること／
/// 付属リソースを1つも作っていないこと。`VpcConfig` は共有できない器なので、別リソースにすると
/// 「誰のものでもない `VpcConfig`」が正本に浮く。
#[test]
fn a_function_placed_in_a_vpc_reaches_the_written_template() {
    use game_app::iac::author::{Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use sim_core::catalog::ServiceRef;

    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();
    let subnets = vec![
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    let sgs = vec![LogicalId::parse("Sg1").unwrap()];
    let placed = place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("lambda", "default"),
        (5, 5),
        None,
        Into::Nested {
            subnets: &subnets,
            security_groups: &sgs,
        },
        &Default::default(),
    )
    .expect("置ける");
    let func = placed.logical_id;

    // 付属リソースを作らない——正本は主リソース1件だけ
    assert_eq!(
        doc.as_ref().expect("正本").resources.len(),
        1,
        "`VpcConfig` のために別リソースを作っている"
    );

    let out = export_cfn_template(
        doc.as_ref().expect("正本"),
        ExportSource::GameState(&bindings),
        &ImportReport::default(),
    )
    .expect("書き出せない");
    let v: serde_json::Value = serde_json::from_str(&out.json).expect("JSON");
    let cfg = &v["Resources"][func.to_string()]["Properties"]["VpcConfig"];

    // 入れ子になっている——平らに潰れていない
    assert!(
        cfg.is_object(),
        "`VpcConfig` が入れ子になっていない:\n{}",
        out.json
    );
    // Subnet が2つとも `Ref` で入る
    let subnet_ids = cfg["SubnetIds"].as_array().expect("SubnetIds が配列でない");
    assert_eq!(subnet_ids.len(), 2, "選んだ数と違う: {subnet_ids:?}");
    assert_eq!(subnet_ids[0]["Ref"], "SubnetA", "`Ref` ではない");
    // Security Group も入る——片方だけの `VpcConfig` は実物にならない
    let sg_ids = cfg["SecurityGroupIds"]
        .as_array()
        .expect("SecurityGroupIds が無い（Subnet だけの VpcConfig は成立しない）");
    assert_eq!(sg_ids.len(), 1, "{sg_ids:?}");
    assert_eq!(sg_ids[0]["Ref"], "Sg1", "`Ref` ではない");

    // 取り込み直せる（往復の入口に戻れる）
    assert!(
        import_cfn_template(&out.json).is_ok(),
        "書き出したものを取り込み直せない:\n{}",
        out.json
    );
}

/// Fargate は2段の入れ子へ書く（docs/62）。
///
/// `NetworkConfiguration.AwsvpcConfiguration.Subnets` は2段——1段で潰すと
/// `NetworkConfiguration.Subnets` になり、実物では通らない。
///
/// 受入は「枠内に残ること」ではない（2026-08-27 利用者判断）——正本へ正しい入れ子が書かれ、
/// 往復しても VPC 直下で安定すること。所属表示は要素数で変えない（`enclosure` 側の番人が見る）。
#[test]
fn a_task_placed_in_a_vpc_writes_the_two_level_nest() {
    use game_app::iac::author::{Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use sim_core::catalog::ServiceRef;

    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();
    // わざと1つだけ——要素数で表示が変わらないことも併せて確かめる
    let subnets = vec![LogicalId::parse("SubnetA").unwrap()];
    let sgs = vec![LogicalId::parse("Sg1").unwrap()];
    let placed = place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("fargate", "default"),
        (5, 5),
        None,
        Into::Nested {
            subnets: &subnets,
            security_groups: &sgs,
        },
        &Default::default(),
    )
    .expect("⚠️ **Fargate が Subnet へ置けない**（docs/62 の不具合）");
    let svc = placed.logical_id;

    // 付属リソースを作らない——入れ子は共有できる器ではない
    assert_eq!(
        doc.as_ref().expect("正本").resources.len(),
        1,
        "入れ子のために別リソースを作っている"
    );

    let out = export_cfn_template(
        doc.as_ref().expect("正本"),
        ExportSource::GameState(&bindings),
        &ImportReport::default(),
    )
    .expect("書き出せない");
    let v: serde_json::Value = serde_json::from_str(&out.json).expect("JSON");
    let props = &v["Resources"][svc.to_string()]["Properties"];

    // 2段になっている——`NetworkConfiguration.Subnets` へ潰れていない
    assert!(
        props["NetworkConfiguration"]["Subnets"].is_null(),
        "⚠️ **入れ子が1段に潰れている**（`AwsvpcConfiguration` が無い）:\n{}",
        out.json
    );
    let cfg = &props["NetworkConfiguration"]["AwsvpcConfiguration"];
    assert!(
        cfg.is_object(),
        "⚠️ **`AwsvpcConfiguration` が無い**（綴りも見ること——`v` は小文字）:\n{}",
        out.json
    );
    // Lambda とはプロパティ名が違う——`SubnetIds` ではなく `Subnets`
    let picked = cfg["Subnets"].as_array().expect("`Subnets` が配列でない");
    assert_eq!(picked.len(), 1, "選んだ数と違う: {picked:?}");
    assert_eq!(
        picked[0]["Ref"], "SubnetA",
        "`Ref` ではない（囲いの親子が切れる）"
    );
    let sg = cfg["SecurityGroups"]
        .as_array()
        .expect("`SecurityGroups` が無い（Subnet だけの awsvpc は成立しない）");
    assert_eq!(sg.len(), 1, "{sg:?}");
    assert_eq!(sg[0]["Ref"], "Sg1", "`Ref` ではない");

    // 往復しても壊れない——取り込み直した正本でも同じ入れ子
    let back = import_cfn_template(&out.json)
        .expect("書き出したものを取り込み直せない")
        .document;
    let again = back.resources.get(&svc).expect("取り込み直すと消えている");
    let bag = again.props().expect("`Properties` が落ちている");
    let CfnValue::Map(outer) = bag.get("NetworkConfiguration").expect("外側が無い") else {
        panic!("外側が入れ子でない");
    };
    let CfnValue::Map(inner) = outer.get("AwsvpcConfiguration").expect("内側が無い") else {
        panic!("内側が入れ子でない");
    };
    assert!(
        matches!(inner.get("Subnets"), Some(CfnValue::List(l)) if l.len() == 1),
        "⚠️ **往復で `Subnets` が壊れた**: {inner:?}"
    );

    // 取り込み直しても VPC 直下のまま——1件でも枠へ入れない
    assert_eq!(
        iac_core::enclosure::subnet_of(&back.resources, &svc),
        None,
        "⚠️ **要素が1つのときだけ Subnet の所属として読んでいる**"
    );
}

/// 成立しない `Nested` は、置くことごと断る（docs/53 §3.5）。
///
/// 「`VpcConfig` を書かずに置く」と、利用者は「VPC の中へ入れる」を選んだのに、黙って VPC の外の
/// Lambda に化ける。見るのは「断ったこと」ではなく「何も動いていないこと」——盤面・正本・
/// 対応表・採番の4つすべて（`prepare` が副作用を持たない前提）。
#[test]
fn a_nested_placement_that_cannot_be_written_is_refused_outright() {
    use game_app::iac::author::{AuthorError, Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use iac_core::subnet_move::NestedProblem;
    use sim_core::catalog::ServiceRef;

    let many_subnets: Vec<LogicalId> = (0..17)
        .map(|i| LogicalId::parse(&format!("Subnet{i}")).unwrap())
        .collect();
    let many_sgs: Vec<LogicalId> = (0..6)
        .map(|i| LogicalId::parse(&format!("Sg{i}")).unwrap())
        .collect();
    let ok_subnets = &many_subnets[..16];
    let ok_sgs = &many_sgs[..5];

    for (subnets, sgs, want, what) in [
        (&[][..], ok_sgs, NestedProblem::NoSubnet, "Subnet が空"),
        (
            ok_subnets,
            &[][..],
            NestedProblem::NoSecurityGroup,
            "Security Group が空",
        ),
        (&[][..], &[][..], NestedProblem::NoSubnet, "両方とも空"),
        (
            &many_subnets[..],
            ok_sgs,
            NestedProblem::TooManySubnets {
                picked: 17,
                max: 16,
            },
            "Subnet が 17",
        ),
        (
            ok_subnets,
            &many_sgs[..],
            NestedProblem::TooManySecurityGroups { picked: 6, max: 5 },
            "Security Group が 6",
        ),
    ] {
        let mut city = CityGraph::default();
        let mut doc: Option<IaCDocument> = None;
        let mut bindings = NodeBindings::new();
        // 対応表も控える——`bind` は盤面ノードができた後に走るので、断りが甘いと
        // ここだけ先に増える形がありうる。
        let before_bindings = bindings.clone();
        let mut allocator = LogicalIdAllocator::new();
        let before_serial = allocator.next_serial();

        let err = place(
            &mut city,
            &mut doc,
            &mut bindings,
            &mut allocator,
            ServiceRef::new("lambda", "default"),
            (5, 5),
            None,
            Into::Nested {
                subnets,
                security_groups: sgs,
            },
            &Default::default(),
        )
        .expect_err(&format!(
            "{what}: 置けてしまった（VPC の外の Lambda に化ける）"
        ));

        // 理由が名指しされる——画面へそのまま出る字
        assert_eq!(
            err,
            AuthorError::NestedNotPossible { problem: want },
            "{what}: 断る理由が違う"
        );
        assert!(
            !err.to_string().is_empty(),
            "{what}: 画面に出す字が空（押しても何も起きないように見える）"
        );

        // 4つとも動いていない（§1.7）
        assert!(city.graph.nodes().is_empty(), "{what}: 盤面に建物が残った");
        assert!(doc.is_none(), "{what}: 正本ができてしまった");
        assert_eq!(bindings, before_bindings, "{what}: 対応表が変わった");
        assert_eq!(
            allocator.next_serial(),
            before_serial,
            "{what}: 採番だけ進んだ"
        );
    }
}

/// ちょうど上限（16 / 5）は通る（docs/53 §3.4）。
///
/// 「超えたら断る」だけを見ていると、上限ちょうども断る退行に気付けない——境界の内側を別に押さえる。
#[test]
fn a_nested_placement_at_the_exact_limit_still_goes_through() {
    use game_app::iac::author::{Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use sim_core::catalog::ServiceRef;

    let subnets: Vec<LogicalId> = (0..16)
        .map(|i| LogicalId::parse(&format!("Subnet{i}")).unwrap())
        .collect();
    let sgs: Vec<LogicalId> = (0..5)
        .map(|i| LogicalId::parse(&format!("Sg{i}")).unwrap())
        .collect();

    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();
    let placed = place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("lambda", "default"),
        (5, 5),
        None,
        Into::Nested {
            subnets: &subnets,
            security_groups: &sgs,
        },
        &Default::default(),
    )
    .expect("ちょうど上限なのに断られた");

    let func = placed.logical_id;
    let cfg = doc
        .as_ref()
        .expect("正本")
        .resources
        .get(&func)
        .expect("Lambda")
        .props()
        .and_then(|p| p.get("VpcConfig"))
        .expect("ちょうど上限なのに `VpcConfig` が無い");
    let iac_core::cfn::CfnValue::Map(inner) = cfg else {
        panic!("入れ子ではない: {cfg:?}")
    };
    let Some(iac_core::cfn::CfnValue::List(ids)) = inner.get("SubnetIds") else {
        panic!("SubnetIds が配列でない")
    };
    assert_eq!(ids.len(), 16, "選んだ数と違う");
}

/// `Nested` で来た `ViaGroup` の型も断る（呼び違いを黙って通さない）。
///
/// RDS は `VpcConfig` を持たない型なので書けないのは正しいが、置けてしまうのは誤り。
#[test]
fn a_nested_placement_on_a_type_that_writes_through_a_group_is_refused() {
    use game_app::iac::author::{AuthorError, Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use iac_core::subnet_move::NestedProblem;
    use sim_core::catalog::ServiceRef;

    let subnets = [LogicalId::parse("SubnetA").unwrap()];
    let sgs = [LogicalId::parse("Sg1").unwrap()];
    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();

    let err = place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        // RDS は `ViaGroup`——`VpcConfig` を持たない
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Nested {
            subnets: &subnets,
            security_groups: &sgs,
        },
        &Default::default(),
    )
    .expect_err("書けない形なのに置けてしまった");
    assert_eq!(
        err,
        AuthorError::NestedNotPossible {
            problem: NestedProblem::NotNested
        }
    );
    assert!(city.graph.nodes().is_empty(), "盤面に建物が残った");
    assert!(doc.is_none(), "正本ができてしまった");
}

/// 成立しない `Group` も、置くことごと断る（docs/53 §3.6）。
///
/// `Nested` と同じ API 境界の穴——窓から届かないことは、防御しない理由にならない
/// （「Group に入れる」と選んだのに、何も書かれていない VPC の外の建物が建つ）。
/// 見るのは4状態が不変であること（`Nested` 側と同じ）。
#[test]
fn a_group_placement_that_cannot_be_written_is_refused_outright() {
    use game_app::iac::author::{AuthorError, Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use iac_core::subnet_move::GroupProblem;
    use sim_core::catalog::ServiceRef;

    let subnets = [LogicalId::parse("SubnetA").unwrap()];
    let ghost = LogicalId::parse("NoSuchGroup").unwrap();
    let bucket = LogicalId::parse("Bucket1").unwrap();

    // 既に S3 が1件在る正本——「指した先が Group でない」を作るため
    let with_bucket = || {
        let mut doc = IaCDocument::new(ImportSource::InGame);
        doc.resources
            .insert(bucket.clone(), IaCResource::new("AWS::S3::Bucket"))
            .unwrap();
        Some(doc)
    };

    #[allow(clippy::type_complexity)]
    let cases: Vec<(
        &str,
        &str,
        Option<IaCDocument>,
        Option<&LogicalId>,
        &[LogicalId],
        GroupProblem,
    )> = vec![
        // 新規なのに Subnet が0件——空の `SubnetIds` を持つ Group を作らない
        (
            "新規なのに Subnet が0件",
            "rds",
            None,
            None,
            &[][..],
            GroupProblem::NoSubnet,
        ),
        // 指した既存の Group が正本に無い——宙に浮いた `Ref` を書かない
        (
            "既存が正本に無い",
            "rds",
            None,
            Some(&ghost),
            &[][..],
            GroupProblem::ExistingMissing { id: ghost.clone() },
        ),
        // 指した先が Group でない——別の型を名前で参照させない
        (
            "既存の型が違う",
            "rds",
            with_bucket(),
            Some(&bucket),
            &[][..],
            GroupProblem::ExistingWrongType {
                id: bucket.clone(),
                got: "AWS::S3::Bucket".to_string(),
            },
        ),
        // Group 経由で書かない型に `Into::Group`（呼び違い）——最後に置く: 検めを外すと
        // `place_properties` の `debug_assert` が先に鳴るので、自前の assert で落ちるものを先に見せる。
        (
            "Group で書かない型",
            "lambda",
            None,
            None,
            &subnets[..],
            GroupProblem::NotViaGroup,
        ),
    ];

    for (what, service, doc_before, existing, subnets, want) in cases {
        let mut city = CityGraph::default();
        let mut doc = doc_before;
        let before_doc = doc.clone();
        let mut bindings = NodeBindings::new();
        // 対応表も控える（`Nested` 側と同じ）
        let before_bindings = bindings.clone();
        let mut allocator = LogicalIdAllocator::new();
        let before_serial = allocator.next_serial();

        let err = place(
            &mut city,
            &mut doc,
            &mut bindings,
            &mut allocator,
            ServiceRef::new(
                service,
                if service == "rds" {
                    "db.t3.small"
                } else {
                    "default"
                },
            ),
            (5, 5),
            None,
            Into::Group { existing, subnets },
            &Default::default(),
        )
        .expect_err(&format!(
            "{what}: 置けてしまった（何も書かれない建物が建つ）"
        ));

        assert_eq!(
            err,
            AuthorError::GroupNotPossible { problem: want },
            "{what}: 断る理由が違う"
        );
        assert!(!err.to_string().is_empty(), "{what}: 画面に出す字が空");

        // 4つとも動いていない（§1.7）
        assert!(city.graph.nodes().is_empty(), "{what}: 盤面に建物が残った");
        assert_eq!(doc, before_doc, "{what}: 正本が変わった");
        assert_eq!(bindings, before_bindings, "{what}: 対応表が変わった");
        assert_eq!(
            allocator.next_serial(),
            before_serial,
            "{what}: 採番だけ進んだ"
        );
    }
}

/// 既存の Group を指したときは、Subnet 0件でも通る（docs/52 §3.1・docs/53 §3.6）。
///
/// 断ると2台目が置けなくなる——既に在る Group を共有するだけで、新しく作らないのだから
/// Subnet は要らない。「0件は常に誤り」と畳まない。
#[test]
fn sharing_an_existing_group_needs_no_subnets() {
    use game_app::iac::author::{Into, place};
    use game_app::play::design::city::CityGraph;
    use iac_core::LogicalIdAllocator;
    use sim_core::catalog::ServiceRef;

    let mut city = CityGraph::default();
    let mut doc: Option<IaCDocument> = None;
    let mut bindings = NodeBindings::new();
    let mut allocator = LogicalIdAllocator::new();
    let subnets = [
        LogicalId::parse("SubnetA").unwrap(),
        LogicalId::parse("SubnetB").unwrap(),
    ];
    // 1台目が Group を作る
    place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (5, 5),
        None,
        Into::Group {
            existing: None,
            subnets: &subnets,
        },
        &Default::default(),
    )
    .expect("1台目");
    let group = doc
        .as_ref()
        .expect("正本")
        .resources
        .iter()
        .find(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
        .map(|(i, _)| i.clone())
        .expect("Group");

    // 2台目は Subnet を1つも渡さない——それが正しい呼び方
    place(
        &mut city,
        &mut doc,
        &mut bindings,
        &mut allocator,
        ServiceRef::new("rds", "db.t3.small"),
        (6, 5),
        None,
        Into::Group {
            existing: Some(&group),
            subnets: &[],
        },
        &Default::default(),
    )
    .expect("既存を共有するのに Subnet を求められた");
}

// =============================================================================
// どれか1つが要る組（CFn の「Required: Conditional」・docs/69 e02）
// =============================================================================

/// EC2 を1つだけ持つ正本を、テンプレート単体として事前検査する。
fn missing_for_instance(bag: Option<PropertyBag>) -> Vec<String> {
    let mut doc = IaCDocument::new(ImportSource::InGame);
    let res = match bag {
        Some(bag) => IaCResource::with_properties("AWS::EC2::Instance", bag),
        None => IaCResource::new("AWS::EC2::Instance"),
    };
    doc.resources.insert(id("Web"), res).unwrap();
    game_app::iac::export::preflight(&doc, ExportSource::TemplateOnly, &ImportReport::default())
        .expect("止まらない")
        .missing_required
        .into_iter()
        .map(|m| m.property)
        .collect()
}

/// `ImageId` も Launch Template も無い EC2 は、そのままでは起動できない——警告する。
///
/// `ImageId` を一律の必須にはしない（docs/69 §5.1）——Launch Template からも指定できる。
#[test]
fn an_instance_with_neither_an_image_nor_a_launch_template_is_warned() {
    let missing = missing_for_instance(None);
    assert!(
        missing.iter().any(|m| m == "ImageId|LaunchTemplate"),
        "どれか1つが要る組が挙がっていない: {missing:?}"
    );
}

/// Launch Template があれば `ImageId` が無くても警告しない（誤警告しない）。
#[test]
fn a_launch_template_satisfies_the_image_requirement() {
    let mut bag = PropertyBag::new();
    bag.insert(
        "LaunchTemplate".to_string(),
        CfnValue::Str("lt-placeholder-for-the-test".into()),
    );
    let missing = missing_for_instance(Some(bag));
    assert!(
        !missing.iter().any(|m| m.contains("ImageId")),
        "Launch Template があるのに ImageId を求めている: {missing:?}"
    );
}

/// どれか1つが要る組は、空のリソースで必ず警告される（docs/69 の e03・e05・e07・e13）。
///
/// 組を試験に写さない——台帳（`required_groups`）から回す。組を足せば試験も自動で広がる。
#[test]
fn every_any_of_group_is_warned_on_an_empty_resource() {
    let types: std::collections::BTreeSet<&str> =
        ledger::all().iter().map(|d| d.cfn_type).collect();
    let mut seen = 0;
    for cfn_type in types {
        for group in ledger::required_groups(cfn_type) {
            if group.len() < 2 {
                continue;
            }
            seen += 1;
            let mut doc = IaCDocument::new(ImportSource::InGame);
            doc.resources
                .insert(id("R"), IaCResource::new(cfn_type))
                .unwrap();
            let report = game_app::iac::export::preflight(
                &doc,
                ExportSource::TemplateOnly,
                &ImportReport::default(),
            )
            .expect("止まらない");
            let want = group.join("|");
            assert!(
                report.missing_required.iter().any(|m| m.property == want),
                "{cfn_type}: 組 {want} が警告されていない"
            );
            assert!(
                report
                    .activation_warnings()
                    .iter()
                    .any(|w| w.contains("どれか1つ")),
                "{cfn_type}: 画面の文が「どれか1つ」と読めない"
            );
        }
    }
    // 0組のまま緑にしない
    assert!(seen >= 5, "どれか1つの組が {seen} 組しか見つからない");
}

// =============================================================================
// AWS が受け付けない値（docs/69 e14・SG の説明の文字種）
// =============================================================================

/// SG を1つだけ持つ正本を事前検査する。
fn sg_report(description: CfnValue) -> game_app::iac::export::ExportReport {
    let mut bag = PropertyBag::new();
    bag.insert("GroupDescription".to_string(), description);
    let mut doc = IaCDocument::new(ImportSource::InGame);
    doc.resources
        .insert(
            id("AppSg"),
            IaCResource::with_properties("AWS::EC2::SecurityGroup", bag),
        )
        .unwrap();
    game_app::iac::export::preflight(&doc, ExportSource::TemplateOnly, &ImportReport::default())
        .expect("止まらない")
}

/// 日本語の説明は AWS が受け付けない——警告する（止めない）。
#[test]
fn a_security_group_description_outside_the_allowed_characters_is_warned() {
    let report = sg_report(CfnValue::Str("アプリ用".into()));
    assert!(
        report
            .invalid_values
            .iter()
            .any(|v| v.logical_id.to_string() == "AppSg" && v.property == "GroupDescription"),
        "文字種の警告が無い: {:?}",
        report.invalid_values
    );
    assert!(
        report.blocks_activation(),
        "有効化できない扱いになっていない"
    );
}

/// 許可文字だけの説明は警告しない（誤警告しない）。種まきの既定値も含む。
#[test]
fn an_allowed_security_group_description_is_not_warned() {
    for ok in [
        "Created by game_app",
        "web (443) #1: a-b_c.d/e,f@g[h]+i=j&k;l{m}!n$o*",
    ] {
        let report = sg_report(CfnValue::Str(ok.into()));
        assert!(report.invalid_values.is_empty(), "{ok:?} を誤って警告した");
    }
}

/// 文字列として確定していない値は見ない——`Ref` は実行時まで分からない。
#[test]
fn a_security_group_description_given_by_reference_is_not_checked() {
    let report = sg_report(CfnValue::reference("Desc").unwrap());
    assert!(
        report.invalid_values.is_empty(),
        "参照を文字列として検査した"
    );
}

/// 値は書き換えない——警告しても、書き出す字面は元のまま。
#[test]
fn a_warned_security_group_description_is_written_as_it_was() {
    let mut bag = PropertyBag::new();
    bag.insert(
        "GroupDescription".to_string(),
        CfnValue::Str("DB 用".into()),
    );
    let mut doc = IaCDocument::new(ImportSource::InGame);
    doc.resources
        .insert(
            id("DbSg"),
            IaCResource::with_properties("AWS::EC2::SecurityGroup", bag),
        )
        .unwrap();
    let (json, report) = export(&doc).expect("書き出せる");
    assert!(!report.invalid_values.is_empty(), "前提: 警告が出ている");
    assert!(json.contains("DB 用"), "値が書き換わった: {json}");
}
