//! リソース間の関係（docs/17 §9-1）。
//!
//! # 保存しない。参照から導出する
//!
//! 関係（Listener → LoadBalancer、Listener → TargetGroup）はすでにプロパティの中に参照として在る。
//! 別の表として持つと、同じ事実が2か所にあって片方が古くなる。
//!
//! # 平坦化しない
//!
//! 参照先だけ集めると `Listener.LoadBalancerArn`（属する LB）と
//! `Listener.DefaultActions[0].TargetGroupArn`（振り分け先）がどちらも「Listener → 何か」になる。
//! どのプロパティのどこから、どういう種類でを持つ。
//!
//! # リソース関係にしないもの
//!
//! | | 理由 |
//! |---|---|
//! | Parameter・擬似パラメータ宛の `Ref` | リソースではない。`Unresolved` として保持する |
//! | `DependsOn` | 作成順序であって参照ではない（docs/17 §5-2）。別の辺 |
//! | `EventBinding` | 非同期の通知（docs/18 §5.3）。別の器 |
//!
//! ただし `NotificationConfiguration` の中の `Ref` はプロパティの参照でもあるので、
//! [`ReferenceKind`] で種類が分かる形で現れる——辺を二重に描かないのは呼び出し側の責任
//! （イベント辺は `EventBinding` から描く）。

use crate::cfn::{LogicalId, RefName, Reference};
use crate::model::IaCProperties;

/// 参照の宛先。リソースかどうかで分ける。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReferenceTarget {
    /// 正本に在るリソース
    Resource(LogicalId),
    /// リソースではない——Parameter・擬似パラメータ・スタック外。
    /// 参照は解決しない（docs/17 §5）ので、名前のまま持つ
    Unresolved(RefName),
}

/// どういう参照か。`Ref` と `GetAtt` を混ぜない——依存としては同じでも、指しているもの
/// （名前/ID か属性か）が違う。
///
/// `Fn::Sub` 由来かどうかは分けない。`${Bucket}` と `{"Ref":"Bucket"}` は同じ依存で、
/// 参照は解決せず書き戻しは元の値をそのまま出す（docs/17 §5）ので、由来で挙動が変わる場面が無い。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ReferenceKind {
    /// `{"Ref": X}` または `Fn::Sub` の `${X}`
    Ref,
    /// `{"Fn::GetAtt": [X, Attr]}` または `Fn::Sub` の `${X.Attr}`
    GetAtt { attribute: String },
}

/// 1本の参照（docs/17 §9-1）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ResourceReference {
    pub from_logical_id: LogicalId,
    /// `"DefaultActions[0].TargetGroupArn"` のような人が読める経路
    pub property_path: String,
    pub to: ReferenceTarget,
    pub kind: ReferenceKind,
}

/// 正本から参照をすべて導出する。保存しない（呼ぶたびに作る）。
///
/// 並びは `(from, property_path)` の順で安定させる——導出のたびに順が変わると、画面も差分も読めない。
pub fn derive_references(props: &IaCProperties) -> Vec<ResourceReference> {
    let mut out = Vec::new();
    for (from, res) in props.iter() {
        // `Properties` 無しのリソースは参照を持たない（参照を集めるうえでは空と同じ＝0本）
        let Some(bag) = res.props() else { continue };
        for (prop_name, value) in bag {
            for (path, r) in value.references_with_path() {
                let property_path = path.with_property(prop_name);
                let (to, kind) = classify(props, r);
                out.push(ResourceReference {
                    from_logical_id: from.clone(),
                    property_path,
                    to,
                    kind,
                });
            }
        }
    }
    out.sort_by(|a, b| {
        (&a.from_logical_id, &a.property_path, &a.to, &a.kind).cmp(&(
            &b.from_logical_id,
            &b.property_path,
            &b.to,
            &b.kind,
        ))
    });
    out
}

/// 参照先が正本に在るリソースかを見て、宛先と種類を決める。
fn classify(props: &IaCProperties, r: Reference) -> (ReferenceTarget, ReferenceKind) {
    match r {
        Reference::Name(name) => {
            let kind = ReferenceKind::Ref;
            // 引けなければ Parameter・擬似パラメータ・スタック外
            match LogicalId::parse(name.as_str()) {
                Ok(id) if props.contains(&id) => (ReferenceTarget::Resource(id), kind),
                _ => (ReferenceTarget::Unresolved(name), kind),
            }
        }
        Reference::Attribute {
            logical_id,
            attribute,
        } => {
            let kind = ReferenceKind::GetAtt { attribute };
            if props.contains(&logical_id) {
                (ReferenceTarget::Resource(logical_id), kind)
            } else {
                // `GetAtt` の宛先は仕様上リソースだが、正本に無ければ未解決
                // （取り込んだテンプレートが不完全なこともある）
                let name = RefName::parse(logical_id.as_str())
                    .expect("論理IDは英数字なので参照名としても通る");
                (ReferenceTarget::Unresolved(name), kind)
            }
        }
    }
}

/// このリソースを指している参照（docs/17 §9-1）。
///
/// 共有リソース（TargetGroup・ECS Cluster）を見つける入口——2つ以上の主リソースから指されていれば共有。
pub fn referrers<'a>(
    refs: &'a [ResourceReference],
    to: &LogicalId,
) -> impl Iterator<Item = &'a ResourceReference> {
    refs.iter()
        .filter(move |r| r.to == ReferenceTarget::Resource(to.clone()))
}

// =============================================================================
// 主リソース（docs/17 §9-1）
// =============================================================================

/// 1ノードを代表する CFn リソース型。
///
/// キーに `provider` を含めるのは、将来 Google Cloud / Azure を「別世界」として足すため
/// （開発規約の確定方針）。一般化はしないが、キーの粒度だけ先に合わせる——後から足すと保存済みのデータが読めなくなる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrimaryResource {
    pub provider: &'static str,
    /// ゲーム内サービスID
    pub service: &'static str,
    /// そのサービスを代表する型。ノードはこれと結ばれる
    pub cfn_type: &'static str,
    /// 盤面での姿（docs/28 §2.2.1）
    pub kind: PrimaryKind,
}

/// 主リソースが盤面で何になるか（docs/28 §2.2.1）。
///
/// `placeable: bool` にしない——`false` が「未実装」なのか「関連リソース」なのか曖昧になる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryKind {
    /// パレットから置ける建物の主リソース
    Placeable,
    /// 囲い（VPC / Subnet）。範囲を持ち、中に建物が入る（docs/28 §2.1）。
    /// v1 では取り込んで表示するだけ——パレットからは置けない
    Enclosure,
}

/// 主リソースの表（docs/17 §9.1・docs/28 §2.2.1）。
///
/// 他の型（Listener・TargetGroup・Cluster・RouteTable…）は主リソースではない——ノードとは結ばず、
/// 参照から辿って詳細に出す。
///
/// 1サービス1つではない（`vpc` は囲いを2つ持つ）が、表を2つに割らず種類を型で持つ——同じ引き方を
/// 2か所に書くと、片方がプロバイダ鍵を落としても気付けない。
///
/// 手書きだが機械照合する（`tests/relation.rs`）——台帳に無い型を指していても、重複していても落ちる。
///
/// 次の型は `SubnetId` も `VpcConfig` も持たず、VPC には属さない（S3 と同じ）:
/// API Gateway・DynamoDB・EventBridge・SNS・Bedrock・CloudWatch。
pub static PRIMARY_RESOURCES: [PrimaryResource; 18] = [
    p("aws", "alb", "AWS::ElasticLoadBalancingV2::LoadBalancer"),
    // ALB と対になる入口（docs/54）——同じ `Role::LoadBalancer`
    p("aws", "apigateway", "AWS::ApiGatewayV2::Api"),
    p("aws", "asg", "AWS::AutoScaling::AutoScalingGroup"),
    p("aws", "cloudfront", "AWS::CloudFront::Distribution"),
    p("aws", "ec2", "AWS::EC2::Instance"),
    p("aws", "fargate", "AWS::ECS::Service"),
    p("aws", "lambda", "AWS::Lambda::Function"),
    p("aws", "rds", "AWS::RDS::DBInstance"),
    // 同じ Role に2つ目（docs/51）——RDS と並ぶ `Role::Database`
    p("aws", "dynamodb", "AWS::DynamoDB::Table"),
    p("aws", "s3", "AWS::S3::Bucket"),
    p("aws", "sqs", "AWS::SQS::Queue"),
    // アプリ層のキャッシュ（docs/46）。主は `CacheCluster` 1つ——番人3が「置けるサービスの
    // Placeable はちょうど1件」を要求する（2件だと新規配置でどちらの型を作るか決まらない）。
    // `ReplicationGroup` は台帳に在り往復も壊さないが、建物にならず、取り込むと「置けなかった」
    // として理由つきで残る（docs/17 §9-1）。実物はレプリカ付き Redis のほうが多いので、
    // 分かっている穴である（docs/46 §9——レプリカの描き方が決まってから昇格する）。
    p("aws", "elasticache", "AWS::ElastiCache::CacheCluster"),
    // `Role::EventRouter` の1つ目（docs/56）。主は `Rule` であって `EventBus` ではない——配る判断は
    // 全部 `Rule` に在り、バスは入れ物。既定バスはテンプレートに書かれないので、`EventBus` を主にすると
    // 普通の構成で主リソースが存在しない。`EventBus` は台帳に在るが建物にならない。
    p("aws", "eventbridge", "AWS::Events::Rule"),
    // `Role::EventRouter` の2つ目（docs/57）。主は `Topic`——`Subscription` は関係であって物ではなく、
    // `TopicPolicy` も IAM のポリシーと同じ扱い（docs/55）で建物にしない。
    p("aws", "sns", "AWS::SNS::Topic"),
    // `Role::Inference` の1つ目（docs/60）。`AWS::Bedrock::*` に「基盤モデル」の型は無いので、
    // 建物は「アプリ用の推論プロファイル」。
    p(
        "aws",
        "bedrock",
        "AWS::Bedrock::ApplicationInferenceProfile",
    ),
    // 囲い（docs/28 §2.1）。`vpc` は2つ持ち、置けるものは0
    enclosure("aws", "vpc", "AWS::EC2::VPC"),
    enclosure("aws", "vpc", "AWS::EC2::Subnet"),
    // `Role::Observability` の1つ目（docs/68）。主は `Alarm`（docs/68 §1.5.1）——`AWS::CloudWatch::*` の
    // 9型のうち建物はこれ1つ（残りは §1.5.5 で「v1 では扱わない」）。`Dashboard` は画面の定義で §3 の対象外。
    // 要求の流れに乗らず、辺はイベント辺（`Observability -> EventRouter`）だけ。見張る相手を辺では
    // 表さない（docs/68 §2 ① 論点1）ので、入ってくる辺は無い。
    p("aws", "cloudwatch", "AWS::CloudWatch::Alarm"),
];

const fn p(
    provider: &'static str,
    service: &'static str,
    cfn_type: &'static str,
) -> PrimaryResource {
    PrimaryResource {
        provider,
        service,
        cfn_type,
        kind: PrimaryKind::Placeable,
    }
}

const fn enclosure(
    provider: &'static str,
    service: &'static str,
    cfn_type: &'static str,
) -> PrimaryResource {
    PrimaryResource {
        provider,
        service,
        cfn_type,
        kind: PrimaryKind::Enclosure,
    }
}

/// このサービスのパレットから置ける主リソース型。
///
/// 名前で「囲いを含まない」ことを言う（docs/28 §2.2.1）。囲いを含む全件が要る側は [`primaries_of`]。
pub fn placeable_primary_of(provider: &str, service: &str) -> Option<&'static str> {
    PRIMARY_RESOURCES
        .iter()
        .find(|p| {
            p.provider == provider && p.service == service && p.kind == PrimaryKind::Placeable
        })
        .map(|p| p.cfn_type)
}

/// このサービスの主リソース全部（囲いを含む）。`vpc` なら VPC と Subnet の2件が返る。
pub fn primaries_of(
    provider: &'static str,
    service: &'static str,
) -> impl Iterator<Item = &'static PrimaryResource> {
    PRIMARY_RESOURCES
        .iter()
        .filter(move |p| p.provider == provider && p.service == service)
}

/// この型が主リソースなら、どのサービスのものか（docs/17 §9.1）。
///
/// [`is_primary`] と同じ引き方で、サービスIDを返す。計画側（[`crate::plan`]）が自前で
/// `PRIMARY_RESOURCES` を走査しないための入口——2か所に書くと、片方がプロバイダ鍵を落としても気付けない。
pub fn primary_service_of(provider: &str, cfn_type: &str) -> Option<&'static str> {
    PRIMARY_RESOURCES
        .iter()
        .find(|p| p.provider == provider && p.cfn_type == cfn_type)
        .map(|p| p.service)
}

/// この型は盤面に建物として立つか（docs/60 段5）。[`is_primary`] より狭く、囲い（VPC / Subnet）は含まない。
///
/// 関連リソースの探索が他の建物へ渡らないために要る——建物は盤面に自分で立っているので、
/// 別の建物の「関連」に並べる意味が無い（共有 IAM ロール・共有 Knowledge Base の向こうの建物まで出ていた）。
pub fn is_placeable_building(provider: &str, cfn_type: &str) -> bool {
    PRIMARY_RESOURCES.iter().any(|p| {
        p.provider == provider && p.cfn_type == cfn_type && p.kind == PrimaryKind::Placeable
    })
}

/// この型はどこかのサービスの主リソースか。
///
/// `false` ＝ ノードとは結ばない（Listener・TargetGroup・Cluster…）。共有されうるので、
/// `NodeBindings` の「1リソース1ノード」に載せられない。
pub fn is_primary(provider: &str, cfn_type: &str) -> bool {
    PRIMARY_RESOURCES
        .iter()
        .any(|p| p.provider == provider && p.cfn_type == cfn_type)
}

// =============================================================================
// IAM の参照（docs/55 §6）
// =============================================================================

/// その参照が無いと何が起きるか（docs/55 §6.1）。
///
/// 「CFn が拒否する」と「実務で付けないのはあり得ない」は別の軸。`Optional` に印を出さない——
/// `ECS::Service.Role` のように書かないのが正しいものまで警告すると、印が信用されなくなる。
///
/// これは「AWS で何が起きるか」だけを言い、印を出すかは別の判断。印は建物に付くので、
/// 建物にならない型（IAM どうしの参照）はそもそも印の対象外。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IamExpectation {
    /// CFn がデプロイを拒否する（台帳の `required` と一致していること）
    Required,
    /// CFn は通すが、実務では必ず付ける——無いと実物が用を成さない。
    /// 台帳からは導けない（AWS の運用知識）ので、表に理由を書く。
    Expected,
    /// 機能を使うときだけ要る。印は出さない
    Optional,
}

/// 参照をどの形で書くのが正しいか（docs/55 §6.1.1）。
///
/// `Ref` と `Fn::GetAtt` は返すものが違う——`Lambda.Role: {"Ref": …}` は ARN が要る所にロール名が入る間違い。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IamRefShape {
    /// ARN が要る——`Fn::GetAtt(…, "Arn")`
    Arn,
    /// 名前が要る——`Ref`（`Role` / `InstanceProfile` の `Ref` は名前を返す）
    Name,
    /// どちらでもよい（公式が「name or full ARN」と書いている）
    NameOrArn,
    /// `Ref` が ARN を返す型——`ManagedPolicy` だけ
    RefIsArn,
}

/// どのプロパティが IAM の何を指すか（docs/55 §6）。
///
/// 手書きだが機械照合する（`tests/relation.rs`）——`TRAFFIC_HOPS` / `PRIMARY_RESOURCES` /
/// `VARIANT_RULES` と同じ規律。導出はできない——CFn スキーマの `relationshipRef` は `.schemas/` に
/// 2ファイル7件しか無く（KMS・Cognito・ACM・`IAM::ServerCertificate`）、IAM の参照元には1件も無い。
///
/// 形は全件、公式ドキュメントで確かめてある（根拠は各行の注記）。
pub static IAM_REFS: [IamRef; 15] = [
    // --- 建物 → IAM ---
    // 公式: 「The Amazon Resource Name (ARN) of the function's execution role」
    iam_ref(
        "AWS::Lambda::Function",
        "Role",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Required,
    ),
    // 公式: 「The name of an IAM instance profile」——ARN は受けない。
    // 無いと AWS API を1つも呼べない（SSM でのログインも不可）が、通信は流れるので壊れて見えない
    iam_ref(
        "AWS::EC2::Instance",
        "IamInstanceProfile",
        "AWS::IAM::InstanceProfile",
        IamRefShape::Name,
        IamExpectation::Expected,
    ),
    // 公式が `conditional` と明記——ECR からの取得と `awslogs` に要るので、Fargate は実質起動しない
    iam_ref(
        "AWS::ECS::TaskDefinition",
        "ExecutionRoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Expected,
    ),
    // アプリが AWS を呼ぶときだけ
    iam_ref(
        "AWS::ECS::TaskDefinition",
        "TaskRoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
    // 公式: 「The name or full Amazon Resource Name (ARN)」。
    // 旧世代専用（Classic ELB ＋ EC2 起動タイプ）——書かないほうが普通
    iam_ref(
        "AWS::ECS::Service",
        "Role",
        "AWS::IAM::Role",
        IamRefShape::NameOrArn,
        IamExpectation::Optional,
    ),
    // 拡張モニタリングを使うときだけ
    iam_ref(
        "AWS::RDS::DBInstance",
        "MonitoringRoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
    // RDS Custom のときだけ（v1 の範囲外）
    iam_ref(
        "AWS::RDS::DBInstance",
        "CustomIAMInstanceProfile",
        "AWS::IAM::InstanceProfile",
        IamRefShape::Name,
        IamExpectation::Optional,
    ),
    // 省略すると AWS が自動で作る——印を出してはいけない代表
    iam_ref(
        "AWS::AutoScaling::AutoScalingGroup",
        "ServiceLinkedRoleARN",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
    // 公式: 「The Amazon Resource Name (ARN) of the role that is used for target invocation」。
    // 配り先によって要否が変わる（docs/56）——Lambda / SNS / SQS は呼ばれる側のリソースベース
    // ポリシーで許すので要らず、要るのは ECS・Step Functions 等。既定の構成（Rule → Lambda）で
    // 印が出ると、置いた全部の規則が赤くなる。
    iam_ref(
        "AWS::Events::Rule",
        "RoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
    // 公式: 「This property applies only to Amazon Data Firehose delivery stream subscriptions」。
    // Firehose 宛のときだけ要る（docs/57）。盤面に Firehose は無いが、IAM を指していることは
    // 事実なので表に載せる（逆向きの番人が要求する）。
    iam_ref(
        "AWS::SNS::Subscription",
        "SubscriptionRoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
    // --- IAM → IAM（関連を辿るためだけ。印には使わない）---
    // `ManagedPolicy` の `Ref` は ARN を返す（公式で確認）
    iam_ref(
        "AWS::IAM::Role",
        "ManagedPolicyArns",
        "AWS::IAM::ManagedPolicy",
        IamRefShape::RefIsArn,
        IamExpectation::Optional,
    ),
    iam_ref(
        "AWS::IAM::Role",
        "PermissionsBoundary",
        "AWS::IAM::ManagedPolicy",
        IamRefShape::RefIsArn,
        IamExpectation::Optional,
    ),
    // スキーマで `required`。`expectation` は AWS の事実で、「印を2か所で出したくない」という
    // UI の都合を混ぜない——印は建物に付き、`InstanceProfile` は建物にならない（docs/55 §3）ので出ない。
    iam_ref(
        "AWS::IAM::InstanceProfile",
        "Roles",
        "AWS::IAM::Role",
        IamRefShape::Name,
        IamExpectation::Required,
    ),
    // --- Bedrock の関連リソース（docs/60 段5）---
    //
    // 公式: 「The ARN of the IAM role with permissions to invoke API operations on the knowledge base」
    // （`required`）。`KnowledgeBase` は建物にならないので印は出ないが、IAM を指す事実として載せる。
    iam_ref(
        "AWS::Bedrock::KnowledgeBase",
        "RoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Required,
    ),
    // 公式: 「ARN of a IAM role」。`required` ではない（スキーマの `required` は `AgentName` だけ）
    iam_ref(
        "AWS::Bedrock::Agent",
        "AgentResourceRoleArn",
        "AWS::IAM::Role",
        IamRefShape::Arn,
        IamExpectation::Optional,
    ),
];

/// [`IAM_REFS`] の1行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IamRef {
    /// 参照を持つ側の CFn 型
    pub from_type: &'static str,
    /// そのプロパティ名（台帳に在ることを番人が照合する）
    pub property: &'static str,
    /// 指す先の IAM 型（[`IAM_TYPES`] のどれか）
    pub to_type: &'static str,
    /// 正しい書き方（docs/55 §6.1.1）
    pub shape: IamRefShape,
    /// 無いと何が起きるか（docs/55 §6.1）
    pub expectation: IamExpectation,
}

const fn iam_ref(
    from_type: &'static str,
    property: &'static str,
    to_type: &'static str,
    shape: IamRefShape,
    expectation: IamExpectation,
) -> IamRef {
    IamRef {
        from_type,
        property,
        to_type,
        shape,
        expectation,
    }
}

/// 台帳に入れた IAM の型（docs/55 §2）。
///
/// 関連欄の探索がここを読む（docs/55 §5.1.1）——IAM へ辿り着いたら、そこから先に辿れるのは
/// IAM の型だけ。型名を呼び側に並べないための1本。
pub static IAM_TYPES: [&str; 4] = [
    "AWS::IAM::Role",
    "AWS::IAM::InstanceProfile",
    "AWS::IAM::ManagedPolicy",
    "AWS::IAM::Policy",
];

/// この型は IAM か（[`IAM_TYPES`] の1本を通す入口）。
pub fn is_iam(cfn_type: &str) -> bool {
    IAM_TYPES.contains(&cfn_type)
}

/// その参照が、いまどうなっているか（docs/55 §6.1.2）。
///
/// 「値が入っているか」だけでは足りない——別の型を指していても値は在る。逆に、外部 ARN・
/// パラメータ・クロススタック参照は、内部に見えなくても正当。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IamRefState {
    /// プロパティが無い（または空文字）
    Missing,
    /// テンプレート内を指しているが、型か属性が違う
    /// （`Lambda.Role: {"Ref": …}` は ARN が要る所にロール名が入る・docs/55 §6.1.1）
    WrongTarget,
    /// テンプレートの外（素の ARN・パラメータ・`Fn::ImportValue`）——正当
    External,
    /// 期待する型・期待する属性を指している
    Valid,
}

/// [`IamRefState`] を1つ求める（純関数）。
///
/// 解決できない参照を不正と見なさない——実テンプレートはパラメータ渡しとクロススタック参照が
/// 普通で、そこに印を出すと印が信用されなくなる。
pub fn iam_ref_state(props: &crate::IaCProperties, logical: &LogicalId, r: &IamRef) -> IamRefState {
    let Some(value) = props
        .get(logical)
        .and_then(|res| res.props()?.get(r.property))
    else {
        return IamRefState::Missing;
    };
    iam_value_state(props, value, r)
}

/// IAM の ARN らしい字面か（docs/55 §6.1.2）。実在するかは見ない。
///
/// パーティションは複数在る（`arn:aws-cn:` `arn:aws-us-gov:`）ので、先頭は `arn:` だけを見て、
/// `:iam:` を含むことで IAM だと判じる。
fn looks_like_iam_arn(text: &str) -> bool {
    let t = text.trim();
    t.starts_with("arn:") && t.contains(":iam:")
}

/// 値1つを見る。配列は「1つでも正しければ正しい」——`ManagedPolicyArns` は
/// AWS 管理ポリシーの ARN（テンプレート外）と自作を混ぜて書く。
fn iam_value_state(
    props: &crate::IaCProperties,
    value: &crate::cfn::CfnValue,
    r: &IamRef,
) -> IamRefState {
    use crate::cfn::{CfnExpr, CfnValue};
    match value {
        // 空文字は未設定と同じ——`""` を書いても実物は動かない
        CfnValue::Str(s) if s.trim().is_empty() => IamRefState::Missing,
        // 素の文字列は「形が合っていれば外部」。ARN が要る欄に ARN でない字が入っているのは、
        // 外部ではなく間違い（無条件に外部にすると、`hello` と打っただけで印が消える）
        CfnValue::Str(text) => match r.shape {
            IamRefShape::Arn | IamRefShape::RefIsArn => {
                if looks_like_iam_arn(text) {
                    IamRefState::External
                } else {
                    IamRefState::WrongTarget
                }
            }
            // 名前を受ける欄は字面から真偽を判定できない（`hello` も実アカウントに在るかもしれない）。
            // 弾くと外部の名前を書けなくなるので通す
            IamRefShape::Name | IamRefShape::NameOrArn => IamRefState::External,
        },
        CfnValue::List(items) if items.is_empty() => IamRefState::Missing,
        CfnValue::List(items) => {
            // 1つでも Valid なら Valid、無ければいちばん軽い判定——混在を「不正」に倒すと、
            // 実物によくある書き方に印が出る
            let states: Vec<IamRefState> =
                items.iter().map(|v| iam_value_state(props, v, r)).collect();
            if states.contains(&IamRefState::Valid) {
                IamRefState::Valid
            } else if states.contains(&IamRefState::External) {
                IamRefState::External
            } else if states.contains(&IamRefState::WrongTarget) {
                IamRefState::WrongTarget
            } else {
                IamRefState::Missing
            }
        }
        CfnValue::Expr(e) => match e.as_ref() {
            CfnExpr::Ref(name) => match LogicalId::parse(name.as_str()) {
                // テンプレートに居ないなら、パラメータか擬似パラメータ——外部
                Ok(id) if props.contains(&id) => {
                    let Some(res) = props.get(&id) else {
                        return IamRefState::External;
                    };
                    if res.cfn_type != r.to_type {
                        return IamRefState::WrongTarget;
                    }
                    // `Ref` が何を返すかは型で決まる（docs/55 §6.1.1）
                    match r.shape {
                        IamRefShape::Name | IamRefShape::NameOrArn | IamRefShape::RefIsArn => {
                            IamRefState::Valid
                        }
                        // ARN が要るのに `Ref`（名前）——よくある書き間違い
                        IamRefShape::Arn => IamRefState::WrongTarget,
                    }
                }
                _ => IamRefState::External,
            },
            CfnExpr::GetAtt {
                logical_id,
                attribute,
            } => {
                let Some(res) = props.get(logical_id) else {
                    return IamRefState::External;
                };
                if res.cfn_type != r.to_type {
                    return IamRefState::WrongTarget;
                }
                match (r.shape, attribute.as_str()) {
                    (IamRefShape::Arn | IamRefShape::NameOrArn, "Arn") => IamRefState::Valid,
                    // 名前が要るのに ARN——逆向きの取り違え
                    (IamRefShape::Name, "Arn") => IamRefState::WrongTarget,
                    // `ManagedPolicy` に `Arn` 属性は無い（`Ref` が ARN）
                    (IamRefShape::RefIsArn, _) => IamRefState::WrongTarget,
                    (_, _) => IamRefState::WrongTarget,
                }
            }
            // `Fn::Sub` や未対応の関数は外部扱い——解決を試みない（docs/17 §5）
            CfnExpr::Sub { .. } | CfnExpr::Other(_) => IamRefState::External,
        },
        _ => IamRefState::External,
    }
}

/// 印の強さ（docs/55 §5.2）。
///
/// [`IamExpectation`] を流用しない——`Optional` は印にならないので、型が起きない値を許してしまう。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeLevel {
    /// CFn がデプロイを拒否する
    Required,
    /// 動くが AWS を呼べない／指し先が違う
    Expected,
}

/// 見つかった1件（docs/55 §6.1.2）。
///
/// `reason` を落とさない——「未設定」と「指し先が違う」は別の問題で、見せる／見せないの方針が違う
/// （§5.2.3a）。ここは事実だけを返し、方針は呼び側で当てる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionProblem {
    /// どの参照か
    pub property: &'static str,
    /// 印の強さ
    pub level: BadgeLevel,
    /// `Missing` か `WrongTarget` のどちらか——`External` / `Valid` は問題ではない
    pub reason: IamRefState,
    /// 文言を組むのに要る（`Ref` と `GetAtt` のどちらが要るか）
    pub shape: IamRefShape,
}

impl PermissionProblem {
    /// 画面に出す1行（docs/55 §6.1）。
    ///
    /// 理由ごとに文言を変える——「無い」と「間違っている」は次にすることが違い、印は色と形しか
    /// 持てないので、なぜ出ているかはここでしか言えない。
    pub fn note(&self) -> String {
        match self.reason {
            IamRefState::Missing => match self.level {
                // CFn が拒否する
                BadgeLevel::Required => {
                    "※ 必須です。空のままでは CloudFormation がデプロイを拒否します".into()
                }
                // 動くが何もできない——壊れて見えないのが厄介
                BadgeLevel::Expected => {
                    "※ 実務では必ず付けます（無いと AWS の API を1つも呼べません）".into()
                }
            },
            IamRefState::WrongTarget => match self.shape {
                // いちばん多い取り違え（docs/55 §6.1.1）
                IamRefShape::Arn => concat!(
                    "※ 指し先が違います。ARN が要ります",
                    "——`Ref` はロール名を返すので `Fn::GetAtt` の `Arn` を使います"
                )
                .into(),
                IamRefShape::RefIsArn => {
                    "※ 指し先が違います。ポリシーの ARN が要ります（`Ref` がそれを返します）".into()
                }
                IamRefShape::Name => {
                    "※ 指し先が違います。名前が要ります（ARN ではありません）".into()
                }
                IamRefShape::NameOrArn => {
                    "※ 指し先が違います（名前でも ARN でも構いません）".into()
                }
            },
            // 問題でないものは文言を持たない（呼び側はここへ来ない）
            IamRefState::External | IamRefState::Valid => String::new(),
        }
    }
}

/// この建物の権限に、いま何が起きているか（docs/55 §6.1.2）。純関数。
///
/// `Optional` の未設定は入れない（書かないのが正しい・§6.1）が、「指し先が違う」なら入れる。
///
/// 抑制はここでしない——「ゲーム内で置いた直後は未設定が正しい」はゲームの方針であって、
/// 正本の事実ではない（`crate::relation` は正本しか知らない）。
pub fn permission_problems(
    props: &crate::IaCProperties,
    logical: &LogicalId,
    cfn_type: &str,
) -> Vec<PermissionProblem> {
    let mut out = Vec::new();
    for r in IAM_REFS.iter().filter(|r| r.from_type == cfn_type) {
        let reason = iam_ref_state(props, logical, r);
        let level = match (reason, r.expectation) {
            // `Optional` が空でも問題ではない
            (IamRefState::Missing, IamExpectation::Optional) => continue,
            (IamRefState::Missing, IamExpectation::Required) => BadgeLevel::Required,
            (IamRefState::Missing, IamExpectation::Expected) => BadgeLevel::Expected,
            // 指し先が違うのは、どの期待でも間違い
            (IamRefState::WrongTarget, IamExpectation::Required) => BadgeLevel::Required,
            (IamRefState::WrongTarget, _) => BadgeLevel::Expected,
            (IamRefState::External | IamRefState::Valid, _) => continue,
        };
        out.push(PermissionProblem {
            property: r.property,
            level,
            reason,
            shape: r.shape,
        });
    }
    out
}
