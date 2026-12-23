//! 設定の表示名の表（docs/58 §3.6・順位22 段1）。
//!
//! 手書きの表なので、機械照合しないと腐る——[`EVENT_HOPS`](iac_core::flow::EVENT_HOPS) と
//! 同じ規律。この番人が守る3つ:
//!
//! | 完全性 | `state` が ✅ の行は必ず表に在る（段1 に空白を作らない） |
//! |---|---|
//! | 正しさ | 表の経路は必ず台帳か要素スキーマで解ける（存在しない経路に名前を付けない） |
//! | 重複なし | 同じ CFn 型の中で名前が重ならない（どちらを直したか分からなくなる） |

use std::collections::{BTreeMap, BTreeSet};

use iac_core::display::{PROPERTY_DISPLAY, display_name};

// =============================================================================
// 台帳と要素スキーマを実データから読む
// =============================================================================

/// TSV を直に読む——要素スキーマは Rust に入っていない（docs/38）。
/// `game_app/tests/element_schema.rs` と同じ読み方。
fn tsv(name: &str) -> Vec<Vec<String>> {
    let path = format!("{}/../../assets/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .skip(1) // 見出し
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

/// `(cfn_resource, cfn_property) -> type`
fn ledger_rows() -> BTreeMap<(String, String), String> {
    tsv("property-ledger.tsv")
        .into_iter()
        .map(|r| ((r[1].clone(), r[2].clone()), r[3].clone()))
        .collect()
}

/// `state` が ✅ の行だけ（列は `service, cfn_resource, cfn_property, type, flags, sensitivity, state, ...`）
fn modeled_rows() -> Vec<(String, String)> {
    tsv("property-ledger.tsv")
        .into_iter()
        .filter(|r| r[6] == "✅")
        .map(|r| (r[1].clone(), r[2].clone()))
        .collect()
}

/// `(cfn_resource, element_type, field) -> type`
fn element_rows() -> BTreeMap<(String, String, String), String> {
    tsv("element-schema.tsv")
        .into_iter()
        .map(|r| ((r[0].clone(), r[1].clone(), r[2].clone()), r[4].clone()))
        .collect()
}

/// `array<T>` から `T` を取り出す（そうでなければそのまま）。
fn element_type(ty: &str) -> &str {
    ty.strip_prefix("array<")
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(ty)
}

/// 経路が本当に在るかを、台帳と要素スキーマだけで確かめる（docs/58 §3.7）——手で
/// 「在るはず」と書かせず、実データが判定する。
///
/// 頭は長いほうから試す——台帳がドット付きの1行を持つことがある
/// （`CachePolicyConfig.DefaultTTL` は台帳の行そのもので、入れ子ではない）。
fn resolves(
    ledger: &BTreeMap<(String, String), String>,
    elements: &BTreeMap<(String, String, String), String>,
    cfn_type: &str,
    path: &str,
) -> Result<String, String> {
    let segs: Vec<String> = path
        .split('.')
        .map(|s| s.replace("[*]", ""))
        .collect::<Vec<_>>();
    let (mut ty, rest) = {
        let mut found = None;
        for n in (1..=segs.len()).rev() {
            let head = segs[..n].join(".");
            if let Some(t) = ledger.get(&(cfn_type.to_string(), head)) {
                found = Some((t.clone(), segs[n..].to_vec()));
                break;
            }
        }
        found.ok_or_else(|| format!("台帳に頭が無い: {cfn_type} / {path}"))?
    };
    for seg in rest {
        let et = element_type(&ty).to_string();
        ty = elements
            .get(&(cfn_type.to_string(), et.clone(), seg.clone()))
            .cloned()
            .ok_or_else(|| format!("要素スキーマに無い: ({cfn_type}, {et}, {seg})"))?;
    }
    Ok(ty)
}

// =============================================================================
// 番人1: 完全性
// =============================================================================

/// `state` が ✅ の行は、必ず表に在る（docs/58 §3.6 番人1）。
///
/// これが「6つで1単位」を強制する（docs/46 §12.10 が1つ伸びた）——新しいサービスで ✅ の行を
/// 足すと、名前を書くまでここが落ちる。落ちたら番人を緩めず、名前を書く。
#[test]
fn every_modeled_row_has_a_display_name() {
    let modeled = modeled_rows();
    // 0件で緑にしない（`EXPECTED_JUDGEMENTS` と同じ考え方）。件数が変わったら表も直す
    // （増えた経緯は docs/60・docs/68 段3）
    assert_eq!(
        modeled.len(),
        137,
        "⚠️ **✅ の行数が変わった**（表も直すこと）"
    );
    let missing: Vec<String> = modeled
        .iter()
        .filter(|(t, p)| display_name(t, p).is_none())
        .map(|(t, p)| format!("{t}.{p}"))
        .collect();
    assert!(
        missing.is_empty(),
        "⚠️ **表示名が無い ✅ の行**（docs/58 §3.6）: {missing:#?}"
    );
}

// =============================================================================
// 番人2: 正しさ
// =============================================================================

/// 表の経路は、必ず台帳か要素スキーマで解ける（docs/58 §3.6 番人2）——存在しない経路に
/// 名前を付けると、画面に一生出ない行ができ、しかも誰も気付かない。
#[test]
fn every_entry_names_a_path_that_actually_exists() {
    let (ledger, elements) = (ledger_rows(), element_rows());
    let broken: Vec<String> = PROPERTY_DISPLAY
        .iter()
        .filter_map(|d| resolves(&ledger, &elements, d.cfn_type, d.path).err())
        .collect();
    assert!(broken.is_empty(), "⚠️ **解けない経路**: {broken:#?}");
}

/// 入れ子・要素配列が実際に入っている（docs/58 §3.7）——トップレベルだけで設計すると、
/// 次の Bedrock で作り直しになる。「入れられる」ではなく「入っている」ことを固定する。
#[test]
fn the_table_already_carries_nested_and_indexed_paths() {
    let nested: Vec<&str> = PROPERTY_DISPLAY
        .iter()
        .filter(|d| d.path.contains('.'))
        .map(|d| d.path)
        .collect();
    assert!(
        nested.len() >= 5,
        "⚠️ **入れ子の経路が少なすぎる**: {nested:?}"
    );
    let indexed: Vec<&str> = PROPERTY_DISPLAY
        .iter()
        .filter(|d| d.path.contains("[*]"))
        .map(|d| d.path)
        .collect();
    assert!(
        indexed.len() >= 3,
        "⚠️ **要素配列の経路が入っていない**: {indexed:?}"
    );
    // 実際に解けることまで見る
    let (ledger, elements) = (ledger_rows(), element_rows());
    assert_eq!(
        resolves(&ledger, &elements, "AWS::Events::Rule", "Targets[*].Arn"),
        Ok("string".to_string())
    );
    assert_eq!(
        resolves(
            &ledger,
            &elements,
            "AWS::S3::Bucket",
            "NotificationConfiguration.LambdaConfigurations[*].Function"
        ),
        Ok("string".to_string())
    );
}

/// 経路に具体的な添字を書かない（`Targets[0]` ではなく `Targets[*]`）——書くと、2本目の要素に
/// 名前が出ない（`flow::normalize_indices` と同じ規則）。
#[test]
fn no_entry_writes_a_concrete_index() {
    for d in &PROPERTY_DISPLAY {
        assert!(
            !d.path.contains(|c: char| c.is_ascii_digit()),
            "⚠️ **添字が具体的**: {} / {}",
            d.cfn_type,
            d.path
        );
    }
}

// =============================================================================
// 番人3: 重複なし
// =============================================================================

/// 同じ CFn 型の中で表示名が重ならない（docs/58 §3.6 番人3）——2つの欄が同じ名前で並ぶと、
/// どちらを直したか分からない。型をまたぐ重複は許す（`Tags` が「タグ」なのはどの型でも同じ）。
#[test]
fn no_two_entries_of_one_type_share_a_name() {
    let mut seen: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for d in &PROPERTY_DISPLAY {
        assert!(
            seen.entry(d.cfn_type).or_default().insert(d.name),
            "⚠️ **{} に「{}」が2つ在る**",
            d.cfn_type,
            d.name
        );
    }
}

/// 同じ鍵が2度出てこない——先に書いたほうだけが効く「効かない行」を作らない。
#[test]
fn no_key_is_written_twice() {
    let mut seen = BTreeSet::new();
    for d in &PROPERTY_DISPLAY {
        assert!(
            seen.insert((d.cfn_type, d.path)),
            "⚠️ **{} / {} が2度**",
            d.cfn_type,
            d.path
        );
    }
}

// =============================================================================
// 名前そのものの規律
// =============================================================================

/// CFn の名前をそのまま書かない（書いたら、この表は何も足していない）。空にもしない
/// （空だと画面から項目が消える）。
#[test]
fn a_display_name_is_never_empty_nor_the_cfn_name_itself() {
    for d in &PROPERTY_DISPLAY {
        assert!(!d.name.trim().is_empty(), "⚠️ **空の名前**: {}", d.path);
        // 経路の末尾と比べる（`VpcConfig.SubnetIds` は `SubnetIds` と比べる）
        let leaf = d.path.rsplit('.').next().expect("空でない");
        assert_ne!(
            d.name, leaf,
            "⚠️ **CFn の名前のまま**: {} / {}",
            d.cfn_type, d.path
        );
        // 英字だけの名前を許さない——訳したつもりで写しただけを止める
        assert!(
            !d.name.is_ascii(),
            "⚠️ **日本語が1文字も無い**: {} / {} → {}",
            d.cfn_type,
            d.path,
            d.name
        );
    }
}

/// 説明はここに持たない（docs/58 §3.6）——台帳の `note` が正本で、写すと台帳を直しても
/// 画面が古いままになる。`PropertyDisplay` が3つ目の欄を生やしていないことを、大きさで見張る。
#[test]
fn the_table_carries_only_a_name() {
    // `&'static str` が3本ぶん——説明を足すと4本になって落ちる
    assert_eq!(
        std::mem::size_of::<iac_core::display::PropertyDisplay>(),
        std::mem::size_of::<&'static str>() * 3,
        "⚠️ **欄が増えた**（説明は台帳の `note` から引くこと・docs/58 §3.6）"
    );
}

/// 引けないものは `None`——CFn の名前を代わりに返さない。返すと、呼び側が
/// 「名前が付いている」と「付いていない」を見分けられない（薄く出す等の判断ができない）。
#[test]
fn a_missing_name_is_none_and_not_the_raw_property_name() {
    assert_eq!(
        display_name("AWS::EC2::Instance", "InstanceType"),
        Some("インスタンスの型")
    );
    // 📦 の行には名前を付けていない（docs/58 §6）
    assert_eq!(display_name("AWS::EC2::Instance", "ImageId"), None);
    // そもそも無い型・経路
    assert_eq!(display_name("AWS::Nope::Nope", "X"), None);
    assert_eq!(display_name("AWS::EC2::Instance", "NoSuchProperty"), None);
}

// =============================================================================
// 参照式（docs/58 §3.4）
// =============================================================================

use iac_core::cfn::{CfnExpr, CfnValue};
use iac_core::ledger;

/// `Fn::Sub` のテンプレート文字列の中の `${…}` も参照である。
///
/// `"${EnvParam}-web"` は式ノードではなく文字列の一部だが、参照である——取りこぼすと、
/// `Fn::Sub` の値をスカラーの欄へ出してしまい、編集した瞬間にリテラルへ壊れる
/// （docs/17 §5 の往復契約が破れる）。
///
/// この番人が固定するのは「どの API を使うか」:
///
/// | [`CfnValue::references_with_path`] | テンプレートを解析する |
/// |---|---|
/// | [`CfnValue::visit_exprs`] | 解析しない（`cfn.rs` にそう書いてある）——式ノードだけ訪ねる |
///
/// 画面が「この値は参照を含むか」を判断するときは、必ず前者を使う。後者は `Fn::Sub` を
/// 取りこぼすので、差が読めないまま乗り換えると静かに往復が壊れる。
#[test]
fn a_sub_template_is_a_reference_and_only_one_api_sees_it() {
    let sub = |template: &str| {
        CfnValue::Expr(Box::new(CfnExpr::Sub {
            template: template.to_string(),
            vars: BTreeMap::new(),
        }))
    };
    let counts = |v: &CfnValue| {
        let mut exprs = 0usize;
        v.visit_exprs(&mut |_| exprs += 1);
        (v.references_with_path().len(), exprs)
    };

    // 参照として数える——式ノードは1つ（`Sub` そのもの）
    assert_eq!(
        counts(&sub("${EnvParam}-web")).0,
        1,
        "⚠️ **テンプレートを読んでいない**"
    );
    assert_eq!(
        counts(&sub("${Other.Arn}")).0,
        1,
        "⚠️ **Fn::Sub の中の「論理ID.属性」の形を読んでいない**"
    );
    // 参照が1つも無いテンプレートは 0（対にしないと「常に1」でも通る）
    assert_eq!(counts(&sub("ただの文字列")).0, 0);
    // エスケープは参照ではない（CFn の規則）
    assert_eq!(counts(&sub("${!NotAReference}")).0, 0);

    // `visit_exprs` ではどのテンプレートでも式ノードは1つで、区別が付かない
    // ——これが「乗り換えると取りこぼす」ということ
    for t in ["${EnvParam}-web", "ただの文字列", "${!NotAReference}"] {
        assert_eq!(
            counts(&sub(t)).1,
            1,
            "前提: `visit_exprs` は中身を見ずに `Sub` を1つ数えるだけ"
        );
    }
}

/// 入れ子の奥の参照も拾える（docs/17 §5「どの深さの式も拾える」）——`Tags` の値が1つだけ
/// `Ref` でも見つかる。
#[test]
fn a_reference_deep_inside_a_list_is_still_found() {
    let tag = |value: CfnValue| {
        CfnValue::Map(BTreeMap::from([
            ("Key".to_string(), CfnValue::Str("env".into())),
            ("Value".to_string(), value),
        ]))
    };
    let literal = CfnValue::List(vec![tag(CfnValue::Str("prod".into()))]);
    assert!(
        literal.references_with_path().is_empty(),
        "前提: 参照が無い"
    );

    let mixed = CfnValue::List(vec![
        tag(CfnValue::Str("prod".into())),
        tag(CfnValue::reference("EnvParam").expect("名前")),
    ]);
    assert_eq!(
        mixed.references_with_path().len(),
        1,
        "⚠️ **入れ子の奥の参照を見ていない**"
    );
    // `Fn::Sub` が奥に在っても同じ
    let sub_inside = CfnValue::List(vec![tag(CfnValue::Expr(Box::new(CfnExpr::Sub {
        template: "${EnvParam}-web".to_string(),
        vars: BTreeMap::new(),
    })))]);
    assert_eq!(sub_inside.references_with_path().len(), 1);
}

/// 秘密の行（`state` が ➖ の3件）には表示名を付けていない——値を持たない
/// （取り込みでも保存でも・docs/17 §6）ので、名前だけあっても読む所が無い。
#[test]
fn the_secret_rows_are_outside_the_display_table() {
    let secrets: Vec<&'static ledger::PropertyDef> = ledger::all()
        .iter()
        .filter(|d| d.state == ledger::State::NotHeld)
        .collect();
    // 0件で緑にしない——実データに3件在る（`writeOnly` のパスワード）
    assert_eq!(secrets.len(), 3, "⚠️ **➖ の行数が変わった**");
    for def in secrets {
        assert_eq!(
            display_name(def.cfn_type, def.name),
            None,
            "{}.{} に名前が付いている（要るなら docs/58 に理由を書くこと）",
            def.cfn_type,
            def.name
        );
    }
}
