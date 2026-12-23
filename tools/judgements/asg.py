"""ASG（`AWS::AutoScaling::{AutoScalingGroup,ScalingPolicy}` + `AWS::EC2::LaunchTemplate`）の判断。

**「同名だから✅」にしない**（2026-07-30ユーザー指示）。既存の `Elastic` の各値が
**実際にどのCFnプロパティ/ポリシーに対応するか**を実装から確かめて判定した。

現行の実装（`crates/sim_core/src/sim.rs` の「Elastic更新」）:

    desired = ceil(需要share / (1ユニットの実効容量 × target_util))
    desired = clamp(desired, min_units, max_units)
    step    = clamp(desired - current, -scale_per_min, +scale_per_min)

対応関係（**1対1なのは min/max だけ**）:

| `Elastic` | 対応するCFn | 一致度 |
|---|---|---|
| `min_units` | `AutoScalingGroup.MinSize` | 一致（**正本の値が効く**・docs/43 段2） |
| `max_units` | `AutoScalingGroup.MaxSize` | 一致（同上。**`MinSize` と一組**で決まる） |
| 開始台数 | `AutoScalingGroup.DesiredCapacity` | 一致（**読めて範囲内のときだけ**。それ以外は下限＋理由） |
| `target_util` | **`ScalingPolicy.TargetTrackingConfiguration.TargetValue`** | 部分——`AutoScalingGroup` 側ではない。**単位が違う**（ゲームは0..1の比率／AWSはメトリクスの単位＝CPU利用率なら%。`0.70`→`70.0`）。指標も固定（利用率）で選べない |
| `scale_per_min` | **対応するCFnプロパティが無い** | 近似——実物は `Cooldown` / `EstimatedInstanceWarmup` / ステップ幅の組み合わせで速度が決まる。ゲームは「毎分±N台」に畳んでいる |

つまり **v1が実装しているのはターゲット追跡の一種だけ**で、
ステップスケーリング・予測スケーリング・スケジュールは未実装。**未実装は📦**にする。

**台数だけは正本から導出する**（docs/43・2026-08-13）——`MinSize` / `MaxSize` /
`DesiredCapacity` の3つは、**取り込んだテンプレートの値がそのままシムに効く**。
**`target_util` と `scale_per_min` は引き続きカタログ由来のモデル値**であり、
**`TargetValue` は読んでいない**——**「AWSのポリシーを再現した」とは言わない**。

cli_flag は `aws autoscaling {create-auto-scaling-group,put-scaling-policy} help` を
ローカル実行して照合（18個・全件一致）。
cdk_prop は `aws-cdk-lib.aws_autoscaling.AutoScalingGroup` 系。ASGのCDKは
**スケーリングをpropsではなくメソッド**（`scaleOnCpuUtilization()` 等）で表すので、
一対一にならない箇所が多い。そこは空欄＋noteにする。
"""

# IAM を指す行に共通の注記（docs/55 §8.2）。行ごとに写さず、ここから足す（写すと片方だけ古くなる）。
COMMON = (
    '⚠️ **2026-08-18 に 📦 から ✅ へ上げた**（docs/55 §8.2 段2）——⚠️ **📦 は編集できない**ので、**取り込んだ Role を手で指せなかった**。⚠️ **「シムに効かない」と「設定できない」は別**である（docs/54 §11 の `createOnly` と同じ判断）。⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**。⚠️ **🔨 にしない**（2026-08-18 レビュー指摘）——**🔨 は「実物では効くが、このシムがまだ見ていない」**であり、**権限を予測に入れる気は無い以上、将来の実装漏れとして登録するのは嘘**である。'
)

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # AutoScalingGroup — 台数の下限上限
    # =========================================================================
    # ---- ✅ モデル化: 実装と1対1で対応する ----
    "AutoScalingGroup.MinSize": ("✅", "✅", "minCapacity", "--min-size",
        "**`Elastic.min_units` と一致**。シムは `clamp(desired, min, max)` で使う。"
        "**正本の値がそのままシムの下限になる**（docs/43 段2・`iac_core::elastic`）——"
        "**取り込んだ `MinSize: 2` は 2 として効く**。"
        "**`MaxSize` と一組**で、片方でも読めなければ**範囲ぜんぶがカタログ既定へ戻る**"
        "（混ざった範囲はどのテンプレートにも実在しないため）。"
        "由来は建物インスペクタの PERFORMANCE 節に出る（`正本` / `カタログ既定`）"),
    "AutoScalingGroup.MaxSize": ("✅", "✅", "maxCapacity", "--max-size",
        "**`Elastic.max_units` と一致**。上限に張り付くと需要を捌けない＝図鑑の題材。"
        "**正本の値がそのままシムの上限になる**（docs/43 段2）。"
        "**`MinSize` と一組**（同上）。**`0..0` は表せない**ので"
        "カタログ既定へ戻す——シムの `Elastic` は `max_units > 0` が不変条件"),
    "AutoScalingGroup.TargetGroupARNs": ("✅", "✅", "", "--target-group-arns",
        "**振り分け先への登録＝ゲームの辺**（LB→ASG）。**部分対応**で、ALBの `Targets` と同じく"
        "接続先の指定に相当する部分だけ（ポート・AZは未表現）。"
        "CDKは `alb.addTargets()` / `asg` をターゲットに渡す形でpropsが無い"),
    "AutoScalingGroup.Tags": ("✅", "🔨", "", "--tags",
        "**コスト配分タグ**（docs/15）。CDKは Tags.of(...) を使う"),

    # ---- 📦 保持のみ ----
    "AutoScalingGroup.DesiredCapacity": ("✅", "✅", "desiredCapacity", "--desired-capacity",
        "**開始台数**（docs/43 段2で✅へ昇格。以前は「シムが持っていない」だった）。"
        "**数として読めて範囲内なら、その台数から始まる**。"
        "**未指定・参照式・範囲外のときは範囲の下限から始まり、その理由を画面に出す**——"
        "**丸めない**（`DesiredCapacity: 99` を上限へ寄せない）。"
        "**「正本の Desired を再現した」と表示するのは、読めて範囲内だったときだけ**である"),
    "AutoScalingGroup.DesiredCapacityType": ("📦", "➖", "", "--desired-capacity-type",
        "台数の単位（units/vcpu/memory-mib）。v1の単位は「ユニット数」固定"),
    "AutoScalingGroup.Cooldown": ("📦", "➖", "cooldown", "--default-cooldown",
        "**`Elastic.scale_per_min` の近似元のひとつ**だが同じものではない。"
        "実物は「スケール後この秒数は次を待つ」で、ゲームは「毎分±N台」に畳んでいる。"
        "bでスケール速度を実物寄りにするならここが対応先になる"),
    "AutoScalingGroup.DefaultInstanceWarmup": ("📦", "➖", "defaultInstanceWarmup", "--default-instance-warmup",
        "起動したインスタンスが計算に入るまでの待ち。**スケールのラグそのもの**で、"
        "`scale_per_min` が畳んでいるもう一方の要素。bで再評価"),
    "AutoScalingGroup.HealthCheckType": ("📦", "➖", "healthChecks", "--health-check-type",
        "EC2 / ELB。**ALBのヘルスチェック（✅）と組で意味を持つ**——ELBを選ばないとALB側の判定が効かない。"
        "bでヘルスチェックを実装するときに一緒に扱う"),
    "AutoScalingGroup.HealthCheckGracePeriod": ("📦", "➖", "healthCheckGracePeriod", "--health-check-grace-period",
        "起動直後にヘルスチェックを猶予する秒数。同上"),
    "AutoScalingGroup.LaunchTemplate": ("📦", "➖", "launchTemplate", "--launch-template",
        "起動テンプレートへの参照。**ゲームではvariantが実質これ**（インスタンスタイプを決める）"),
    "AutoScalingGroup.LaunchConfigurationName": ("📦", "➖", "", "--launch-configuration-name",
        "旧世代の起動設定。LaunchTemplateが後継"),
    "AutoScalingGroup.MixedInstancesPolicy": ("📦", "➖", "mixedInstancesPolicy", "--mixed-instances-policy",
        "複数インスタンスタイプ・スポットの混在。**v1の1ノード=1variant**では表せない"),
    "AutoScalingGroup.InstanceId": ("📦", "➖", "", "--instance-id",
        "既存インスタンスからASGを作る。移行操作であって構成ではない"),
    "AutoScalingGroup.AutoScalingGroupName": ("📦", "➖", "autoScalingGroupName", "--auto-scaling-group-name",
        "名前。ゲームのNodeIdが相当"),
    "AutoScalingGroup.AvailabilityZones": ("📦", "➖", "", "--availability-zones",
        "配置AZ。**v1の地理階層はリージョンまで**（AZは§11のVPC=島）"),
    "AutoScalingGroup.AvailabilityZoneIds": ("📦", "➖", "", "--availability-zone-ids", "同上"),
    "AutoScalingGroup.AvailabilityZoneDistribution": ("📦", "➖", "azCapacityDistributionStrategy", "--availability-zone-distribution",
        "AZ間の分散方針。同上"),
    "AutoScalingGroup.AvailabilityZoneImpairmentPolicy": ("📦", "➖", "availabilityZoneImpairmentPolicy", "--availability-zone-impairment-policy",
        "AZ障害時の振る舞い。**AZ障害は表現したい題材**だがv1にAZが無い"),
    "AutoScalingGroup.VPCZoneIdentifier": ("📦", "➖", "vpcSubnets", "--vpc-zone-identifier",
        "配置サブネット。VPC=島（§11）"),
    "AutoScalingGroup.PlacementGroup": ("📦", "➖", "", "--placement-group",
        "配置グループ（物理的な近接）。v1に物理配置の表現が無い"),
    "AutoScalingGroup.LoadBalancerNames": ("📦", "➖", "", "--load-balancer-names",
        "旧世代のCLB連携。TargetGroupARNsが後継"),
    "AutoScalingGroup.TrafficSources": ("📦", "➖", "", "--traffic-sources",
        "トラフィック元の一般形（ALB/NLB/VPC Lattice）。TargetGroupARNsの後継だがv1はALBのみ"),
    "AutoScalingGroup.TerminationPolicies": ("📦", "➖", "terminationPolicies", "--termination-policies",
        "縮退時にどれを落とすか。**v1のユニットは区別が無い**（同質なので選びようがない）"),
    "AutoScalingGroup.NewInstancesProtectedFromScaleIn": ("📦", "➖", "newInstancesProtectedFromScaleIn", "--new-instances-protected-from-scale-in",
        "新規インスタンスを縮退対象から外す。同上"),
    "AutoScalingGroup.MaxInstanceLifetime": ("📦", "➖", "maxInstanceLifetime", "--max-instance-lifetime",
        "インスタンスの最大寿命（定期入れ替え）。v1にインスタンスの個体差・寿命が無い"),
    "AutoScalingGroup.InstanceMaintenancePolicy": ("📦", "➖", "instanceMaintenancePolicy", "--instance-maintenance-policy",
        "入れ替え時に維持する台数の下限/上限。同上"),
    "AutoScalingGroup.InstanceLifecyclePolicy": ("📦", "➖", "", "",
        "インスタンスのライフサイクル方針。CLI/CDKに対応が見当たらない新しめの項目"),
    "AutoScalingGroup.LifecycleHookSpecificationList": ("📦", "➖", "", "--lifecycle-hook-specification-list",
        "起動/終了時のフック。v1に相当する表現が無い（`LifecycleHook` 型自体は対象外）"),
    "AutoScalingGroup.CapacityRebalance": ("📦", "➖", "capacityRebalance", "--capacity-rebalance",
        "スポット中断の予兆で入れ替える。v1にスポットが無い"),
    "AutoScalingGroup.CapacityReservationSpecification": ("📦", "➖", "", "--capacity-reservation-specification",
        "キャパシティ予約の利用方針。**ALBの `MinimumLoadBalancerCapacity` と同じ性格**（事前確保）だが、"
        "v1に予約の概念が無い"),
    "AutoScalingGroup.MetricsCollection": ("📦", "➖", "", "--metrics-collection",
        "CloudWatchへ送る集計値の指定。" + "⚠️ **2026-09-08 に据え置きと決めた**（docs/68 §2 ③④）——**CloudWatch は入れるが料金を入れない**ので、**昇格しても選ぶ理由が画面に出ない**。**メトリクスの粒度による警報遅延と、その料金をモデル化する段で再評価する**"),
    "AutoScalingGroup.NotificationConfigurations": ("📦", "➖", "notifications", "--notification-configurations",
        "スケール時の通知（SNS）。SNSはサービス追加候補（docs/14 §4）"),
    "AutoScalingGroup.ServiceLinkedRoleARN": ("✅", "➖", "", "--service-linked-role-arn",
        "ASGが使うサービスリンクロールのARN。⚠️ **省略すると AWS が自動で作る**ので、"
        "**印は出さない**（docs/55 §6.1 の `Optional`）。"
        + COMMON),
    "AutoScalingGroup.DeletionProtection": ("📦", "➖", "", "",
        "削除保護。RDS/ALBの `DeletionProtection` と同じ性格だが、"
        "**ASGでは文字列型で新しめ**でCLI/CDKに対応が見当たらない。bで揃えて判断する"),
    "AutoScalingGroup.Context": ("📦", "➖", "", "--context", "予約領域（AWS内部用）。設定項目としての意味が無い"),
    "AutoScalingGroup.SkipZonalShiftValidation": ("📦", "➖", "", "--skip-zonal-shift-validation",
        "ゾーンシフト検証の省略。更新操作の設定"),

    # =========================================================================
    # ScalingPolicy — スケーリング方針
    # =========================================================================
    "ScalingPolicy.TargetTrackingConfiguration": ("✅", "✅", "", "--target-tracking-configuration",
        "**`Elastic.target_util` の対応先**。**部分対応**——対応しているのは `TargetValue` 相当だけ。"
        "**単位が違うので変換が要る**: ゲームの `target_util` は **0.0..=1.0 の比率**、"
        "AWSの `TargetValue` は**選んだメトリクスの単位**で表す値（CPU利用率なら通常 %）。"
        "つまり `target_util: 0.70` → `TargetValue: 70.0`（CPU利用率メトリクスの場合）。"
        "さらに `PredefinedMetricSpecification`（どの指標を追うか）は**利用率固定で選べず**、"
        "`CustomizedMetricSpecification`（カスタムメトリクス）と `DisableScaleIn` は未表現。"
        "CDKは `scaleOnCpuUtilization()` などのメソッドで表すのでpropsが無い"),
    "ScalingPolicy.PolicyType": ("📦", "➖", "", "--policy-type",
        "TargetTracking / Step / Simple / PredictiveScaling。"
        "**v1はターゲット追跡の一種しか実装していないので選ばせない**"
        "（RDSの `Engine`・ALBの `Type` と同じ構図）。方式を増やすと決めた時点で✅へ昇格する"),
    "ScalingPolicy.StepAdjustments": ("📦", "➖", "", "--step-adjustments",
        "**ステップスケーリングは未実装**なので📦（2026-07-30ユーザー指示: 未実装なら📦が正確）"),
    "ScalingPolicy.AdjustmentType": ("📦", "➖", "", "--adjustment-type",
        "増減の単位（台数/割合）。ステップ/シンプル方式の設定で未実装"),
    "ScalingPolicy.ScalingAdjustment": ("📦", "➖", "", "--scaling-adjustment",
        "1回の増減量。同上（シンプルスケーリング）"),
    "ScalingPolicy.MinAdjustmentMagnitude": ("📦", "➖", "", "--min-adjustment-magnitude",
        "割合指定時の最小増減台数。同上"),
    "ScalingPolicy.MetricAggregationType": ("📦", "➖", "", "--metric-aggregation-type",
        "指標の集計方法（Average/Min/Max）。ステップ方式の設定で未実装"),
    "ScalingPolicy.PredictiveScalingConfiguration": ("📦", "➖", "", "--predictive-scaling-configuration",
        "**予測スケーリングは未実装**なので📦。**需要カーブが既知のゲームとは相性が良い題材**"
        "（先読みして先に増やす）なので、bの候補としてnoteに残す"),
    "ScalingPolicy.Cooldown": ("📦", "➖", "cooldown", "--cooldown",
        "ポリシー単位のクールダウン。`AutoScalingGroup.Cooldown` と同じく `scale_per_min` の近似元"),
    "ScalingPolicy.EstimatedInstanceWarmup": ("📦", "➖", "estimatedInstanceWarmup", "--estimated-instance-warmup",
        "起動待ち時間の見積り。**スケールのラグ**で、`scale_per_min` が畳んでいる要素のひとつ"),
    "ScalingPolicy.AutoScalingGroupName": ("📦", "➖", "autoScalingGroup", "--auto-scaling-group-name",
        "対象ASGへの参照。**ゲームでは同じノードの一部**なので構造としては持たないが、IaC書き出しに要る"),

    # =========================================================================
    # LaunchTemplate — 起動するインスタンスの設定
    # =========================================================================
    "LaunchTemplate.LaunchTemplateData": ("📦", "➖", "launchTemplateData", "--launch-template-data",
        "**起動設定の本体**（30項目: InstanceType / ImageId / SecurityGroups / BlockDeviceMappings / "
        "UserData / Placement / Monitoring 等）。**うち `InstanceType` はゲームのvariantが相当**する。"
        "ネスト型は1行として保持する方針（docs/15）なのでここでは展開しない——"
        "展開するならEC2の `Instance` と重複するので、**EC2側の判断を先に固めてから**再評価する"),
    "LaunchTemplate.LaunchTemplateName": ("📦", "➖", "launchTemplateName", "--launch-template-name",
        "テンプレート名。識別子"),
    "LaunchTemplate.VersionDescription": ("📦", "➖", "versionDescription", "--version-description",
        "バージョンの説明文。**テンプレートのバージョン管理はv1に無い**（変更は即時反映）"),
    "LaunchTemplate.TagSpecifications": ("📦", "➖", "tagSpecifications", "--tag-specifications",
        "起動するインスタンスへ付けるタグ。**ASG本体の `Tags`（✅）とは別物**——"
        "こちらは配下のインスタンス側に付く。タグ別内訳を実装するときに扱いを決める"),
    # ---- 非推奨（2026-07-31・deprecated の自動➖をやめたため判断が要る）----
    "AutoScalingGroup.NotificationConfiguration": ("📦", "➖", "", "",
        "**非推奨**（仕様側 deprecated。後継は `NotificationConfigurations`）。非推奨でも**設定はできる**ので、テンプレートに書いてあれば往復させる（docs/17 §4）"),
}

# 秘密の感度（docs/17 §6.1）。readOnly も含め全プロパティを明示する（理由は `__init__.py`）。
SENS: dict[str, str] = dict.fromkeys([
    "AdjustmentType",
    "Arn",
    "AutoScalingGroup.AutoScalingGroupName",
    "AutoScalingGroup.Cooldown",
    "AutoScalingGroupARN",
    "AvailabilityZoneDistribution",
    "AvailabilityZoneIds",
    "AvailabilityZoneImpairmentPolicy",
    "AvailabilityZones",
    "CapacityRebalance",
    "CapacityReservationSpecification",
    "Context",
    "DefaultInstanceWarmup",
    "DefaultVersionNumber",
    "DeletionProtection",
    "DesiredCapacity",
    "DesiredCapacityType",
    "EstimatedInstanceWarmup",
    "HealthCheckGracePeriod",
    "HealthCheckType",
    "InstanceId",
    "InstanceLifecyclePolicy",
    "InstanceMaintenancePolicy",
    "LatestVersionNumber",
    "LaunchConfigurationName",
    "LaunchTemplate",
    "LaunchTemplateId",
    "LaunchTemplateName",
    "LifecycleHookSpecificationList",
    "LoadBalancerNames",
    "MaxInstanceLifetime",
    "MaxSize",
    "MetricAggregationType",
    "MetricsCollection",
    "MinAdjustmentMagnitude",
    "MinSize",
    "MixedInstancesPolicy",
    "NewInstancesProtectedFromScaleIn",
    "NotificationConfiguration",
    "NotificationConfigurations",
    "PlacementGroup",
    "PolicyName",
    "PolicyType",
    "PredictiveScalingConfiguration",
    "ScalingAdjustment",
    "ScalingPolicy.AutoScalingGroupName",
    "ScalingPolicy.Cooldown",
    "ServiceLinkedRoleARN",
    "SkipZonalShiftValidation",
    "StepAdjustments",
    "TagSpecifications",
    "Tags",
    "TargetGroupARNs",
    "TargetTrackingConfiguration",
    "TerminationPolicies",
    "TrafficSources",
    "VPCZoneIdentifier",
    "VersionDescription",
], "normal") | {
    "LaunchTemplateData": "may-secret",
}

# パス単位の秘密（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}


# どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。型の末尾 -> 組の並び。
# 生スキーマの `required` には載らない（2026-11-16 に5型で確認）ので、人が書く判断である。
# 根拠: https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-autoscaling-autoscalinggroup.html（2026-11-16 確認）——LaunchTemplate を省くなら残り3つのどれか
REQUIRED_ANY: dict[str, list[tuple[str, ...]]] = {
    "AutoScalingGroup": [("LaunchTemplate", "MixedInstancesPolicy", "LaunchConfigurationName", "InstanceId")],
}
