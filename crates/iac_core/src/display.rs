//! 設定の表示名（docs/58 §3.6）。
//!
//! これは CFn を隠すための表ではない——普段は意味で読ませ、必要なら正本まで戻れる（docs/58）。
//! 「インスタンスの型」と出しても、対応先は `AWS::EC2::Instance` の `InstanceType` と一対一。
//!
//! UI 用の別設定モデルを作らない——作ると「ゲームの設定」と「CFn の設定」の2つの正本ができ、
//! 往復のたびにどちらが真かを決め直すことになる（docs/18 §3.4 が `Node.props` をやめたのと同じ理由）。
//!
//! # 持つのは名前だけ
//!
//! | 説明 | 台帳の [`crate::ledger::PropertyDef::note`]。ここへ写さない（写すと台帳を直しても画面が古いまま） |
//! |---|---|
//! | 表示種別（3段階） | 台帳と値から機械的に出す（docs/58 §3.2）。手で並べない |
//! | この表 | 名前だけ |
//!
//! `game_app` ではなく `iac_core` に置く——書き出しや診断からも、台帳と同じ `(CFn型, 経路)` で引くため。
//!
//! # 新しいサービスを足すときは6つで1単位
//!
//! docs/46 §12.10 の連鎖: 台帳 → 主リソース表 → カタログ → variant規則 → シムの流路 → この表。
//! `state` が ✅ の行を足すと、名前を書くまで `tests/display.rs` の
//! `every_modeled_row_has_a_display_name` が落ちる。

/// 1つの設定の表示名（docs/58 §3.6）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PropertyDisplay {
    /// `"AWS::EC2::Instance"`
    pub cfn_type: &'static str,
    /// プロパティ経路（`"InstanceType"` / `"Targets[*].Arn"`）。
    ///
    /// 添字は `[*]` に畳む（`flow::normalize_indices` と同じ規則。`Targets[0]` と `Targets[1]` に
    /// 別の名前は要らない）。入れ子も対象に含める（docs/58 §3.7）。
    pub path: &'static str,
    /// 人へ出す名前。CFn のプロパティ名と同じにしない（同じなら、この表は何も足していない）。
    pub name: &'static str,
}

const fn d(cfn_type: &'static str, path: &'static str, name: &'static str) -> PropertyDisplay {
    PropertyDisplay {
        cfn_type,
        path,
        name,
    }
}

/// 手書きだが機械照合する（`tests/display.rs`）——
/// [`crate::flow::EVENT_HOPS`] / [`crate::relation::PRIMARY_RESOURCES`] と同じ規律。
/// `(CFn型, 経路)` の昇順は探しやすさのためで、引くのは [`display_name`]。
///
/// 入っているのは、`state` が ✅ の行すべて（番人が強制する）と、経路の形が使えることを示す
/// 入れ子・要素配列の行（§3.7）。数はここに書かない——正しい数は `tests/display.rs` の
/// `modeled.len()` が持つ。
///
/// 対象は「編集できるもの」ではなく「意味の名前を出すもの」——✅ には専用の欄が無く
/// 生 JSON のまま出る形（複合の並び・入れ子オブジェクト・docs/27）も入る。何の欄かは読めたほうがよい。
///
/// 📦 の行には付けていない（docs/58 §6。CFn の名前のまま出す）。表は追加を拒まないので後から足せる
/// （番人は経路の実在だけを見る）。
pub static PROPERTY_DISPLAY: [PropertyDisplay; 142] = [
    d("AWS::ApiGatewayV2::Api", "ProtocolType", "API の種類"),
    d("AWS::ApiGatewayV2::Integration", "IntegrationUri", "統合先"),
    d(
        "AWS::ApiGatewayV2::Stage",
        "DefaultRouteSettings",
        "既定のルート設定",
    ),
    d(
        "AWS::AutoScaling::AutoScalingGroup",
        "DesiredCapacity",
        "開始台数",
    ),
    d(
        "AWS::AutoScaling::AutoScalingGroup",
        "MaxSize",
        "台数の上限",
    ),
    d(
        "AWS::AutoScaling::AutoScalingGroup",
        "MinSize",
        "台数の下限",
    ),
    d(
        "AWS::AutoScaling::AutoScalingGroup",
        "ServiceLinkedRoleARN",
        "サービスリンクロール",
    ),
    d("AWS::AutoScaling::AutoScalingGroup", "Tags", "タグ"),
    d(
        "AWS::AutoScaling::AutoScalingGroup",
        "TargetGroupARNs",
        "登録先のターゲットグループ",
    ),
    d(
        "AWS::AutoScaling::ScalingPolicy",
        "TargetTrackingConfiguration",
        "目標追従の設定",
    ),
    // --- Bedrock の関連リソース（docs/60 段5）---
    // 3型とも建物にならないが、関連リソースとして編集でき画面に出るので名前が要る。
    d("AWS::Bedrock::Agent", "AgentName", "このエージェントの名前"),
    d(
        "AWS::Bedrock::Agent",
        "AgentResourceRoleArn",
        "エージェントが使う権限",
    ),
    d("AWS::Bedrock::Agent", "Description", "説明"),
    d(
        "AWS::Bedrock::Agent",
        "FoundationModel",
        "呼び出すモデル（または推論プロファイル）",
    ),
    d(
        "AWS::Bedrock::Agent",
        "IdleSessionTTLInSeconds",
        "会話を保つ秒数",
    ),
    d(
        "AWS::Bedrock::Agent",
        "Instruction",
        "エージェントへの指示文",
    ),
    d("AWS::Bedrock::Agent", "KnowledgeBases", "参照する知識"),
    d(
        "AWS::Bedrock::DataSource",
        "DataDeletionPolicy",
        "消したときのベクトルの扱い",
    ),
    d(
        "AWS::Bedrock::DataSource",
        "DataSourceConfiguration",
        "どこから取り込むか",
    ),
    d("AWS::Bedrock::DataSource", "Description", "説明"),
    d(
        "AWS::Bedrock::DataSource",
        "KnowledgeBaseId",
        "属する知識ベース",
    ),
    d("AWS::Bedrock::DataSource", "Name", "この取り込み元の名前"),
    d(
        "AWS::Bedrock::DataSource",
        "VectorIngestionConfiguration",
        "どう刻んで埋め込むか",
    ),
    d("AWS::Bedrock::KnowledgeBase", "Description", "説明"),
    d(
        "AWS::Bedrock::KnowledgeBase",
        "KnowledgeBaseConfiguration",
        "知識ベースの中身",
    ),
    d(
        "AWS::Bedrock::KnowledgeBase",
        "Name",
        "この知識ベースの名前",
    ),
    d("AWS::Bedrock::KnowledgeBase", "RoleArn", "知識を読む権限"),
    d(
        "AWS::Bedrock::KnowledgeBase",
        "StorageConfiguration",
        "ベクトルの置き場",
    ),
    // 必須の欄——打てないと、作った正本が不正なまま直せない
    d(
        "AWS::Bedrock::ApplicationInferenceProfile",
        "InferenceProfileName",
        "この推論プロファイルの名前",
    ),
    // 入れ子の経路が ✅ になった最初の行（docs/60）
    d(
        "AWS::Bedrock::ApplicationInferenceProfile",
        "ModelSource.CopyFrom",
        "呼び出すモデル",
    ),
    d(
        "AWS::CloudFront::CachePolicy",
        "CachePolicyConfig.DefaultTTL",
        "既定の保持時間（秒）",
    ),
    d(
        "AWS::CloudFront::CachePolicy",
        "CachePolicyConfig.MaxTTL",
        "最大の保持時間（秒）",
    ),
    d(
        "AWS::CloudFront::CachePolicy",
        "CachePolicyConfig.MinTTL",
        "最小の保持時間（秒）",
    ),
    d(
        "AWS::CloudFront::CachePolicy",
        "CachePolicyConfig.ParametersInCacheKeyAndForwardedToOrigin",
        "キャッシュキーと転送する値",
    ),
    d(
        "AWS::CloudFront::Distribution",
        "DistributionConfig.DefaultCacheBehavior",
        "既定のキャッシュ動作",
    ),
    d(
        "AWS::CloudFront::Distribution",
        "DistributionConfig.Origins",
        "オリジン",
    ),
    d("AWS::CloudFront::Distribution", "Tags", "タグ"),
    d("AWS::DynamoDB::Table", "BillingMode", "課金モード"),
    d("AWS::DynamoDB::Table", "OnDemandThroughput", "従量の上限"),
    d(
        "AWS::DynamoDB::Table",
        "ProvisionedThroughput",
        "確保した読み書き容量",
    ),
    d("AWS::DynamoDB::Table", "TableClass", "テーブルクラス"),
    d(
        "AWS::EC2::Instance",
        "DisableApiTermination",
        "誤終了の防止",
    ),
    d(
        "AWS::EC2::Instance",
        "IamInstanceProfile",
        "インスタンスプロファイル",
    ),
    d("AWS::EC2::Instance", "InstanceType", "インスタンスの型"),
    d(
        "AWS::EC2::Instance",
        "SecurityGroupIds",
        "セキュリティグループ",
    ),
    d("AWS::EC2::Instance", "Tags", "タグ"),
    d("AWS::EC2::InternetGateway", "Tags", "タグ"),
    d(
        "AWS::EC2::NatGateway",
        "ConnectivityType",
        "外向きか VPC 内だけか",
    ),
    d("AWS::EC2::NatGateway", "SubnetId", "置くサブネット"),
    d("AWS::EC2::NatGateway", "Tags", "タグ"),
    d(
        "AWS::EC2::Route",
        "GatewayId",
        "行き先のインターネットゲートウェイ",
    ),
    d(
        "AWS::EC2::Route",
        "NatGatewayId",
        "行き先の NAT ゲートウェイ",
    ),
    d("AWS::EC2::Route", "RouteTableId", "所属するルートテーブル"),
    d("AWS::EC2::RouteTable", "Tags", "タグ"),
    d("AWS::EC2::RouteTable", "VpcId", "所属する VPC"),
    d("AWS::EC2::SecurityGroup", "Tags", "タグ"),
    d("AWS::EC2::SecurityGroup", "VpcId", "所属する VPC"),
    d(
        "AWS::EC2::Subnet",
        "MapPublicIpOnLaunch",
        "起動時にパブリック IP を割り当てる",
    ),
    d("AWS::EC2::Subnet", "Tags", "タグ"),
    d("AWS::EC2::Subnet", "VpcId", "所属する VPC"),
    d(
        "AWS::EC2::SubnetRouteTableAssociation",
        "RouteTableId",
        "関連付けるルートテーブル",
    ),
    d(
        "AWS::EC2::SubnetRouteTableAssociation",
        "SubnetId",
        "関連付けるサブネット",
    ),
    d("AWS::EC2::VPC", "Tags", "タグ"),
    d(
        "AWS::EC2::VPCGatewayAttachment",
        "InternetGatewayId",
        "取り付けるインターネットゲートウェイ",
    ),
    d(
        "AWS::EC2::VPCGatewayAttachment",
        "VpcId",
        "取り付け先の VPC",
    ),
    d("AWS::ECS::Cluster", "Tags", "タグ"),
    d("AWS::ECS::Service", "DesiredCount", "希望タスク数"),
    d(
        "AWS::ECS::Service",
        "LoadBalancers",
        "振り分け元のロードバランサー",
    ),
    d("AWS::ECS::Service", "Role", "サービスロール（旧世代）"),
    d("AWS::ECS::Service", "Tags", "タグ"),
    d("AWS::ECS::TaskDefinition", "Cpu", "タスクの vCPU 量"),
    d(
        "AWS::ECS::TaskDefinition",
        "EphemeralStorage",
        "一時ストレージ",
    ),
    d(
        "AWS::ECS::TaskDefinition",
        "ExecutionRoleArn",
        "実行ロール（イメージ取得・ログ）",
    ),
    d("AWS::ECS::TaskDefinition", "Memory", "タスクのメモリ量"),
    d("AWS::ECS::TaskDefinition", "Tags", "タグ"),
    d(
        "AWS::ECS::TaskDefinition",
        "TaskRoleArn",
        "タスクロール（アプリが使う）",
    ),
    d(
        "AWS::ElastiCache::CacheCluster",
        "CacheNodeType",
        "ノードの型",
    ),
    d("AWS::ElastiCache::CacheCluster", "Engine", "エンジン"),
    d(
        "AWS::ElastiCache::CacheCluster",
        "NumCacheNodes",
        "ノード台数",
    ),
    d(
        "AWS::ElastiCache::ReplicationGroup",
        "CacheNodeType",
        "ノードの型",
    ),
    d("AWS::ElastiCache::ReplicationGroup", "Engine", "エンジン"),
    d(
        "AWS::ElastiCache::ReplicationGroup",
        "NumCacheClusters",
        "クラスタ台数（プライマリ＋レプリカ）",
    ),
    d(
        "AWS::ElastiCache::ReplicationGroup",
        "NumNodeGroups",
        "シャード数",
    ),
    d(
        "AWS::ElastiCache::ReplicationGroup",
        "ReplicasPerNodeGroup",
        "シャードあたりのレプリカ数",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        "Scheme",
        "インターネットに面するか",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        "SecurityGroups",
        "セキュリティグループ",
    ),
    d("AWS::ElasticLoadBalancingV2::LoadBalancer", "Tags", "タグ"),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "HealthCheckEnabled",
        "ヘルスチェックの有無",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "HealthCheckIntervalSeconds",
        "ヘルスチェックの間隔（秒）",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "HealthCheckTimeoutSeconds",
        "ヘルスチェックのタイムアウト（秒）",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "HealthyThresholdCount",
        "復帰と判定する連続成功回数",
    ),
    d("AWS::ElasticLoadBalancingV2::TargetGroup", "Tags", "タグ"),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "TargetGroupAttributes",
        "振り分けの詳細設定",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "Targets",
        "振り分け先",
    ),
    d(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "UnhealthyThresholdCount",
        "切り離すと判定する連続失敗回数",
    ),
    // この型で ✅ はこれ1つ（docs/68 §2 ① 論点1）。「メトリクス名」と綴らない——
    // プレイヤーが選ぶのは盤面の警報原因（盤面が出す固定カスタムメトリクス）で、CloudWatch の名前空間ではない。
    d("AWS::CloudWatch::Alarm", "MetricName", "見張る原因"),
    d("AWS::Events::Rule", "EventBusName", "載せるイベントバス"),
    d("AWS::Events::Rule", "EventPattern", "反応する条件"),
    d("AWS::Events::Rule", "RoleArn", "配り先を呼ぶロール"),
    d("AWS::Events::Rule", "ScheduleExpression", "スケジュール式"),
    d("AWS::Events::Rule", "State", "有効・無効"),
    d("AWS::Events::Rule", "Targets", "配り先"),
    d("AWS::Events::Rule", "Targets[*].Arn", "配り先の ARN"),
    d(
        "AWS::Lambda::Alias",
        "ProvisionedConcurrencyConfig",
        "プロビジョニング済み同時実行数",
    ),
    d(
        "AWS::Lambda::Function",
        "Architectures",
        "CPU アーキテクチャ",
    ),
    d("AWS::Lambda::Function", "EphemeralStorage", "/tmp の容量"),
    d("AWS::Lambda::Function", "MemorySize", "メモリ量"),
    d(
        "AWS::Lambda::Function",
        "ReservedConcurrentExecutions",
        "予約済み同時実行数",
    ),
    d("AWS::Lambda::Function", "Role", "実行ロール"),
    d("AWS::Lambda::Function", "Tags", "タグ"),
    d("AWS::Lambda::Function", "Timeout", "実行時間の上限（秒）"),
    d("AWS::Lambda::Function", "VpcConfig", "VPC 接続"),
    d(
        "AWS::Lambda::Function",
        "VpcConfig.SubnetIds",
        "接続するサブネット",
    ),
    d(
        "AWS::Lambda::Version",
        "ProvisionedConcurrencyConfig",
        "プロビジョニング済み同時実行数",
    ),
    d(
        "AWS::RDS::DBInstance",
        "AllocatedStorage",
        "ストレージ量（GiB）",
    ),
    d(
        "AWS::RDS::DBInstance",
        "BackupRetentionPeriod",
        "バックアップの保持日数",
    ),
    d(
        "AWS::RDS::DBInstance",
        "CustomIAMInstanceProfile",
        "RDS Custom のインスタンスプロファイル",
    ),
    d(
        "AWS::RDS::DBInstance",
        "DBInstanceClass",
        "インスタンスクラス",
    ),
    d("AWS::RDS::DBInstance", "DeletionProtection", "誤削除の防止"),
    d(
        "AWS::RDS::DBInstance",
        "EngineVersion",
        "エンジンのバージョン",
    ),
    d("AWS::RDS::DBInstance", "Iops", "プロビジョンド IOPS"),
    d(
        "AWS::RDS::DBInstance",
        "MaxAllocatedStorage",
        "ストレージ自動拡張の上限（GiB）",
    ),
    d(
        "AWS::RDS::DBInstance",
        "MonitoringRoleArn",
        "拡張モニタリングのロール",
    ),
    d("AWS::RDS::DBInstance", "MultiAZ", "マルチ AZ 配置"),
    d(
        "AWS::RDS::DBInstance",
        "PubliclyAccessible",
        "インターネットから接続できるか",
    ),
    d(
        "AWS::RDS::DBInstance",
        "StorageThroughput",
        "ストレージのスループット",
    ),
    d("AWS::RDS::DBInstance", "StorageType", "ストレージの種類"),
    d("AWS::RDS::DBInstance", "Tags", "タグ"),
    d(
        "AWS::RDS::DBInstance",
        "VPCSecurityGroups",
        "セキュリティグループ",
    ),
    d("AWS::RDS::DBSubnetGroup", "SubnetIds", "配置するサブネット"),
    d(
        "AWS::S3::Bucket",
        "NotificationConfiguration.LambdaConfigurations[*].Function",
        "通知先の関数",
    ),
    d(
        "AWS::S3::Bucket",
        "PublicAccessBlockConfiguration",
        "パブリックアクセスの遮断",
    ),
    d("AWS::S3::Bucket", "Tags", "タグ"),
    d("AWS::SNS::Subscription", "Endpoint", "配る先"),
    d("AWS::SNS::Subscription", "Protocol", "配り方"),
    d("AWS::SNS::Subscription", "TopicArn", "購読するトピック"),
    d("AWS::SNS::Topic", "FifoTopic", "FIFO トピックにするか"),
    d("AWS::SNS::Topic", "Subscription", "トピックの中に書く購読"),
    d(
        "AWS::SNS::Topic",
        "Subscription[*].Endpoint",
        "購読の配る先",
    ),
    d(
        "AWS::SNS::Topic",
        "Subscription[*].Protocol",
        "購読の配り方",
    ),
    d("AWS::SNS::Topic", "TopicName", "トピック名"),
    d("AWS::SQS::Queue", "Tags", "タグ"),
];

/// 表示名を引く。無ければ `None` で、呼び側が CFn の名前へ落とす。
///
/// ここで CFn の名前を返さない——「名前が付いている」と「付いていないので生の名前を出す」は
/// 別の事実で、返すと画面が見分けられなくなる（薄く出す等の判断ができない）。
pub fn display_name(cfn_type: &str, path: &str) -> Option<&'static str> {
    PROPERTY_DISPLAY
        .iter()
        .find(|d| d.cfn_type == cfn_type && d.path == path)
        .map(|d| d.name)
}
