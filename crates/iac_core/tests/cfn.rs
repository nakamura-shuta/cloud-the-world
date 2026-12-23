//! B1: `CfnValue` / `CfnExpr` / `NumLexeme` の型と検証（docs/18 §3・§7）。
//!
//! ここでは `Node` にも `LogicalId` の採番にも繋がない——器の性質だけを固定する。

use std::collections::{BTreeMap, HashMap, HashSet};

use iac_core::{
    CfnExpr, CfnValue, LogicalId, NumLexeme, NumLexemeError, PropertyBag, RefName, Reference,
};

fn num(raw: &str) -> NumLexeme {
    NumLexeme::parse(raw).unwrap_or_else(|e| panic!("{raw:?} は受け付けられるはず: {e}"))
}

fn name_ref(name: &str) -> Reference {
    Reference::Name(RefName::parse(name).unwrap())
}

fn attr_ref(logical_id: &str, attribute: &str) -> Reference {
    Reference::Attribute {
        logical_id: LogicalId::parse(logical_id).unwrap(),
        attribute: attribute.to_string(),
    }
}

// =============================================================================
// 数値の文法
// =============================================================================

#[test]
fn the_number_grammar_accepts_what_json_accepts() {
    // RFC 8259 の number。JSON に書ける形はすべて通す
    let ok = [
        "0",
        "-0",
        "1",
        "-1",
        "1.5",
        "1.50",
        "-1.5",
        "0.1",
        "1e3",
        "1E3",
        "1e+3",
        "1e-3",
        "1E-7",
        "-2.5e-10",
        "0.0",
        "123456789012345678901234567890",
        "1.0000000000000001",
    ];
    for raw in ok {
        assert!(NumLexeme::parse(raw).is_ok(), "{raw:?} を弾いてしまった");
    }
}

#[test]
fn the_number_grammar_rejects_what_json_rejects() {
    // ここを緩めると読めたが書けない値ができる（出力したテンプレートが壊れる）
    let ng = [
        "+1",       // JSONに先頭 + は無い
        ".5",       // 整数部が要る
        "1.",       // 小数点の後に桁が要る
        "01",       // 先頭ゼロ埋めは不可
        "-01",      //
        "1e",       // 指数の桁が無い
        "1e+",      //
        "Infinity", // JSONの数値ではない
        "NaN",      //
        "0x10",     // 16進はJSONに無い
        "1 ",       // 前後の空白も数値ではない
        " 1",       //
        "1_000",    //
        "1.2.3",    //
        "--1",      //
        "abc",      //
        "-",        //
        "1,000",    //
    ];
    for raw in ng {
        assert!(
            NumLexeme::parse(raw).is_err(),
            "{raw:?} を受け付けてしまった"
        );
    }
    assert_eq!(NumLexeme::parse(""), Err(NumLexemeError::Empty));
}

#[test]
fn an_exponent_too_big_to_compare_is_refused_instead_of_saturated() {
    // 文法上は正しいが、受けると比較で飽和させるしかなくなり、別の値が等しくなる。
    // 静かに間違えるより断る
    for raw in [
        "1e99999999999999999999",
        "1e99999999999999999998",
        "1e-99999999999999999999",
        "1E+99999999999999999999",
    ] {
        assert!(
            matches!(
                NumLexeme::parse(raw),
                Err(NumLexemeError::ExponentOutOfRange { .. })
            ),
            "{raw:?} を受け付けてしまった（比較で飽和して別の値と等しくなる）"
        );
    }
    // 境界のすぐ内側は通り、正しく比較できる（受け入れ範囲を狭めすぎていない）。
    // 符号は別に扱うので、範囲は ±i64::MAX で対称
    let big = num("1e9223372036854775807");
    let one_less = num("1e9223372036854775806");
    assert_ne!(big, one_less, "指数が1違う値が等しくなっている");
    assert_eq!(big, num("1E+9223372036854775807"));
    assert!(NumLexeme::parse("1e-9223372036854775807").is_ok());
    assert!(NumLexeme::parse("1e-9223372036854775808").is_err());

    // 桁数を稼ぐためのゼロ埋めは指数部では合法（`01` 禁止は整数部だけの規則）
    assert_eq!(num("1e0000000003"), num("1000"));
}

#[test]
fn the_extremes_of_the_exponent_range_do_not_overflow() {
    // 受け入れた指数から 10のべき を出す途中で桁あふれしないこと。小数部の桁数を引くと下へ、
    // 末尾の0を落とすと上へ振れるので、範囲の両端にそれぞれ寄せて確かめる
    let low = num("1.55e-9223372036854775807"); // 引き算で i64 の下を突き抜ける
    assert_eq!(low, num("1.55e-9223372036854775807"));
    assert_ne!(low, num("1.55e-9223372036854775806"));

    let high = num("100e9223372036854775807"); // 末尾の0を落として i64 の上を突き抜ける
    assert_eq!(high, num("100e9223372036854775807"));
    assert_ne!(high, num("1e9223372036854775807"));
    assert_ne!(high, num("10e9223372036854775807"));
}

#[test]
fn a_number_can_only_be_made_by_parsing() {
    // 任意の文字列から作れると「数値の位置に数値でないものが入っている」状態が表現できてしまう。
    // 構築経路を parse 1本に絞ってあることを JSON 経由でも確かめる
    let via_serde: Result<NumLexeme, _> = serde_json::from_str(r#""not-a-number""#);
    assert!(via_serde.is_err(), "検証を通らない文字列から作れてしまった");

    let ok: NumLexeme = serde_json::from_str(r#""1.50""#).expect("正しい字面は通る");
    assert_eq!(ok.as_str(), "1.50");
    // 保存しても字面が変わらない
    assert_eq!(serde_json::to_string(&ok).unwrap(), r#""1.50""#);
}

// =============================================================================
// 数値の比較（意味上の一致）
// =============================================================================

#[test]
fn numbers_compare_by_value_not_by_letter() {
    // docs/17 §3 が保証するのは意味上の一致。字面が違っても値が同じなら等しい
    let same: &[(&str, &str)] = &[
        ("1.50", "1.5"),
        ("1.5000", "1.5"),
        ("1e3", "1000"),
        ("1E3", "1000"),
        ("1e+3", "1000"),
        ("100e-2", "1"),
        ("-0", "0"),
        ("-0.0", "0"),
        ("0.0", "0"),
        ("1E-7", "0.0000001"),
        ("0.1e1", "1"),
        ("1.0", "1"),
    ];
    for (a, b) in same {
        assert_eq!(num(a), num(b), "{a} と {b} は同じ値のはず");
    }

    let differ: &[(&str, &str)] = &[
        ("1.5", "1.6"),
        ("1e3", "1e4"),
        ("1", "-1"),
        ("0.1", "0.10001"),
        ("1e3", "-1e3"),
    ];
    for (a, b) in differ {
        assert_ne!(num(a), num(b), "{a} と {b} は違う値のはず");
    }
}

#[test]
fn big_and_precise_numbers_stay_exact() {
    // `f64` を経由していないことの証拠。どちらも f64 では同じ値に潰れる
    assert_ne!(
        num("123456789012345678901234567890"),
        num("123456789012345678901234567891"),
        "巨大整数の末尾1桁が潰れている（f64 を経由している）"
    );
    assert_ne!(
        num("1.0000000000000001"),
        num("1"),
        "f64 の精度を超える差が潰れている"
    );
    // 10のべき が同じで末尾の桁だけが違う組。有効数字を途中で切ると等しくなる
    assert_ne!(
        num("123456789012345678901234567891"),
        num("123456789012345678901234567892"),
        "有効数字が途中で切られている"
    );
    // それでいて、値として同じものは正しく等しい
    assert_eq!(
        num("123456789012345678901234567890"),
        num("12345678901234567890123456789e1")
    );
}

#[test]
fn the_letter_is_kept_even_though_comparison_ignores_it() {
    // 比較は値・出力は字面。必要以上に値を書き換えないため
    let a = num("1.50");
    let b = num("1.5");
    assert_eq!(a, b);
    assert_eq!(a.as_str(), "1.50");
    assert_eq!(b.as_str(), "1.5");
    assert_eq!(num("-0").as_str(), "-0");
    assert_eq!(num("1e3").to_string(), "1e3");
}

#[test]
fn hashing_agrees_with_equality() {
    // Eq と Hash がずれると HashMap が壊れる
    let mut set = HashSet::new();
    set.insert(num("1.50"));
    set.insert(num("1.5"));
    set.insert(num("15e-1"));
    assert_eq!(set.len(), 1, "同じ値が別々に入っている");

    let mut counts: HashMap<CfnValue, u32> = HashMap::new();
    for raw in ["1000", "1e3", "1E+3"] {
        *counts.entry(CfnValue::num(raw).unwrap()).or_default() += 1;
    }
    assert_eq!(counts.len(), 1);
    assert_eq!(counts.values().sum::<u32>(), 3);
}

// =============================================================================
// 識別子
// =============================================================================

#[test]
fn a_logical_id_is_alphanumeric_only() {
    for raw in ["Queue", "Queue1", "MyBucket", "A"] {
        assert!(LogicalId::parse(raw).is_ok(), "{raw:?} を弾いてしまった");
    }
    // CFn の論理IDに使えない文字。ここを通すと書けないテンプレートが作れる
    for raw in [
        "",
        "My-Bucket",
        "My_Bucket",
        "My Bucket",
        "AWS::Region",
        "キュー",
    ] {
        assert!(LogicalId::parse(raw).is_err(), "{raw:?} を通してしまった");
    }
}

#[test]
fn a_ref_name_also_takes_parameters_and_pseudo_parameters() {
    // `Ref` の宛先はリソースとは限らない（docs/18 §3.6）
    let pseudo = RefName::parse("AWS::Region").expect("擬似パラメータは通る");
    assert!(pseudo.is_pseudo());

    let param = RefName::parse("EnvName").expect("パラメータ名は通る");
    assert!(!param.is_pseudo(), "パラメータを擬似パラメータと誤判定した");

    assert!(RefName::parse("").is_err(), "空の参照先を通してしまった");
}

// =============================================================================
// 値の入れ子
// =============================================================================

/// `Code: { S3Bucket: { Ref: ArtifactBucket }, S3Key: "f.zip" }` のような、
/// ネストの内側に参照がある形を組み立てる
fn nested_code_property() -> CfnValue {
    let mut code = BTreeMap::new();
    code.insert(
        "S3Bucket".to_string(),
        CfnValue::reference("ArtifactBucket").unwrap(),
    );
    code.insert("S3Key".to_string(), CfnValue::Str("f.zip".to_string()));
    CfnValue::Map(code)
}

#[test]
fn an_expression_can_sit_at_any_depth() {
    // 2層（値と式を分ける）設計だと、ここで参照が値に潰れる
    let mut bag = PropertyBag::new();
    bag.insert("Code".to_string(), nested_code_property());
    bag.insert(
        "Environment".to_string(),
        CfnValue::List(vec![
            CfnValue::Str("plain".to_string()),
            CfnValue::reference("AWS::Region").unwrap(),
        ]),
    );
    bag.insert("Timeout".to_string(), CfnValue::num("30").unwrap());

    let found: Vec<Reference> = bag.values().flat_map(|v| v.references()).collect();
    assert_eq!(
        found,
        vec![name_ref("ArtifactBucket"), name_ref("AWS::Region")],
        "ネストの内側／リストの要素の参照を取りこぼした"
    );
}

#[test]
fn an_unknown_function_keeps_whatever_is_inside_it() {
    // docs/17 §4: 解釈できない組み込み関数も落とさずそのまま持つ
    let mut inner = BTreeMap::new();
    inner.insert(
        "Fn::If".to_string(),
        CfnValue::List(vec![
            CfnValue::Str("IsProd".to_string()),
            CfnValue::reference("ProdBucket").unwrap(),
            CfnValue::reference("DevBucket").unwrap(),
        ]),
    );
    let unknown = CfnValue::Expr(Box::new(CfnExpr::Other(CfnValue::Map(inner))));

    assert_eq!(
        unknown.references(),
        vec![name_ref("ProdBucket"), name_ref("DevBucket")],
        "未対応の組み込み関数の中の参照が見えていない"
    );
}

#[test]
fn get_att_points_at_a_resource() {
    // `GetAtt` の宛先は仕様上かならずリソースなので `LogicalId`（`RefName` ではない）
    let att = CfnExpr::GetAtt {
        logical_id: LogicalId::parse("Queue").unwrap(),
        attribute: "Arn".to_string(),
    };
    // `Ref` と混ぜない——依存としては同じでも、書き出すときに別の式へ戻す
    assert_eq!(
        CfnValue::Expr(Box::new(att)).references(),
        vec![attr_ref("Queue", "Arn")]
    );
}

// =============================================================================
// Fn::Sub のテンプレート内参照
// =============================================================================

fn sub(template: &str, vars: &[(&str, CfnValue)]) -> CfnValue {
    let vars = vars
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect();
    CfnValue::Expr(Box::new(CfnExpr::Sub {
        template: template.to_string(),
        vars,
    }))
}

#[test]
fn a_sub_template_reference_is_a_real_dependency() {
    // `${Bucket}` は `{"Ref": "Bucket"}` と同じ意味。テンプレートを解析しないと、
    // 盤面に描かれない辺・気付かれない依存になる
    assert_eq!(
        sub("s3://${Bucket}/object", &[]).references(),
        vec![name_ref("Bucket")]
    );
    // `${Logical.Attr}` は GetAtt と同じ意味
    assert_eq!(
        sub("${Queue.Arn}", &[]).references(),
        vec![attr_ref("Queue", "Arn")]
    );
    // 擬似パラメータも来る（`.` を含まないので名前として扱う）
    assert_eq!(
        sub("arn:aws:s3:${AWS::Region}:${AWS::AccountId}:x", &[]).references(),
        vec![name_ref("AWS::Region"), name_ref("AWS::AccountId")]
    );
    // 1つのテンプレートに複数・混在（2つ目以降も拾う）
    assert_eq!(
        sub("${Bucket}/${Queue.Arn}/${AWS::Region}", &[]).references(),
        vec![
            name_ref("Bucket"),
            attr_ref("Queue", "Arn"),
            name_ref("AWS::Region"),
        ]
    );
    // 属性名に `.` が入る形が実在する（入れ子スタックの `Fn::GetAtt: [Stack, Outputs.Name]`）。
    // 最初の `.` で切るのが正しく、最後で切ると論理IDに `.` が混ざって参照が名前へ落ちる
    assert_eq!(
        sub("${NestedStack.Outputs.QueueUrl}", &[]).references(),
        vec![attr_ref("NestedStack", "Outputs.QueueUrl")]
    );
}

#[test]
fn a_sub_does_not_invent_references_that_are_not_there() {
    // `${!Literal}` はエスケープ——`${Literal}` という文字列になるだけ
    assert!(sub("${!NotARef}", &[]).references().is_empty());
    // `vars` に在る名前はその場で束縛されているので外部への依存ではない。
    // ただし束縛した値の中の参照は拾う
    assert_eq!(
        sub(
            "s3://${bucket}/key",
            &[("bucket", CfnValue::reference("ArtifactBucket").unwrap())]
        )
        .references(),
        vec![name_ref("ArtifactBucket")],
        "束縛名を外部参照と誤認したか、束縛した値の中の参照を落とした"
    );
    // 閉じていない `${` は参照の形になっていない
    assert!(sub("${Bucket", &[]).references().is_empty());
    // `${}` も同様（名前が空なので指す先が無い）
    assert!(sub("${}", &[]).references().is_empty());
    // `${` を含まない普通の文字列
    assert!(sub("plain text", &[]).references().is_empty());

    // 壊れた形は捨てずに名前として持つ。CFn なら通らない字面だが、ここで落とすと `${…}` が
    // 静かに消える——引けなければ辺にならないだけで、見えている参照を消すほうが害が大きい
    // （docs/18 §3.6 と同じ判断）
    assert_eq!(sub("${.Arn}", &[]).references(), vec![name_ref(".Arn")]);
    assert_eq!(sub("${Queue.}", &[]).references(), vec![name_ref("Queue.")]);
}

#[test]
fn visit_exprs_does_not_see_inside_a_sub_template() {
    // 契約の明示——`visit_exprs` は格納されている式ノードだけを訪ねる。
    // テンプレート内の `${…}` は式ノードではないので現れない
    let mut seen = 0;
    sub("${Bucket}", &[]).visit_exprs(&mut |_| seen += 1);
    assert_eq!(seen, 1, "訪ねたのは Sub 自身の1つだけのはず");
    assert_eq!(
        sub("${Bucket}", &[]).references(),
        vec![name_ref("Bucket")],
        "references は visit_exprs より広い（テンプレートも解析する）"
    );
}

// =============================================================================
// 未指定の表し方
// =============================================================================

#[test]
fn an_unset_property_is_an_absent_key_not_a_value() {
    // docs/18 §3.1: `Unset` を値として作らない。作ると
    // 「書き忘れて `Unset` を入れた」と区別できなくなる
    let mut bag = PropertyBag::new();
    bag.insert("FifoQueue".to_string(), CfnValue::Bool(true));
    bag.insert("Tags".to_string(), CfnValue::Null);

    assert!(bag.contains_key("Tags"), "明示された null は保持される");
    assert_eq!(bag.get("Tags"), Some(&CfnValue::Null));
    assert_eq!(bag.get("DelaySeconds"), None, "未指定はキーが無い");
}

// =============================================================================
// 子パスの取り除き（docs/17 §6.1a）
// =============================================================================

fn oidc_action(secret: &str) -> CfnValue {
    let mut conf = BTreeMap::new();
    conf.insert("Issuer".to_string(), CfnValue::Str("https://x".to_string()));
    conf.insert("ClientId".to_string(), CfnValue::Str("public".to_string()));
    conf.insert(
        "ClientSecret".to_string(),
        CfnValue::Str(secret.to_string()),
    );
    let mut action = BTreeMap::new();
    action.insert(
        "Type".to_string(),
        CfnValue::Str("authenticate-oidc".to_string()),
    );
    action.insert("AuthenticateOidcConfig".to_string(), CfnValue::Map(conf));
    CfnValue::Map(action)
}

#[test]
fn a_child_path_can_be_removed_without_taking_its_siblings() {
    // 行ごと落とすと転送先やリダイレクト設定まで消える（docs/17 §6.1a）
    let mut actions = CfnValue::List(vec![
        oidc_action("SECRET-A"),
        CfnValue::Map(BTreeMap::from([(
            "Type".to_string(),
            CfnValue::Str("forward".to_string()),
        )])),
        oidc_action("SECRET-B"),
    ]);

    let removed = actions.remove_at("[*].AuthenticateOidcConfig.ClientSecret");
    assert_eq!(
        removed,
        [
            "[0].AuthenticateOidcConfig.ClientSecret",
            "[2].AuthenticateOidcConfig.ClientSecret",
        ],
        "どこを落としたかが正しくない"
    );

    let CfnValue::List(items) = &actions else {
        unreachable!()
    };
    assert_eq!(items.len(), 3, "アクションごと消えている");
    for i in [0, 2] {
        let CfnValue::Map(a) = &items[i] else {
            unreachable!()
        };
        let CfnValue::Map(conf) = &a["AuthenticateOidcConfig"] else {
            unreachable!()
        };
        assert!(!conf.contains_key("ClientSecret"));
        // 兄弟は残る
        assert!(conf.contains_key("Issuer"));
        assert!(conf.contains_key("ClientId"));
        assert!(a.contains_key("Type"));
    }
    // OIDCでないアクションは無傷
    assert!(matches!(&items[1], CfnValue::Map(m) if m.len() == 1));
}

#[test]
fn removing_a_path_that_is_not_there_reports_nothing() {
    // 無いのに「落とした」と報告しない——報告は export を止めるので、
    // 誤報は「秘密が入っていないのに書き出せない」を意味する
    let mut v = CfnValue::Map(BTreeMap::from([(
        "Issuer".to_string(),
        CfnValue::Str("https://x".to_string()),
    )]));
    assert!(v.remove_at(".ClientSecret").is_empty());
    assert!(v.remove_at("[*].A.B").is_empty(), "形が違うのに触っている");

    // 空のリストも同じ
    let mut empty = CfnValue::List(vec![]);
    assert!(
        empty
            .remove_at("[*].AuthenticateOidcConfig.ClientSecret")
            .is_empty()
    );
}

#[test]
fn a_single_level_path_works_too() {
    // Lambdaの `Code.ZipFile` の形（`[*]` を含まない）
    let mut code = CfnValue::Map(BTreeMap::from([
        ("ZipFile".to_string(), CfnValue::Str("...".to_string())),
        ("Handler".to_string(), CfnValue::Str("index".to_string())),
    ]));
    assert_eq!(code.remove_at(".ZipFile"), ["ZipFile"]);
    let CfnValue::Map(m) = &code else {
        unreachable!()
    };
    assert!(!m.contains_key("ZipFile"));
    assert!(m.contains_key("Handler"), "兄弟まで落としている");
}

#[test]
fn a_path_that_does_not_match_the_shape_removes_nothing() {
    // 形が違えば触らない（`[*]` の位置がリストでない、値がスカラーなど）。
    // 推測で消すと、消したことを報告できないまま値が失われる
    let mut scalar = CfnValue::Str("x".to_string());
    assert!(
        scalar.remove_at(".A").is_empty(),
        "スカラーの中を消しにいった"
    );
    assert_eq!(scalar, CfnValue::Str("x".to_string()));

    // `[*]` の位置がマップ
    let mut map = CfnValue::Map(BTreeMap::from([(
        "A".to_string(),
        CfnValue::Str("x".to_string()),
    )]));
    assert!(map.remove_at("[*].A").is_empty());
    assert!(matches!(&map, CfnValue::Map(m) if m.contains_key("A")));

    // 途中がスカラーで先へ進めない
    let mut nested = CfnValue::Map(BTreeMap::from([(
        "A".to_string(),
        CfnValue::Str("not a map".to_string()),
    )]));
    assert!(nested.remove_at(".A.B").is_empty());
    assert!(matches!(&nested, CfnValue::Map(m) if m.contains_key("A")));
}

#[test]
fn an_unsupported_bracket_stops_instead_of_guessing() {
    // `[0]` のような添字指定はこの構文に無い。読み違えたまま消すより止める
    let mut v = CfnValue::List(vec![CfnValue::Map(BTreeMap::from([(
        "Secret".to_string(),
        CfnValue::Str("s".to_string()),
    )]))]);
    assert!(
        v.remove_at("[0].Secret").is_empty(),
        "この構文に無い添字を解釈してしまった"
    );
    // 値は残る
    let CfnValue::List(items) = &v else {
        unreachable!()
    };
    assert!(matches!(&items[0], CfnValue::Map(m) if m.contains_key("Secret")));

    // `[*]` は通る（対比）
    assert_eq!(v.remove_at("[*].Secret"), ["[0].Secret"]);
}

#[test]
fn a_malformed_path_removes_nothing_at_all() {
    // 途中まで読めた分で消しにいかない——`".A[0]"` を `["A"]` として読むと、親の `A` を
    // 丸ごと消す（「不明な角括弧では安全に止める」の逆の、最悪の結果）
    for path in [
        ".A[0]",   // 添字指定（この構文に無い）
        ".A.",     // 末尾の区切り
        ".A[0].B", // 添字の後に続く
        "A[1]",    // 先頭の `.` が無い形でも同じ
        "",        // 空の経路で「全部消す」ことにしない
        ".",       //
        "[0]",     //
    ] {
        let mut v = CfnValue::Map(BTreeMap::from([
            ("A".to_string(), CfnValue::Str("残るべき".to_string())),
            (
                "B".to_string(),
                CfnValue::Map(BTreeMap::from([(
                    "C".to_string(),
                    CfnValue::Str("これも".to_string()),
                )])),
            ),
        ]));
        let removed = v.remove_at(path);
        assert!(removed.is_empty(), "{path:?} で何かを消した: {removed:?}");
        let CfnValue::Map(m) = &v else { unreachable!() };
        assert!(m.contains_key("A"), "{path:?} で親の A が消えた");
        assert!(m.contains_key("B"), "{path:?} で B が消えた");
    }

    // 正しい形は通る（拒否しすぎていないこと）
    let mut ok = CfnValue::Map(BTreeMap::from([(
        "A".to_string(),
        CfnValue::Str("x".to_string()),
    )]));
    assert_eq!(ok.remove_at(".A"), ["A"]);
}

#[test]
fn a_path_with_a_stray_bracket_terminates() {
    // 1周ごとに必ず進むこと。進まない枝があると `Vec` が伸び続けてプロセスが落ちる——
    // 失敗ではなくハングなので、テストが無いと気付けない（変異テストで露出した）
    let mut v = CfnValue::Map(BTreeMap::from([(
        "A".to_string(),
        CfnValue::Str("x".to_string()),
    )]));
    for path in ["[0].A", "[", "[[", "]]", "[*", "..", "[*][*]", ".[0]."] {
        // 落ちない・返ってくることが要点（何を消すかはこの形では問わない）
        let _ = v.remove_at(path);
    }
    assert!(matches!(&v, CfnValue::Map(m) if m.contains_key("A")));
}

// =============================================================================
// 保存
// =============================================================================

#[test]
fn a_property_bag_survives_a_save_and_load() {
    let mut bag = PropertyBag::new();
    bag.insert("Code".to_string(), nested_code_property());
    bag.insert("Timeout".to_string(), CfnValue::num("1.50").unwrap());
    bag.insert("Fifo".to_string(), CfnValue::Bool(true));
    bag.insert("Nothing".to_string(), CfnValue::Null);

    let text = serde_json::to_string(&bag).unwrap();
    let back: PropertyBag = serde_json::from_str(&text).unwrap();
    assert_eq!(back, bag);
    // 字面も保たれる（比較は値なので、`==` だけでは確かめられない）
    let CfnValue::Num(n) = &back["Timeout"] else {
        panic!("数値が数値として戻っていない")
    };
    assert_eq!(n.as_str(), "1.50");
}

// =============================================================================
// 伏せた子の書き戻し（docs/60 段5）
// =============================================================================

fn collaborator(name: &str, instruction: Option<&str>) -> CfnValue {
    let mut m = BTreeMap::new();
    m.insert(
        "CollaboratorName".to_string(),
        CfnValue::Str(name.to_string()),
    );
    if let Some(i) = instruction {
        m.insert(
            "CollaborationInstruction".to_string(),
            CfnValue::Str(i.to_string()),
        );
    }
    CfnValue::Map(m)
}

/// 並べ替えられたら、添字で合わせない。
///
/// 添字で合わせると、別の要素へ秘密を移す（取り違え）——消えるより悪い。中身で1つに決まる
/// ときだけ戻す。戻せなかったら位置が返らないので、呼び側が確定を断れる。
#[test]
fn a_hidden_child_is_matched_by_content_not_by_index() {
    let original = CfnValue::List(vec![
        collaborator("First", Some("ひとつめ")),
        collaborator("Second", Some("ふたつめ")),
    ]);
    let path = "[*].CollaborationInstruction";

    // 触っていなければ、両方戻る
    let mut same = CfnValue::List(vec![
        collaborator("First", None),
        collaborator("Second", None),
    ]);
    let mut at = same.restore_at(path, &original);
    at.sort();
    assert_eq!(
        at,
        [
            "[0].CollaborationInstruction",
            "[1].CollaborationInstruction"
        ]
    );
    assert_eq!(same, original, "⚠️ **触っていないのに値が変わった**");

    // 並べ替えられたら、それぞれの中身で決まる——取り違えない
    let mut swapped = CfnValue::List(vec![
        collaborator("Second", None),
        collaborator("First", None),
    ]);
    swapped.restore_at(path, &original);
    assert_eq!(
        swapped,
        CfnValue::List(vec![
            collaborator("Second", Some("ふたつめ")),
            collaborator("First", Some("ひとつめ")),
        ]),
        "⚠️ **並べ替えたら別の相手へ指示文が移った**（添字で合わせている）"
    );

    // 要素を消したら、その分は戻らない——呼び側が数の食い違いで気付く
    let mut dropped = CfnValue::List(vec![collaborator("First", None)]);
    assert_eq!(
        dropped.restore_at(path, &original),
        ["[0].CollaborationInstruction"],
        "消した要素のぶんまで戻ってはいけない"
    );

    // 要素の中を打ち替えたら戻らない——同じ要素だと決められない
    let mut edited = CfnValue::List(vec![
        collaborator("Renamed", None),
        collaborator("Second", None),
    ]);
    assert_eq!(
        edited.restore_at(path, &original),
        ["[1].CollaborationInstruction"],
        "⚠️ **打ち替えた要素にも戻している**（どの要素だったか決まらないのに）"
    );

    // 同じ姿の要素が2つ在ったら、1つに決まらないのでどちらにも戻さない
    let twins = CfnValue::List(vec![
        collaborator("Same", Some("あ")),
        collaborator("Same", Some("い")),
    ]);
    let mut ambiguous =
        CfnValue::List(vec![collaborator("Same", None), collaborator("Same", None)]);
    assert!(
        ambiguous.restore_at(path, &twins).is_empty(),
        "⚠️ **見分けが付かないのに戻している**（どちらの指示文か決まらない）"
    );
}

/// 要素を増やされたときの振る舞い（docs/62 の P1 完了条件）。
///
/// 減らす側は `a_hidden_child_is_matched_by_content_not_by_index` が見ている。増やす側は
/// 位置が動くかどうかで2通りに分かれる:
///
/// | 末尾に足す | 添字が動かないので、呼び側は確定できる |
/// |---|---|
/// | 前に挿す | 添字が動くので、呼び側は数の食い違いで拒む |
///
/// どちらも中身で相手を決めているので、値の取り違えは起きない。前に挿した場合は、値としては
/// 正しく戻っているのに拒まれる——位置の文字列で突き合わせているためで、安全側に倒した代償。
#[test]
fn a_hidden_child_survives_a_new_element_but_the_position_may_shift() {
    let original = CfnValue::List(vec![
        collaborator("First", Some("ひとつめ")),
        collaborator("Second", Some("ふたつめ")),
    ]);
    let path = "[*].CollaborationInstruction";

    // 末尾に足しても、元の2つは同じ添字のまま戻る
    let mut appended = CfnValue::List(vec![
        collaborator("First", None),
        collaborator("Second", None),
        collaborator("Third", None),
    ]);
    let mut at = appended.restore_at(path, &original);
    at.sort();
    assert_eq!(
        at,
        [
            "[0].CollaborationInstruction",
            "[1].CollaborationInstruction"
        ],
        "⚠️ **足した要素にまで戻している**、または元の位置が動いている"
    );
    assert_eq!(
        appended,
        CfnValue::List(vec![
            collaborator("First", Some("ひとつめ")),
            collaborator("Second", Some("ふたつめ")),
            collaborator("Third", None),
        ]),
        "⚠️ **足した要素へ指示文が漏れている**、または元へ戻っていない"
    );

    // 前に挿すと添字が動く——値は正しい相手へ戻るが、位置が合わない
    let mut inserted = CfnValue::List(vec![
        collaborator("New", None),
        collaborator("First", None),
        collaborator("Second", None),
    ]);
    let mut at = inserted.restore_at(path, &original);
    at.sort();
    assert_eq!(
        at,
        [
            "[1].CollaborationInstruction",
            "[2].CollaborationInstruction"
        ],
        "⚠️ **挿した分を勘定していない**（呼び側が食い違いに気付けなくなる）"
    );
    assert_eq!(
        inserted,
        CfnValue::List(vec![
            collaborator("New", None),
            collaborator("First", Some("ひとつめ")),
            collaborator("Second", Some("ふたつめ")),
        ]),
        "⚠️ **挿した要素へ指示文が移った**（添字で合わせている）"
    );
}

/// 親を消された・別の型にされたら、戻さない（同上・Map の側）。
#[test]
fn a_hidden_child_is_not_restored_when_its_parent_is_gone() {
    let mut inner = BTreeMap::new();
    inner.insert("Prompt".to_string(), CfnValue::Str("伏せる文".into()));
    let mut outer = BTreeMap::new();
    outer.insert("Parsing".to_string(), CfnValue::Map(inner));
    let original = CfnValue::Map(outer);
    let path = ".Parsing.Prompt";

    // 親が在れば戻る
    let mut kept = CfnValue::Map(
        [("Parsing".to_string(), CfnValue::Map(BTreeMap::new()))]
            .into_iter()
            .collect(),
    );
    assert_eq!(kept.restore_at(path, &original), ["Parsing.Prompt"]);

    // 親を消したら戻らない
    let mut gone = CfnValue::Map(
        [("Other".to_string(), CfnValue::Str("x".into()))]
            .into_iter()
            .collect(),
    );
    assert!(
        gone.restore_at(path, &original).is_empty(),
        "⚠️ **戻る先が無いのに戻している**"
    );

    // 親を別の型にしたら戻らない
    let mut wrong = CfnValue::Map(
        [("Parsing".to_string(), CfnValue::Str("none".into()))]
            .into_iter()
            .collect(),
    );
    assert!(
        wrong.restore_at(path, &original).is_empty(),
        "⚠️ **型が違うのに戻している**"
    );
}
