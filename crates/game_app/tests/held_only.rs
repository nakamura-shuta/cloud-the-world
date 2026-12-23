//! 📦保持のみ は詳細表示のみ・編集不可（docs/18 §5.5.1・2026-08-04）。
//!
//! 📦はシムに効かないので、触らせると「設定した効果がある」と嘘を教える（前の「📦でも
//! 編集できる」を覆した決定）。
//!
//! | | 固定すること |
//! |---|---|
//! | 1 | 全 📦 行が編集不可。台帳を回して全件見る（書き写さない） |
//! | 2 | ✅ の代表が編集できる（`rds/DBInstanceClass` が死んだら設計違反） |
//! | 3 | 編集不可でも 取り込み→保存→書き出し で値が失われない（UI の規則であって器の規則ではない） |
//! | 4 | 文言が理由を示す——`readOnly` / `createOnly` と区別できる |
//!
//! プロパティ名のリストは持たない（`state` から導く）——`state` を ✅ へ上げれば自動で編集できる。

use game_app::iac::export::{ExportSource, export_cfn_template};
use game_app::iac::import::import_cfn_template;
use game_app::persistence::sandbox::{SandboxSave, capture, restore};
use game_app::play::design::city::CityGraph;
use game_app::play::project::edit::{
    self, EditError, EditInput, EditTarget, Editing, NotEditable, begin, clearable, editable,
    respond,
};
use game_app::play::ui::inspector::{self, Badge, is_editable_now};
use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
use iac_core::ledger::{self, Editability, PropertyDef, SimEffect, State};
use iac_core::{IaCProperties, IaCResource, NodeBindings};
use sim_core::catalog::Catalog;

/// 欄へ字を入れる（`inline_edit.rs` と同じ形）。
fn type_into(target: &mut EditTarget, text: &str) {
    target.0.as_mut().expect("開いている").input = text.to_string();
}

fn id(s: &str) -> LogicalId {
    LogicalId::parse(s).unwrap()
}

fn def(cfn_type: &str, name: &str) -> &'static PropertyDef {
    ledger::find(cfn_type, name).unwrap_or_else(|| panic!("台帳に無い: {cfn_type} {name}"))
}

/// 欄の候補を引くためのカタログ（`tests/edit.rs` と同じ形）。📦 は開く前に止まるが、`begin` が受け取る。
fn catalog() -> &'static Catalog {
    static CATALOG: std::sync::LazyLock<Catalog> = std::sync::LazyLock::new(Catalog::slice_default);
    &CATALOG
}

/// 台帳の 📦 行すべて。
fn held_only() -> Vec<&'static PropertyDef> {
    ledger::all()
        .iter()
        .filter(|d| d.state == State::HeldOnly)
        .collect()
}

// =============================================================================
// 1. 全 📦 行が編集不可（台帳を回して全件）
// =============================================================================

#[test]
fn every_held_only_row_is_uneditable() {
    // 代表例だけ見ない——名前を書き写すと、台帳が増えたときに漏れる
    let rows = held_only();
    assert!(
        !rows.is_empty(),
        "台帳に 📦 が1行も無い（前提が崩れている）"
    );

    for d in rows {
        let at = format!("{} {}", d.cfn_type, d.name);
        // 判断は台帳の側（`PropertyDef::editability`）
        assert_eq!(
            d.editability(),
            Editability::HeldOnly,
            "{at} が 📦 なのに 📦 の規則で止まっていない"
        );
        // 配置前でも編集できない（`createOnly` と違う）
        assert!(!is_editable_now(d), "配置前に 📦 を編集できる: {at}");
        assert!(!is_editable_now(d), "配置後に 📦 を編集できる: {at}");

        // 理由も 📦 のもの（`readOnly` や `createOnly` に化けていない）
        assert_eq!(editable(d), Err(NotEditable::HeldOnly), "{at}");
        assert_eq!(editable(d), Err(NotEditable::HeldOnly), "{at}");
        // 欄を開くこともできない
        assert_eq!(
            begin(d, None, catalog()).unwrap_err(),
            NotEditable::HeldOnly,
            "{at}"
        );
        // 消すのも編集（別の道から抜けられては意味が無い）
        assert_eq!(
            clearable(d),
            Err(EditError::NotEditable {
                why: NotEditable::HeldOnly
            }),
            "{at} を消せてしまう"
        );
    }
}

#[test]
fn a_held_only_row_still_shows_its_value() {
    // 隠すのではない（docs/18 §5.5.1「変わらないこと」）——値を出した上で編集させない。
    // 出さないと「取り込んだのに消えた」と同じに見える
    let mut props = IaCProperties::new();
    let mut bag = PropertyBag::new();
    bag.insert("Runtime".into(), CfnValue::Str("python3.12".into()));
    bag.insert("MemorySize".into(), CfnValue::num("512").unwrap());
    props
        .insert(
            id("Fn1"),
            IaCResource::with_properties("AWS::Lambda::Function", bag),
        )
        .unwrap();

    let groups = inspector::iac_details("lambda", &props, &[id("Fn1")]);
    let rows = &groups
        .iter()
        .find(|g| g.short_name == "Function")
        .expect("Function のグループ")
        .instances[0]
        .rows;
    let row = |name: &str| {
        rows.iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("{name} の行が無い"))
    };

    // 📦: 値は見える・編集はできない
    let runtime = row("Runtime");
    assert_eq!(runtime.def.map(|d| d.state), Some(State::HeldOnly));
    assert_eq!(
        runtime.value.as_deref(),
        Some("python3.12"),
        "📦 の値を画面から消している"
    );
    assert!(!runtime.editable_now, "📦 を編集できることにしている");
    // 📦 の印は付けない——欄が出ないことで分かり、理由は触ったときの文言が言う（下の試験）
    assert!(!runtime.badges.contains(&Badge::HeldOnly));

    // ✅: 同じ画面で編集できる
    let memory = row("MemorySize");
    assert_eq!(memory.value.as_deref(), Some("512"));
    assert!(memory.editable_now, "✅ まで編集できなくなっている");
}

// =============================================================================
// 2. ✅ の代表は編集できる（中核が死んでいないか）
// =============================================================================

#[test]
fn the_modeled_properties_stay_editable() {
    // 盤面の判断になるものを触れなくしたら、ゲームとして成立しない
    for (cfn_type, name) in [
        ("AWS::EC2::Instance", "InstanceType"),
        ("AWS::Lambda::Function", "MemorySize"),
        ("AWS::Lambda::Function", "Timeout"),
        ("AWS::Lambda::Function", "Architectures"),
        ("AWS::RDS::DBInstance", "DBInstanceClass"),
    ] {
        let d = def(cfn_type, name);
        assert_eq!(d.state, State::Modeled, "{name} が ✅ でなくなっている");
        assert!(is_editable_now(d), "{name} を触れなくしている");
        assert!(editable(d).is_ok(), "{name} を触れなくしている");
    }

    // `sim_effect` ではなく `state` を見る——`DBInstanceClass` は ✅🔨（まだシムに効かせて
    // いない）なので、`sim_effect` で決めると RDS の中核が編集不可になる
    let rds = def("AWS::RDS::DBInstance", "DBInstanceClass");
    assert_eq!(rds.sim_effect, SimEffect::NotImplemented);
    assert!(
        is_editable_now(rds),
        "sim_effect で編集可否を決めている（✅🔨 が死ぬ）"
    );

    // 契約は「✅ は全部編集できる」ではなく、「✅ なら `HeldOnly` にされず、`flags` の規則
    // だけが効く」。台帳の ✅ 全件で確かめる
    let mut seen = 0;
    for d in ledger::all().iter().filter(|d| d.state == State::Modeled) {
        let at = format!("{} {}", d.cfn_type, d.name);
        // 本体: ✅ なら `editability` は `flags` の答えをそのまま返す
        assert_eq!(
            d.editability(),
            d.flags.editability(),
            "{at}: ✅ なのに flags の規則と違う答えになっている"
        );
        assert_ne!(
            d.editability(),
            Editability::HeldOnly,
            "{at}: ✅ に HeldOnly を被せている"
        );
        // `flags` の規則がそのまま効くことを、振る舞いで裏取りする
        match d.flags.editability() {
            // ✅ かつ `readOnly` は 📥 と食い違う（`iac_core/tests/ledger.rs` が固定）
            Editability::ReadOnly => panic!("{at} が ✅ かつ readOnly"),
            // ✅ の `createOnly` は配置後も触れる（docs/54 §11）。代償（置き換え）はバッジが言う
            Editability::CreateOnly => {
                assert!(is_editable_now(d), "{at} を触れなくしている");
            }
            Editability::Editable => {
                assert!(is_editable_now(d), "{at} を触れなくしている");
            }
            Editability::HeldOnly => unreachable!("flags は HeldOnly を返さない"),
        }
        seen += 1;
    }
    // `> 0` にしない——行が減っても気付けない
    assert_eq!(seen, EXPECTED_MODELED_ROWS, "台帳の ✅ の行数が変わった");
}

/// 台帳の `✅モデル化` の行数。増減したら同じコミットでここも直す
/// （`> 0` だと、✅ が1行に減っても「全件見た」ことになる）。
// 増えた経緯（判断の出典）: ネットワークの境界8型（docs/28・CIDR は入れない）・
// IGW の付け先（docs/35）・ASG の台数（docs/43 段2）・ElastiCache（docs/46 段2）・
// DBSubnetGroup（docs/52）・DynamoDB（docs/51・`KeySchema` は 📦）・API Gateway（docs/54）・
// IAM を指す側の8件（docs/55 §8.2 段2・IAM の型そのものは ✅ を持たない）・
// EventBridge の `Rule`（docs/56 段2）・SNS（docs/57）・Bedrock（docs/60・段5 の関連3型は
// 全部 `✅➖`。入れ子の深い設定も、📦 だと画面から触れないので ✅・docs/27 区分E）・
// CloudWatch の `MetricName`（docs/68 段3）。
const EXPECTED_MODELED_ROWS: usize = 137;

// =============================================================================
// 3. 編集不可でも値は失われない（UIの規則であって器の規則ではない）
// =============================================================================

/// 📦 のプロパティを含む Lambda（`Runtime` `Handler` `SnapStart`）。
///
/// `SnapStart` は docs/22 §4.3 が「効かない設定を触らせると不正な組み合わせを作れる」例。
const A_LAMBDA: &str = r#"{
  "Resources": {
    "Fn1": {
      "Type": "AWS::Lambda::Function",
      "Properties": {
        "MemorySize": 512,
        "Runtime": "python3.12",
        "Handler": "app.handler",
        "SnapStart": { "ApplyOn": "PublishedVersions" }
      }
    }
  }
}"#;

#[test]
fn a_held_only_value_survives_import_save_export() {
    // 本命: 編集不可にしたついでに値を落とすと往復が壊れる
    let imported = import_cfn_template(A_LAMBDA).expect("取り込めない");
    assert!(imported.report.is_lossless(), "取り込みで失っている");

    // 保存（`may-secret` を省く経路を通した上で残ること）
    let saved = capture(
        &CityGraph::default(),
        Some(&imported.document),
        &NodeBindings::new(),
        &imported.report,
        &[],
        &[],
        1,
        &Default::default(),
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("保存できない");
    // ファイル形式ごと往復させる（構造体の往復だけだと書けない型に気付けない）
    let text = ron::ser::to_string_pretty(&saved, ron::ser::PrettyConfig::default()).unwrap();
    let parsed: SandboxSave = ron::from_str(&text).unwrap();
    let restored = restore(&parsed).expect("読み直せない");
    let doc = restored.document.expect("正本がセーブから消えている");

    let props = doc
        .resources
        .get(&id("Fn1"))
        .and_then(|r| r.props())
        .expect("リソースが消えている");
    assert_eq!(
        props.get("Runtime"),
        Some(&CfnValue::Str("python3.12".into())),
        "📦 の値がセーブで消えた"
    );
    assert_eq!(
        props.get("Handler"),
        Some(&CfnValue::Str("app.handler".into()))
    );
    assert!(props.get("SnapStart").is_some(), "📦 の構造が消えた");

    // 書き出しにも出る
    let exported = export_cfn_template(&doc, ExportSource::TemplateOnly, &restored.losses)
        .expect("書き出せない");
    let out: serde_json::Value = serde_json::from_str(&exported.json).unwrap();
    let written = &out["Resources"]["Fn1"]["Properties"];
    assert_eq!(written["Runtime"], "python3.12", "📦 が書き出しから落ちた");
    assert_eq!(written["Handler"], "app.handler");
    assert_eq!(written["SnapStart"]["ApplyOn"], "PublishedVersions");

    // 同じプロパティが編集不可であること——値が残る道と止める道を1つの試験で見る
    for name in ["Runtime", "Handler", "SnapStart"] {
        let d = def("AWS::Lambda::Function", name);
        assert_eq!(d.state, State::HeldOnly, "{name} が 📦 でなくなっている");
        assert!(!is_editable_now(d), "{name} を編集できる");
    }
}

// =============================================================================
// 4. 文言が理由を示す
// =============================================================================

#[test]
fn the_reason_says_held_only_and_not_read_only() {
    // 理由が3つとも区別できる——同じ文言だと「実物でも設定できない」のか
    // 「シムに効かないだけ」なのかが読めない
    let held = NotEditable::HeldOnly.text();
    let read_only = NotEditable::ReadOnly.text();
    // `createOnly` は止めなくなった（docs/54 §11）ので、バッジの文言と比べる
    let create_only = game_app::play::ui::inspector::Badge::CreateOnly.tooltip();

    assert!(held.contains("保持のみ"), "保持のみだと分からない: {held}");
    assert_ne!(held, read_only, "readOnly と同じ文言になっている");
    assert_ne!(held, create_only, "createOnly と同じ文言になっている");
    assert!(
        !held.contains("読み取り専用"),
        "readOnly の文言が混ざっている: {held}"
    );
    assert!(
        !held.contains("作成後"),
        "createOnly の文言が混ざっている: {held}"
    );
    // 実物では設定できる——「効かないのはこちらの都合」が伝わること
    assert!(
        held.contains("予測に効かない"),
        "なぜ編集できないのかが読めない: {held}"
    );

    // 画面に出るのは `EditError` 経由でも同じ文言（別の文を書き足していない）
    let d = held_only()[0];
    assert_eq!(
        clearable(d).unwrap_err().to_string(),
        held,
        "消す道だけ別の文言になっている"
    );
    assert_eq!(begin(d, None, catalog()).unwrap_err().text(), held);

    // バッジの説明も編集できないことまで言う（📦 だけでは触れると思わせる）
    let badge = Badge::HeldOnly.tooltip();
    assert!(
        badge.contains("編集できません"),
        "📦 のバッジが編集可否を言っていない: {badge}"
    );
    assert_ne!(
        badge,
        Badge::ImportOnly.tooltip(),
        "📥 と同じ説明になっている"
    );
}

// =============================================================================
// 5. 「作成時のみ」はゲーム内で一度も設定できない行には出さない
// =============================================================================

/// 「作成時のみ」は「設計フェーズなら設定できる」の意味なので、設計フェーズでも触れない
/// 📦 の行に出すと嘘になる（`readOnly` と同じ扱い）。
#[test]
fn a_held_only_row_does_not_claim_it_can_be_set_at_creation() {
    // `PackageType` は 📦 かつ `createOnly`——この規則が画面に出る形
    let pkg = def("AWS::Lambda::Function", "PackageType");
    assert_eq!(
        pkg.state,
        State::HeldOnly,
        "前提: PackageType が 📦 でなくなった"
    );
    assert!(
        pkg.flags.create_only,
        "前提: PackageType が createOnly でなくなった"
    );
    // 設計フェーズでも編集できない（`createOnly` なら触れるはずの局面）。バッジとセットで固定する
    assert!(
        !is_editable_now(pkg),
        "設計フェーズで PackageType を編集できる（📦 が createOnly に負けている）"
    );
    assert_eq!(
        editable(pkg),
        Err(NotEditable::HeldOnly),
        "設計フェーズの理由が 📦 のものになっていない"
    );
    assert_eq!(
        editable(pkg),
        Err(NotEditable::HeldOnly),
        "実行フェーズの理由が createOnly に化けている"
    );
    assert!(
        !inspector::badges(pkg).contains(&Badge::CreateOnly),
        "📦 なのに「作成時のみ」を出している（設計フェーズでも触れないので嘘）"
    );

    // 台帳全件——📦 の行はどれも「作成時のみ」を出さない
    for d in ledger::all().iter().filter(|d| d.state == State::HeldOnly) {
        assert!(
            !inspector::badges(d).contains(&Badge::CreateOnly),
            "{} {} が 📦 なのに「作成時のみ」を出している",
            d.cfn_type,
            d.name
        );
    }

    // ✅ の `createOnly` では出し続ける——こちらは本当に設定できる
    let named = ledger::all()
        .iter()
        .find(|d| d.state == State::Modeled && d.flags.create_only)
        .expect("✅ かつ createOnly の行が台帳に在る");
    assert!(
        inspector::badges(named).contains(&Badge::CreateOnly),
        "{} {} で「作成時のみ」を落としている",
        named.cfn_type,
        named.name
    );
    assert!(is_editable_now(named), "設計フェーズでは設定できるはず");
}

// =============================================================================
// Bedrock の関連リソース（docs/60 段5）
// =============================================================================

/// `{"Fn::GetAtt": [logical, attr]}`。実際のテンプレートがこう書く（ID も ARN も作ってから決まる）。
fn get_att(logical: &str, attribute: &str) -> CfnValue {
    CfnValue::Expr(Box::new(iac_core::cfn::CfnExpr::GetAtt {
        logical_id: id(logical),
        attribute: attribute.to_string(),
    }))
}

/// 建物から Knowledge Base まで辿り着ける（docs/60 §5.7）。推論プロファイルは
/// Knowledge Base を指さず、`Agent` が両方を指すので、そこでしか鎖が繋がらない:
///
/// ```text
/// ApplicationInferenceProfile ← Agent.FoundationModel
///                               Agent.KnowledgeBases → KnowledgeBase ← DataSource.KnowledgeBaseId
/// ```
///
/// 台帳は読まない（`related_of` は正本の `GetAtt` を直に辿る）。守るのは参照の形が
/// 実物どおりかだけで、台帳の側は `the_knowledge_base_settings_can_actually_be_edited` が守る。
/// 「`Agent` が無ければ届かない」を先に確かめる——崩れたら何も守っていない。
#[test]
fn a_knowledge_base_is_reachable_from_the_building_through_the_agent() {
    let mut props = IaCProperties::new();

    // 建物（推論プロファイル）
    let mut profile = PropertyBag::new();
    profile.insert("InferenceProfileName".into(), CfnValue::Str("Chat".into()));
    props
        .insert(
            id("Profile1"),
            IaCResource::with_properties("AWS::Bedrock::ApplicationInferenceProfile", profile),
        )
        .unwrap();

    // 知識（建物を指していない）
    let mut kb = PropertyBag::new();
    kb.insert("Name".into(), CfnValue::Str("Docs".into()));
    props
        .insert(
            id("Kb1"),
            IaCResource::with_properties("AWS::Bedrock::KnowledgeBase", kb),
        )
        .unwrap();

    // 取り込み元（知識を指す）
    let mut ds = PropertyBag::new();
    ds.insert("Name".into(), CfnValue::Str("S3Docs".into()));
    ds.insert("KnowledgeBaseId".into(), get_att("Kb1", "KnowledgeBaseId"));
    props
        .insert(
            id("Ds1"),
            IaCResource::with_properties("AWS::Bedrock::DataSource", ds),
        )
        .unwrap();

    // 前提: `Agent` が無ければ辿り着けない
    let without_agent = inspector::related_of(&props, &[id("Profile1")]);
    assert!(
        !without_agent.contains(&id("Kb1")),
        "前提: `Agent` が無ければ知識は建物から見えない（見えていたら、この試験は何も守っていない）"
    );

    // 鎖を繋ぐ（`Agent` が両方を指す）
    let mut agent = PropertyBag::new();
    agent.insert("AgentName".into(), CfnValue::Str("Helper".into()));
    agent.insert(
        "FoundationModel".into(),
        get_att("Profile1", "InferenceProfileArn"),
    );
    agent.insert(
        "KnowledgeBases".into(),
        CfnValue::List(vec![CfnValue::Map(
            [(
                "KnowledgeBaseId".to_string(),
                get_att("Kb1", "KnowledgeBaseId"),
            )]
            .into_iter()
            .collect(),
        )]),
    );
    props
        .insert(
            id("Agent1"),
            IaCResource::with_properties("AWS::Bedrock::Agent", agent),
        )
        .unwrap();

    let related = inspector::related_of(&props, &[id("Profile1")]);
    for want in ["Agent1", "Kb1", "Ds1"] {
        assert!(
            related.contains(&id(want)),
            "⚠️ **{want} が建物から辿り着けない**（鎖が切れている）: {related:?}"
        );
    }
}

/// 建物を起点に、Knowledge Base の欄を実際に編集して正本が変わる。
///
/// 「関連欄に届く」と「台帳で編集できる」を別々に見ると、関連欄の組み立てや編集対象の
/// 論理 ID が壊れても両方通る。本番と同じ道（`iac_details` → 行を選ぶ → 確定 → 正本）を通す。
#[test]
fn editing_a_knowledge_base_row_from_the_building_changes_that_resource() {
    let mut props = bedrock_chain();

    // 建物を起点に、本番と同じ組み立てを通す
    let groups = inspector::iac_details("bedrock", &props, &[id("Profile1")]);
    let group = groups
        .iter()
        .find(|g| g.short_name == "KnowledgeBase")
        .expect("⚠️ **関連欄に Knowledge Base のまとまりが無い**");
    let instance = group
        .instances
        .iter()
        .find(|i| i.logical_id.as_ref() == Some(&id("Kb1")))
        .expect("⚠️ **Kb1 の実体が関連欄に出ていない**（探索が届いていない）");
    let row = instance
        .rows
        .iter()
        .find(|r| r.name == "Name")
        .expect("⚠️ **`Name` の行が無い**");
    assert!(
        row.editable_now,
        "⚠️ **関連欄の行が編集できない**——**📦 に落ちていると触れない**"
    );

    // `inline_session` → `respond` → `apply_action`（本番と同じ並び）。`apply_to` を直に
    // 呼ぶと、欄の組み立ても確定の判断も飛ばす。定義は画面の行から取る。
    // 段5 の目的は入れ子の設定なので、`Name` ではなく `KnowledgeBaseConfiguration` を打つ
    let target = instance.logical_id.clone().expect("実体が在る");
    let nested = instance
        .rows
        .iter()
        .find(|r| r.name == "KnowledgeBaseConfiguration")
        .expect("⚠️ **知識ベースの中身の行が無い**");
    let def = nested.def.expect("台帳の定義が在る");
    let current = props
        .get(&target)
        .and_then(|r| r.props())
        .and_then(|b| inspector::current_value(b, def));
    let session = edit::inline_session(def, true, nested.editable_now, current, catalog())
        .expect("⚠️ **入れ子の欄が開けない**");
    let mut editing = EditTarget(Some(Editing::start(
        target.clone(),
        def.name,
        session,
        edit::changes_the_board(def.service, def.name),
    )));
    let typed = r#"{"Type":"VECTOR"}"#;
    type_into(&mut editing, typed);
    // JSON の欄は Enter を奪わない（改行を入れる）——保存ボタンで確定する
    let action = respond(&mut editing, EditInput::Saved).expect("保存で確定する");
    let mut document = iac_core::IaCDocument {
        source: iac_core::ImportSource::InGame,
        resources: props.clone(),
        other_sections: Default::default(),
    };
    assert!(
        edit::apply_action(&mut document, action),
        "⚠️ **正本へ当たっていない**"
    );
    props = document.resources;

    let value = |which: &str, name: &str| {
        props
            .get(&id(which))
            .and_then(|r| r.props())
            .and_then(|b| b.get(name))
            .cloned()
    };
    assert_eq!(
        value("Kb1", "KnowledgeBaseConfiguration"),
        Some(CfnValue::Map(
            [("Type".to_string(), CfnValue::Str("VECTOR".into()))]
                .into_iter()
                .collect()
        )),
        "⚠️ **入れ子の編集が Knowledge Base の正本に届いていない**"
    );
    // 他の建物・他のリソースを巻き込んでいない
    assert_eq!(
        value("Profile1", "InferenceProfileName"),
        Some(CfnValue::Str("Chat".into())),
        "⚠️ **建物のほうが書き換わった**（編集対象の論理IDが壊れている）"
    );
    assert_eq!(
        value("Ds1", "Name"),
        Some(CfnValue::Str("S3Docs".into())),
        "⚠️ **取り込み元まで書き換わった**"
    );
}

/// 建物 ← Agent → KnowledgeBase ← DataSource の小さな正本。
fn bedrock_chain() -> IaCProperties {
    let mut props = IaCProperties::new();
    let mut profile = PropertyBag::new();
    profile.insert("InferenceProfileName".into(), CfnValue::Str("Chat".into()));
    props
        .insert(
            id("Profile1"),
            IaCResource::with_properties("AWS::Bedrock::ApplicationInferenceProfile", profile),
        )
        .unwrap();
    let mut kb = PropertyBag::new();
    kb.insert("Name".into(), CfnValue::Str("Docs".into()));
    props
        .insert(
            id("Kb1"),
            IaCResource::with_properties("AWS::Bedrock::KnowledgeBase", kb),
        )
        .unwrap();
    let mut ds = PropertyBag::new();
    ds.insert("Name".into(), CfnValue::Str("S3Docs".into()));
    ds.insert("KnowledgeBaseId".into(), get_att("Kb1", "KnowledgeBaseId"));
    props
        .insert(
            id("Ds1"),
            IaCResource::with_properties("AWS::Bedrock::DataSource", ds),
        )
        .unwrap();
    let mut agent = PropertyBag::new();
    agent.insert("AgentName".into(), CfnValue::Str("Helper".into()));
    agent.insert(
        "FoundationModel".into(),
        get_att("Profile1", "InferenceProfileArn"),
    );
    agent.insert(
        "KnowledgeBases".into(),
        CfnValue::List(vec![CfnValue::Map(
            [(
                "KnowledgeBaseId".to_string(),
                get_att("Kb1", "KnowledgeBaseId"),
            )]
            .into_iter()
            .collect(),
        )]),
    );
    props
        .insert(
            id("Agent1"),
            IaCResource::with_properties("AWS::Bedrock::Agent", agent),
        )
        .unwrap();
    props
}

/// 関連リソースの欄が実際に編集できる（docs/60 段5 の目的）。📦 は画面で触れないので ✅ にする
/// しかない。崩れる変異: 判断を ✅ から 📦 へ落とす。
#[test]
fn the_knowledge_base_settings_can_actually_be_edited() {
    // 知識の中身そのもの
    for (cfn_type, property) in [
        ("AWS::Bedrock::KnowledgeBase", "Name"),
        ("AWS::Bedrock::KnowledgeBase", "KnowledgeBaseConfiguration"),
        ("AWS::Bedrock::KnowledgeBase", "StorageConfiguration"),
        ("AWS::Bedrock::DataSource", "DataSourceConfiguration"),
        ("AWS::Bedrock::DataSource", "VectorIngestionConfiguration"),
        ("AWS::Bedrock::Agent", "Instruction"),
        ("AWS::Bedrock::Agent", "KnowledgeBases"),
    ] {
        let d = ledger::find(cfn_type, property)
            .unwrap_or_else(|| panic!("{cfn_type}.{property} が台帳に無い"));
        assert_eq!(
            editable(d),
            Ok(()),
            "⚠️ **{cfn_type}.{property} が編集できない**——\
             **📦 に落ちていると画面から一切触れない**"
        );
        // シムの予測は変えない——「編集させたい」と「モデル化した」を混ぜない
        assert_eq!(
            d.sim_effect,
            SimEffect::NoEffect,
            "{cfn_type}.{property}: シムに知識の概念は無い"
        );
    }
}

/// プロンプトは「秘密が混ざりうる自由記述」として扱う（docs/17 §6.1）。
///
/// 平文で書くから秘密ではない、とはならない（`UserData` も同じ）。`normal` だと画面に出て、
/// 通常のセーブにも残る。崩れる変異: `Agent.Instruction` を `normal` へ戻す／
/// 入れ子の経路を `SENSITIVE_PATHS` から外す。
#[test]
fn the_prompt_fields_are_treated_as_free_text_that_may_hide_a_secret() {
    use iac_core::ledger::Sensitivity;

    // 人が直に書く長い文——行ごとマスクしてよい
    let instruction = ledger::find("AWS::Bedrock::Agent", "Instruction").expect("台帳にある");
    assert_eq!(
        instruction.sensitivity,
        Sensitivity::MaySecret,
        "⚠️ **エージェントへの指示文が `normal` になっている**——\
         **画面に出て、通常のセーブにも残る**"
    );

    // 入れ子の中にプロンプトを持つ行——行ごとマスクすると参照まで消えるので、
    // 子のパスだけに感度を付ける（Lambda の `Code` と同じ形）
    for (cfn_type, property, child) in [
        (
            "AWS::Bedrock::Agent",
            "AgentCollaborators",
            "[*].CollaborationInstruction",
        ),
        (
            "AWS::Bedrock::Agent",
            "PromptOverrideConfiguration",
            ".PromptConfigurations[*].BasePromptTemplate",
        ),
        (
            "AWS::Bedrock::DataSource",
            "VectorIngestionConfiguration",
            ".ParsingConfiguration.BedrockFoundationModelConfiguration.ParsingPrompt.ParsingPromptText",
        ),
    ] {
        let d = ledger::find(cfn_type, property).expect("台帳にある");
        assert_eq!(
            d.sensitivity,
            Sensitivity::HasSensitiveChild,
            "⚠️ **{cfn_type}.{property} が「子に秘密を含む」になっていない**"
        );
        let paths = iac_core::ledger::sensitive_paths(cfn_type, property);
        assert!(
            paths.iter().any(|p| p.path == child),
            "⚠️ **{cfn_type}.{property} の {child} に感度が付いていない**: {:?}",
            paths.iter().map(|p| p.path).collect::<Vec<_>>()
        );
    }

    // 前提: 建物のほうは Normal（「全部 may-secret」でも通る、を避ける）
    let model = ledger::find(
        "AWS::Bedrock::ApplicationInferenceProfile",
        "ModelSource.CopyFrom",
    )
    .expect("台帳にある");
    assert_eq!(
        model.sensitivity,
        Sensitivity::Normal,
        "⚠️ **ARN は参照であって秘密ではない**"
    );
}

/// IAM へ辿り着いたら、そこから先に辿れるのは IAM の型だけ（docs/55 §5.1.1・受入12）
/// ——同じロールを使う別の Lambda を関連欄に出さない。
///
/// 崩れる変異: `from_iam` の判定を消す。
#[test]
fn arriving_at_an_iam_role_does_not_lead_back_out_to_other_buildings() {
    let mut props = IaCProperties::new();
    let mut role = PropertyBag::new();
    role.insert("RoleName".into(), CfnValue::Str("ExecRole".into()));
    props
        .insert(
            id("Role1"),
            IaCResource::with_properties("AWS::IAM::Role", role),
        )
        .unwrap();
    for f in ["Fn1", "Fn2"] {
        let mut b = PropertyBag::new();
        b.insert("Runtime".into(), CfnValue::Str("python3.12".into()));
        b.insert("Role".into(), get_att("Role1", "Arn"));
        props
            .insert(
                id(f),
                IaCResource::with_properties("AWS::Lambda::Function", b),
            )
            .unwrap();
    }
    // IAM の型は辿れる（インラインポリシーは Role を指す側・§5.1.1）
    let mut policy = PropertyBag::new();
    policy.insert("PolicyName".into(), CfnValue::Str("ReadBucket".into()));
    policy.insert(
        "Roles".into(),
        CfnValue::List(vec![CfnValue::Str("ExecRole".into())]),
    );
    props
        .insert(
            id("ReadBucketPolicy"),
            IaCResource::with_properties("AWS::IAM::Policy", policy),
        )
        .unwrap();

    let related = inspector::related_of(&props, &[id("Fn1")]);
    assert!(
        related.contains(&id("Role1")),
        "前提: 自分のロールは関連欄に出る（docs/55 受入11）"
    );
    assert!(
        !related.contains(&id("Fn2")),
        "⚠️ **同じロールを使う別の Lambda が関連欄に出ている**（docs/55 受入12）: {related:?}"
    );
}

/// 子に秘密が混ざりうる行は、編集欄にもプロンプトを出さない（保存から省くだけでは足りない）。
///
/// 行ごと伏せると `ParsingStrategy` のような無害な設定まで見えなくなるので、子だけ抜いて見せ、
/// 確定のときに元へ戻す。崩れる変異: `initial_input` の `HasSensitiveChild` の枝を消す／
/// `commit` の書き戻しを消す。
#[test]
fn a_prompt_hidden_inside_a_configuration_never_reaches_the_edit_field() {
    let d = ledger::find("AWS::Bedrock::DataSource", "VectorIngestionConfiguration")
        .expect("台帳にある");
    const SECRET: &str = "この文にキーが混ざりうる";
    let value = CfnValue::Map(
        [
            (
                "ParsingConfiguration".to_string(),
                CfnValue::Map(
                    [
                        (
                            "ParsingStrategy".to_string(),
                            CfnValue::Str("BEDROCK_FOUNDATION_MODEL".into()),
                        ),
                        (
                            "BedrockFoundationModelConfiguration".to_string(),
                            CfnValue::Map(
                                [
                                    (
                                        "ModelArn".to_string(),
                                        CfnValue::Str("arn:aws:bedrock:…".into()),
                                    ),
                                    (
                                        "ParsingPrompt".to_string(),
                                        CfnValue::Map(
                                            [(
                                                "ParsingPromptText".to_string(),
                                                CfnValue::Str(SECRET.into()),
                                            )]
                                            .into_iter()
                                            .collect(),
                                        ),
                                    ),
                                ]
                                .into_iter()
                                .collect(),
                            ),
                        ),
                    ]
                    .into_iter()
                    .collect(),
                ),
            ),
            (
                "ChunkingConfiguration".to_string(),
                CfnValue::Str("FIXED_SIZE".into()),
            ),
        ]
        .into_iter()
        .collect(),
    );

    let session = begin(d, Some(&value), catalog()).expect("編集できる");
    // プロンプトが欄に出ていない
    assert!(
        !session.initial.contains(SECRET),
        "⚠️ **編集欄にプロンプトが平文で出ている**:\n{}",
        session.initial
    );
    // 無害な設定は見えている（行ごと伏せていない）
    for keep in ["ParsingStrategy", "ModelArn", "ChunkingConfiguration"] {
        assert!(
            session.initial.contains(keep),
            "⚠️ **{keep} まで見えなくなっている**（行ごと伏せている）:\n{}",
            session.initial
        );
    }

    // 伏せたまま確定しても、元のプロンプトが残る
    let Ok(game_app::play::project::edit::Committed::Set(after)) = session.commit(&session.initial)
    else {
        panic!("確定できない");
    };
    let prompt = |v: &CfnValue| -> Option<String> {
        let CfnValue::Map(m) = v else { return None };
        let CfnValue::Map(p) = m.get("ParsingConfiguration")? else {
            return None;
        };
        let CfnValue::Map(b) = p.get("BedrockFoundationModelConfiguration")? else {
            return None;
        };
        let CfnValue::Map(t) = b.get("ParsingPrompt")? else {
            return None;
        };
        match t.get("ParsingPromptText")? {
            CfnValue::Str(s) => Some(s.clone()),
            _ => None,
        }
    };
    assert_eq!(
        prompt(&after).as_deref(),
        Some(SECRET),
        "⚠️ **伏せたまま確定したらプロンプトが消えた**"
    );
    // 他の欄は打ったとおりになる（戻しすぎていない）
    let edited = session.initial.replace("FIXED_SIZE", "HIERARCHICAL");
    let Ok(game_app::play::project::edit::Committed::Set(after)) = session.commit(&edited) else {
        panic!("確定できない");
    };
    let CfnValue::Map(m) = &after else {
        panic!("形が違う")
    };
    assert_eq!(
        m.get("ChunkingConfiguration"),
        Some(&CfnValue::Str("HIERARCHICAL".into())),
        "⚠️ **打った値が戻されている**（戻しすぎ）"
    );
    assert_eq!(prompt(&after).as_deref(), Some(SECRET));
}

/// 関連欄は「この建物の部品」を出す場所で、他の建物へは渡らない（docs/60 段5）。
///
/// 共有 Knowledge Base 越しの別の推論プロファイルや、エージェントの道具 Lambda を出さない。
/// Bedrock 固有の抜け道にせず一般の規則にした（固有にすると同じ穴が IAM 側に残る）。
/// 囲いは含まない（VPC は別の枝で辿る）。崩れる変異: `is_placeable_building` の判定を消す。
#[test]
fn the_related_panel_does_not_wander_into_another_building() {
    let mut props = bedrock_chain();
    // 同じ Knowledge Base を共有する別の建物（正当な構成）
    let mut profile_b = PropertyBag::new();
    profile_b.insert("InferenceProfileName".into(), CfnValue::Str("Other".into()));
    props
        .insert(
            id("Profile2"),
            IaCResource::with_properties("AWS::Bedrock::ApplicationInferenceProfile", profile_b),
        )
        .unwrap();
    let mut tool = PropertyBag::new();
    tool.insert("Runtime".into(), CfnValue::Str("python3.12".into()));
    props
        .insert(
            id("Tool1"),
            IaCResource::with_properties("AWS::Lambda::Function", tool),
        )
        .unwrap();
    let mut agent_b = PropertyBag::new();
    agent_b.insert("AgentName".into(), CfnValue::Str("Other".into()));
    agent_b.insert(
        "FoundationModel".into(),
        get_att("Profile2", "InferenceProfileArn"),
    );
    agent_b.insert(
        "KnowledgeBases".into(),
        CfnValue::List(vec![CfnValue::Map(
            [(
                "KnowledgeBaseId".to_string(),
                get_att("Kb1", "KnowledgeBaseId"),
            )]
            .into_iter()
            .collect(),
        )]),
    );
    props
        .insert(
            id("Agent2"),
            IaCResource::with_properties("AWS::Bedrock::Agent", agent_b),
        )
        .unwrap();
    // エージェントが道具の Lambda を呼ぶ
    if let Some(agent_a) = props.get_mut(&id("Agent1"))
        && let Some(bag) = agent_a.properties.as_mut()
    {
        bag.insert(
            "ActionGroups".into(),
            CfnValue::List(vec![CfnValue::Map(
                [(
                    "ActionGroupExecutor".to_string(),
                    CfnValue::Map(
                        [("Lambda".to_string(), get_att("Tool1", "Arn"))]
                            .into_iter()
                            .collect(),
                    ),
                )]
                .into_iter()
                .collect(),
            )]),
        );
    }

    let related = inspector::related_of(&props, &[id("Profile1")]);
    // 前提: 自分の部品は出る（「何も出ない」でも通る、を避ける）
    for want in ["Agent1", "Kb1", "Ds1"] {
        assert!(
            related.contains(&id(want)),
            "前提: {want} は自分の部品として出る: {related:?}"
        );
    }
    // 他の建物へは渡らない
    for leaked in ["Profile2", "Tool1"] {
        assert!(
            !related.contains(&id(leaked)),
            "⚠️ **{leaked}（別の建物）が関連欄に出ている**: {related:?}"
        );
    }
}

/// 伏せた値の入れ子の親を消したら、確定を断る（Map の側）。`[*]` と違い経路は一意なので、
/// 起きうるのは「戻る先が無い」だけ。
#[test]
fn deleting_the_parent_of_a_hidden_value_is_refused() {
    let d = ledger::find("AWS::Bedrock::DataSource", "VectorIngestionConfiguration")
        .expect("台帳にある");
    let value = CfnValue::Map(
        [(
            "ParsingConfiguration".to_string(),
            CfnValue::Map(
                [(
                    "BedrockFoundationModelConfiguration".to_string(),
                    CfnValue::Map(
                        [(
                            "ParsingPrompt".to_string(),
                            CfnValue::Map(
                                [(
                                    "ParsingPromptText".to_string(),
                                    CfnValue::Str("秘密が混ざりうる文".into()),
                                )]
                                .into_iter()
                                .collect(),
                            ),
                        )]
                        .into_iter()
                        .collect(),
                    ),
                )]
                .into_iter()
                .collect(),
            ),
        )]
        .into_iter()
        .collect(),
    );
    let session = begin(d, Some(&value), catalog()).expect("編集できる");

    // 触らなければ通る
    assert!(matches!(
        session.commit(&session.initial),
        Ok(game_app::play::project::edit::Committed::Set(_))
    ));
    // 親を消したら断る
    assert!(
        matches!(
            session.commit(r#"{"ChunkingConfiguration":"FIXED_SIZE"}"#),
            Err(EditError::HiddenValueCannotBeRestored { .. })
        ),
        "⚠️ **親を消しても確定できてしまう**（伏せた文が消える）"
    );
    // 別の型にしても断る
    assert!(
        matches!(
            session.commit(r#"{"ParsingConfiguration":"none"}"#),
            Err(EditError::HiddenValueCannotBeRestored { .. })
        ),
        "⚠️ **親を別の型にしても確定できてしまう**"
    );
}
