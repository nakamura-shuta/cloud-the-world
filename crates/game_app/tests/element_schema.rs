//! 要素スキーマ表（ネスト型の中身・docs/38 段1）。
//!
//! `(リソース型, 要素型)` で引くことと必須の取り違えは、この表の実データでしか確かめられない
//! ——実データが無ければ、名前引きの誤りは永久に緑で通る。

use std::collections::{BTreeMap, BTreeSet};

fn rows() -> Vec<Vec<String>> {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/element-schema.tsv"
    ))
    .expect("assets/element-schema.tsv が無い（再生成し忘れ）");
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .skip(1) // 見出し
        .map(|l| l.split('\t').map(str::to_string).collect())
        .collect()
}

/// 0件で緑にしない。`>=` にしない（抽出が空になったのに通るのが一番まずい）。
/// 増減したら同じコミットでここも直す。
#[test]
fn the_table_has_the_expected_size() {
    let rows = rows();
    // `.schemas/` の各型の `definitions` を全部・1段だけ。型を足すたびに増える
    // （ElastiCache・docs/46 段2／DBSubnetGroup・docs/52／DynamoDB・docs/51／API Gateway・docs/54／IAM・docs/55／
    // EventBridge・docs/56 段2／SNS・docs/57／Bedrock・docs/60 §3.3.1 と段5／
    // CloudWatch の `Alarm`・docs/68 段3）。ポリシー本文や `FilterPolicy` のような
    // `object|string` は要素型を持たない（opaque 保持・docs/55 §7）
    assert_eq!(rows.len(), 1798, "要素スキーマの行数が変わった");
    let pairs: BTreeSet<(String, String)> =
        rows.iter().map(|r| (r[0].clone(), r[1].clone())).collect();
    // 列挙の文字列（`InferenceProfileStatus` など）は `properties` を持たないので組にならない
    // （下の `NOT_OBJECTS`）
    assert_eq!(pairs.len(), 578, "(リソース型, 要素型) の組数が変わった");
}

/// 列と並びの契約——`(cfn_resource, element_type, field)` で整列。並べ替えを外すと、
/// 再生成のたびに意味のない差分が出る（docs/38 §4.1）。
#[test]
fn the_table_is_sorted_and_well_formed() {
    let rows = rows();
    let mut last: Option<(&str, &str, &str)> = None;
    for r in &rows {
        assert_eq!(r.len(), 5, "列数が違う: {r:?}");
        assert!(r[0].starts_with("AWS::"), "リソース型でない: {r:?}");
        assert!(
            r[3].is_empty() || r[3] == "required",
            "required 列が真偽で書かれていない: {r:?}"
        );
        let key = (r[0].as_str(), r[1].as_str(), r[2].as_str());
        if let Some(prev) = last {
            assert!(prev < key, "並んでいない: {prev:?} → {key:?}");
        }
        last = Some(key);
    }
}

/// 同名で中身が違う要素型が実在する（docs/38 §3.3）——`(リソース型, 要素型)` で引くべき根拠。
/// 名前だけで引くと、Lambda の `EphemeralStorage` に ECS の必須が出る（逆も）。
#[test]
fn the_same_element_name_means_different_things_per_resource() {
    let rows = rows();
    let mut by: BTreeMap<(String, String), Vec<(String, bool)>> = BTreeMap::new();
    for r in &rows {
        by.entry((r[0].clone(), r[1].clone()))
            .or_default()
            .push((r[2].clone(), r[3] == "required"));
    }
    let of = |res: &str, el: &str| {
        by.get(&(res.to_string(), el.to_string()))
            .unwrap_or_else(|| panic!("{res} / {el} が無い"))
            .clone()
    };
    // フィールド名からして違う
    assert_eq!(
        of("AWS::Lambda::Function", "EphemeralStorage"),
        vec![("Size".to_string(), true)],
        "Lambda の EphemeralStorage が違う"
    );
    assert_eq!(
        of("AWS::ECS::TaskDefinition", "EphemeralStorage"),
        vec![("SizeInGiB".to_string(), false)],
        "ECS の EphemeralStorage が違う"
    );

    // 同名で中身が違う型が複数あることを数で固定する
    let mut differing = 0usize;
    let mut per_name: BTreeMap<String, BTreeSet<Vec<(String, bool)>>> = BTreeMap::new();
    for ((_, el), fields) in &by {
        let mut f = fields.clone();
        f.sort();
        per_name.entry(el.clone()).or_default().insert(f);
    }
    for shapes in per_name.values() {
        if shapes.len() > 1 {
            differing += 1;
        }
    }
    // 例: `Endpoint` は ElastiCache が `{Address, Port}`・RDS が `{Address, HostedZoneId, Port}`。
    // `Events::Rule` の `Targets` は ECS のタスク起動設定を抱え、同名で必須の付き方だけが違う
    // （`PlacementConstraint.Type` は `ECS::Service` で必須・`Events::Rule` で任意・docs/56 段2）。
    // CloudWatch の `Metric` 系も `AutoScaling::ScalingPolicy` と同名で中身が違う（docs/68 段3）
    assert_eq!(
        differing, 24,
        "同名で中身が違う要素型の数が変わった（名前引きの危険度が変わった）"
    );
}

/// 必須は型ごとに違う——`Tag` を一律に固定しない（docs/38 §5.4 の番人3）。
#[test]
fn required_fields_are_per_resource_not_per_name() {
    let rows = rows();
    let req = |res: &str, el: &str| -> BTreeSet<String> {
        rows.iter()
            .filter(|r| r[0] == res && r[1] == el && r[3] == "required")
            .map(|r| r[2].clone())
            .collect()
    };
    // 同じ `Tag` でも required が違う型が在る——一律 `[Key, Value]` は嘘になる
    let shapes: BTreeSet<BTreeSet<String>> = rows
        .iter()
        .filter(|r| r[1] == "Tag")
        .map(|r| r[0].clone())
        .collect::<BTreeSet<_>>()
        .iter()
        .map(|res| req(res, "Tag"))
        .collect();
    assert!(
        shapes.len() > 1,
        "Tag の required が全型で同じになっている（実データでは違う）"
    );
}

/// 台帳が指している要素型は、表に在る（docs/38 §5.4 の番人1）。抽出から型を1つ落とすと落ちる。
#[test]
fn every_named_type_in_the_ledger_has_its_element_schema() {
    let ledger = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/property-ledger.tsv"
    ))
    .expect("台帳が無い");
    let have: BTreeSet<(String, String)> = rows()
        .iter()
        .map(|r| (r[0].clone(), r[1].clone()))
        .collect();
    let mut missing: Vec<String> = Vec::new();
    for line in ledger.lines().filter(|l| !l.starts_with('#')).skip(1) {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 4 {
            continue;
        }
        let (res, ty) = (f[1], f[3]);
        // `array<Tag>` / `Tag` のような名前付きだけを見る
        let name = ty
            .strip_prefix("array<")
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or(ty);
        // 素の型・列挙・object は要素スキーマを持たない
        if name.is_empty()
            || name.chars().next().is_some_and(|c| c.is_lowercase())
            || name.starts_with("enum(")
            || name == "object"
            || name.contains('|')
        {
            continue;
        }
        // 名前は付いているが構造ではないもの（docs/38 §3.4）。台帳の `type` 列は `$ref` の
        // 末尾の名前を取るだけなので、中身が文字列でも「名前付き」に見える。黙って通さず名指しする。
        //
        // | 理由 | 型 |
        // |---|---|
        // | 列挙・ただの文字列 | `ConnectionMode` / `RecursiveLoop` / `Arn`（S3）/ `InferenceProfileStatus` / `InferenceProfileType` / Bedrock 段5 の列挙6件 |
        // | `pattern` で縛った文字列 | `FoundationModel`（ARN の形） |
        // | `patternProperties` だけのオブジェクト（決まった欄が無い） | `TagsMap` 2件 |
        //
        // `InferenceProfileModelSource` は本物のオブジェクト（`oneOf` の枝が1つ）なので入れない
        // ——「出ないから例外にする」で済ませず、生成器の側を直した。
        const NOT_OBJECTS: [(&str, &str); 14] = [
            ("AWS::Bedrock::Agent", "AgentCollaboration"),
            ("AWS::Bedrock::Agent", "AgentStatus"),
            ("AWS::Bedrock::Agent", "FoundationModel"),
            ("AWS::Bedrock::Agent", "OrchestrationType"),
            ("AWS::Bedrock::Agent", "TagsMap"),
            ("AWS::Bedrock::DataSource", "DataDeletionPolicy"),
            ("AWS::Bedrock::DataSource", "DataSourceStatus"),
            ("AWS::Bedrock::KnowledgeBase", "KnowledgeBaseStatus"),
            ("AWS::Bedrock::KnowledgeBase", "TagsMap"),
            (
                "AWS::Bedrock::ApplicationInferenceProfile",
                "InferenceProfileStatus",
            ),
            (
                "AWS::Bedrock::ApplicationInferenceProfile",
                "InferenceProfileType",
            ),
            ("AWS::CloudFront::Distribution", "ConnectionMode"),
            ("AWS::Lambda::Function", "RecursiveLoop"),
            ("AWS::S3::Bucket", "Arn"),
        ];
        if NOT_OBJECTS.contains(&(res, name)) {
            continue;
        }
        if !have.contains(&(res.to_string(), name.to_string())) {
            missing.push(format!("{res} / {name}"));
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "台帳が指しているのに要素スキーマが無い:\n{}",
        missing.join("\n")
    );
}

// =============================================================================
// 段2: TSV → `ELEMENT_FIELDS`（docs/38 §5.4 の番人2・3・6）
// =============================================================================

/// `(cfn_type, element)` の両方で引いている（番人2）。名前だけで引くと `EphemeralStorage` が
/// 食い違う——Lambda は `{Size}`（必須）、ECS は `{SizeInGiB}`（必須なし）。
#[test]
fn the_lookup_uses_the_resource_type_not_just_the_name() {
    use iac_core::ledger::{element_fields, required_element_fields};

    let lambda = element_fields("AWS::Lambda::Function", "EphemeralStorage");
    let ecs = element_fields("AWS::ECS::TaskDefinition", "EphemeralStorage");
    assert_eq!(lambda.len(), 1, "{lambda:?}");
    assert_eq!(ecs.len(), 1, "{ecs:?}");
    assert_eq!(lambda[0].field, "Size");
    assert_eq!(ecs[0].field, "SizeInGiB");
    // 必須まで違う
    assert_eq!(
        required_element_fields("AWS::Lambda::Function", "EphemeralStorage"),
        vec!["Size"]
    );
    assert!(
        required_element_fields("AWS::ECS::TaskDefinition", "EphemeralStorage").is_empty(),
        "ECS の EphemeralStorage に必須が出ている"
    );

    // 無い組は空——推測で他の型のものを返さない
    assert!(element_fields("AWS::S3::Bucket", "EphemeralStorage").is_empty());
    assert!(element_fields("AWS::Lambda::Function", "NoSuchElement").is_empty());
}

/// 必須は型ごとに引ける（番人3）。`Tag` を一律 `[Key, Value]` にすると、必須の無い型で嘘になる。
#[test]
fn required_fields_come_from_the_resource_not_a_fixed_table() {
    use iac_core::ledger::required_element_fields;

    // 実データで「Tag の必須が型ごとに違う」ことを示す
    let mut shapes: BTreeSet<Vec<&'static str>> = BTreeSet::new();
    for res in [
        "AWS::EC2::Instance",
        "AWS::Lambda::Function",
        "AWS::ECS::Service",
        "AWS::S3::Bucket",
        "AWS::SQS::Queue",
    ] {
        shapes.insert(required_element_fields(res, "Tag"));
    }
    assert!(
        shapes.len() > 1,
        "Tag の必須が全型で同じ（実データでは違う）: {shapes:?}"
    );
    // 「必須なし」も答えとして返す——空を隠さない（docs/38 §5.3）
    assert!(
        shapes.iter().any(|s| s.is_empty()),
        "必須の無い Tag が1つも無い"
    );
}

/// 表と生成物が食い違っていない（番人6・再生成し忘れ）。`property_defs.py --check` が
/// 台帳と要素スキーマの両方を見る。
#[test]
fn the_generated_rust_matches_the_element_table() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = std::process::Command::new("python3")
        .current_dir(&root)
        .args([
            "tools/property_defs.py",
            "--check",
            "assets/property-ledger.tsv",
            "crates/iac_core/src/ledger_generated.rs",
        ])
        .output()
        .expect("python3 を起動できない");
    assert!(
        out.status.success(),
        "生成物が台帳／要素スキーマとずれている（再生成し忘れ？）\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// 表の全行が生成物に載っている——落ちた行が黙って消えない。
#[test]
fn every_row_in_the_table_reaches_the_generated_rust() {
    use iac_core::ledger::element_fields;
    let rows = rows();
    let mut checked = 0usize;
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for r in &rows {
        pairs.insert((r[0].clone(), r[1].clone()));
    }
    for (res, el) in &pairs {
        let want: Vec<&str> = rows
            .iter()
            .filter(|r| &r[0] == res && &r[1] == el)
            .map(|r| r[2].as_str())
            .collect();
        let got: Vec<&str> = element_fields(res, el).iter().map(|e| e.field).collect();
        assert_eq!(got, want, "{res} / {el} の中身がずれている");
        checked += want.len();
    }
    assert_eq!(checked, rows.len(), "全行を見ていない");
}

// =============================================================================
// 段3: 画面に出す1行（docs/38 §5.3）
// =============================================================================

/// 必須が在るなら名指しする（docs/27 §3.2 ①）。
#[test]
fn the_shape_line_names_the_required_fields() {
    use game_app::play::project::edit::element_shape;
    let def =
        iac_core::ledger::find("AWS::Lambda::Function", "EphemeralStorage").expect("台帳に無い");
    let line = element_shape(def).expect("形が出ない");
    assert!(line.contains("EphemeralStorage"), "{line}");
    assert!(
        line.contains("必須: Size"),
        "必須を名指ししていない: {line}"
    );
    assert!(line.contains("1項目"), "項目数が出ていない: {line}");
}

/// 必須が複数でも全部は並べない——全部並べると最長125文字になり、1行で読めない
/// （全部を知りたいときは生 JSON 欄が答え）。
///
/// 組み立てを試験側に写さず、台帳に実在する行（`InventoryConfigurations` は必須5件）で
/// 本番の `element_shape` を直に呼ぶ。
#[test]
fn many_required_fields_are_not_all_listed() {
    use game_app::play::project::edit::element_shape;

    // 前提: この要素型の必須は5件
    let req =
        iac_core::ledger::required_element_fields("AWS::S3::Bucket", "InventoryConfiguration");
    assert_eq!(req.len(), 5, "前提が崩れている（必須が5件でない）: {req:?}");
    let first = req[0];

    // 本番の関数を直に呼ぶ
    let def =
        iac_core::ledger::find("AWS::S3::Bucket", "InventoryConfigurations").expect("台帳に無い");
    let line = element_shape(def).expect("形が出ない");

    assert!(
        line.contains(&format!("必須: {first} ほか4")),
        "必須を全部並べている（折り返して読めない）: {line}"
    );
    for never in &req[1..] {
        assert!(!line.contains(never), "2件目以降を名指ししている: {line}");
    }
    // 1行に収まる長さ
    assert!(
        line.chars().count() < 60,
        "1行が長すぎる（{}文字）: {line}",
        line.chars().count()
    );
}

/// 必須が無いときは「必須なし」と書く——空を隠さない（docs/38 §5.3）。出さないと「読み込み中」に見える。
#[test]
fn the_shape_line_says_so_when_nothing_is_required() {
    use game_app::play::project::edit::element_shape;
    let def =
        iac_core::ledger::find("AWS::ECS::TaskDefinition", "EphemeralStorage").expect("台帳に無い");
    let line = element_shape(def).expect("形が出ない");
    assert!(line.contains("必須なし"), "空を隠している: {line}");
    // 中身は Lambda と違う
    assert!(!line.contains("Size,"), "{line}");
}

/// 要素スキーマが無いものには何も出さない（docs/38 §3.4）。`ConnectionMode` / `RecursiveLoop`
/// は名前付きなのに実物が文字列——推測で `{"…": "…"}` を出さない。
#[test]
fn nothing_is_shown_for_named_types_that_are_really_strings() {
    use game_app::play::project::edit::element_shape;
    for (res, prop) in [
        // 台帳の行名は入れ子の経路で書く（以前は `ConnectionMode` で引いて行が無く、黙って飛ばしていた）
        (
            "AWS::CloudFront::Distribution",
            "DistributionConfig.ConnectionMode",
        ),
        ("AWS::Lambda::Function", "RecursiveLoop"),
    ] {
        // 行が無ければ落とす——`continue` だと台帳から消えた日に何も見ずに通る（docs/71 R3-3）
        let def = iac_core::ledger::find(res, prop)
            .unwrap_or_else(|| panic!("{res}/{prop} が台帳に無い——試験が対象を見失っている"));
        assert_eq!(
            element_shape(def),
            None,
            "{res}/{prop} に形を出している（実物は文字列）"
        );
    }
    // 素のスカラーにも出さない
    let def = iac_core::ledger::find("AWS::Lambda::Function", "MemorySize").expect("台帳に無い");
    assert_eq!(element_shape(def), None, "スカラーに形を出している");
}

/// `array<Tag>` の中身も見る——リストの要素型で引く。
#[test]
fn a_list_of_named_elements_shows_the_element_shape() {
    use game_app::play::project::edit::element_shape;
    let def = iac_core::ledger::find("AWS::EC2::Instance", "Tags").expect("台帳に無い");
    let line = element_shape(def).expect("形が出ない");
    assert!(line.contains("Tag"), "{line}");
    assert!(line.contains("2項目"), "{line}");
}
