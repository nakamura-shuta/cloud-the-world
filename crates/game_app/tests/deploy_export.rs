//! デプロイ用の書き出し（docs/70 段B・docs/20 §1.5 の例外）の振る舞い。
//!
//! 6種を固定する（docs/70 §4）——正本不変・保持用出力不変・補完の決定性・明示値優先・
//! ID衝突・秘密の制限。エミュレーターは使わない（作成完了の確認は段C・`tools/emu` の仕事）。
//!
//! 入力は本物の M1（`assets/missions/mission01.ron` を `InitialDesign` で組んだもの）。
//! M1 の正本は `LoadBalancer1`・`Instance2`・`Instance3`・`DBInstance4` の4つで、
//! プロパティは1つも無い（docs/70 §3.1）。

use std::path::{Path, PathBuf};

use game_app::content::PlaySource;
use game_app::iac::deploy_export::{
    self, DeployError, DeployInput, Deployment, Item, METADATA_KEY, Origin, PROFILE_NAME,
};
use game_app::iac::export::{ExportError, ExportSource, export_cfn_template};
use game_app::iac::import::{DroppedSecret, ImportReport};
use game_app::play::project::initial::InitialDesign;
use game_app::sim_overrides::SimOverrides;
use iac_core::cfn::{CfnValue, LogicalId};
use iac_core::{IaCDocument, IaCResource, NodeBindings, OmittedForSave, Sensitivity};
use serde_json::{Value, json};
use sim_core::catalog::Catalog;

const SSM_AMI: &str =
    "{{resolve:ssm:/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-x86_64}}";

/// 書き出しに渡す一式を持ち主として抱える（`DeployInput` は借りるだけ）。
struct Board {
    document: IaCDocument,
    bindings: NodeBindings,
    graph: sim_core::Graph,
    losses: ImportReport,
    omitted: Vec<OmittedForSave>,
    overrides: SimOverrides,
}

impl Board {
    fn m1() -> Self {
        let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let src = std::fs::read_to_string(root.join("assets/missions/mission01.ron"))
            .expect("mission01.ron");
        let mission = sim_core::Mission::from_ron(&src).expect("M1 を読める");
        let design = InitialDesign::build(mission, &Catalog::slice_default(), PlaySource::Mission);
        Board {
            document: design.document.expect("M1 は初期の正本を持つ"),
            bindings: design.bindings,
            graph: design.city.graph,
            losses: ImportReport::default(),
            omitted: Vec::new(),
            overrides: SimOverrides::default(),
        }
    }

    fn input(&self) -> DeployInput<'_> {
        DeployInput {
            document: &self.document,
            bindings: &self.bindings,
            graph: &self.graph,
            losses: &self.losses,
            omitted: &self.omitted,
            overrides: &self.overrides,
        }
    }

    fn deploy(&self) -> Result<Deployment, DeployError> {
        deploy_export::export_deployment(&self.input())
    }

    fn deploy_json(&self) -> Value {
        let out = self
            .deploy()
            .unwrap_or_else(|e| panic!("デプロイ用に書き出せない: {e}"));
        serde_json::from_str(&out.exported.json).expect("JSON")
    }

    fn retention_json(&self) -> String {
        export_cfn_template(
            &self.document,
            ExportSource::GameState(&self.bindings),
            &self.losses,
        )
        .expect("保持用は書き出せる")
        .json
    }

    fn set(&mut self, id: &str, prop: &str, value: CfnValue) {
        self.document
            .resources
            .get_mut(&lid(id))
            .unwrap_or_else(|| panic!("{id} が正本に無い"))
            .properties
            .get_or_insert_with(Default::default)
            .insert(prop.to_string(), value);
    }

    /// 正本と対応表の両方から外す（片方だけだと宙に浮いた対応表で止まる）
    fn remove_building(&mut self, id: &str) {
        let node = self.bindings.owner_of(&lid(id)).expect("盤面の建物");
        self.bindings.unbind(node);
        self.document.resources.remove(&lid(id));
    }

    fn unsupported(&self) -> Vec<String> {
        match self.deploy() {
            Err(DeployError::Unsupported(list)) => list.iter().map(|u| u.to_string()).collect(),
            Ok(_) => panic!("補完不可のはずが書き出せた"),
            Err(e) => panic!("補完不可のはずが別の理由で止まった: {e}"),
        }
    }
}

fn lid(s: &str) -> LogicalId {
    LogicalId::parse(s).expect("有効な論理ID")
}

fn text(v: &str) -> CfnValue {
    CfnValue::Str(v.to_string())
}

fn refer(id: &str) -> Value {
    json!({ "Ref": id })
}

// =============================================================================
// 本体: M1 が「必須の欠け無し」で出る
// =============================================================================

#[test]
fn the_m1_deployment_output_has_nothing_missing() {
    let board = Board::m1();
    let out = board.deploy().expect("M1 はデプロイ用に書き出せる");
    let report = &out.exported.report;
    assert!(
        !report.blocks_activation(),
        "⛔ デプロイ用なのに有効化できない警告が残っている: {:?}",
        report.activation_warnings()
    );

    let t: Value = serde_json::from_str(&out.exported.json).expect("JSON");
    let r = &t["Resources"];
    for id in ["LoadBalancer1", "Instance2", "Instance3", "DBInstance4"] {
        assert!(r.get(id).is_some(), "元の {id} が書き出しから消えた");
    }

    let ec2 = &r["Instance2"]["Properties"];
    assert_eq!(ec2["ImageId"], json!(SSM_AMI));
    assert_eq!(ec2["InstanceType"], json!("t3.micro"), "盤面のバリアント");
    let private = [refer("DeployPrivateSubnetA"), refer("DeployPrivateSubnetB")];
    assert!(
        private.contains(&ec2["SubnetId"]),
        "EC2 は非公開の Subnet: {ec2}"
    );
    assert_eq!(
        ec2["SecurityGroupIds"],
        json!([refer("DeployAppSecurityGroup")])
    );

    let db = &r["DBInstance4"];
    assert_eq!(db["Properties"]["Engine"], json!("mysql"));
    assert_eq!(db["Properties"]["DBInstanceClass"], json!("db.t3.small"));
    assert_eq!(
        db["Properties"]["DBSubnetGroupName"],
        refer("DeployDbSubnetGroup")
    );
    assert_eq!(db["Properties"]["PubliclyAccessible"], json!(false));
    assert_eq!(db["Properties"]["ManageMasterUserPassword"], json!(true));
    assert_eq!(db["DeletionPolicy"], json!("Delete"));
    assert_eq!(db["UpdateReplacePolicy"], json!("Delete"));

    let alb = &r["LoadBalancer1"];
    assert_eq!(
        alb["Properties"]["Subnets"],
        json!([refer("DeployPublicSubnetA"), refer("DeployPublicSubnetB")])
    );
    assert_eq!(alb["Properties"]["Scheme"], json!("internet-facing"));
    assert_eq!(alb["DependsOn"], json!("DeployGatewayAttachment"));

    // 2AZ は `Fn::GetAZs` の0番と1番（a9 で測った形）
    assert_eq!(
        r["DeployPublicSubnetB"]["Properties"]["AvailabilityZone"],
        json!({ "Fn::Select": [1, { "Fn::GetAZs": "" }] })
    );

    let meta = &t["Metadata"][METADATA_KEY];
    assert_eq!(meta["Profile"], json!(PROFILE_NAME));
    assert_eq!(meta["Mode"], json!("deployment"));

    // 出どころを分ける（docs/70 §6.1 補足）
    let origin_of = |id: &str, name: &str| {
        out.prepared
            .supplements
            .iter()
            .find(|s| {
                s.logical_id.as_ref().map(|l| l.as_str()) == Some(id)
                    && matches!(&s.item, Item::Property { name: n, .. } if n == name)
            })
            .map(|s| s.origin)
    };
    assert_eq!(
        origin_of("Instance2", "InstanceType"),
        Some(Origin::BoardVariant)
    );
    assert_eq!(
        origin_of("DBInstance4", "DBInstanceClass"),
        Some(Origin::BoardVariant)
    );
    assert_eq!(
        origin_of("DBInstance4", "Engine"),
        Some(Origin::DemoProfile)
    );
    assert_eq!(origin_of("Instance2", "ImageId"), Some(Origin::DemoProfile));
}

// =============================================================================
// 1. 正本不変
// =============================================================================

#[test]
fn preparing_the_deployment_leaves_the_source_and_bindings_untouched() {
    let board = Board::m1();
    let document = board.document.clone();
    let bindings = board.bindings.clone();
    board.deploy().expect("書き出せる");
    assert_eq!(board.document, document, "⛔ 正本が書き換わった");
    assert_eq!(board.bindings, bindings, "⛔ 対応表が書き換わった");
}

// =============================================================================
// 2. 保持用出力不変
// =============================================================================

#[test]
fn the_retention_export_is_unchanged_by_the_deployment_export() {
    let board = Board::m1();
    let before = board.retention_json();
    board.deploy().expect("書き出せる");
    assert_eq!(board.retention_json(), before, "⛔ 保持用の出力が変わった");

    // 保持用は従来どおり、補わずに不足を報告する（docs/20 §1.5）
    let t: Value = serde_json::from_str(&before).expect("JSON");
    assert_eq!(t["Resources"]["Instance2"].get("Properties"), None);
    assert!(t.get("Metadata").is_none(), "保持用に版の記録が混ざった");
    let report = export_cfn_template(
        &board.document,
        ExportSource::GameState(&board.bindings),
        &board.losses,
    )
    .expect("書き出せる")
    .report;
    assert!(
        report
            .missing_required
            .iter()
            .any(|m| m.logical_id.as_str() == "Instance2" && m.property == "ImageId|LaunchTemplate"),
        "保持用の警告が消えた: {:?}",
        report.missing_required
    );
}

// =============================================================================
// 3. 補完の決定性
// =============================================================================

#[test]
fn the_same_board_gives_the_same_deployment_output() {
    let board = Board::m1();
    let a = board.deploy().expect("書き出せる");
    let b = board.deploy().expect("書き出せる");
    assert_eq!(a.exported.json, b.exported.json);
    assert_eq!(a.prepared.supplements, b.prepared.supplements);
}

#[test]
fn an_instance_keeps_its_subnet_when_another_is_removed() {
    let board = Board::m1();
    let before = board.deploy_json()["Resources"]["Instance3"]["Properties"]["SubnetId"].clone();
    let mut fewer = Board::m1();
    fewer.remove_building("Instance2");
    let after = fewer.deploy_json()["Resources"]["Instance3"]["Properties"]["SubnetId"].clone();
    assert_eq!(
        after, before,
        "⛔ 他の建物を消したら Subnet の割り当てが変わった"
    );
}

// =============================================================================
// 4. 明示値優先
// =============================================================================

#[test]
fn explicit_values_win_over_the_supplements() {
    let mut board = Board::m1();
    board.set("Instance2", "InstanceType", text("t3.small"));
    board.set("Instance2", "ImageId", text("ami-0123456789abcdef0"));
    board.set("DBInstance4", "MasterUsername", text("dbowner"));
    let out = board.deploy().expect("書き出せる");
    let t: Value = serde_json::from_str(&out.exported.json).expect("JSON");
    let ec2 = &t["Resources"]["Instance2"]["Properties"];
    assert_eq!(ec2["InstanceType"], json!("t3.small"));
    assert_eq!(ec2["ImageId"], json!("ami-0123456789abcdef0"));
    assert_eq!(
        t["Resources"]["DBInstance4"]["Properties"]["MasterUsername"],
        json!("dbowner")
    );
    for (id, prop) in [
        ("Instance2", "InstanceType"),
        ("Instance2", "ImageId"),
        ("DBInstance4", "MasterUsername"),
    ] {
        assert!(
            out.prepared
                .kept
                .iter()
                .any(|k| k.logical_id.as_str() == id && k.property == prop),
            "{id}.{prop} を「元の値を採用」に挙げていない: {:?}",
            out.prepared.kept
        );
        assert!(
            !out.prepared.supplements.iter().any(|s| {
                s.logical_id.as_ref().map(|l| l.as_str()) == Some(id)
                    && matches!(&s.item, Item::Property { name, .. } if name == prop)
            }),
            "{id}.{prop} を補ったことにしている"
        );
    }
}

#[test]
fn a_launch_template_is_not_given_an_image() {
    let mut board = Board::m1();
    let mut lt = std::collections::BTreeMap::new();
    lt.insert("LaunchTemplateId".to_string(), text("lt-0123456789abcdef0"));
    lt.insert("Version".to_string(), text("1"));
    board.set("Instance2", "LaunchTemplate", CfnValue::Map(lt));
    let t = board.deploy_json();
    assert_eq!(
        t["Resources"]["Instance2"]["Properties"].get("ImageId"),
        None,
        "⛔ Launch Template を持つのに ImageId を足した"
    );
}

#[test]
fn an_explicit_password_is_not_doubled_with_a_managed_one() {
    let mut board = Board::m1();
    board.set("DBInstance4", "MasterUserPassword", text("example-only"));
    let t = board.deploy_json();
    assert_eq!(
        t["Resources"]["DBInstance4"]["Properties"].get("ManageMasterUserPassword"),
        None,
        "⛔ 明示したパスワードに管理パスワードを重ねた"
    );
}

#[test]
fn an_engine_other_than_the_demo_one_is_not_supplemented() {
    let mut board = Board::m1();
    board.set("DBInstance4", "Engine", text("postgres"));
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("DBInstance4") && r.contains("Engine")),
        "{reasons:?}"
    );
}

#[test]
fn an_explicit_placement_is_not_supplemented() {
    let mut board = Board::m1();
    board.set("Instance2", "SubnetId", text("subnet-0123456789abcdef0"));
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("Instance2") && r.contains("SubnetId")),
        "{reasons:?}"
    );
}

/// シムの上書きは書き出しへ漏らさない（`the_export_never_reads_the_simulation_inputs` と同じ線）。
/// 盤面のバリアントが上書きから来ているなら、その値を `InstanceType` にしない。
#[test]
fn a_sim_override_is_not_written_as_a_deployed_value() {
    let mut board = Board::m1();
    board.overrides.set_variant(lid("Instance2"), "t3.medium");
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("Instance2") && r.contains("InstanceType")),
        "{reasons:?}"
    );

    // 明示した値があれば、上書きは関係ない
    board.set("Instance2", "InstanceType", text("t3.small"));
    let t = board.deploy_json();
    assert_eq!(
        t["Resources"]["Instance2"]["Properties"]["InstanceType"],
        json!("t3.small")
    );
}

#[test]
fn a_board_outside_the_first_scope_is_refused() {
    let mut board = Board::m1();
    board
        .document
        .resources
        .insert(lid("Queue9"), IaCResource::new("AWS::SQS::Queue"))
        .expect("新しいID");
    let reasons = board.unsupported();
    assert!(reasons.iter().any(|r| r.contains("Queue9")), "{reasons:?}");

    let mut board = Board::m1();
    board
        .document
        .resources
        .insert(lid("MyVpc"), IaCResource::new("AWS::EC2::VPC"))
        .expect("新しいID");
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("MyVpc") && r.contains("ネットワーク")),
        "⚠️ 既存のネットワークを持つ入力は補わない（docs/70 §6.1 の2）: {reasons:?}"
    );
}

// =============================================================================
// 5. ID衝突
// =============================================================================

#[test]
fn a_generated_id_already_in_use_is_refused() {
    let mut board = Board::m1();
    let mut bag = std::collections::BTreeMap::new();
    bag.insert("InstanceType".to_string(), text("t3.micro"));
    bag.insert("ImageId".to_string(), text("ami-0123456789abcdef0"));
    board
        .document
        .resources
        .insert(
            lid("DeployVpc"),
            IaCResource::with_properties("AWS::EC2::Instance", bag),
        )
        .expect("新しいID");
    let before = board.document.clone();
    let reasons = board.unsupported();
    assert!(
        reasons.iter().any(|r| r.contains("DeployVpc")),
        "{reasons:?}"
    );
    assert_eq!(board.document, before, "⛔ 衝突した既存の資源を書き換えた");
}

#[test]
fn an_existing_metadata_entry_of_the_same_name_is_refused() {
    let mut board = Board::m1();
    let mut meta = std::collections::BTreeMap::new();
    meta.insert(METADATA_KEY.to_string(), text("someone else"));
    board
        .document
        .other_sections
        .insert("Metadata".to_string(), CfnValue::Map(meta));
    let reasons = board.unsupported();
    assert!(
        reasons.iter().any(|r| r.contains(METADATA_KEY)),
        "{reasons:?}"
    );
}

#[test]
fn other_metadata_and_description_are_kept() {
    let mut board = Board::m1();
    let mut meta = std::collections::BTreeMap::new();
    meta.insert("Team".to_string(), text("keep me"));
    board
        .document
        .other_sections
        .insert("Metadata".to_string(), CfnValue::Map(meta));
    board
        .document
        .other_sections
        .insert("Description".to_string(), text("as written"));
    let t = board.deploy_json();
    assert_eq!(t["Metadata"]["Team"], json!("keep me"));
    assert_eq!(t["Metadata"][METADATA_KEY]["Profile"], json!(PROFILE_NAME));
    assert_eq!(t["Description"], json!("as written"));
}

/// 論理名はテンプレート全体で一意——パラメーター名とも衝突させない。
/// 根拠: <https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/parameters-section-structure.html>
/// 「unique among all logical names within the template」
#[test]
fn a_generated_id_used_as_a_parameter_name_is_refused() {
    let mut board = Board::m1();
    board
        .document
        .other_sections
        .insert("Parameters".to_string(), parameters(&["DeployVpc"]));
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("DeployVpc") && r.contains("パラメーター")),
        "{reasons:?}"
    );
}

fn parameters(names: &[&str]) -> CfnValue {
    let mut out = std::collections::BTreeMap::new();
    for name in names {
        let mut decl = std::collections::BTreeMap::new();
        decl.insert("Type".to_string(), text("String"));
        out.insert((*name).to_string(), CfnValue::Map(decl));
    }
    CfnValue::Map(out)
}

// =============================================================================
// 4'. 補う AMI と型の整合
// =============================================================================

/// 明示した ARM の型に x86_64 の AMI を補わない——明示値は保持し、補完不可にする。
#[test]
fn an_explicit_arm_type_is_not_given_an_x86_image() {
    let mut board = Board::m1();
    board.set("Instance2", "InstanceType", text("t4g.micro"));
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("Instance2") && r.contains("ImageId") && r.contains("t4g.micro")),
        "{reasons:?}"
    );

    // AMI を明示すれば、型も AMI も元のまま通る（整合は利用者の選択）
    board.set("Instance2", "ImageId", text("ami-0123456789abcdef0"));
    let t = board.deploy_json();
    let ec2 = &t["Resources"]["Instance2"]["Properties"];
    assert_eq!(ec2["InstanceType"], json!("t4g.micro"));
    assert_eq!(ec2["ImageId"], json!("ami-0123456789abcdef0"));
}

/// 式の型は判定できない——x86_64 と決めつけて AMI を補わない。
#[test]
fn an_instance_type_given_by_expression_is_not_given_an_image() {
    let mut board = Board::m1();
    board
        .document
        .other_sections
        .insert("Parameters".to_string(), parameters(&["InstanceTypeParam"]));
    board.set(
        "Instance2",
        "InstanceType",
        CfnValue::reference("InstanceTypeParam").expect("有効な名前"),
    );
    let reasons = board.unsupported();
    assert!(
        reasons
            .iter()
            .any(|r| r.contains("Instance2") && r.contains("ImageId")),
        "{reasons:?}"
    );
}

// =============================================================================
// 6. 秘密の制限（補完で迂回しない）
// =============================================================================

#[test]
fn a_dropped_secret_still_blocks_the_deployment() {
    let mut board = Board::m1();
    board.losses.secrets_dropped.push(DroppedSecret {
        logical_id: lid("DBInstance4"),
        property: "MasterUserPassword".to_string(),
        path: None,
    });
    match board.deploy() {
        Err(DeployError::Blocked(ExportError::BlockedBySecretLoss { .. })) => {}
        other => panic!(
            "⛔ 秘密を落とした正本を補って書き出した: {:?}",
            other.map(|_| ())
        ),
    }
}

#[test]
fn a_value_omitted_from_the_save_still_blocks_the_deployment() {
    let mut board = Board::m1();
    board.omitted.push(OmittedForSave {
        logical_id: lid("DBInstance4"),
        property: "MasterUserPassword".to_string(),
        path: None,
        why: Sensitivity::MaySecret,
    });
    match board.deploy() {
        Err(DeployError::OmittedFromSave(1)) => {}
        other => panic!(
            "⛔ セーブで省いた値を補って書き出した: {:?}",
            other.map(|_| ())
        ),
    }
}

#[test]
fn a_dangling_binding_still_blocks_the_deployment() {
    let mut board = Board::m1();
    board.document.resources.remove(&lid("Instance2"));
    match board.deploy() {
        Err(DeployError::Blocked(ExportError::BlockedByDanglingBinding { .. })) => {}
        other => panic!("⛔ 盤面と食い違う正本を書き出した: {:?}", other.map(|_| ())),
    }
}

// =============================================================================
// 段C の入口（エミュレーターへ流す）
// =============================================================================

/// `DEPLOY_EXPORT_OUT=<ファイル>` のときだけ、M1 のデプロイ用出力を書く。
///
/// 外へは繋がない——流すのは `tools/emu/deploy.py <ファイル> --system 4-deploy`。
/// 普段は書かない（書き出せることは上の試験が見ている）。既に在れば上書きしない。
/// 保持用の測定（`emu_export.rs`・docs/69。値を補わない入口）とは混ぜない。
#[test]
fn the_m1_deployment_output_is_written_only_when_asked() {
    let json = Board::m1()
        .deploy()
        .expect("M1 はデプロイ用に書き出せる")
        .exported
        .json;
    let Ok(path) = std::env::var("DEPLOY_EXPORT_OUT") else {
        return;
    };
    assert!(
        !Path::new(&path).exists(),
        "⛔ {path} は既に在る——上書きしない"
    );
    std::fs::write(&path, json).expect("書けない");
}

// =============================================================================
// 段B: 書き出しの経路へ繋ぐ（`play::ui::windows::export`）
// =============================================================================
//
// 画面と同じ入口（`export_to_path`・`run_export`）を通し、経路が補完の結果をそのまま書くことと、
// 保持用の止め方がデプロイ用でも効くことを見る。

use game_app::play::design::document::IaCState;
use game_app::play::ui::windows::export::{
    DeployBoard, ExportFormat, ExportPathInput, ExportState, ExportUiError, export_to_path,
};

impl Board {
    /// 画面の正本の器（`IaCState`）に入れた写し。盤面とシム側の上書きは器の外（`deploy_board`）
    fn iac_state(&self) -> IaCState {
        IaCState {
            document: Some(self.document.clone()),
            bindings: self.bindings.clone(),
            losses: self.losses.clone(),
            omitted: self.omitted.clone(),
            ..IaCState::default()
        }
    }

    fn deploy_board(&self) -> DeployBoard<'_> {
        DeployBoard {
            graph: &self.graph,
            overrides: &self.overrides,
        }
    }
}

/// 試験ごとの書き先（実際のセーブの場所には触らない）
fn scratch_file(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("cloud-world-deploy-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::remove_file(&path).ok();
    path
}

#[test]
fn the_deployment_format_writes_what_the_preparation_made() {
    let board = Board::m1();
    let path = scratch_file("m1-deploy.json");

    let out = export_to_path(
        &board.iac_state(),
        Some(board.deploy_board()),
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnDeployment,
    )
    .unwrap_or_else(|e| panic!("デプロイ用に書き出せない: {e}"));

    let expected = board.deploy().expect("M1 は補える");
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        written, expected.exported.json,
        "画面の経路が、補完処理の結果と違うものを書いた"
    );
    let v: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        v["Metadata"][METADATA_KEY]["Profile"],
        json!(PROFILE_NAME),
        "成果物に構成名が記録されていない"
    );
    assert_eq!(out.format, ExportFormat::CfnDeployment);
    assert_eq!(
        out.supplemented,
        Some(expected.prepared.supplements.len()),
        "補った件数を報告していない"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn the_retention_format_is_unchanged_on_the_same_board() {
    let board = Board::m1();
    let path = scratch_file("m1-retention.json");

    let out = export_to_path(
        &board.iac_state(),
        Some(board.deploy_board()),
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnJson,
    )
    .unwrap_or_else(|e| panic!("保持用に書き出せない: {e}"));

    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        board.retention_json(),
        "⛔ 盤面を渡しただけで、保持用の出力に補完が漏れた"
    );
    assert_eq!(out.supplemented, None);
    std::fs::remove_file(&path).ok();
}

#[test]
fn an_unsupported_board_writes_nothing() {
    let mut board = Board::m1();
    board.set("DBInstance4", "Engine", text("postgres"));
    let path = scratch_file("unsupported.json");

    let err = export_to_path(
        &board.iac_state(),
        Some(board.deploy_board()),
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnDeployment,
    )
    .expect_err("補えない盤面を書き出した");

    match &err {
        ExportUiError::CannotDeploy(list) => assert!(
            list.iter()
                .any(|u| u.to_string().contains("DBInstance4") && u.to_string().contains("Engine")),
            "補えない理由に Engine が無い: {err}"
        ),
        other => panic!("補えない理由で止まっていない: {other:?}"),
    }
    assert!(!path.exists(), "補えないのにファイルを作った");
}

#[test]
fn the_deployment_format_without_a_board_writes_nothing() {
    let board = Board::m1();
    let path = scratch_file("no-board.json");

    let err = export_to_path(
        &board.iac_state(),
        None,
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnDeployment,
    )
    .expect_err("盤面が無いのに、補わずに書き出した");

    assert_eq!(err, ExportUiError::NoBoardForDeploy);
    assert!(!path.exists());
}

/// 保持用で止まる理由は、デプロイ用でも同じ理由で止まる（補完で迂回しない・docs/70 §6.3）
#[test]
fn the_deployment_format_keeps_the_same_stops() {
    // セーブで省いた値
    let mut omitted = Board::m1();
    omitted.omitted.push(OmittedForSave {
        logical_id: lid("DBInstance4"),
        property: "MasterUserPassword".to_string(),
        path: None,
        why: Sensitivity::MaySecret,
    });
    // 盤面と食い違う正本
    let mut dangling = Board::m1();
    dangling.document.resources.remove(&lid("Instance2"));

    for (name, board) in [("省いた値", &omitted), ("食い違い", &dangling)] {
        let state = board.iac_state();
        let path = scratch_file(&format!("stops-{}.json", name.len()));
        let as_retention = export_to_path(
            &state,
            Some(board.deploy_board()),
            path.to_str().unwrap(),
            false,
            ExportFormat::CfnJson,
        )
        .expect_err("保持用で止まらない（試験の前提が崩れた）");
        let as_deployment = export_to_path(
            &state,
            Some(board.deploy_board()),
            path.to_str().unwrap(),
            false,
            ExportFormat::CfnDeployment,
        )
        .expect_err("⛔ 保持用で止まるものを、デプロイ用で書き出した");
        assert_eq!(
            as_deployment, as_retention,
            "{name}: デプロイ用の止め方が保持用と違う"
        );
        assert!(!path.exists());
    }

    // 在るファイルは、許しが無ければ上書きしない
    let board = Board::m1();
    let path = scratch_file("existing.json");
    std::fs::write(&path, "もとのテンプレート").unwrap();
    let err = export_to_path(
        &board.iac_state(),
        Some(board.deploy_board()),
        path.to_str().unwrap(),
        false,
        ExportFormat::CfnDeployment,
    )
    .expect_err("許しが無いのに上書きした");
    assert!(
        matches!(err, ExportUiError::WouldOverwrite { .. }),
        "{err:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "もとのテンプレート"
    );
    std::fs::remove_file(&path).ok();
}

/// 押してから書くまでを本物の `App` で回す——盤面とシム側の上書きは資源から読む
#[test]
fn pressing_export_in_the_deployment_format_writes_it() {
    use bevy::prelude::*;
    let board = Board::m1();
    let path = scratch_file("pressed.json");

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(board.iac_state())
        .insert_resource(game_app::play::design::city::CityGraph {
            graph: board.graph.clone(),
            ..Default::default()
        })
        .insert_resource(board.overrides.clone())
        .insert_resource(ExportPathInput {
            format: ExportFormat::CfnDeployment,
            path: path.to_string_lossy().into_owned(),
            requested: true,
            edited: true,
            ..ExportPathInput::default()
        })
        .init_resource::<ExportState>()
        .add_systems(Update, game_app::play::ui::windows::export::run_export);
    app.update();

    let last = &app.world().resource::<ExportState>().0;
    assert!(matches!(last, Some(Ok(_))), "{last:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        board.deploy().expect("M1 は補える").exported.json,
        "押して書いたものが、補完の結果と違う"
    );
    std::fs::remove_file(&path).ok();
}

// -----------------------------------------------------------------------------
// 段B: 画面の事前表示（docs/70 §6.1「構成名・追加する資源・値・元の値を採用した箇所・補えない箇所」）
// -----------------------------------------------------------------------------

use game_app::play::ui::windows::export::{
    deploy_preview_lines, deploy_section, prepare_deployment,
};

#[test]
fn the_preview_lists_the_profile_and_every_supplement() {
    let board = Board::m1();
    let prepared =
        prepare_deployment(&board.iac_state(), board.deploy_board()).expect("M1 は正本を持つ");
    let p = prepared.as_ref().expect("M1 は補える");
    let lines = deploy_preview_lines(&prepared);

    assert!(
        lines[0].contains(PROFILE_NAME) && lines[0].contains("規則 v1"),
        "1行目に構成名と規則の版が無い: {lines:#?}"
    );
    // 1件の補完につき、出どころつきの行が1つ——件数が合わなければ、見せずに書くものがある
    let with_origin = lines
        .iter()
        .filter(|l| l.contains("盤面のバリアントから") || l.contains("デモ構成から"))
        .count();
    assert_eq!(
        with_origin,
        p.supplements.len(),
        "事前表示の行数が補完の件数と合わない: {lines:#?}"
    );
    assert!(
        lines.iter().any(|l| l.contains("盤面のバリアントから")),
        "出どころ「盤面のバリアントから」の行が無い: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Instance2.ImageId") && l.contains(SSM_AMI)),
        "補う値の中身が出ていない: {lines:#?}"
    );
}

#[test]
fn the_preview_shows_where_the_original_value_was_kept() {
    let mut board = Board::m1();
    board.set("Instance2", "ImageId", text("ami-0123456789abcdef0"));
    let prepared = prepare_deployment(&board.iac_state(), board.deploy_board()).unwrap();
    let kept = prepared
        .as_ref()
        .expect("明示した AMI でも補える")
        .kept
        .len();
    assert!(kept > 0, "試験の前提: 元の値を採用した箇所が無い");

    let lines = deploy_preview_lines(&prepared);
    assert!(
        lines
            .iter()
            .any(|l| l.contains(&format!("元の値を採用した箇所 {kept}件"))),
        "元の値を採用した箇所が出ていない: {lines:#?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.contains("Instance2.ImageId") && !l.contains("ami-0123")),
        "採用した箇所の名前が出ていない: {lines:#?}"
    );
}

#[test]
fn the_preview_says_why_it_cannot_supplement() {
    let mut board = Board::m1();
    board.set("DBInstance4", "Engine", text("postgres"));
    let prepared = prepare_deployment(&board.iac_state(), board.deploy_board()).unwrap();
    let Err(DeployError::Unsupported(list)) = &prepared else {
        panic!("試験の前提: 補えない盤面のはず");
    };

    let lines = deploy_preview_lines(&prepared);
    assert_eq!(
        lines[0],
        format!("デプロイ用に補えません（{}件）", list.len())
    );
    for u in list {
        assert!(
            lines.iter().any(|l| l.contains(&u.to_string())),
            "理由「{u}」が出ていない: {lines:#?}"
        );
    }
}

/// `deploy_section` を egui で描き、押せるかと描かれた字を返す。
///
/// `Area` は初回フレームを測るだけに使い、何も塗らない——1フレーム捨ててから見る
fn draw_deploy_section(
    prepared: Option<&Result<deploy_export::Prepared, DeployError>>,
) -> (Option<bool>, Vec<String>) {
    use bevy_egui::egui;
    let ctx = egui::Context::default();
    let mut pressable = None;
    let mut out = None;
    for _ in 0..2 {
        let mut o = ctx.run_ui(Default::default(), |ctx| {
            egui::Area::new("probe".into()).show(ctx, |ui| {
                pressable = Some(deploy_section(ui, prepared));
            });
        });
        o.textures_delta.clear();
        out = Some(o);
    }
    (pressable, drawn_texts(&out.expect("2フレーム回した")))
}

/// 描かれた字を全部集める——落ちたときに「何が出ていたか」を言う
fn drawn_texts(out: &bevy_egui::egui::FullOutput) -> Vec<String> {
    fn walk(shape: &bevy_egui::egui::Shape, out: &mut Vec<String>) {
        match shape {
            bevy_egui::egui::Shape::Text(t) => out.push(t.galley.job.text.clone()),
            bevy_egui::egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for c in &out.shapes {
        walk(&c.shape, &mut found);
    }
    found
}

/// 画面なしで egui を回し、事前表示が実際に描かれ、押せるかが補えるかと一致することを見る
#[test]
fn the_deployment_preview_is_drawn() {
    let ok = Board::m1();
    let mut ng = Board::m1();
    ng.set("DBInstance4", "Engine", text("postgres"));

    for (board, expect_press) in [(&ok, true), (&ng, false)] {
        let prepared = prepare_deployment(&board.iac_state(), board.deploy_board());
        let (pressable, texts) = draw_deploy_section(prepared.as_ref());
        let first = deploy_preview_lines(prepared.as_ref().unwrap())[0].clone();
        assert!(
            texts.iter().any(|t| t == &first),
            "事前表示の1行目「{first}」が描かれていない。描かれた字: {texts:#?}"
        );
        assert_eq!(
            pressable,
            Some(expect_press),
            "押せるかが補えるかと食い違う"
        );
    }

    // 盤面が無いときは、押せず、理由を出す
    let (pressable, texts) = draw_deploy_section(None);
    assert_eq!(pressable, Some(false));
    assert!(
        texts.iter().any(|t| t.contains("盤面がありません")),
        "盤面が無い理由が描かれていない: {texts:#?}"
    );
}
