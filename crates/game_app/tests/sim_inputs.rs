//! 画面から上書きと入口を設定する（docs/25 段2「右パネル」）。
//!
//! 固定するもの:
//!
//! 1. 設定も解除も同じ射影経路を通る——盤面の型が古いまま残ると、次の併合取り込みが
//!    `ExistingBindingDiffersFromPlan` で止まる
//! 2. 戻せる——上書きで初めて出た建物は解除で盤面から降り、正本のリソースは残る（撤去ではない）
//! 3. 降りた後も保存できる——対応表を残すと `BindingToMissingNode` で保存が丸ごと拒まれる
//! 4. 使えなかった上書きが診断に出る——`VariantUndecidable` と同じ現在形を二重に出さない
//! 5. 入口の値と文言——LBは「LBグループへの入力」、受けられない段には欄を出さない
//! 6. 段3: 設定した入口が効く——画面が読む合計と需要カーブがシムと同じ定義から来る
//!
//! 注入そのもの（tick の各段・二重計上）は `sim_core` の `tests/traffic.rs` が見る。
//! ここは画面側の接続を見る。

use game_app::iac::build::Layout;
use game_app::iac::import_pipeline::{Existing, Imported, import_template};
use game_app::iac::projection::apply_document_to_board;
use game_app::iac::sim_override::{Change, ChangeError, apply_change};
use game_app::persistence::sandbox::capture;
use game_app::play::design::city::CityGraph;
use game_app::play::design::document::IaCState;
use game_app::play::diagnostics::{self, Diagnostic, DiagnosticCode, Scope, override_entry};
use game_app::play::ui::hud::{curve_peak, curve_rps};
use game_app::play::ui::sim_section::{
    RouterEntry, SimEdit, TrafficError, TrafficInput, TrafficSupport, capacity_view, inflow_label,
    parse_rps, traffic_support,
};
use game_app::sim_overrides::SimOverrides;
use iac_core::cfn::LogicalId;
use sim_core::catalog::{Catalog, Role};
use sim_core::{NodeId, TrafficSource};

const BOARD: Layout = Layout {
    width: 16,
    height: 9,
};

/// `tests/sim_overrides.rs` と同じ盤——導出で置けるものと置けないものを1枚に。
const MIXED: &str = r#"{"Resources":{
    "Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}},
    "Batch1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"p4d.24xlarge"}}
}}"#;

/// 併合で足すぶん（`MIXED` と論理IDがぶつからない）。
const ANOTHER: &str = r#"{"Resources":{
    "Db1":{"Type":"AWS::RDS::DBInstance","Properties":{"DBInstanceClass":"db.t3.small"}}
}}"#;

fn catalog() -> Catalog {
    Catalog::slice_default()
}

fn logical(s: &str) -> LogicalId {
    LogicalId::parse(s).expect("論理IDとして正しい")
}

fn import(json: &str, overrides: &SimOverrides) -> Imported {
    import_template(json, &catalog(), BOARD, None, Existing::Replace, overrides)
        .expect("取り込める")
}

/// 取り込んだ状態を本番の器（`CityGraph` ＋ `IaCState`）へ載せる。
struct Scene {
    city: CityGraph,
    state: IaCState,
    overrides: SimOverrides,
}

impl Scene {
    fn new(json: &str) -> Self {
        let out = import(json, &SimOverrides::default());
        let mut city = CityGraph::default();
        let bindings = city.apply_board(out.board);
        let state = IaCState {
            document: Some(out.document),
            bindings,
            reservations: out.reservations,
            ..Default::default()
        };
        Self {
            city,
            state,
            overrides: SimOverrides::default(),
        }
    }

    /// 本番と同じ1本（`sim_override::apply_change`）を通す。
    fn change(&mut self, change: Change) -> Result<(), ChangeError> {
        let document = self.state.document.clone().expect("正本が在る");
        let done = apply_change(
            change,
            &mut self.overrides,
            &mut self.city,
            &document,
            &mut self.state.bindings,
            &catalog(),
            BOARD,
        )?;
        self.state.reservations = done.reservations;
        Ok(())
    }

    fn variant_of(&self, id: &str) -> Option<String> {
        let node = self.state.bindings.owner_of(&logical(id))?;
        Some(self.city.graph.node(node)?.service.variant.clone())
    }

    fn node_of(&self, id: &str) -> Option<NodeId> {
        self.state.bindings.owner_of(&logical(id))
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        diagnostics::collect(&self.state, None)
    }
}

// =============================================================================
// 本命1: 設定も解除も同じ射影経路を通る
// =============================================================================

/// 上書きを確定すると盤面の型が変わる（docs/25 §2）。
#[test]
fn setting_an_override_reaches_the_board() {
    let mut scene = Scene::new(MIXED);
    assert_eq!(scene.variant_of("Web1").as_deref(), Some("t3.micro"));
    scene
        .change(Change::Set {
            logical_id: logical("Web1"),
            variant: "m5.large".into(),
        })
        .expect("上書きできる");
    assert_eq!(
        scene.variant_of("Web1").as_deref(),
        Some("m5.large"),
        "上書きを確定したのに盤面の型が古いまま"
    );
}

/// 上書きの後でも併合取り込みが通る（docs/25 §8）。
///
/// 盤面の型が古いまま残ると、次の取り込みは `ExistingBindingDiffersFromPlan` で止まる
/// ——上書きを確定したら射影を通す理由。上の試験は盤面を直に書いても通るので、
/// 経路として正しいかはここが見る。
#[test]
fn the_board_after_an_override_still_takes_a_merging_import() {
    let mut scene = Scene::new(MIXED);
    scene
        .change(Change::Set {
            logical_id: logical("Web1"),
            variant: "m5.large".into(),
        })
        .expect("上書きできる");

    let board = game_app::board::Board {
        graph: scene.city.graph.clone(),
        positions: scene.city.pos.iter().map(|(k, v)| (*k, *v)).collect(),
        bindings: scene.state.bindings.clone(),
    };
    let document = scene.state.document.clone().expect("正本が在る");
    import_template(
        ANOTHER,
        &catalog(),
        BOARD,
        None,
        Existing::MergeInto {
            document: &document,
            board: &board,
            losses: &scene.state.losses,
        },
        &scene.overrides,
    )
    .expect("上書きの後でも足せる（盤面の型が古いまま残っていない）");
}

/// 通常の建物: 解除で導出へ戻り、ノードは消えない（2026-08-06 利用者指定）。
#[test]
fn clearing_an_override_falls_back_to_the_derivation_and_keeps_the_building() {
    let mut scene = Scene::new(MIXED);
    let before = scene.node_of("Web1").expect("盤面に在る");
    scene
        .change(Change::Set {
            logical_id: logical("Web1"),
            variant: "m5.large".into(),
        })
        .expect("上書きできる");
    scene
        .change(Change::Clear {
            logical_id: logical("Web1"),
        })
        .expect("解除できる");

    assert_eq!(
        scene.variant_of("Web1").as_deref(),
        Some("t3.micro"),
        "解除しても上書きの型が残っている"
    );
    assert_eq!(
        scene.node_of("Web1"),
        Some(before),
        "導出で置けるのに建物が消えた（解除は撤去ではない）"
    );
    assert_eq!(scene.overrides.variant_of(&logical("Web1")), None);
}

// =============================================================================
// 本命2: 建物が無いリソース——出して、戻せる
// =============================================================================

/// 上書きで建物が出て、解除で降りる（2026-08-06 利用者指定）。
///
/// 降りるのは盤面の側だけで、`IaCDocument` の `p4d.24xlarge` は残る——撤去
/// （`author::remove`）と混ぜると「上書きを戻したらテンプレートからリソースが消えた」になる。
#[test]
fn an_override_builds_the_missing_building_and_clearing_it_withdraws_only_the_board() {
    let mut scene = Scene::new(MIXED);
    assert!(
        scene.node_of("Batch1").is_none(),
        "前提が崩れている（導出だけで置けてしまっている）"
    );

    scene
        .change(Change::Set {
            logical_id: logical("Batch1"),
            variant: "c5.large".into(),
        })
        .expect("上書きできる");
    assert_eq!(
        scene.variant_of("Batch1").as_deref(),
        Some("c5.large"),
        "上書きを付けても建物が出ない（配置経路を通っていない）"
    );

    scene
        .change(Change::Clear {
            logical_id: logical("Batch1"),
        })
        .expect("解除できる");
    assert!(
        scene.node_of("Batch1").is_none(),
        "導けなくなったのに建物が盤面に残っている"
    );
    // 対応表も外れている——残すと次の保存が丸ごと拒まれる（下の試験）
    assert!(
        scene
            .state
            .bindings
            .nodes()
            .all(|(_, ids)| !ids.contains(&logical("Batch1"))),
        "対応表に降ろした建物が残っている"
    );
    // 正本は無傷——また上書きを付ければ戻ってくる
    let written = scene
        .state
        .document
        .as_ref()
        .and_then(|d| d.resources.get(&logical("Batch1")))
        .and_then(|r| r.props()?.get("InstanceType"))
        .map(|v| format!("{v:?}"))
        .unwrap_or_default();
    assert!(
        written.contains("p4d.24xlarge"),
        "解除が正本のリソースまで消している（撤去と混ざっている）: {written}"
    );
}

/// 降ろした後も保存できる。
///
/// 対応表に消えたノードが残っていると `capture` が `BindingToMissingNode` で拒み、
/// その回の編集も配線も全部消える。
#[test]
fn the_state_after_a_withdrawal_can_still_be_saved() {
    let mut scene = Scene::new(MIXED);
    scene
        .change(Change::Set {
            logical_id: logical("Batch1"),
            variant: "c5.large".into(),
        })
        .expect("上書きできる");
    scene
        .change(Change::Clear {
            logical_id: logical("Batch1"),
        })
        .expect("解除できる");

    capture(
        &scene.city,
        scene.state.document.as_ref(),
        &scene.state.bindings,
        &Default::default(),
        &[],
        &[],
        1,
        &scene.overrides,
        &sim_core::LoadScale::none(),
        None,
    )
    .expect("降ろした後も保存できる（対応表に置き去りが無い）");
}

/// 入口はノードの持ち物なので、ノードが降りれば消える（docs/25 §8.5）。
/// 驚きうるが意図した形であることを試験で残す。
#[test]
fn the_traffic_dies_with_the_withdrawn_building() {
    let mut scene = Scene::new(MIXED);
    scene
        .change(Change::Set {
            logical_id: logical("Batch1"),
            variant: "c5.large".into(),
        })
        .expect("上書きできる");
    let node = scene.node_of("Batch1").expect("上書きで盤面に出る");
    scene
        .city
        .graph
        .set_traffic(node, Some(TrafficSource { rps: 5.0 }));

    scene
        .change(Change::Clear {
            logical_id: logical("Batch1"),
        })
        .expect("解除できる");
    assert!(
        scene.city.graph.nodes().iter().all(|n| n.traffic.is_none()),
        "建物が降りたのに入口だけ残っている"
    );
}

// =============================================================================
// 本命3: 使えなかった上書きが診断に出る（二重にしない）
// =============================================================================

/// カタログに無い上書きは診断になる（docs/25 §8.2）——`rejected_override` を読む側。
#[test]
fn a_rejected_override_becomes_a_diagnostic() {
    let mut overrides = SimOverrides::default();
    overrides.set_variant(logical("Web1"), "x9.enormous");
    let out = import(MIXED, &overrides);
    let state = IaCState {
        reservations: out.reservations,
        ..Default::default()
    };
    let shown: Vec<Diagnostic> = diagnostics::collect(&state, None)
        .into_iter()
        .filter(|d| d.code == DiagnosticCode::SimOverrideRejected)
        .collect();
    assert_eq!(
        shown.len(),
        1,
        "使えなかった上書きが画面に届いていない: {shown:?}"
    );
    assert!(
        shown[0].message.contains("x9.enormous"),
        "宣言した字面が出ていない: {}",
        shown[0].message
    );
}

/// `VariantUndecidable` と同じ現在形を二重に出さない（docs/24 §2・docs/25 §7）。
///
/// `p4d.24xlarge` へ綴り違いの上書きを宣言すると両方が立つ。別の事実なので2件出てよいが、
/// 「いまシムが何で動いているか」を言うのは `VariantUndecidable` だけ。
#[test]
fn the_rejected_override_does_not_repeat_the_variant_claim() {
    let mut overrides = SimOverrides::default();
    overrides.set_variant(logical("Batch1"), "x9.enormous");
    let out = import(MIXED, &overrides);
    let state = IaCState {
        reservations: out.reservations,
        ..Default::default()
    };
    let all = diagnostics::collect(&state, None);
    let of = |code: DiagnosticCode| -> Vec<String> {
        all.iter()
            .filter(|d| {
                d.code == code && matches!(&d.scope, Scope::Resource(id) if id.as_str() == "Batch1")
            })
            .map(|d| d.message.clone())
            .collect()
    };
    let rejected = of(DiagnosticCode::SimOverrideRejected);
    let undecidable = of(DiagnosticCode::VariantUndecidable);
    // ① どちらも1件ずつ（`(code, scope)` が同一性・docs/24 §5）
    assert_eq!(
        rejected.len(),
        1,
        "使えなかった上書きが1件でない: {rejected:?}"
    );
    assert_eq!(
        undecidable.len(),
        1,
        "variant の診断が1件でない: {undecidable:?}"
    );
    // ② 現在形の主張が重なっていない
    for claim in ["盤面には出ていません", "予測に反映できるのは"] {
        assert!(
            undecidable[0].contains(claim),
            "前提が崩れている（`VariantUndecidable` が {claim} を言っていない）: {}",
            undecidable[0]
        );
        assert!(
            !rejected[0].contains(claim),
            "使えなかった上書きが同じ現在形を二重に出している（{claim}）: {}",
            rejected[0]
        );
    }
    // ③ 並びは上書きが先（上から直せば次が繰り上がる・docs/25 §8.4）
    let codes: Vec<DiagnosticCode> = all
        .iter()
        .filter(|d| matches!(&d.scope, Scope::Resource(id) if id.as_str() == "Batch1"))
        .map(|d| d.code)
        .collect();
    assert_eq!(
        codes,
        vec![
            DiagnosticCode::SimOverrideRejected,
            DiagnosticCode::VariantUndecidable
        ],
        "上書きのほうが後に出ている（直す順が逆になる）"
    );
}

/// 上書きを選び直せば、両方消える（③の順位の根拠）。
#[test]
fn choosing_a_real_variant_clears_both_diagnostics() {
    let mut scene = Scene::new(MIXED);
    scene
        .change(Change::Set {
            logical_id: logical("Batch1"),
            variant: "x9.enormous".into(),
        })
        .expect("宣言そのものは通る（解決できないだけ）");
    assert_eq!(
        scene.diagnostics().len(),
        2,
        "前提が崩れている: {:?}",
        scene.diagnostics()
    );
    scene
        .change(Change::Set {
            logical_id: logical("Batch1"),
            variant: "c5.large".into(),
        })
        .expect("選び直せる");
    assert!(
        scene.diagnostics().is_empty(),
        "選び直したのに診断が残っている: {:?}",
        scene.diagnostics()
    );
}

/// 診断の行から開けるのは建物が無いぶんだけ（docs/25 §3）。
/// 建物が在るぶんは右インスペクタの節が同じ器を出している——入口は2つでも開く先は1つ。
#[test]
fn only_the_building_less_rows_open_the_override() {
    let id = logical("Batch1");
    let diag = |code, scope| Diagnostic {
        code,
        scope,
        message: String::new(),
        source: "tests/sim_inputs.rs",
    };
    assert_eq!(
        override_entry(&diag(
            DiagnosticCode::VariantUndecidable,
            Scope::Resource(id.clone())
        )),
        Some(&id),
        "建物が無い variant の行から上書きを開けない（最重要の場面で層が使えない）"
    );
    assert_eq!(
        override_entry(&diag(
            DiagnosticCode::SimOverrideRejected,
            Scope::Resource(id.clone())
        )),
        Some(&id)
    );
    // 建物が在るぶん（`Node`）はここでは開けない
    assert_eq!(
        override_entry(&diag(
            DiagnosticCode::VariantUndecidable,
            Scope::Node(NodeId(0))
        )),
        None
    );
    // 上書きと関係の無い診断には付けない
    assert_eq!(
        override_entry(&diag(
            DiagnosticCode::ActivationBlocked,
            Scope::Resource(id)
        )),
        None
    );
}

// =============================================================================
// 本命4: 候補はカタログの variant の指名に限る（docs/25 §6）
// =============================================================================

/// 候補はそのサービスの variant だけ（自由入力にしない）。
/// 別のサービスの型は `effective_variant` が解決できず、宣言だけが宙に浮く。
#[test]
fn the_choices_are_the_catalog_variants_of_that_service() {
    let scene = Scene::new(MIXED);
    let view = capacity_view(
        scene.state.document.as_ref(),
        &logical("Batch1"),
        &scene.overrides,
        &catalog(),
        game_app::play::project::TuneRule::Free,
    );
    assert_eq!(view.service.as_deref(), Some("ec2"));
    assert!(view.can_override(), "上書きの候補が1つも無い");
    assert!(
        view.choices.iter().any(|c| c == "c5.large"),
        "カタログの型が候補に出ていない: {:?}",
        view.choices
    );
    // 正本の値は候補にならない——カタログに無いのだから指名できない
    assert!(
        !view.choices.iter().any(|c| c == "p4d.24xlarge"),
        "カタログに無い値を指名させている: {:?}",
        view.choices
    );
    // 他のサービスの型も混ざらない
    assert!(
        !view.choices.iter().any(|c| c == "db.t3.small"),
        "別のサービスの型が候補に混ざっている: {:?}",
        view.choices
    );
    assert!(!view.declared_is_usable(), "宣言していないのに使えている");
}

/// カタログに対応する型が無いリソースには上書きを出さない。
#[test]
fn a_resource_outside_the_catalog_offers_no_override() {
    // 代表には、カタログへ入れる予定の無い型を選ぶ（入れると代表でなくなる）
    let scene =
        Scene::new(r#"{"Resources":{"Machine1":{"Type":"AWS::StepFunctions::StateMachine"}}}"#);
    let view = capacity_view(
        scene.state.document.as_ref(),
        &logical("Machine1"),
        &scene.overrides,
        &catalog(),
        game_app::play::project::TuneRule::Free,
    );
    assert_eq!(view.service, None);
    assert!(!view.can_override(), "当てようが無いのに候補を出している");
}

// =============================================================================
// 本命5: 入口の値と文言（docs/25 §4）
// =============================================================================

/// 打った字を入口に変える。0・負・数でないものは丸めない。
#[test]
fn the_rps_field_refuses_what_it_cannot_use() {
    assert_eq!(parse_rps(" 12.5 "), Ok(TrafficSource { rps: 12.5 }));
    assert_eq!(parse_rps("abc"), Err(TrafficError::NotANumber));
    assert_eq!(parse_rps(""), Err(TrafficError::NotANumber));
    // 0 は「入口が無い」とは意味が違うので、外す操作に回す（docs/25 §4）
    assert_eq!(parse_rps("0"), Err(TrafficError::NotPositive));
    assert_eq!(parse_rps("-3"), Err(TrafficError::NotPositive));
    assert_eq!(parse_rps("inf"), Err(TrafficError::NotPositive));
    assert_eq!(parse_rps("NaN"), Err(TrafficError::NotPositive));
    assert!(
        parse_rps("0").unwrap_err().to_string().contains("解除"),
        "0 を入れた人に次の一手を言っていない"
    );
}

/// LBに付けた入力は「LBグループへの入力」（docs/25 §4 の UI契約）。
///
/// 実装はプール（`per_lb = lb_inflow / lbs.len()`）で、選んだ1台だけが受ける保証はない。
/// 言葉のほうを実装に合わせる。
#[test]
fn the_load_balancer_input_is_named_after_the_pool() {
    assert_eq!(inflow_label(Role::LoadBalancer), "LBグループへの入力");
    for role in [Role::Cache, Role::Storage, Role::Compute, Role::Database] {
        assert_ne!(
            inflow_label(role),
            inflow_label(Role::LoadBalancer),
            "{role:?} まで LB の言い方になっている"
        );
    }
}

/// 受けられない段には欄を出さない（docs/25 §4）——付けられるのに効かない状態を作らない。
///
/// 判断の正本はシムの側（`sim_core::accepts_traffic`）で、画面は写すだけ。ここは両者が
/// 食い違っていないことまで見る（別表にすると「注入する段を足したのに欄が出ない」が起きる）。
#[test]
fn only_the_services_the_tick_can_receive_take_an_input() {
    // サービス単位で見る（docs/46 §10）——同じ Role に外から叩けるものと叩けないものが同居しうる
    let c = sim_core::Catalog::slice_default();
    let def = |id: &str| c.service(id).expect(id).clone();
    for id in ["cloudfront", "alb", "s3"] {
        assert_eq!(
            traffic_support(&def(id), RouterEntry::default()),
            TrafficSupport::Injectable,
            "{id} が入口にできない"
        );
    }
    for id in ["lambda", "ec2", "sqs"] {
        assert!(
            matches!(
                traffic_support(&def(id), RouterEntry::default()),
                TrafficSupport::NotYet(_)
            ),
            "{id} が v1 で受けられることになっている"
        );
    }
    assert!(
        matches!(
            traffic_support(&def("rds"), RouterEntry::default()),
            TrafficSupport::Never(_)
        ),
        "データ層が入口にできることになっている"
    );
    // シムと画面が食い違っていない
    for d in &c.services {
        // 配るものだけは同値ではない（docs/56 §5.1）——`accepts_traffic` は「この建物は入口に
        // なりうる」、`traffic_support` は「この規則はいま入口になるか」で、正本で狭まる。
        // 狭まる向きだけを許す（シムが受けないのに画面が欄を出すのは禁止）。
        // Role で一括にしない（docs/57）——同じ `EventRouter` でも EventBridge は入口になり、
        // SNS はならない（publish はアプリコードで、時刻で湧くものが無い）
        if d.role == sim_core::Role::EventRouter {
            if sim_core::accepts_traffic(d) {
                // 入口になりうるものだけ、正本で狭まる
                continue;
            }
            // 入口にならないと言った配るものは、正本が何を言っても入口にならない（docs/57）。
            // 既定の `RouterEntry` は「何にも反応しない規則」でどのみち `Never` なので、
            // 規則が書かれた場合も通す——通さないと、腕を消しても気づけない
            for router in [
                RouterEntry::default(),
                RouterEntry {
                    has_pattern: true,
                    schedule: None,
                    disabled: false,
                },
                RouterEntry {
                    has_pattern: false,
                    schedule: Some(iac_core::rule::parse_schedule("rate(5 minutes)")),
                    disabled: false,
                },
                RouterEntry {
                    has_pattern: true,
                    schedule: Some(iac_core::rule::parse_schedule("rate(5 minutes)")),
                    disabled: false,
                },
                RouterEntry {
                    has_pattern: true,
                    schedule: Some(iac_core::rule::parse_schedule("cron(0 12 * * ? *)")),
                    disabled: false,
                },
            ] {
                assert!(
                    matches!(traffic_support(d, router), TrafficSupport::Never(_)),
                    "{} は入口にならないと言っているのに、正本しだいで入口になった（{:?}）",
                    d.id,
                    router
                );
            }
            continue;
        }
        assert_eq!(
            sim_core::accepts_traffic(d),
            traffic_support(d, RouterEntry::default()) == TrafficSupport::Injectable,
            "⚠️ **{} でシムと画面が食い違っている**",
            d.id
        );
    }
}

/// 配るものの入口は正本を読んで決まる（docs/56 §5.1）。
/// `accepts_traffic` だけで決めると、何にも反応しない規則にも欄が出て、打った数がどこにも効かない。
#[test]
fn a_rule_takes_an_input_only_when_the_source_says_it_can_fire() {
    let c = sim_core::Catalog::slice_default();
    let def = c.service("eventbridge").expect("eventbridge").clone();
    let rate = iac_core::rule::parse_schedule("rate(5 minutes)");
    let cron = iac_core::rule::parse_schedule("cron(0 12 * * ? *)");
    let broken = iac_core::rule::parse_schedule("rate(1 hours)");
    let entry = |has_pattern, schedule| RouterEntry {
        has_pattern,
        schedule,
        disabled: false,
    };
    let cases = [
        // (パターン, 式, 期待, なぜ)
        (
            entry(true, None),
            TrafficSupport::Injectable,
            "パターンだけ＝上流の量は人が決める",
        ),
        (
            entry(false, Some(rate)),
            TrafficSupport::FromSource,
            "式だけ＝量は正本から来る（手入力させない）",
        ),
        (
            entry(true, Some(rate)),
            TrafficSupport::Injectable,
            "両方＝加算するので手入力も要る",
        ),
    ];
    for (router, want, why) in cases {
        assert_eq!(traffic_support(&def, router), want, "⚠️ **{why}**");
    }
    // 読めない式——0 にしないので、入口にはしない
    assert!(
        matches!(
            traffic_support(&def, entry(false, Some(cron))),
            TrafficSupport::NotYet(_)
        ),
        "⚠️ **cron 式で入口にしている**（量を出せないのに）"
    );
    assert!(
        matches!(
            traffic_support(&def, entry(false, Some(broken))),
            TrafficSupport::NotYet(_)
        ),
        "⚠️ **壊れた式で入口にしている**"
    );
    // どちらも無い——手入力でも動かせない
    assert!(
        matches!(
            traffic_support(&def, entry(false, None)),
            TrafficSupport::Never(_)
        ),
        "⚠️ **何にも反応しない規則に欄を出している**"
    );
    // 読めない式でも、パターンが在れば手では入れられる
    assert_eq!(
        traffic_support(&def, entry(true, Some(cron))),
        TrafficSupport::Injectable,
        "⚠️ **cron のせいでパターンぶんまで入れられなくなっている**"
    );
}

/// 正本から読む（`RouterEntry::of`）——規則以外は既定。
#[test]
fn the_entry_conditions_are_read_from_the_source() {
    use iac_core::{CfnValue, IaCResource, PropertyBag};
    let rule = |props: PropertyBag| IaCResource::with_properties("AWS::Events::Rule", props);
    let bag = |items: &[(&str, CfnValue)]| -> PropertyBag {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect()
    };
    assert_eq!(RouterEntry::of(None), RouterEntry::default());
    assert_eq!(
        RouterEntry::of(Some(&IaCResource::with_properties(
            "AWS::Lambda::Function",
            bag(&[("EventPattern", CfnValue::Str("x".into()))])
        ))),
        RouterEntry::default(),
        "⚠️ **規則でない型から読んでいる**"
    );
    let read = RouterEntry::of(Some(&rule(bag(&[
        ("EventPattern", CfnValue::Str("{}".into())),
        ("ScheduleExpression", CfnValue::Str("rate(1 minute)".into())),
    ]))));
    assert!(read.has_pattern);
    assert_eq!(read.schedule.and_then(|s| s.rps()), Some(1.0 / 60.0));
    // 式でない値は「書かれていない」と同じ扱いにせず、壊れた式として返す
    let unresolved = RouterEntry::of(Some(&rule(bag(&[(
        "ScheduleExpression",
        CfnValue::reference("P1").unwrap(),
    )]))));
    assert!(
        matches!(
            unresolved.schedule,
            Some(iac_core::rule::Schedule::Malformed(_))
        ),
        "⚠️ **参照を「式が無い」と同じにしている**: {:?}",
        unresolved.schedule
    );
}

/// 欄は選んだノードが変わったら入れ直す——残すと前の建物の数字が出る。
#[test]
fn the_rps_field_follows_the_selected_node() {
    let mut input = TrafficInput::default();
    input.focus(NodeId(1), Some(TrafficSource { rps: 7.0 }));
    assert_eq!(input.text, "7");
    input.text = "12".into();
    input.focus(NodeId(1), Some(TrafficSource { rps: 7.0 }));
    assert_eq!(input.text, "12", "打ちかけの字が毎フレーム消されている");
    input.focus(NodeId(2), None);
    assert_eq!(input.text, "", "前の建物の数字が残っている");
}

// =============================================================================
// 念のため: 上書きは書き出しにも tick にも漏れない（段1の契約を壊していない）
// =============================================================================

/// 入口を付けても射影は触らない（docs/25 §3——競合する導出が無い）。
#[test]
fn the_projection_leaves_the_traffic_alone() {
    let mut scene = Scene::new(MIXED);
    let node = scene.node_of("Web1").expect("盤面に在る");
    scene
        .city
        .graph
        .set_traffic(node, Some(TrafficSource { rps: 3.5 }));
    let document = scene.state.document.clone().expect("正本が在る");
    let _ = apply_document_to_board(
        &document,
        &catalog(),
        &scene.state.bindings,
        &scene.overrides,
        &mut scene.city.graph,
    );
    assert_eq!(
        scene.city.graph.node(node).expect("ノードが在る").traffic,
        Some(TrafficSource { rps: 3.5 }),
        "射影が入口を消している"
    );
}

// =============================================================================
// 本命6: 段3——設定した入口が効く（docs/25 §5）
// =============================================================================

/// 画面で打った数がシムの要求量になる（docs/25 §4・§5）——「設定できたのに何も変わらない」を消す。
///
/// 画面の `parse_rps` から `Node.traffic`、そこから `TickReport::requested_rps` までを1本で通す
/// （tick の中の配り方は `sim_core` の `tests/traffic.rs`）。
#[test]
fn the_number_typed_on_the_screen_becomes_the_requested_total() {
    let mut scene = Scene::new(MIXED);
    // 入口になる LB を1つ足して、既存の EC2 へ繋ぐ（取り込みには LB が無い）
    let web = scene.node_of("Web1").expect("盤面に在る");
    let lb = scene
        .city
        .graph
        .add_node(sim_core::catalog::ServiceRef::new("alb", "default"));
    scene.city.graph.connect(lb, web);

    // 画面と同じ道で値を作る——`parse_rps` を迂回して数値を直に置かない
    let typed = parse_rps("50").expect("読める数");
    assert!(scene.city.graph.set_traffic(lb, Some(typed)));

    let mission = sim_core::Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める");
    let r = sim_core::Simulation::new(mission, catalog(), scene.city.graph.clone()).tick();

    assert_eq!(r.demand_rps, 0.0, "前提が崩れている（カーブが0でない）");
    assert!(
        (r.requested_rps - 50.0).abs() < 1e-9,
        "画面で打った 50rps が要求量 {} になっている",
        r.requested_rps
    );
    assert!(
        r.served_rps > 0.0,
        "入口を置いたのに1件も処理されていない（注入が段へ届いていない）"
    );
}

/// 倍率なし。既存の期待値を1つも動かさないための助手。
fn none() -> sim_core::LoadScale {
    sim_core::LoadScale::none()
}

/// 需要カーブは入口を加算して描く（docs/25 §4——置き換えない）。
/// 純関数として固定する（egui の中で足すと起動しないと確かめられない）。
#[test]
fn the_demand_curve_adds_the_entrances_to_the_curve() {
    let mission = sim_core::Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: 100.0), (t_min: 10, rps: 200.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める");

    // 入口が無ければカーブそのもの（1ビットも動かない）
    assert_eq!(curve_rps(&mission, 0.0, &none(), 0), 100.0);
    assert_eq!(curve_peak(&mission, 0.0, &none()), 200.0);
    // 足す（置き換えない）——全時刻に同じ量が乗る
    assert_eq!(curve_rps(&mission, 50.0, &none(), 0), 150.0);
    assert_eq!(curve_rps(&mission, 50.0, &none(), 10), 250.0);
    // 縦の基準も足した後で取る——足す前の最大で割ると天井を突き抜ける
    assert_eq!(curve_peak(&mission, 50.0, &none()), 250.0);
}

/// 倍率は絵にも掛かる（docs/66 の決めること9・14c 段1-B）——掛からないと、⚡ でスパイクを
/// 入れても絵が動かない。シムは需要にも入口にも同じ倍率を掛けるので、足した後に1度掛けた値と一致する。
#[test]
fn the_demand_curve_multiplies_by_the_load_scale() {
    let mission = sim_core::Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 100, seed: 42,
           demand: [(t_min: 0, rps: 100.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める");
    let spike = sim_core::LoadScale::spike(40, 80, 5.0).expect("倍率として正しい");

    // 窓の外はそのまま——全体に掛けない
    assert_eq!(curve_rps(&mission, 0.0, &spike, 39), 100.0);
    // 窓の中は5倍。入口も一緒に掛かる（シムと同じ形）
    assert_eq!(curve_rps(&mission, 0.0, &spike, 40), 500.0);
    assert_eq!(curve_rps(&mission, 20.0, &spike, 40), 600.0);
    // 半開区間——終わりは含まない
    assert_eq!(curve_rps(&mission, 0.0, &spike, 80), 100.0);

    // 天井もスパイクを容れる高さで取る——取らないとバーが突き抜ける
    assert_eq!(curve_peak(&mission, 0.0, &spike), 500.0);
    assert!(
        curve_rps(&mission, 0.0, &spike, 40) <= curve_peak(&mission, 0.0, &spike),
        "⚠️ **バーが縦の基準を超えている**（グラフから溢れる）"
    );
    // 倍率が無いときは1ビットも動かさない
    assert_eq!(
        curve_peak(&mission, 0.0, &none()).to_bits(),
        100.0_f64.to_bits()
    );
}

/// カーブが無くても入口だけで絵になる（サンドボックスの形）。
/// 需要0のまま縦の基準が 1.0 に張り付くと、バーが天井を突き抜けて何も読めない。
#[test]
fn the_curve_scales_to_the_entrances_when_the_mission_has_no_demand() {
    let mission = sim_core::Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める");
    assert_eq!(
        curve_peak(&mission, 0.0, &none()),
        1.0,
        "0除算を避ける下限が消えている"
    );
    assert_eq!(curve_peak(&mission, 80.0, &none()), 80.0);
    assert!(
        curve_rps(&mission, 80.0, &none(), 0) <= curve_peak(&mission, 80.0, &none()),
        "バーが縦の基準を超えている（グラフから溢れる）"
    );
}

/// `SimEdit` は値を持って帰るだけ（描画中に何も書き換えない）。
#[test]
fn the_screen_only_carries_the_request() {
    let edit = SimEdit::SetVariant {
        logical_id: logical("Batch1"),
        variant: "c5.large".into(),
    };
    assert_eq!(
        edit,
        SimEdit::SetVariant {
            logical_id: logical("Batch1"),
            variant: "c5.large".into()
        }
    );
}

// =============================================================================
// 走っていないのに走った顔をしない（docs/30 §3.1）
// =============================================================================

/// 設定の誤りで止まっているとき、観測値を出さない。
///
/// 0 tick の `summary()` は可用性 `100.0`・p95 `0.0` を返す。`sim.is_some()` だけで出すと、
/// 走っていないのに「可用性100%」が緑で出る（数字は嘘ではないが、意味が嘘）。
#[test]
fn a_simulation_stopped_by_a_config_error_reports_no_observations() {
    use game_app::play::simulation::run::SimState;

    // 0 tick の要約は「可用性100%」を返す
    let mission = sim_core::Mission::from_ron(
        r#"(id: "t", title: "t", brief: "t", duration_min: 10, seed: 42,
           demand: [(t_min: 0, rps: 0.0)],
           initial: (nodes: [], edges: []),
           clear: (budget_usd: 100.0, p95_ms: 500.0, availability_pct: 99.0),
           par_changes: 1)"#,
    )
    .expect("ミッションが読める");
    let sim = sim_core::Simulation::new(mission, catalog(), sim_core::Graph::default());
    let sum = sim.summary();
    assert_eq!(
        sum.availability_pct, 100.0,
        "前提が崩れている（0 tick の要約が 100% でない）"
    );

    // 状態は4つに分かれる
    for (state, shows) in [
        (SimState::NotStarted, false),
        (SimState::Blocked, false),
        (SimState::Starting, false),
        (SimState::Running, true),
    ] {
        assert_eq!(
            state.has_observations(),
            shows,
            "{state:?} で観測値を出すかの判断が違う"
        );
    }

    // 「走らせていない」と「設定の誤りで止まっている」を同じ言葉にしない
    let not_started = SimState::NotStarted.why_not().expect("理由が無い");
    let blocked = SimState::Blocked.why_not().expect("理由が無い");
    assert_ne!(
        not_started, blocked,
        "止まっている理由が「走らせていない」と同じ文言になっている"
    );
    assert!(
        blocked.contains("設定"),
        "設定の誤りだと分からない文言: {blocked}"
    );
}

// ============================================================================
// 台数の由来（docs/43 段3）
// ============================================================================

mod unit_origin {
    use game_app::iac::projection::{DerivedUnits, UnitsSource, policy_line};
    use iac_core::cfn::LogicalId;
    use iac_core::elastic::{DesiredProblem, DesiredUnusable, RangeProblem, Start, StartReason};
    use sim_core::{Elastic, NodeId};

    fn units(range: UnitsSource, start: Start, min: u32, max: u32) -> DerivedUnits {
        DerivedUnits {
            node: NodeId(1),
            logical_id: LogicalId::parse("Fleet").expect("id"),
            range,
            min,
            max,
            start,
        }
    }

    /// 範囲が正本由来でも、`DesiredCapacity` が読めなければ開始台数は正本由来ではない
    /// ——1つの札に潰すと嘘になる。
    #[test]
    fn a_readable_range_does_not_make_an_unreadable_start_come_from_the_source() {
        let u = units(
            UnitsSource::Source,
            Start {
                units: 2,
                why: StartReason::MinBecause(DesiredUnusable::Unreadable(
                    DesiredProblem::Expression,
                )),
            },
            2,
            17,
        );
        assert!(
            u.range_line().contains("設計図"),
            "範囲: {}",
            u.range_line()
        );
        assert!(
            !u.start_line().contains("設計図"),
            "⚠️ **開始台数まで「正本」と言っている**: {}",
            u.start_line()
        );
        assert!(
            u.start_line().contains("読めません"),
            "理由が出ていない: {}",
            u.start_line()
        );
    }

    /// 3つの事実（範囲・開始台数・方式）は別の行。
    #[test]
    fn the_three_facts_are_three_separate_lines() {
        let u = units(
            UnitsSource::Source,
            Start {
                units: 9,
                why: StartReason::FromSource,
            },
            2,
            17,
        );
        let policy = policy_line(&Elastic {
            min_units: 2,
            max_units: 17,
            target_util: 0.7,
            scale_per_min: 1,
        });
        assert!(u.range_line().contains("2～17"));
        assert!(u.start_line().contains("9 台"));
        // 方式は常にカタログ由来——「AWS のポリシーを再現した」とは言わない
        assert!(policy.contains("ゲームのモデル"), "{policy}");
        assert!(
            !policy.contains("設計図"),
            "⚠️ **方式が正本由来に見える**: {policy}"
        );
        // 3行が互いを含まない（1つに潰れていない）
        assert_ne!(u.range_line(), u.start_line());
    }

    /// 戻した理由は要約に出さず、診断へ（同じ事実を2か所に出さない）。
    #[test]
    fn the_reason_for_falling_back_is_not_in_the_summary() {
        let u = units(
            UnitsSource::CatalogDefault(RangeProblem::Expression {
                property: "MaxSize",
            }),
            Start {
                units: 1,
                why: StartReason::NoDesired,
            },
            1,
            6,
        );
        assert!(u.range_line().contains("カタログ既定"));
        assert!(
            !u.range_line().contains("参照式"),
            "⚠️ **要約に理由まで出ている**: {}",
            u.range_line()
        );
        let reason = u.fallback_line().expect("理由が出ない");
        assert!(
            reason.contains("MaxSize") && reason.contains("参照式"),
            "{reason}"
        );
    }

    /// 正本から採れていれば理由は出ない——診断が「常に1件出る」状態にしない。
    #[test]
    fn nothing_is_reported_when_the_range_came_from_the_source() {
        let u = units(
            UnitsSource::Source,
            Start {
                units: 2,
                why: StartReason::NoDesired,
            },
            2,
            17,
        );
        assert_eq!(u.fallback_line(), None);
    }
}

/// 正本から式を消したら、盤面の量も消える（docs/56 §5・§4.3）。
///
/// `apply_reserved_concurrency` と同じく対応表の全ノードを毎回書き直す——書き直さないと、
/// 消えた式が効き続ける。取り込みは毎回まっさらな盤面から組むので、ここ（編集の道）で見る。
#[test]
fn clearing_the_schedule_in_the_source_clears_it_on_the_board() {
    const WITH_RATE: &str = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "ScheduleExpression":"rate(1 minute)",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let mut scene = Scene::new(WITH_RATE);
    let node = scene.node_of("Rule1").expect("盤面に在る");
    assert_eq!(
        scene.city.graph.node(node).expect("ノード").schedule_rps,
        Some(1.0 / 60.0),
        "前提が崩れている（取り込みで量が入っていない）"
    );

    // 正本から式だけを消す——盤面はそのまま（編集の道）
    let mut document = scene.state.document.clone().expect("正本が在る");
    let rule = document
        .resources
        .get_mut(&iac_core::LogicalId::parse("Rule1").unwrap())
        .expect("規則が在る");
    rule.properties
        .as_mut()
        .expect("プロパティが在る")
        .remove("ScheduleExpression");
    let _ = apply_document_to_board(
        &document,
        &catalog(),
        &scene.state.bindings,
        &scene.overrides,
        &mut scene.city.graph,
    );
    assert_eq!(
        scene.city.graph.node(node).expect("ノード").schedule_rps,
        None,
        "⚠️ **正本から消えた式が効き続けている**"
    );
}

/// 式を当てても、人が打った量は触らない（docs/56 §5.1「両方あるなら加算」）。
/// `traffic` へ畳むと、人が打った値を上書きするか式の値を人が消せるかになるので、別の口にしてある。
#[test]
fn projecting_the_schedule_leaves_what_the_player_typed_alone() {
    const WITH_BOTH: &str = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "EventPattern":{"source":["custom"]},
            "ScheduleExpression":"rate(1 minute)",
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let mut scene = Scene::new(WITH_BOTH);
    let node = scene.node_of("Rule1").expect("盤面に在る");
    scene
        .city
        .graph
        .set_traffic(node, Some(TrafficSource { rps: 2.5 }));
    let document = scene.state.document.clone().expect("正本が在る");
    let _ = apply_document_to_board(
        &document,
        &catalog(),
        &scene.state.bindings,
        &scene.overrides,
        &mut scene.city.graph,
    );
    let n = scene.city.graph.node(node).expect("ノード");
    assert_eq!(
        n.traffic,
        Some(TrafficSource { rps: 2.5 }),
        "⚠️ **射影が人の打った量を上書きしている**"
    );
    assert_eq!(
        n.schedule_rps,
        Some(1.0 / 60.0),
        "⚠️ **式の量が入っていない**"
    );
}

/// `EventPattern` を消したら、手入力の量も効かなくなる。
///
/// 射影は意図して `traffic` を残す（§5.1「設定値は消さない」）ので、値は残して効力だけ止める
/// （`hand_events_enabled`）。止めないと、画面は「入口ではない」と言うのにシムは発火し続ける。
#[test]
fn clearing_the_pattern_stops_the_hand_written_events_without_losing_the_value() {
    const WITH_PATTERN: &str = r#"{"Resources":{
        "Rule1":{"Type":"AWS::Events::Rule","Properties":{
            "EventPattern":{"source":["custom"]},
            "Targets":[{"Id":"t1","Arn":{"Fn::GetAtt":["Fn1","Arn"]}}]
        }},
        "Fn1":{"Type":"AWS::Lambda::Function","Properties":{"Handler":"index.handler"}}
    }}"#;
    let mut scene = Scene::new(WITH_PATTERN);
    let node = scene.node_of("Rule1").expect("盤面に在る");
    scene
        .city
        .graph
        .set_traffic(node, Some(TrafficSource { rps: 5.0 }));
    // 前提: パターンが在るうちは効く
    let flowing = |g: &sim_core::Graph| {
        sim_core::sim::event_inflow(g, &catalog())
            .iter()
            .map(|(_, rps)| *rps)
            .sum::<f64>()
    };
    assert_eq!(flowing(&scene.city.graph), 5.0, "前提が崩れている");

    // 正本からパターンを消す（盤面はそのまま）
    let mut document = scene.state.document.clone().expect("正本が在る");
    document
        .resources
        .get_mut(&iac_core::LogicalId::parse("Rule1").unwrap())
        .expect("規則が在る")
        .properties
        .as_mut()
        .expect("プロパティ")
        .remove("EventPattern");
    let _ = apply_document_to_board(
        &document,
        &catalog(),
        &scene.state.bindings,
        &scene.overrides,
        &mut scene.city.graph,
    );
    assert_eq!(
        flowing(&scene.city.graph),
        0.0,
        "⚠️ **何にも反応しない規則が発火し続けている**"
    );
    // 値そのものは消さない——パターンを戻せば元の量で動く
    assert_eq!(
        scene.city.graph.node(node).expect("ノード").traffic,
        Some(TrafficSource { rps: 5.0 }),
        "⚠️ **人が打った値まで消している**（§5.1「設定値は消さない」）"
    );
}

/// 画面が「入口ではない」と言う規則は、シムでも発火しない。判断は `RouterEntry` の1本。
#[test]
fn what_the_screen_calls_not_an_entry_never_fires_in_the_sim() {
    let c = sim_core::Catalog::slice_default();
    let def = c.service("eventbridge").expect("eventbridge").clone();
    let rate = iac_core::rule::parse_schedule("rate(5 minutes)");
    let cron = iac_core::rule::parse_schedule("cron(0 12 * * ? *)");
    let mut checked = 0usize;
    for has_pattern in [false, true] {
        for schedule in [None, Some(rate), Some(cron)] {
            let router = RouterEntry {
                has_pattern,
                schedule,
                disabled: false,
            };
            // 盤面には量が入ったまま——効くかだけを射影が決める
            let mut g = sim_core::Graph::new();
            let node = g.add_node(sim_core::ServiceRef::new("eventbridge", "rule"));
            g.set_traffic(node, Some(TrafficSource { rps: 9.0 }));
            g.set_hand_events_enabled(node, router.takes_hand_input());
            g.set_schedule_rps(node, router.schedule.and_then(|s| s.rps()));
            let fired: f64 = sim_core::sim::event_inflow(&g, &c)
                .iter()
                .map(|(_, rps)| *rps)
                .sum();
            let screen_takes_hand_input =
                traffic_support(&def, router) == TrafficSupport::Injectable;
            // 手入力ぶんが効くかが、画面とシムで一致している
            assert_eq!(
                screen_takes_hand_input,
                fired >= 9.0,
                "⚠️ **画面とシムが食い違っている**（{router:?} で 発火 {fired}）"
            );
            // 打った値は消えていない（§5.1「設定値は消さない」）
            assert_eq!(
                g.node(node).expect("ノード").traffic,
                Some(TrafficSource { rps: 9.0 }),
                "⚠️ **値まで消している**"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 6, "⚠️ **組み合わせを見落としている**");
}

/// 止まっている規則には入口の欄を出さない（docs/62 §4 の解決済み記録）。
///
/// 出すと、`hand_events_enabled` が false なので人が打った数が1件も効かない。
/// 3経路（診断・手入力・式）のうち、画面の欄を出すかどうかを見る。
#[test]
fn a_disabled_rule_shows_no_input_box() {
    let c = sim_core::Catalog::slice_default();
    let def = c.service("eventbridge").expect("eventbridge").clone();
    let rate = iac_core::rule::parse_schedule("rate(5 minutes)");
    // 動いていれば欄が出る——対にしないと「常に出さない」でも通る
    let running = RouterEntry {
        has_pattern: true,
        schedule: Some(rate),
        disabled: false,
    };
    assert_eq!(
        traffic_support(&def, running),
        TrafficSupport::Injectable,
        "⚠️ **動いている規則に欄が出ていない**"
    );
    // 止まっていれば、式が在っても欄は出ない
    let stopped = RouterEntry {
        disabled: true,
        ..running
    };
    // 字面ではなく欄が出ないことを見る——守りたいのは「打った数が効かないのに欄が出る」形で、
    // 綴りではない（内部語を探すと、画面から内部語を消した日に落ちる・docs/62 §2.2）
    let stopped_support = traffic_support(&def, stopped);
    assert!(
        matches!(stopped_support, TrafficSupport::Never(_)),
        "⚠️ **止まっている規則に入口の欄が出ている**（打った数は1件も効かない）: {stopped_support:?}"
    );
    // 理由が空だと、人には「なぜ出ないか」が分からない
    assert!(
        matches!(&stopped_support, TrafficSupport::Never(m) if !m.trim().is_empty()),
        "⚠️ **欄を出さない理由が言われていない**"
    );
}

// =============================================================================
// トークン量の欄（docs/60 §3.1）
// =============================================================================

/// 「ゲームの初期値に戻す」が「確定」に勝つ。
///
/// 欄からボタンへ移ると、同じフレームで `lost_focus()` も立つ。両方を積むと `None` のあとに
/// `Some(打った値)` が乗り、初期値に戻したのに直前の入力が残る。
#[test]
fn resetting_the_token_amount_wins_over_the_field_losing_focus() {
    use game_app::play::ui::sim_section::{TokenCommit, token_commit};
    // 同じフレームで両方立っている——実際に起きる形
    assert_eq!(
        token_commit(true, true, "9999", "8888"),
        TokenCommit::Reset,
        "⚠️ **確定が勝っている**——初期値に戻したのに打った値が残る"
    );
    // 確定だけなら確定する（「常に Reset」でも通る、を避ける）
    assert_eq!(
        token_commit(true, false, "9999", "8888"),
        TokenCommit::Set(sim_core::TokenUsage {
            input_per_request: 9999.0,
            output_per_request: 8888.0,
        })
    );
    assert_eq!(token_commit(false, false, "1", "2"), TokenCommit::Nothing);
    // 数でなければ理由を返す——黙って既定へ倒さない
    assert!(matches!(
        token_commit(true, false, "たくさん", "2"),
        TokenCommit::Failed(_)
    ));
    // 負は断る（丸めない）
    assert!(matches!(
        token_commit(true, false, "-1", "2"),
        TokenCommit::Failed(_)
    ));
    // 戻すときは、打った字が壊れていても関係ない
    assert_eq!(
        token_commit(true, true, "たくさん", ""),
        TokenCommit::Reset,
        "⚠️ **壊れた字のせいで「戻す」が効かない**"
    );
}
