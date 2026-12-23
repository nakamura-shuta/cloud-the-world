"""Fargate（`AWS::ECS::{TaskDefinition,Service,Cluster}`）の判断。

**焦点は `TaskDefinition` の Cpu/Memory と、現行の4軸・料金明細の対応**（レビュー指定）。
実装を確かめた結果:

- カタログの variant は **`task-0.5vcpu` の1つだけ**で、
  **タスクサイズ（0.5 vCPU / 1 GB）が variant の意味そのもの**になっている
- **料金明細は既に2件に分かれている**（`component_id: vcpu` / `memory`。どちらも `UptimeHours`）。
  ★優先-2で「1課金明細=1 PricingComponent」にしたのはこのためで、
  **vCPU時間とメモリGB時間は別ディメンション**だから合算しない
- ただし **`Cpu` / `Memory` という値そのものをシムは持っていない**。
  0.5 vCPU / 1 GB は**単価（`rate_usd`）と `unit_label` に織り込まれている**だけで、
  変数として読まれてはいない
- **4軸（`resources`）は未指定**＝互換モード（全軸 `capacity_rps` = 90）。
  つまり **Cpu を増やしても CPU軸の容量は増えない**

したがって `Cpu`/`Memory` は **✅モデル化（variantが表しているもの）/ 🔨未実装**。
✅/🔨は**「aで明示プロパティとして保持し前面に出す」目標**を表し、
**現状はプロパティとして未保持**（variant名・単価・`unit_label` に埋まっているだけ）と note に明記する。

**Cpu と Memory は独立のつまみではない**——Fargateは有効な組合せ表が決まっている
（0.25vCPU=0.5〜2GB、0.5vCPU=1〜4GB …）ので、**1組の設定**として扱う。
aでは値域だけでなく**無効な組合せを拒否する検証**まで実装対象にする。

**タスク全体の `Cpu`/`Memory` と、各コンテナの `Cpu`/`MemoryReservation` は別物**。
後者は `ContainerDefinitions` の中にあり、**v1にコンテナ構成が無い**ので📦に分ける
（タスク全体側と一緒に「対応済み」とは書かない）。

判断の分かれ目（RDSの `DBInstanceClass` と同じ扱い）:
**ゲームの variant が表しているものは✅**（選択肢が今1つでも、それが variant の意味）。
**ゲームに対応する軸が無いものは📦**（RDSの `Engine`、ALBの `Type`）。

cli_flag は `aws ecs {register-task-definition,create-service,create-cluster} help` を
ローカル実行して照合（21個・全件一致）。cdk_prop は `FargateTaskDefinitionProps` /
`FargateServiceProps` / `ClusterProps`。CDKは L2 が Fargate 専用に絞られているため、
`LaunchType` や `RequiresCompatibilities` のように**コンストラクタが吸収してpropsが無い**ものがある。
"""

# IAM を指す行に共通の注記（docs/55 §8.2）。行ごとに写さず、ここから足す（写すと片方だけ古くなる）。
COMMON = (
    '⚠️ **2026-08-18 に 📦 から ✅ へ上げた**（docs/55 §8.2 段2）——⚠️ **📦 は編集できない**ので、**取り込んだ Role を手で指せなかった**。⚠️ **「シムに効かない」と「設定できない」は別**である（docs/54 §11 の `createOnly` と同じ判断）。⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**。⚠️ **🔨 にしない**（2026-08-18 レビュー指摘）——**🔨 は「実物では効くが、このシムがまだ見ていない」**であり、**権限を予測に入れる気は無い以上、将来の実装漏れとして登録するのは嘘**である。'
)

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # TaskDefinition — タスクのCPU/メモリとコンテナ
    # =========================================================================
    # ---- ✅ モデル化 ----
    # タスク全体の Cpu / Memory（各コンテナの `Cpu`/`MemoryReservation` とは別物。下の
    # `ContainerDefinitions` を参照）。独立したつまみではなく、Fargateの有効な組合せ表で
    # 結ばれた1組なので、判断も実装も対で扱う。
    "TaskDefinition.Cpu": ("✅", "🔨", "cpu", "--cpu",
        "**タスク全体のvCPU量**（コンテナ単位の割当とは別）。"
        "**✅/🔨は「aで明示プロパティとして保持し前面に出す」という目標**であって、"
        "**現状はプロパティとして未保持**——0.5 vCPU という値は variant名（`task-0.5vcpu`）・"
        "単価（$0.02528/時）・`unit_label`（vCPU時間(0.5vCPU)）に**埋まっているだけ**で、"
        "シムが読む変数ではない。したがって**Cpuを増やしてもCPU軸の容量は増えない**"
        "（`resources` 未指定＝全軸 `capacity_rps`=90）。"
        "料金の**構造**だけは対応済み（★優先-2で `vcpu`/`memory` の2明細に分けた理由がこれ）。"
        "**aの対象は `Memory` と対**——値域だけでなく**無効な組合せを拒否する検証**まで含む"
        "（Fargateは 0.25vCPU=0.5〜2GB、0.5vCPU=1〜4GB のように有効な組合せ表が決まっている）"),
    "TaskDefinition.Memory": ("✅", "🔨", "memoryLimitMiB", "--memory",
        "**タスク全体のメモリ量**（コンテナ単位の `MemoryReservation` とは別）。`Cpu` と同じ状態で、"
        "**プロパティとしては未保持**（1GB という値は単価 $0.00553/時 と `unit_label` に埋まっているだけ）。"
        "**メモリ軸の容量にも未反映**。"
        "**`Cpu` と1組**なので、aでは**組合せ表による検証**（無効な組合せを拒否）まで実装対象にする"),
    "TaskDefinition.ContainerDefinitions": ("📦", "➖", "addContainer()", "--container-definitions",
        "コンテナの定義（イメージ・ポート・環境変数・**コンテナ単位の `Cpu`/`MemoryReservation`**）。"
        "**コンテナ単位のCPU/メモリはタスク全体の `Cpu`/`Memory` とは別物**で、"
        "タスクの枠内を複数コンテナへどう配分するかを決める。"
        "**v1にコンテナ構成が無い**（1ノード=1タスクを暗黙に仮定し、サイドカーも表せない）ので、"
        "**タスク全体側（✅）と一緒に対応済みとは書かない**（2026-07-31レビュー指摘）。"
        "ネスト型は1行として保持する方針（docs/15）。CDKは `taskDefinition.addContainer()` メソッド"),
    "TaskDefinition.EphemeralStorage": ("✅", "🔨", "ephemeralStorageGiB", "--ephemeral-storage",
        "タスクに付く一時ストレージ（GiB）。**20GiBを超えると課金される**ので料金構造に効く。"
        "**IO軸の容量**にも関わりうるのでbで再評価"),
    "TaskDefinition.Tags": ("✅", "🔨", "", "--tags", "**コスト配分タグ**（docs/15）。CDKは Tags.of(...)"),
    "Service.DesiredCount": ("✅", "🔨", "desiredCount", "--desired-count",
        "**希望タスク数**。ASGの `DesiredCapacity` と同じ構図で、"
        "シムは初期ユニット数に `Elastic.min_units` を使っており**これを持っていない**。"
        "開始時点の台数を選ばせるなら✅として効かせる"),
    "Service.LoadBalancers": ("✅", "✅", "", "--load-balancers",
        "ALBのターゲットグループへの登録＝**ゲームの辺**（LB→Fargate）。"
        "**部分対応**——ALBの `Targets`・ASGの `TargetGroupARNs` と同じく接続先の指定に相当する部分だけで、"
        "コンテナ名・コンテナポートは未表現。CDKは `alb.addTargets()` 側で表す"),
    "Service.Tags": ("✅", "🔨", "", "--tags", "コスト配分タグ（TaskDefinition.Tagsと同じ）"),
    "Cluster.Tags": ("✅", "🔨", "", "--tags", "同上"),

    # ---- 📦 保持のみ ----
    "TaskDefinition.RequiresCompatibilities": ("📦", "➖", "", "--requires-compatibilities",
        "EC2 / FARGATE / EXTERNAL。**v1のfargateはFargate固定で選ばせない**"
        "（RDSの `Engine`・ALBの `Type` と同じ構図）。ECS on EC2 はサービス追加候補（docs/14 §4）。"
        "CDKは `FargateTaskDefinition` というクラス自体が固定するのでpropsが無い"),
    "TaskDefinition.Family": ("📦", "➖", "family", "--family", "タスク定義の名前。識別子"),
    "TaskDefinition.RuntimePlatform": ("📦", "🔨", "runtimePlatform", "--runtime-platform",
        "CPUアーキテクチャ（x86_64 / ARM64）とOS。**ARM64は単価が安い**ので料金構造に効きうるが、"
        "v1にアーキテクチャの概念が無い。bの候補"),
    "TaskDefinition.NetworkMode": ("📦", "➖", "networkMode", "--network-mode",
        "awsvpc / bridge / host。**Fargateは awsvpc 固定**なので選択肢が無い"),
    "TaskDefinition.TaskRoleArn": ("✅", "➖", "taskRole", "--task-role-arn",
        "タスク（アプリ）が使うIAMロールのARN。⚠️ **アプリが AWS を呼ぶときだけ要る**ので、"
        "**印は出さない**（docs/55 §6.1 の `Optional`）。"
        + COMMON),
    "TaskDefinition.ExecutionRoleArn": ("✅", "➖", "executionRole", "--execution-role-arn",
        "イメージ取得・ログ出力に**コンテナエージェントが**使うロールのARN。"
        "⚠️ **CFn の必須ではないが、AWS 公式が `conditional` と明記**——"
        "**ECR から取得できず `awslogs` も書けない**ので、**Fargate は実質起動しない**。"
        "⚠️ **鍵の印を出す**（docs/55 §6.1 の `Expected`）。"
        + COMMON),
    "TaskDefinition.Volumes": ("📦", "➖", "volumes", "--volumes",
        "マウントするボリューム（EFS等）。v1に永続ボリュームの概念が無い"),
    "TaskDefinition.PlacementConstraints": ("📦", "➖", "placementConstraints", "--placement-constraints",
        "配置の制約。**Fargateでは使えない**（EC2起動タイプ向け）"),
    "TaskDefinition.ProxyConfiguration": ("📦", "➖", "proxyConfiguration", "--proxy-configuration",
        "App Meshのサイドカープロキシ。v1にサービスメッシュが無い"),
    "TaskDefinition.IpcMode": ("📦", "➖", "ipcMode", "--ipc-mode",
        "コンテナ間のIPC名前空間。**Fargateでは使えない**"),
    "TaskDefinition.PidMode": ("📦", "➖", "pidMode", "--pid-mode", "PID名前空間。同上"),
    "TaskDefinition.EnableFaultInjection": ("📦", "➖", "enableFaultInjection", "--enable-fault-injection",
        "障害注入の有効化。**障害を起こす題材としては魅力的**（FIS連携）だがv1に故障注入の機構が無い。"
        "ジョブ（07 §11.2-2）が近いのでbで関係を整理する"),

    "Service.LaunchType": ("📦", "➖", "", "--launch-type",
        "EC2 / FARGATE / EXTERNAL。`RequiresCompatibilities` と同じくFargate固定。"
        "CDKは `FargateService` クラスが固定するのでpropsが無い"),
    "Service.Cluster": ("📦", "➖", "cluster", "--cluster",
        "所属クラスタへの参照。**ゲームではノードが独立していてクラスタの概念が無い**が、"
        "IaC書き出しには要るので保持する"),
    "Service.TaskDefinition": ("📦", "➖", "taskDefinition", "--task-definition",
        "使うタスク定義への参照。**ゲームではvariantが実質これ**"),
    "Service.ServiceName": ("📦", "➖", "serviceName", "--service-name", "サービス名。ゲームのNodeIdが相当"),
    "Service.CapacityProviderStrategy": ("📦", "➖", "capacityProviderStrategies", "--capacity-provider-strategy",
        "FARGATE と FARGATE_SPOT の配分。**スポットは大幅に安い**ので料金構造の題材になるが、"
        "v1にスポット（中断のリスクと引き換えに安い）の概念が無い。bの候補"),
    "Service.DeploymentConfiguration": ("📦", "➖", "", "--deployment-configuration",
        "デプロイ中に維持する台数の割合（`MinimumHealthyPercent`/`MaximumPercent`）とアラーム連動。"
        "**v1に「デプロイ」という操作が無い**（構成変更は即時反映）。"
        "CDKは `minHealthyPercent`/`maxHealthyPercent`/`deploymentAlarms` の個別propsに展開されており一対一でない"),
    "Service.DeploymentController": ("📦", "➖", "deploymentController", "--deployment-controller",
        "ECS / CODE_DEPLOY / EXTERNAL（Blue/Green）。同上"),
    "Service.HealthCheckGracePeriodSeconds": ("📦", "➖", "healthCheckGracePeriod", "--health-check-grace-period-seconds",
        "起動直後にALBのヘルスチェックを猶予する秒数。**ALBのヘルスチェック（✅）とASGの同名項目と組**で、"
        "bでヘルスチェックを実装するときに一緒に扱う"),
    "Service.NetworkConfiguration": ("📦", "➖", "vpcSubnets/securityGroups/assignPublicIp", "--network-configuration",
        "サブネット・SG・**パブリックIPの割当**。**`AssignPublicIp` は§11のパブリック可視化に直結**するが、"
        "ネスト型は1行として保持する方針。CDKでは3つの個別propsに展開されており一対一でない"),
    "Service.PlatformVersion": ("📦", "➖", "platformVersion", "--platform-version",
        "Fargateのプラットフォームバージョン。v1にバージョン差の表現が無い"),
    "Service.SchedulingStrategy": ("📦", "➖", "", "--scheduling-strategy",
        "REPLICA / DAEMON。**Fargateは REPLICA のみ**なので選択肢が無い"),
    "Service.PlacementStrategies": ("📦", "➖", "placementStrategies", "--placement-strategies",
        "タスクの分散方針（AZ分散・ビンパック）。**Fargateでは使えない**"),
    "Service.PlacementConstraints": ("📦", "➖", "placementConstraints", "--placement-constraints", "同上"),
    "Service.AvailabilityZoneRebalancing": ("📦", "➖", "availabilityZoneRebalancing", "--availability-zone-rebalancing",
        "AZ間の再配置。**v1の地理階層はリージョンまで**（AZは§11）"),
    "Service.EnableECSManagedTags": ("📦", "➖", "enableECSManagedTags", "--enable-ecs-managed-tags",
        "ECSが自動で付けるタグ。タグ別内訳を実装するときに扱いを決める"),
    "Service.PropagateTags": ("📦", "➖", "propagateTags", "--propagate-tags",
        "タグをタスクへ伝播するか。同上"),
    "Service.EnableExecuteCommand": ("📦", "➖", "enableExecuteCommand", "--enable-execute-command",
        "実行中コンテナへのシェル接続（ECS Exec）。運用操作でありv1に相当が無い"),
    "Service.ForceNewDeployment": ("📦", "➖", "", "--force-new-deployment",
        "強制再デプロイ。更新操作の設定で構成ではない"),
    "Service.Role": ("✅", "➖", "", "--role",
        "旧世代のサービスロール（Classic ELB＋EC2起動タイプ用）。Fargateでは使わない。"
        "⚠️ **書かないほうが普通**なので、**印は出さない**（docs/55 §6.1 の `Optional`）——"
        "⚠️ **ここに印を出すと「書かないのが正しい」ものを警告することになる**。"
        + COMMON),
    "Service.ServiceRegistries": ("📦", "➖", "cloudMapOptions", "--service-registry-arn",
        "Cloud Mapへのサービス登録（サービスディスカバリ）。**Route 53はサービス追加候補**（docs/14 §4）"),
    "Service.ServiceConnectConfiguration": ("📦", "➖", "serviceConnectConfiguration", "--service-connect-configuration",
        "ECS Service Connect（サービス間通信の管理）。**辺の一般化（docs/14 §2）と関係する**のでそこで判断"),
    "Service.VolumeConfigurations": ("📦", "➖", "volumeConfigurations", "--volume-configurations",
        "サービス単位のボリューム設定。v1に永続ボリュームが無い"),
    "Service.VpcLatticeConfigurations": ("📦", "➖", "vpcLatticeConfigurations", "--vpc-lattice-configurations",
        "VPC Lattice連携。v1にサービスネットワークが無い"),
    "Service.Monitoring": ("📦", "➖", "", "--monitoring",
        "監視設定。" + "⚠️ **2026-09-08 に据え置きと決めた**（docs/68 §2 ③④）——**CloudWatch は入れるが料金を入れない**ので、**昇格しても選ぶ理由が画面に出ない**。**メトリクスの粒度による警報遅延と、その料金をモデル化する段で再評価する**"),

    "Cluster.ClusterName": ("📦", "➖", "clusterName", "--cluster-name", "クラスタ名。識別子"),
    "Cluster.CapacityProviders": ("📦", "➖", "enableFargateCapacityProviders", "--capacity-providers",
        "使える容量提供者（FARGATE / FARGATE_SPOT）。`Service.CapacityProviderStrategy` と組でスポットの題材"),
    "Cluster.DefaultCapacityProviderStrategy": ("📦", "➖", "defaultCapacityProviderStrategy", "--default-capacity-provider-strategy", "同上（既定の配分）"),
    "Cluster.ClusterSettings": ("📦", "➖", "containerInsights", "--settings",
        "Container Insights の有効化。**有効にすると課金が増える**のでbの候補。"
        "CDKは `containerInsights` という個別propsに展開されており一対一でない"),
    "Cluster.Configuration": ("📦", "➖", "executeCommandConfiguration", "--configuration",
        "ECS Execのログ出力先など。運用設定"),
    "Cluster.ServiceConnectDefaults": ("📦", "➖", "defaultCloudMapNamespace", "--service-connect-defaults",
        "Service Connectの既定名前空間。`Service.ServiceConnectConfiguration` と同じ扱い"),
    # ---- 非推奨（2026-07-31・deprecated の自動➖をやめたため判断が要る）----
    "TaskDefinition.InferenceAccelerators": ("📦", "➖", "", "",
        "**非推奨**（Elastic Inference は新規利用不可）。往復のため保持する。シムに推論アクセラレータの概念は無い"),
}

# 秘密の感度（docs/17 §6.1）。readOnly も含め全プロパティを明示する（理由は `__init__.py`）。
SENS: dict[str, str] = dict.fromkeys([
    "Arn",
    "AvailabilityZoneRebalancing",
    "CapacityProviderStrategy",
    "CapacityProviders",
    "Cluster",
    "Cluster.Tags",
    "ClusterName",
    "ClusterSettings",
    "Configuration",
    "Cpu",
    "DefaultCapacityProviderStrategy",
    "DeploymentConfiguration",
    "DeploymentController",
    "DesiredCount",
    "EnableECSManagedTags",
    "EnableExecuteCommand",
    "EnableFaultInjection",
    "EphemeralStorage",
    "ExecutionRoleArn",
    "Family",
    "ForceNewDeployment",
    "HealthCheckGracePeriodSeconds",
    "InferenceAccelerators",
    "IpcMode",
    "LaunchType",
    "LoadBalancers",
    "Memory",
    "Monitoring",
    "Name",
    "NetworkConfiguration",
    "NetworkMode",
    "PidMode",
    "PlacementStrategies",
    "PlatformVersion",
    "PropagateTags",
    "ProxyConfiguration",
    "RequiresCompatibilities",
    "Role",
    "RuntimePlatform",
    "SchedulingStrategy",
    "Service.PlacementConstraints",
    "Service.Tags",
    "ServiceArn",
    "ServiceConnectConfiguration",
    "ServiceConnectDefaults",
    "ServiceName",
    "ServiceRegistries",
    "TaskDefinition",
    "TaskDefinition.PlacementConstraints",
    "TaskDefinition.Tags",
    "TaskDefinitionArn",
    "TaskRoleArn",
    "VolumeConfigurations",
    "Volumes",
    "VpcLatticeConfigurations",
], "normal") | {
    "ContainerDefinitions": "may-secret",
}

# パス単位の秘密（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
