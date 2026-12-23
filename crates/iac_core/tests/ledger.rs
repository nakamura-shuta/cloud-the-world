//! B2: 台帳TSV → `PropertyDef` の生成がずれていないことを固定する（docs/18 §4）。
//!
//! `ledger_generated.rs` は生成物なので、台帳を更新して再生成し忘れると静かにずれる
//! （同じ判断が2箇所にあり、片方だけ古くなる）。ここで TSV と突き合わせておけば、忘れたときに落ちる。

use std::collections::{BTreeMap, BTreeSet};

use iac_core::ledger::{self, Editability, PropType, ScalarType, Sensitivity, SimEffect, State};

const LEDGER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/property-ledger.tsv"
));

/// TSVのデータ行を `列名 → 値` にして返す。
fn tsv_rows() -> Vec<BTreeMap<&'static str, &'static str>> {
    let mut lines = LEDGER
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    let header: Vec<&str> = lines.next().expect("ヘッダ行").split('\t').collect();
    lines
        .map(|l| header.iter().copied().zip(l.split('\t')).collect())
        .collect()
}

// =============================================================================
// 生成物と台帳のずれ
// =============================================================================

#[test]
fn every_ledger_row_became_a_definition() {
    let rows = tsv_rows();
    assert_eq!(
        ledger::all().len(),
        rows.len(),
        "台帳の行数と定義の件数が違う。**再生成し忘れ**の可能性: \
         python3 tools/property_defs.py assets/property-ledger.tsv \
         crates/iac_core/src/ledger_generated.rs"
    );

    let from_tsv: BTreeSet<(&str, &str)> = rows
        .iter()
        .map(|r| (r["cfn_resource"], r["cfn_property"]))
        .collect();
    let from_defs: BTreeSet<(&str, &str)> =
        ledger::all().iter().map(|d| (d.cfn_type, d.name)).collect();
    assert_eq!(
        from_tsv, from_defs,
        "台帳と定義で (型, プロパティ) が食い違う"
    );
}

#[test]
fn the_judgement_columns_survived_the_generation() {
    // state と sensitivity は判断そのもの（docs/15）。ずれると
    // 「持たないと決めた秘密を持ってしまう」ような取り違えが起きる
    let states = [
        ("✅", State::Modeled),
        ("📦", State::HeldOnly),
        ("📥", State::ImportOnly),
        ("➖", State::NotHeld),
    ];
    let sensitivities = [
        ("normal", Sensitivity::Normal),
        ("may-secret", Sensitivity::MaySecret),
        ("has-sensitive-child", Sensitivity::HasSensitiveChild),
        ("secret", Sensitivity::Secret),
    ];
    for row in tsv_rows() {
        let def = ledger::find(row["cfn_resource"], row["cfn_property"]).unwrap_or_else(|| {
            panic!(
                "定義が無い: {} {}",
                row["cfn_resource"], row["cfn_property"]
            )
        });
        let want_state = states
            .iter()
            .find(|(mark, _)| *mark == row["state"])
            .unwrap_or_else(|| panic!("未知の state: {:?}", row["state"]))
            .1;
        let want_sens = sensitivities
            .iter()
            .find(|(name, _)| *name == row["sensitivity"])
            .unwrap_or_else(|| panic!("未知の sensitivity: {:?}", row["sensitivity"]))
            .1;
        assert_eq!(def.state, want_state, "state がずれた: {}", def.name);
        assert_eq!(
            def.sensitivity, want_sens,
            "sensitivity がずれた: {}",
            def.name
        );
        assert_eq!(
            def.service, row["service"],
            "service がずれた: {}",
            def.name
        );
        assert_eq!(
            def.cdk_prop, row["cdk_prop"],
            "cdk_prop がずれた: {}",
            def.name
        );
        assert_eq!(
            def.cli_flag, row["cli_flag"],
            "cli_flag がずれた: {}",
            def.name
        );
        assert_eq!(def.note, row["note"], "note がずれた: {}", def.name);
    }
}

#[test]
fn the_sim_effect_axis_survived_the_generation() {
    // `state` とは別の軸。落とすと「🔨未実装」と「➖効果なし」を区別できず、
    // UI で「効きません」と嘘をつく
    let table = [
        ("✅", SimEffect::Effective),
        ("🔨", SimEffect::NotImplemented),
        ("➖", SimEffect::NoEffect),
    ];
    let mut counts = BTreeMap::new();
    for row in tsv_rows() {
        let def = ledger::find(row["cfn_resource"], row["cfn_property"]).expect("定義");
        let want = table
            .iter()
            .find(|(mark, _)| *mark == row["sim_effect"])
            .unwrap_or_else(|| panic!("未知の sim_effect: {:?}", row["sim_effect"]))
            .1;
        assert_eq!(def.sim_effect, want, "sim_effect がずれた: {}", def.name);
        *counts.entry(row["sim_effect"]).or_insert(0usize) += 1;
    }
    // 3種すべてが実在すること。1種に潰れていたら軸として死んでいる
    assert_eq!(
        counts.len(),
        3,
        "sim_effect が3種そろっていない: {counts:?}"
    );
}

/// `✅➖` の行数（docs/55 §8.2）。
///
/// `State::Modeled` の定義は「シムかゲームの概念に写像されている」なので、「ゲームでは設定でき
/// 正本へ書けるが、実物でも性能・料金には効かない」行は在りうる（IAM の参照など）。`✅➖` を
/// 禁じると `🔨` へ逃げることになり、`SimEffect` の注記が禁じている「`NoEffect` と
/// `NotImplemented` を混ぜる」をやってしまう。
///
/// 禁止をやめる代わりに数で固定し、「編集させたいから ✅ にする」が無自覚に増えるのを止める。
/// 増減したら同じコミットでここを直すこと。✅ にする理由は次の3つ（経緯は docs/56 段2・
/// docs/57・docs/60 段5）:
///
/// - 編集させたいが、権限は予測に入れない（IAM の参照・`AWS::Events::Rule.RoleArn`）
/// - 診断が読む（`AWS::SNS::Topic.TopicName`——FIFO は名前が `.fifo` で終わる必要が在る）
/// - 必須の欄は打てなければならない——📦 は編集できず（`Editability::HeldOnly`）、配置は何も
///   書かないので、作った正本が不正なまま直せない（Bedrock の関連リソース）
///
/// ここが増えるのは「編集させたい」が増えたということで、シムが賢くなったということではない。
const EXPECTED_MODELED_WITHOUT_EFFECT: usize = 29;

#[test]
fn a_row_that_does_not_affect_anything_is_not_the_same_as_one_we_have_not_built() {
    // `✅➖` は「設定でき正本へ書けるが、実物でも性能・料金に効かない」。数で固定する
    // （理由は上の定数のところ）
    let modeled_without_effect: Vec<&str> = ledger::all()
        .iter()
        .filter(|d| d.state == State::Modeled && d.sim_effect == SimEffect::NoEffect)
        .map(|d| d.name)
        .collect();
    assert_eq!(
        modeled_without_effect.len(),
        EXPECTED_MODELED_WITHOUT_EFFECT,
        "✅➖ の行数が変わった: {modeled_without_effect:?}"
    );
    // 🔨 は「実物では効くが未実装」——未実装なのだから ✅モデル化 では説明できない
    // 行が大半のはず。ここが0件なら軸が潰れている
    let pending = ledger::all()
        .iter()
        .filter(|d| d.sim_effect == SimEffect::NotImplemented)
        .count();
    assert!(pending > 0, "🔨（未実装）が1件も無い");
    // `✅✅`（現に効いている）も残っていること——`✅➖` を許したことで
    // 「✅ は全部 ➖ でよい」に倒れていないかを見る
    let effective = ledger::all()
        .iter()
        .filter(|d| d.state == State::Modeled && d.sim_effect == SimEffect::Effective)
        .count();
    assert!(effective > 0, "✅✅（現に効いている）が1件も無い");
}

#[test]
fn the_flags_survived_the_generation() {
    for row in tsv_rows() {
        let def = ledger::find(row["cfn_resource"], row["cfn_property"]).expect("定義");
        let raw: BTreeSet<&str> = row["flags"].split('|').filter(|s| !s.is_empty()).collect();
        let f = def.flags;
        assert_eq!(
            f.required,
            raw.contains("required"),
            "required: {}",
            def.name
        );
        assert_eq!(
            f.create_only,
            raw.contains("createOnly"),
            "createOnly: {}",
            def.name
        );
        assert_eq!(
            f.read_only,
            raw.contains("readOnly"),
            "readOnly: {}",
            def.name
        );
        assert_eq!(
            f.write_only,
            raw.contains("writeOnly"),
            "writeOnly: {}",
            def.name
        );
        assert_eq!(
            f.deprecated,
            raw.contains("deprecated"),
            "deprecated: {}",
            def.name
        );
    }
}

#[test]
fn the_type_column_was_parsed_not_guessed() {
    // 代表例を台帳の実データで固定する。パーサの分岐を1つずつ通す
    let cases: &[(&str, &str, PropType)] = &[
        // scalar
        (
            "AWS::EC2::Instance",
            "InstanceType",
            PropType::Scalar(ScalarType::Str),
        ),
        (
            "AWS::SQS::Queue",
            "DelaySeconds",
            PropType::Scalar(ScalarType::Int),
        ),
        (
            "AWS::SQS::Queue",
            "FifoQueue",
            PropType::Scalar(ScalarType::Bool),
        ),
        // array<scalar> と array<構造体>
        (
            "AWS::EC2::Instance",
            "SecurityGroupIds",
            PropType::List(&PropType::Scalar(ScalarType::Str)),
        ),
        (
            "AWS::EC2::Instance",
            "Tags",
            PropType::List(&PropType::Named("Tag")),
        ),
        // 名前付き構造体（展開しない）
        (
            "AWS::S3::Bucket",
            "PublicAccessBlockConfiguration",
            PropType::Named("PublicAccessBlockConfiguration"),
        ),
        ("AWS::Lambda::Function", "Code", PropType::Named("Code")),
        // 台帳の `object`（構造の名前すら無い）と `object|string`（片方に決められない）は
        // 別物。混ぜると「JSON欄」と「文字列でも書ける欄」の区別が消える
        ("AWS::EC2::Instance", "CpuOptions", PropType::Opaque),
        ("AWS::SQS::Queue", "RedrivePolicy", PropType::Union),
    ];
    for (cfn_type, name, want) in cases {
        let def =
            ledger::find(cfn_type, name).unwrap_or_else(|| panic!("台帳に無い: {cfn_type} {name}"));
        assert_eq!(def.ty, *want, "{cfn_type} {name} の型");
    }
}

#[test]
fn every_row_type_round_trips_back_to_the_ledger() {
    // 代表例だけだと `array<Origin>` のような1件しかない形の誤変換を見逃す。
    // 全行を台帳の書き方へ戻して突き合わせる
    let mut elided = 0;
    for row in tsv_rows() {
        let def = ledger::find(row["cfn_resource"], row["cfn_property"]).expect("定義");
        let raw = row["type"];
        // 省略つき列挙だけは戻らないことが正しい（値が欠けた一覧を出さないため）
        if raw.starts_with("enum(") && raw.contains('…') {
            elided += 1;
            assert_eq!(def.ty, PropType::Scalar(ScalarType::Str));
            continue;
        }
        assert_eq!(
            def.ty.to_ledger_type(),
            raw,
            "{} {} の型が台帳へ戻らない",
            def.cfn_type,
            def.name
        );
    }
    assert!(elided > 0, "省略つき列挙が消えたら上の分岐は死んでいる");
}

#[test]
fn a_named_type_is_a_bare_name_not_a_swallowed_structure() {
    // `Named` は解析の最後の受け皿なので、`array<X>` や `enum(...)` を取りこぼすと丸ごとここへ
    // 落ちる。落ちても台帳へは同じ字面で戻るので、上の往復テストだけでは気付けない——名前に
    // 構造が混ざっていないことを別に見る
    for def in ledger::all() {
        let mut stack = vec![def.ty];
        while let Some(ty) = stack.pop() {
            match ty {
                PropType::Named(name) => {
                    assert!(
                        !name.contains(['<', '>', '|', '(', ')', ',']),
                        "{} {} の Named に構造が混ざっている: {name:?}",
                        def.cfn_type,
                        def.name
                    );
                    assert!(
                        !["string", "integer", "boolean", "number", "object"].contains(&name),
                        "{} {} でスカラー/objectが Named へ落ちている: {name:?}",
                        def.cfn_type,
                        def.name
                    );
                }
                PropType::List(inner) => stack.push(*inner),
                PropType::Scalar(_) | PropType::Enum(_) | PropType::Opaque | PropType::Union => {}
            }
        }
    }
}

#[test]
fn an_enum_with_an_elided_tail_does_not_pretend_to_be_complete() {
    // 台帳が `…` で省略している列挙を `Enum` にすると、一部だけの一覧を
    // 「選べる値」として UI に出してしまう。素の文字列へ落としてあること
    let elided: Vec<_> = tsv_rows()
        .into_iter()
        .filter(|r| r["type"].starts_with("enum(") && r["type"].contains('…'))
        .collect();
    assert!(
        !elided.is_empty(),
        "省略つき列挙が台帳から消えたらこのテストは無意味"
    );
    for row in elided {
        let def = ledger::find(row["cfn_resource"], row["cfn_property"]).expect("定義");
        assert_eq!(
            def.ty,
            PropType::Scalar(ScalarType::Str),
            "省略つき列挙 {:?} を Enum にしている",
            row["type"]
        );
    }

    // 省略の無い列挙は値をすべて持つ
    let def = ledger::find("AWS::ECS::Service", "LaunchType").expect("定義");
    let PropType::Enum(members) = def.ty else {
        panic!("列挙として解析されていない: {:?}", def.ty)
    };
    assert_eq!(members, ["EC2", "FARGATE", "EXTERNAL"]);
}

#[test]
fn a_sensitive_child_path_belongs_to_one_type_and_one_property() {
    // 子パスの引き方（docs/17 §6.1a）。型とプロパティの両方で絞る。
    //
    // いまはどれも「その名前を持つ型が1つだけ」なので、実データを回すだけでは絞りの片方が
    // 消えても気付けない——`Code` や `Actions` を持つ型が増えた瞬間に、別のリソースの
    // 秘密パスを適用することになる
    let lambda = ledger::sensitive_paths("AWS::Lambda::Function", "Code");
    assert_eq!(lambda.len(), 1, "Lambdaの Code に子パスが無い");
    assert_eq!(lambda[0].path, ".ZipFile");
    assert_eq!(lambda[0].sensitivity, Sensitivity::MaySecret);

    // 型が違えば引けない（プロパティ名だけで引いていたら通ってしまう）
    assert!(
        ledger::sensitive_paths("AWS::SQS::Queue", "Code").is_empty(),
        "型を見ずにプロパティ名だけで子パスを引いている"
    );
    // プロパティが違えば引けない（型だけで引いていたら通ってしまう）
    assert!(
        ledger::sensitive_paths("AWS::Lambda::Function", "Handler").is_empty(),
        "プロパティを見ずに型だけで子パスを引いている"
    );

    // ALB の OIDC シークレットは秘密の本文（import で落とす側）
    let listener =
        ledger::sensitive_paths("AWS::ElasticLoadBalancingV2::Listener", "DefaultActions");
    assert_eq!(listener.len(), 1);
    assert_eq!(listener[0].path, "[*].AuthenticateOidcConfig.ClientSecret");
    assert_eq!(listener[0].sensitivity, Sensitivity::Secret);
}

#[test]
fn every_sensitive_path_points_at_a_property_that_exists() {
    // 手書きの判断が台帳とずれていないか——存在しないプロパティに子パスを付けても、
    // 実行時には黙って何も起きない
    for sp in ledger::all_sensitive_paths() {
        let def = ledger::find(sp.cfn_type, sp.property)
            .unwrap_or_else(|| panic!("子パスの親が台帳に無い: {} {}", sp.cfn_type, sp.property));
        // 親は行としては保持する（子だけ落とす）ので ➖ ではない
        assert_ne!(
            def.state,
            State::NotHeld,
            "{} {} は行ごと落とす対象なのに子パスが付いている",
            sp.cfn_type,
            sp.property
        );
        // 親に「子に感度がある」印が付いていること
        assert_eq!(
            def.sensitivity,
            Sensitivity::HasSensitiveChild,
            "{} {} に子パスが在るのに has-sensitive-child でない",
            sp.cfn_type,
            sp.property
        );
    }
}

// =============================================================================
// 引き方
// =============================================================================

#[test]
fn the_table_is_sorted_so_the_lookup_can_be_binary() {
    // 並んでいることが二分探索の前提。生成側が並べ替えをやめたら、線形探索へ
    // 静かに劣化するのではなく、ここで落ちる
    let keys: Vec<(&str, &str)> = ledger::all().iter().map(|d| (d.cfn_type, d.name)).collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted, "定義表が (cfn_type, name) で整列していない");
    sorted.dedup();
    assert_eq!(sorted.len(), keys.len(), "同じ (型, プロパティ) が2件ある");
}

#[test]
fn looking_up_by_type_and_name_finds_the_right_row() {
    let def = ledger::find("AWS::SQS::Queue", "FifoQueue").expect("SQSのFifoQueue");
    assert_eq!(def.service, "sqs");
    assert_eq!(def.ty, PropType::Scalar(ScalarType::Bool));

    // 型が違えば別物。同じプロパティ名が複数の型に在る（`Tags` など）
    assert!(ledger::find("AWS::S3::Bucket", "FifoQueue").is_none());
    assert!(ledger::find("AWS::Nonexistent::Type", "FifoQueue").is_none());
    assert!(ledger::find("AWS::SQS::Queue", "NotAProperty").is_none());

    let tag_holders: BTreeSet<&str> = ledger::all()
        .iter()
        .filter(|d| d.name == "Tags")
        .map(|d| d.cfn_type)
        .collect();
    assert!(
        tag_holders.len() > 1,
        "同名プロパティが複数の型に在る前提が崩れた"
    );
}

#[test]
fn asking_for_a_type_returns_exactly_that_types_rows() {
    let rows = ledger::for_type("AWS::SQS::Queue");
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|d| d.cfn_type == "AWS::SQS::Queue"),
        "他の型が混ざっている"
    );
    let expected = tsv_rows()
        .iter()
        .filter(|r| r["cfn_resource"] == "AWS::SQS::Queue")
        .count();
    assert_eq!(rows.len(), expected, "台帳の件数と合わない");

    // 前後の型を巻き込まない（partition_point の境界）
    for cfn_type in ["AWS::SQS::Queu", "AWS::SQS::QueueX", "AWS::Nope::Nope"] {
        assert!(
            ledger::for_type(cfn_type).is_empty(),
            "{cfn_type} で行が返った"
        );
    }
    // 全型を足すと全件になる（どれも取りこぼしていない）
    let types: BTreeSet<&str> = ledger::all().iter().map(|d| d.cfn_type).collect();
    let total: usize = types.iter().map(|t| ledger::for_type(t).len()).sum();
    assert_eq!(total, ledger::all().len());
}

// =============================================================================
// 編集可否（docs/18 §5.5）
// =============================================================================

#[test]
fn the_strongest_constraint_decides_editability() {
    // readOnly > createOnly > writeOnly。required と deprecated は直交
    let flags = |required, create_only, read_only, write_only, deprecated| iac_core::PropFlags {
        required,
        create_only,
        read_only,
        write_only,
        deprecated,
    };
    assert_eq!(
        flags(false, true, true, false, false).editability(),
        Editability::ReadOnly,
        "readOnly が createOnly に負けている"
    );
    assert_eq!(
        flags(false, true, false, true, false).editability(),
        Editability::CreateOnly,
        "createOnly が writeOnly に負けている"
    );
    assert_eq!(
        flags(false, false, false, true, false).editability(),
        Editability::Editable,
        "writeOnly だけで編集を止めている"
    );
    // 非推奨でも設定はできる（docs/15）
    assert_eq!(
        flags(true, false, false, false, true).editability(),
        Editability::Editable,
        "required か deprecated が編集可否を変えている"
    );
    // `createOnly|writeOnly` は両方の注記が要る
    let both = flags(false, true, false, true, false);
    assert_eq!(both.editability(), Editability::CreateOnly);
    assert!(both.is_write_only());
}

#[test]
fn a_held_only_row_cannot_be_edited_whatever_the_flags_say() {
    // docs/18 §5.5.1: 📦はシムに効かないので詳細表示だけ。`state` が唯一の正本
    // ——プロパティ名のリストは持たない
    let row = |state, flags| ledger::PropertyDef {
        cfn_type: "AWS::Test::Thing",
        name: "Hypothetical",
        service: "test",
        ty: PropType::Scalar(ScalarType::Str),
        flags,
        state,
        // `sim_effect` は見ない——✅🔨（盤面の判断だがまだ効かせていない）を
        // 編集不可にすると `rds/DBInstanceClass` のような中核が死ぬ
        sim_effect: SimEffect::NotImplemented,
        sensitivity: Sensitivity::Normal,
        cdk_prop: "",
        cli_flag: "",
        note: "",
    };
    let flags = |create_only, read_only| iac_core::PropFlags {
        required: false,
        create_only,
        read_only,
        write_only: false,
        deprecated: false,
    };

    // 制約なしでも 📦 なら編集不可
    assert_eq!(
        row(State::HeldOnly, flags(false, false)).editability(),
        Editability::HeldOnly,
        "📦 を編集できることにしている"
    );
    // `createOnly` より強い——配置前でも触らせない（配置の前後で扱いが変わらない）
    assert_eq!(
        row(State::HeldOnly, flags(true, false)).editability(),
        Editability::HeldOnly,
        "📦 が createOnly に負けている"
    );
    // `readOnly` のほうが強い（§5.5.1 の並び順）。実物でも設定できない
    assert_eq!(
        row(State::HeldOnly, flags(false, true)).editability(),
        Editability::ReadOnly,
        "readOnly が 📦 に負けている"
    );

    // ✅ は `flags` の規則がそのまま効く（§5.5 は 📦 以外で変わっていない）
    assert_eq!(
        row(State::Modeled, flags(false, false)).editability(),
        Editability::Editable,
        "✅ まで編集不可にしている（sim_effect で決めていないか）"
    );
    assert_eq!(
        row(State::Modeled, flags(true, false)).editability(),
        Editability::CreateOnly
    );
    // 📥 は readOnly なので元から編集不可
    assert_eq!(
        row(State::ImportOnly, flags(false, true)).editability(),
        Editability::ReadOnly
    );
}

#[test]
fn read_only_and_import_only_are_the_same_rows() {
    // docs/17 §2: `readOnly` ＝ 📥取り込みのみ。台帳生成の自動規則で、
    // ずれると export に出力値を混ぜてしまう
    for def in ledger::all() {
        if def.flags.read_only {
            assert_eq!(
                def.state,
                State::ImportOnly,
                "{} {} が readOnly なのに 📥 でない",
                def.cfn_type,
                def.name
            );
        }
        assert_eq!(
            def.state == State::ImportOnly,
            def.flags.read_only,
            "{} {} の 📥 と readOnly が食い違う",
            def.cfn_type,
            def.name
        );
    }
}

#[test]
fn the_only_rows_we_refuse_to_hold_are_secrets() {
    // docs/15: ➖持たない の理由は安全上のものに限る
    for def in ledger::all().iter().filter(|d| d.state == State::NotHeld) {
        assert_eq!(
            def.sensitivity,
            Sensitivity::Secret,
            "{} {} を秘密でない理由で ➖ にしている",
            def.cfn_type,
            def.name
        );
    }
    // 逆向き——秘密は必ず持たない
    for def in ledger::all()
        .iter()
        .filter(|d| d.sensitivity == Sensitivity::Secret)
    {
        assert_eq!(
            def.state,
            State::NotHeld,
            "{} {} が secret なのに保持している",
            def.cfn_type,
            def.name
        );
    }
}
