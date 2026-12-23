//! デプロイ用の書き出し（docs/70 段B・docs/20 §1.5 の例外）。
//!
//! 保持用の書き出し（[`super::export`]）は正本をそのまま出し、足りないものは報告するだけ。
//! ここは利用者が明示的に選んだときだけ、正本の写しへ値・ネットワーク・関連リソースを補う。
//! 正本・対応表・採番器・セーブは変えない——入力はすべて借りるだけ（`&`）。
//!
//! | 初回の範囲（docs/70 §6.1） | |
//! |---|---|
//! | 対象 | M1 の L1——ALB・EC2・RDS の3型だけ。他の型が1つでもあれば補わない |
//! | ネットワーク | 持たない盤面にだけ作る（a9 で測った 2AZ・公開2つ＋非公開2つ） |
//! | 値 | 明示された値と式が勝つ。足すのはキーが無いときだけ |
//! | 補えないとき | 黙って直さず、理由を [`Unsupported`] で返す |
//!
//! 盤面の辺は読まない——配線の反映は L2 で、この例外に含めない（docs/20 §1.5）。
//! 空の TargetGroup は作成を通すためで、繋がることの確認ではない。
//!
//! 出どころを分ける: [`Origin::BoardVariant`] は盤面のバリアント
//! （[`iac_core::plan::variant_properties`]）、[`Origin::DemoProfile`] は製品が選んだデモ構成
//! （[`PROFILE_NAME`]）。シムの上書き（`SimOverrides`）から来たバリアントは使わない——
//! シムのためだけに選んだ値が、デプロイされる値になる
//! （保持用の `the_export_never_reads_the_simulation_inputs` と同じ線）。
//!
//! 止める理由は、補う前に保持用と同じものを見る——秘密の欠落・セーブで省いた値・
//! 宙に浮いた対応表は、補っても解けないので迂回しない（docs/70 §2）。

use std::collections::BTreeMap;

use iac_core::cfn::{CfnExpr, CfnValue, LogicalId, PropertyBag};
use iac_core::{DependsOn, IaCDocument, IaCResource, NodeBindings, OmittedForSave};
use sim_core::catalog::ServiceRef;

use super::export::{ExportError, ExportSource, Exported, cfn_to_value};
use super::import::ImportReport;
use crate::sim_overrides::SimOverrides;

/// 採用したデモ構成の名前（docs/70 §6.1 の1）。成果物の `Metadata` にも書く
pub const PROFILE_NAME: &str = "M1 demo v1";
/// 補う規則の版。規則を変えたら上げる（同じ盤面から違う成果物が出るため）
pub const RULES_VERSION: u32 = 1;
/// 版を記録する `Metadata` の項目。既存の項目は上書きしない
pub const METADATA_KEY: &str = "CloudTheWorld::DeploymentExport";

const ALB: &str = "AWS::ElasticLoadBalancingV2::LoadBalancer";
const EC2: &str = "AWS::EC2::Instance";
const RDS: &str = "AWS::RDS::DBInstance";

/// 最新を指す参照なので、解決される AMI は時期で変わる（docs/70 §3.1・a1）。
/// x86_64 の AMI——[`X86_64_FAMILIES`] の型にだけ補う
const SSM_AMI: &str =
    "{{resolve:ssm:/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-x86_64}}";

/// 補う AMI（x86_64）との整合を確かめた型の系列（2026-11-17 確認）。
///
/// T3・C5・M5 は Intel (x86_64)——
/// <https://docs.aws.amazon.com/ec2/latest/instancetypes/gp.html#gp_summary>（T3・M5）・
/// <https://docs.aws.amazon.com/ec2/latest/instancetypes/co.html>（C5）。カタログの EC2 はこの3系列だけ。
/// 載っていない系列には補わない（`t4g` などの Graviton も、確かめていない系列も）——
/// 名前の形から推し量らない。AMI と型の整合の条件:
/// <https://docs.aws.amazon.com/autoscaling/ec2/userguide/ts-as-ami.html>
const X86_64_FAMILIES: [&str; 3] = ["t3", "c5", "m5"];

// 生成する論理ID は固定の名前——既存と衝突したら補わない（上書きしない）
const VPC: &str = "DeployVpc";
const PUBLIC: [&str; 2] = ["DeployPublicSubnetA", "DeployPublicSubnetB"];
const PRIVATE: [&str; 2] = ["DeployPrivateSubnetA", "DeployPrivateSubnetB"];
const IGW: &str = "DeployInternetGateway";
const ATTACHMENT: &str = "DeployGatewayAttachment";
const PUBLIC_ROUTE_TABLE: &str = "DeployPublicRouteTable";
const DEFAULT_ROUTE: &str = "DeployPublicDefaultRoute";
const PUBLIC_ASSOCIATION: [&str; 2] = ["DeployPublicAssociationA", "DeployPublicAssociationB"];
const PRIVATE_ROUTE_TABLE: &str = "DeployPrivateRouteTable";
const PRIVATE_ASSOCIATION: [&str; 2] = ["DeployPrivateAssociationA", "DeployPrivateAssociationB"];
const ALB_SG: &str = "DeployAlbSecurityGroup";
const APP_SG: &str = "DeployAppSecurityGroup";
const DB_SG: &str = "DeployDbSecurityGroup";
const DB_SUBNET_GROUP: &str = "DeployDbSubnetGroup";

// デモ出力用の値——既存 VPC との接続や peering は考えていない（docs/70 §6.1 の2）
const VPC_CIDR: &str = "10.0.0.0/16";
const PUBLIC_CIDR: [&str; 2] = ["10.0.1.0/24", "10.0.2.0/24"];
const PRIVATE_CIDR: [&str; 2] = ["10.0.11.0/24", "10.0.12.0/24"];

/// 書き出しに渡すもの。すべて借りるだけ——ここから正本へ書き戻す道は無い。
pub struct DeployInput<'a> {
    pub document: &'a IaCDocument,
    pub bindings: &'a NodeBindings,
    /// 盤面のバリアントを読むためだけに使う（辺は読まない）
    pub graph: &'a sim_core::Graph,
    pub losses: &'a ImportReport,
    pub omitted: &'a [OmittedForSave],
    /// バリアントが上書きから来ていないかを見るためだけに使う
    pub overrides: &'a SimOverrides,
}

/// 補った値の出どころ。画面で分けて見せる（docs/70 §6.1 補足）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 盤面の建物のバリアントから（`t3.micro` → `InstanceType`）
    BoardVariant,
    /// 製品が選んだデモ構成から（[`PROFILE_NAME`]）
    DemoProfile,
}

/// 補ったもの1件の中身。値は書き出す JSON の字面で持つ（画面に出すため）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Resource {
        cfn_type: String,
    },
    Property {
        name: String,
        value: String,
    },
    /// `DependsOn`・`DeletionPolicy` などのリソース属性
    Attribute {
        name: String,
        value: String,
    },
    /// テンプレートの `Metadata` の項目
    Metadata {
        key: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supplement {
    /// `None` はテンプレート全体（`Metadata`）
    pub logical_id: Option<LogicalId>,
    pub item: Item,
    pub origin: Origin,
}

/// 補う場所だったが、元の値を採用したもの（docs/70 §6.1「元の値を採用した箇所」）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub logical_id: LogicalId,
    pub property: String,
}

/// 補えない理由1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported {
    pub logical_id: Option<LogicalId>,
    pub reason: String,
}

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.logical_id {
            Some(id) => write!(f, "{id}: {}", self.reason),
            None => write!(f, "{}", self.reason),
        }
    }
}

/// デプロイ用に書き出せなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployError {
    /// 保持用でも止まる理由（秘密の欠落・宙に浮いた対応表など）。補完で迂回しない
    Blocked(ExportError),
    /// セーブで省いた値がある（docs/17 §6.1）。補完で迂回しない
    OmittedFromSave(usize),
    /// 初回の範囲では補えない（理由は全部集めて返す）
    Unsupported(Vec<Unsupported>),
}

impl std::fmt::Display for DeployError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeployError::Blocked(e) => write!(f, "{e}"),
            DeployError::OmittedFromSave(n) => write!(
                f,
                "セーブで省いた値が{n}件あるので書き出せません（元のテンプレートを読み直してください）"
            ),
            DeployError::Unsupported(list) => {
                let lines: Vec<String> = list.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "デプロイ用に補えません（{}件）: {}",
                    list.len(),
                    lines.join(" ／ ")
                )
            }
        }
    }
}

impl std::error::Error for DeployError {}

/// 補った写しと、その一覧。画面の事前表示と保存は同じこれを使う（docs/70 §6.1 の3）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// 正本の写し——正本そのものではない
    pub document: IaCDocument,
    pub supplements: Vec<Supplement>,
    pub kept: Vec<Kept>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deployment {
    pub exported: Exported,
    pub prepared: Prepared,
}

/// 補った写しを作る（純関数）。書き出しはしない。
pub fn prepare(input: &DeployInput) -> Result<Prepared, DeployError> {
    // 止める理由を先に——保持用の `preflight` と同じ判断を通す（2箇所に書かない）
    if iac_core::redact::blocks_export(input.omitted) {
        return Err(DeployError::OmittedFromSave(input.omitted.len()));
    }
    super::export::preflight(
        input.document,
        ExportSource::GameState(input.bindings),
        input.losses,
    )
    .map_err(DeployError::Blocked)?;

    let source = input.document;
    let mut work = Work {
        variants: board_variants(input.bindings, input.graph),
        overrides: input.overrides,
        supplements: Vec::new(),
        kept: Vec::new(),
        unsupported: Vec::new(),
    };

    if source.resources.is_empty() {
        work.refuse(None, "書き出す建物がありません");
    }
    let mut albs = Vec::new();
    let (mut has_ec2, mut has_rds) = (false, false);
    for (id, res) in source.resources.iter() {
        match res.cfn_type.as_str() {
            ALB => albs.push(id.clone()),
            EC2 => has_ec2 = true,
            RDS => has_rds = true,
            // 既存のネットワークを持つ入力は補わない（docs/70 §6.1 の2）——
            // サンドボックスの既定ネットワークを書き換えず、並べて別の VPC も足さない
            t if t.starts_with("AWS::EC2::") => work.refuse(
                Some(id),
                format!("ネットワーク（{t}）を持つ盤面は、初回のデプロイ用書き出しでは補いません"),
            ),
            t => work.refuse(
                Some(id),
                format!("{t} は初回のデプロイ用書き出しの対象外です（ALB・EC2・RDS だけ）"),
            ),
        }
    }

    let mut out = source.clone();
    let generated = network(&albs, has_ec2, has_rds, &mut work);
    // 論理名はテンプレート全体で一意——パラメーター名とも衝突させない。
    // 根拠: <https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/parameters-section-structure.html>
    let parameters = match source.other_sections.get("Parameters") {
        None => Some(Vec::new()),
        Some(CfnValue::Map(m)) => Some(m.keys().cloned().collect::<Vec<_>>()),
        Some(_) => None,
    };
    if parameters.is_none() {
        work.refuse(
            None,
            "Parameters がマップでないので、追加する論理IDとの衝突を確かめられません",
        );
    }
    let parameters = parameters.unwrap_or_default();
    for (id, _) in &generated {
        if source.resources.contains(id) {
            work.refuse(
                Some(id),
                "追加する論理IDが既に使われています（既存の資源を上書きしません）",
            );
        } else if parameters.iter().any(|p| p == id.as_str()) {
            work.refuse(
                Some(id),
                "追加する論理IDが既存のパラメーター名と同じです（論理名はテンプレート全体で一意）",
            );
        }
    }

    let ids: Vec<(LogicalId, String)> = source
        .resources
        .iter()
        .map(|(id, r)| (id.clone(), r.cfn_type.clone()))
        .collect();
    for (id, cfn_type) in ids {
        let res = out.resources.get_mut(&id).expect("写しなので在る");
        match cfn_type.as_str() {
            ALB => work.load_balancer(&id, res),
            EC2 => work.instance(&id, res),
            RDS => work.database(&id, res),
            _ => {}
        }
    }
    work.metadata(&mut out);

    if !work.unsupported.is_empty() {
        return Err(DeployError::Unsupported(work.unsupported));
    }
    for (id, res) in generated {
        work.supplements.push(Supplement {
            logical_id: Some(id.clone()),
            item: Item::Resource {
                cfn_type: res.cfn_type.clone(),
            },
            origin: Origin::DemoProfile,
        });
        out.resources
            .insert(id, res)
            .expect("衝突は上で確かめて止めている");
    }
    Ok(Prepared {
        document: out,
        supplements: work.supplements,
        kept: work.kept,
    })
}

/// 補ってから、保持用と同じ経路で書き出す——JSON の組み立てと検査を2本にしない。
pub fn export_deployment(input: &DeployInput) -> Result<Deployment, DeployError> {
    let prepared = prepare(input)?;
    let exported = super::export::export_cfn_template(
        &prepared.document,
        ExportSource::GameState(input.bindings),
        input.losses,
    )
    .map_err(DeployError::Blocked)?;
    Ok(Deployment { exported, prepared })
}

/// 論理ID → その資源を持つ盤面の建物のサービスとバリアント。
fn board_variants<'a>(
    bindings: &NodeBindings,
    graph: &'a sim_core::Graph,
) -> BTreeMap<LogicalId, &'a ServiceRef> {
    let mut out = BTreeMap::new();
    for (node, ids) in bindings.nodes() {
        if let Some(n) = graph.node(node) {
            for id in ids {
                out.insert(id.clone(), &n.service);
            }
        }
    }
    out
}

struct Work<'a> {
    variants: BTreeMap<LogicalId, &'a ServiceRef>,
    overrides: &'a SimOverrides,
    supplements: Vec<Supplement>,
    kept: Vec<Kept>,
    unsupported: Vec<Unsupported>,
}

impl Work<'_> {
    fn refuse(&mut self, id: Option<&LogicalId>, reason: impl Into<String>) {
        self.unsupported.push(Unsupported {
            logical_id: id.cloned(),
            reason: reason.into(),
        });
    }

    fn keep(&mut self, id: &LogicalId, property: &str) {
        self.kept.push(Kept {
            logical_id: id.clone(),
            property: property.to_string(),
        });
    }

    /// キーが無いときだけ足す。在れば元の値を採用したことを記録する
    fn add_unless_set(
        &mut self,
        id: &LogicalId,
        bag: &mut PropertyBag,
        name: &str,
        value: CfnValue,
        origin: Origin,
    ) {
        if bag.contains_key(name) {
            self.keep(id, name);
            return;
        }
        self.supplements.push(Supplement {
            logical_id: Some(id.clone()),
            item: Item::Property {
                name: name.to_string(),
                value: shown(&value),
            },
            origin,
        });
        bag.insert(name.to_string(), value);
    }

    /// 配置先・作り方が明示されているなら、デモ構成では補わない
    fn refuse_if_set(&mut self, id: &LogicalId, bag: &PropertyBag, names: &[&str]) {
        for name in names {
            if bag.contains_key(*name) {
                self.refuse(
                    Some(id),
                    format!(
                        "{name} が明示されているので、デモ構成のネットワークには載せません（補いません）"
                    ),
                );
            }
        }
    }

    /// 盤面のバリアントから `prop` を導く（docs/70 §6.1 補足）。
    ///
    /// シムの上書きから来たバリアントは使わない・導けないものを導けると扱わない。
    fn supply_from_variant(
        &mut self,
        id: &LogicalId,
        cfn_type: &str,
        bag: &mut PropertyBag,
        prop: &str,
    ) {
        if bag.contains_key(prop) {
            self.keep(id, prop);
            return;
        }
        if self.overrides.variant_of(id).is_some() {
            self.refuse(
                Some(id),
                format!(
                    "{prop} が未設定で、盤面の型は「想定の型」から来ています（想定の値はデプロイしません。{prop} を明示してください）"
                ),
            );
            return;
        }
        let derived = self.variants.get(id).and_then(|s| {
            let primary = iac_core::relation::placeable_primary_of(
                iac_core::plan::PROVIDER,
                s.service.as_str(),
            );
            if primary != Some(cfn_type) {
                return None;
            }
            iac_core::plan::variant_properties(&s.service, &s.variant)
                .into_iter()
                .find(|(name, _)| *name == prop)
                .map(|(_, v)| v)
        });
        match derived {
            Some(value) => self.add_unless_set(id, bag, prop, value, Origin::BoardVariant),
            None => self.refuse(
                Some(id),
                format!("{prop} が未設定で、盤面のバリアントからも導けません"),
            ),
        }
    }

    fn load_balancer(&mut self, id: &LogicalId, res: &mut IaCResource) {
        let bag = res.properties.get_or_insert_with(PropertyBag::new);
        self.refuse_if_set(id, bag, &["Subnets", "SubnetMappings", "SecurityGroups"]);
        match bag.get("Type") {
            None => {}
            Some(CfnValue::Str(t)) if t == "application" => {}
            Some(_) => self.refuse(
                Some(id),
                "Type が application 以外なので、HTTP の Listener を足せません",
            ),
        }
        match bag.get("Scheme") {
            None => self.add_unless_set(
                id,
                bag,
                "Scheme",
                text("internet-facing"),
                Origin::DemoProfile,
            ),
            Some(CfnValue::Str(s)) if s == "internet-facing" || s == "internal" => {
                self.keep(id, "Scheme")
            }
            Some(_) => self.refuse(
                Some(id),
                "Scheme が internet-facing・internal のどちらでもありません",
            ),
        }
        if !bag.contains_key("Subnets") {
            self.add_unless_set(id, bag, "Subnets", refs(&PUBLIC), Origin::DemoProfile);
        }
        if !bag.contains_key("SecurityGroups") {
            self.add_unless_set(
                id,
                bag,
                "SecurityGroups",
                refs(&[ALB_SG]),
                Origin::DemoProfile,
            );
        }
        // internet-facing の ALB は IGW が付いてから（a5〜a9 と同じ形）
        match res.depends_on {
            DependsOn::Unset => {
                res.depends_on = DependsOn::One(ATTACHMENT.to_string());
                self.supplements.push(Supplement {
                    logical_id: Some(id.clone()),
                    item: Item::Attribute {
                        name: "DependsOn".to_string(),
                        value: format!("\"{ATTACHMENT}\""),
                    },
                    origin: Origin::DemoProfile,
                });
            }
            _ => self.refuse(
                Some(id),
                "DependsOn が既に在るので、IGW への依存を足せません（書き換えません）",
            ),
        }
    }

    fn instance(&mut self, id: &LogicalId, res: &mut IaCResource) {
        let bag = res.properties.get_or_insert_with(PropertyBag::new);
        self.refuse_if_set(
            id,
            bag,
            &[
                "SubnetId",
                "NetworkInterfaces",
                "SecurityGroupIds",
                "SecurityGroups",
                "AvailabilityZone",
            ],
        );
        // Launch Template が型を決めているかもしれない——インスタンス側で上書きしない
        // 型を先に決める——補う AMI は x86_64 なので、型と整合するときだけ足す
        if !bag.contains_key("LaunchTemplate") {
            self.supply_from_variant(id, EC2, bag, "InstanceType");
        }
        // Launch Template も条件つき必須の片方（docs/69 §5.1）——在れば AMI を足さない
        if bag.contains_key("ImageId") {
            self.keep(id, "ImageId");
        } else if bag.contains_key("LaunchTemplate") {
            self.keep(id, "LaunchTemplate");
        } else {
            match bag.get("InstanceType") {
                Some(CfnValue::Str(t)) if is_x86_64_family(t) => {
                    self.add_unless_set(id, bag, "ImageId", text(SSM_AMI), Origin::DemoProfile)
                }
                Some(CfnValue::Str(t)) => {
                    let reason = format!(
                        "InstanceType {t} は補う AMI（x86_64）との整合を確かめた型ではないので、ImageId を補いません（ImageId を明示してください）"
                    );
                    self.refuse(Some(id), reason);
                }
                Some(_) => self.refuse(
                    Some(id),
                    "InstanceType が式なので、補う AMI（x86_64）と整合するか判定できません（ImageId を明示してください）",
                ),
                // 型を導けなかった理由は `supply_from_variant` が返している
                None => {}
            }
        }
        if !bag.contains_key("SubnetId") {
            let subnet = PRIVATE[subnet_slot(id)];
            self.add_unless_set(id, bag, "SubnetId", refer(subnet), Origin::DemoProfile);
        }
        if !bag.contains_key("SecurityGroupIds") {
            self.add_unless_set(
                id,
                bag,
                "SecurityGroupIds",
                refs(&[APP_SG]),
                Origin::DemoProfile,
            );
        }
    }

    fn database(&mut self, id: &LogicalId, res: &mut IaCResource) {
        let bag = res.properties.get_or_insert_with(PropertyBag::new);
        self.refuse_if_set(
            id,
            bag,
            &[
                "DBSubnetGroupName",
                "VPCSecurityGroups",
                "DBSecurityGroups",
                "AvailabilityZone",
                // 作り方が違う（クラスタの一員・複製・スナップショットから）——
                // `Engine` などの要否が変わるので、デモ構成を混ぜない
                "DBClusterIdentifier",
                "SourceDBInstanceIdentifier",
                "DBSnapshotIdentifier",
            ],
        );
        // Engine はバリアントから導けない——デモ構成の MySQL だけを扱う
        match bag.get("Engine") {
            None => self.add_unless_set(id, bag, "Engine", text("mysql"), Origin::DemoProfile),
            Some(CfnValue::Str(e)) if e.eq_ignore_ascii_case("mysql") => self.keep(id, "Engine"),
            Some(_) => self.refuse(
                Some(id),
                "Engine がデモ構成（mysql）と違うので、MySQL 用の値を混ぜません",
            ),
        }
        self.supply_from_variant(id, RDS, bag, "DBInstanceClass");
        self.add_unless_set(id, bag, "AllocatedStorage", text("20"), Origin::DemoProfile);
        self.add_unless_set(
            id,
            bag,
            "MasterUsername",
            text("admin"),
            Origin::DemoProfile,
        );
        // 明示したパスワードに管理パスワードを重ねない（docs/70 §6.1 の1）
        if bag.contains_key("MasterUserPassword") {
            self.keep(id, "MasterUserPassword");
        } else {
            self.add_unless_set(
                id,
                bag,
                "ManageMasterUserPassword",
                CfnValue::Bool(true),
                Origin::DemoProfile,
            );
        }
        match bag.get("PubliclyAccessible") {
            None => self.add_unless_set(
                id,
                bag,
                "PubliclyAccessible",
                CfnValue::Bool(false),
                Origin::DemoProfile,
            ),
            Some(CfnValue::Bool(false)) => self.keep(id, "PubliclyAccessible"),
            Some(_) => self.refuse(
                Some(id),
                "非公開の Subnet に置くので、PubliclyAccessible は false だけを扱います",
            ),
        }
        self.add_unless_set(
            id,
            bag,
            "MultiAZ",
            CfnValue::Bool(false),
            Origin::DemoProfile,
        );
        if !bag.contains_key("DBSubnetGroupName") {
            self.add_unless_set(
                id,
                bag,
                "DBSubnetGroupName",
                refer(DB_SUBNET_GROUP),
                Origin::DemoProfile,
            );
        }
        if !bag.contains_key("VPCSecurityGroups") {
            self.add_unless_set(
                id,
                bag,
                "VPCSecurityGroups",
                refs(&[DB_SG]),
                Origin::DemoProfile,
            );
        }
        // データを消す選択——デモ出力だけの規則で、本番の推奨値ではない（docs/70 §6.1 の1）
        for name in ["DeletionPolicy", "UpdateReplacePolicy"] {
            if res.other_attributes.contains_key(name) {
                self.keep(id, name);
                continue;
            }
            res.other_attributes
                .insert(name.to_string(), text("Delete"));
            self.supplements.push(Supplement {
                logical_id: Some(id.clone()),
                item: Item::Attribute {
                    name: name.to_string(),
                    value: "\"Delete\"".to_string(),
                },
                origin: Origin::DemoProfile,
            });
        }
    }

    /// 構成名と規則の版を `Metadata.CloudTheWorld::DeploymentExport` に記録する。
    /// 既存の項目は保持し、同名や形の合わない `Metadata` は上書きしない
    fn metadata(&mut self, doc: &mut IaCDocument) {
        let mut record = BTreeMap::new();
        record.insert("Profile".to_string(), text(PROFILE_NAME));
        record.insert(
            "RulesVersion".to_string(),
            CfnValue::num(&RULES_VERSION.to_string()).expect("整数"),
        );
        record.insert("Mode".to_string(), text("deployment"));
        let record = CfnValue::Map(record);
        match doc.other_sections.get_mut("Metadata") {
            None => {
                let mut meta = BTreeMap::new();
                meta.insert(METADATA_KEY.to_string(), record);
                doc.other_sections
                    .insert("Metadata".to_string(), CfnValue::Map(meta));
            }
            Some(CfnValue::Map(meta)) if meta.contains_key(METADATA_KEY) => self.refuse(
                None,
                format!("Metadata の {METADATA_KEY} が既に在ります（上書きしません）"),
            ),
            Some(CfnValue::Map(meta)) => {
                meta.insert(METADATA_KEY.to_string(), record);
            }
            Some(_) => self.refuse(
                None,
                format!("Metadata がマップでないので、{METADATA_KEY} を足せません"),
            ),
        }
        self.supplements.push(Supplement {
            logical_id: None,
            item: Item::Metadata {
                key: METADATA_KEY.to_string(),
            },
            origin: Origin::DemoProfile,
        });
    }
}

/// `t3.micro` → `t3`。系列が [`X86_64_FAMILIES`] に在るときだけ x86_64 と扱う。
fn is_x86_64_family(instance_type: &str) -> bool {
    instance_type
        .split_once('.')
        .is_some_and(|(family, size)| !size.is_empty() && X86_64_FAMILIES.contains(&family))
}

/// EC2 をどちらの非公開 Subnet に置くか——その論理IDだけから決める。
///
/// 他の建物を足し引きしても変わらないことを優先した（docs/70 §6.1 の2）。
/// 並び順の交互にしない（1台消すと後ろが全部入れ替わる）。
/// 2台が別の AZ に入る保証は付けない——文字コードの和の偶奇なので、偏ることがある。
fn subnet_slot(id: &LogicalId) -> usize {
    id.as_str().bytes().map(usize::from).sum::<usize>() % 2
}

/// a9 で測ったネットワーク（docs/70 §6.2）。対象の型が在るぶんだけ SG と DB subnet group を作る。
fn network(
    albs: &[LogicalId],
    has_ec2: bool,
    has_rds: bool,
    work: &mut Work,
) -> Vec<(LogicalId, IaCResource)> {
    let mut out: Vec<(LogicalId, IaCResource)> = Vec::new();
    let mut add = |name: &str, res: IaCResource| out.push((id(name), res));

    add(
        VPC,
        resource(
            "AWS::EC2::VPC",
            &[
                ("CidrBlock", text(VPC_CIDR)),
                ("EnableDnsSupport", CfnValue::Bool(true)),
                ("EnableDnsHostnames", CfnValue::Bool(true)),
            ],
        ),
    );
    for (names, cidrs) in [(PUBLIC, PUBLIC_CIDR), (PRIVATE, PRIVATE_CIDR)] {
        for (az, (name, cidr)) in names.into_iter().zip(cidrs).enumerate() {
            add(
                name,
                resource(
                    "AWS::EC2::Subnet",
                    &[
                        ("VpcId", refer(VPC)),
                        ("CidrBlock", text(cidr)),
                        ("AvailabilityZone", nth_az(az)),
                        // 公開側も false——置くのは ALB だけで、ALB は自分で公開 IP を持つ
                        ("MapPublicIpOnLaunch", CfnValue::Bool(false)),
                    ],
                ),
            );
        }
    }
    add(IGW, IaCResource::new("AWS::EC2::InternetGateway"));
    add(
        ATTACHMENT,
        resource(
            "AWS::EC2::VPCGatewayAttachment",
            &[("VpcId", refer(VPC)), ("InternetGatewayId", refer(IGW))],
        ),
    );
    add(
        PUBLIC_ROUTE_TABLE,
        resource("AWS::EC2::RouteTable", &[("VpcId", refer(VPC))]),
    );
    let mut route = resource(
        "AWS::EC2::Route",
        &[
            ("RouteTableId", refer(PUBLIC_ROUTE_TABLE)),
            (
                "DestinationCidrBlock",
                text(iac_core::vpc_reach::ANYWHERE_IPV4),
            ),
            ("GatewayId", refer(IGW)),
        ],
    );
    route.depends_on = DependsOn::One(ATTACHMENT.to_string());
    add(DEFAULT_ROUTE, route);
    // 非公開側は外向きの既定ルートを持たない（NAT Gateway は作らない・docs/70 §6.1 の2）
    add(
        PRIVATE_ROUTE_TABLE,
        resource("AWS::EC2::RouteTable", &[("VpcId", refer(VPC))]),
    );
    for (associations, subnets, table) in [
        (PUBLIC_ASSOCIATION, PUBLIC, PUBLIC_ROUTE_TABLE),
        (PRIVATE_ASSOCIATION, PRIVATE, PRIVATE_ROUTE_TABLE),
    ] {
        for (association, subnet) in associations.into_iter().zip(subnets) {
            add(
                association,
                resource(
                    "AWS::EC2::SubnetRouteTableAssociation",
                    &[("SubnetId", refer(subnet)), ("RouteTableId", refer(table))],
                ),
            );
        }
    }

    // 公開の HTTP 80 は ALB だけ。EC2・RDS の受信は開けない——辺に対応する許可は L2 の設計
    if !albs.is_empty() {
        let mut ingress = BTreeMap::new();
        ingress.insert("IpProtocol".to_string(), text("tcp"));
        ingress.insert("FromPort".to_string(), num("80"));
        ingress.insert("ToPort".to_string(), num("80"));
        ingress.insert(
            "CidrIp".to_string(),
            text(iac_core::vpc_reach::ANYWHERE_IPV4),
        );
        add(
            ALB_SG,
            resource(
                "AWS::EC2::SecurityGroup",
                &[
                    (
                        "GroupDescription",
                        text("Cloud The World demo load balancer"),
                    ),
                    ("VpcId", refer(VPC)),
                    (
                        "SecurityGroupIngress",
                        CfnValue::List(vec![CfnValue::Map(ingress)]),
                    ),
                ],
            ),
        );
    }
    if has_ec2 {
        add(
            APP_SG,
            resource(
                "AWS::EC2::SecurityGroup",
                &[
                    ("GroupDescription", text("Cloud The World demo instances")),
                    ("VpcId", refer(VPC)),
                ],
            ),
        );
    }
    if has_rds {
        add(
            DB_SG,
            resource(
                "AWS::EC2::SecurityGroup",
                &[
                    ("GroupDescription", text("Cloud The World demo database")),
                    ("VpcId", refer(VPC)),
                ],
            ),
        );
        add(
            DB_SUBNET_GROUP,
            resource(
                "AWS::RDS::DBSubnetGroup",
                &[
                    (
                        "DBSubnetGroupDescription",
                        text("Cloud The World demo database subnets"),
                    ),
                    ("SubnetIds", refs(&PRIVATE)),
                ],
            ),
        );
    }

    // ALB ごとに HTTP 80 の Listener と、宛先の無い TargetGroup——作成を通すためで、配線ではない
    for alb in albs {
        let (Ok(tg), Ok(listener)) = (
            LogicalId::parse(&format!("Deploy{alb}TargetGroup")),
            LogicalId::parse(&format!("Deploy{alb}Listener")),
        ) else {
            work.refuse(
                Some(alb),
                "論理IDが長すぎて、Listener と TargetGroup の名前を作れません",
            );
            continue;
        };
        out.push((
            tg.clone(),
            resource(
                "AWS::ElasticLoadBalancingV2::TargetGroup",
                &[
                    ("VpcId", refer(VPC)),
                    ("Protocol", text("HTTP")),
                    ("Port", num("80")),
                    ("TargetType", text("instance")),
                ],
            ),
        ));
        let mut action = BTreeMap::new();
        action.insert("Type".to_string(), text("forward"));
        action.insert("TargetGroupArn".to_string(), refer(tg.as_str()));
        out.push((
            listener,
            resource(
                "AWS::ElasticLoadBalancingV2::Listener",
                &[
                    ("LoadBalancerArn", refer(alb.as_str())),
                    ("Protocol", text("HTTP")),
                    ("Port", num("80")),
                    (
                        "DefaultActions",
                        CfnValue::List(vec![CfnValue::Map(action)]),
                    ),
                ],
            ),
        ));
    }
    out
}

/// `{"Fn::Select": [i, {"Fn::GetAZs": ""}]}`——取り込みと同じ形（未解釈の組み込み関数は `Other`）
fn nth_az(i: usize) -> CfnValue {
    let mut get_azs = BTreeMap::new();
    get_azs.insert("Fn::GetAZs".to_string(), text(""));
    let mut select = BTreeMap::new();
    select.insert(
        "Fn::Select".to_string(),
        CfnValue::List(vec![
            num(&i.to_string()),
            CfnValue::Expr(Box::new(CfnExpr::Other(CfnValue::Map(get_azs)))),
        ]),
    );
    CfnValue::Expr(Box::new(CfnExpr::Other(CfnValue::Map(select))))
}

fn resource(cfn_type: &str, props: &[(&str, CfnValue)]) -> IaCResource {
    let mut bag = PropertyBag::new();
    for (k, v) in props {
        bag.insert((*k).to_string(), v.clone());
    }
    IaCResource::with_properties(cfn_type, bag)
}

fn id(name: &str) -> LogicalId {
    LogicalId::parse(name).expect("定数なので有効")
}

fn text(v: &str) -> CfnValue {
    CfnValue::Str(v.to_string())
}

fn num(v: &str) -> CfnValue {
    CfnValue::num(v).expect("定数なので有効")
}

fn refer(name: &str) -> CfnValue {
    CfnValue::reference(name).expect("有効な論理ID")
}

fn refs(names: &[&str]) -> CfnValue {
    CfnValue::List(names.iter().copied().map(refer).collect())
}

/// 補完一覧に出す字面。書き出す JSON と同じ経路で作る
fn shown(v: &CfnValue) -> String {
    cfn_to_value(v, "").map_or_else(|_| "?".to_string(), |j| j.to_string())
}
