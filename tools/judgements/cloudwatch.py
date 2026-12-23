"""CloudWatch（`AWS::CloudWatch::Alarm`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/68）

⚠️ **9つの `Role` に「見張るもの」が1つも無かった**——
**10 個目の `Role::Observability` は段3 で入れてある**（docs/68 §2 ②）。

⚠️ **置くと起きること（①）は「案え」に狭く定義してある**（docs/68 §2 ①）:
**盤面が `CauseKind` ごと・リージョンごとに発行する、`Dimensions` なしの固定
カスタムメトリクスを Alarm が監視し、`OK → ALARM` の遷移1回につき出来事を1つ出す。**
**その出来事を `Alarm → EventBridge → Lambda` で受ける。**

## ⚠️ この型は 🔨 が多い（**理由を先に書く**）

⚠️ **実物の Alarm は「しきい値をどう評価するか」の設定でできている**
（`Threshold` / `Period` / `EvaluationPeriods` / `Statistic` …）。
⛔ **このシムに「しきい値」という概念が無い**——**原因は出ているか出ていないかの2値**で、
**`alarm::CauseKind` がそう作られている**（docs/68 §2 ① 論点1）。

⚠️ **だからこれらは `➖` にできない**——**`➖` は「実物でも性能・料金に影響しない」**の意味で、
⛔ **`Threshold` は実物では確実に効く**（いつ鳴るかが変わる）。**`➖` と書くのは嘘である。**

✅ **`🔨` にして「実物では効くが、このシムはまだ見ていない」と言い切る**——
**API Gateway の3件（`ProtocolType` / `IntegrationUri` / `DefaultRouteSettings`）を
「選べるが、予測は変わらない」と言い切ったのと同じ形**である（docs/54）。

⚠️ **行き先は2つ**（docs/68 に記録済み。**空手形にしない**）:

| 行 | 🔨 を外す段 |
|---|---|
| `MetricName` | ⚠️ **段4**（**どの `CauseKind` を見張るかが盤面の判断になる**） |
| `ActionsEnabled` | ⚠️ **段4**（**`false` なら出来事を出さない**——`Rule.State: DISABLED` と同じ形） |
| `Period` / `EvaluationPeriods` / `DatapointsToAlarm` / `EvaluationInterval` | ⚠️ **メトリクスの粒度による警報遅延をモデル化する段**（docs/68 §2 ④） |
| `Dimensions` | ⚠️ **`Dimensions` 対応の回**（docs/68 §2 ① 案B——**ノード単位の監視**） |
| `AlarmActions` / `OKActions` / `InsufficientDataActions` | ⛔ **外す段は無い**（下記） |
| その他 | ⛔ **外す段は無い**（下記） |

## ⚠️ `AlarmActions` は「有効だが、このシミュレーションの対象外の経路」

⚠️ **実物の Alarm は2つの出口を持つ**（docs/68 §1.5.6）:
**直接経路（`AlarmActions` → Lambda / SNS）**と、
**EventBridge 経路（状態変化が自動配信され、規則が受ける）**。

✅ **案えが採ったのは EventBridge 経路**である。
⛔ **`AlarmActions` を「受け手なし」とは言わない**——**有効な CFn であり、実物では届く**。
✅ **無損失で保持し、診断は `Info` で「保持するがシムには反映しない」と言う**
（docs/68 §2 ⑦）。⚠️ **だから `sim_effect` は `🔨`**——**実物では効くが、こちらが見ていない**。

## ⛔ 料金は入れない（docs/68 §2 ③）

⚠️ **実物の CloudWatch 料金はアラーム/月・カスタムメトリクス/月・API 要求・
ログ取り込み GB の別立て**だが、⛔ **`BillingMeter` の7つでは1つも表せない**。
✅ **カタログは `rate_usd: 0.0` の明細を1本だけ持つ**
（`assets/catalog-provenance.md#aws-cloudwatch-alarm-alarms`）。
⚠️ **この型のどのプロパティも料金には効かない**——**料金は「置いたかどうか」で決まる**。
"""

# この型は1つだけなので、キーは修飾なしのプロパティ名で書く（`dynamodb` と同じ）。
J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ 盤面の判断になるもの（①がここに載る）
    # =========================================================================
    "MetricName": (
        "✅", "🔨", "metricName", "--metric-name",
        "⚠️ **何を見張るか**——**①の中核**（docs/68 §2 ① 論点1）。"
        "⚠️ **盤面が `CauseKind` ごと・リージョンごとに発行する固定カスタムメトリクス**を指す"
        "（**門・枠・timeout・過負荷・キュー滞留の5つ**）。"
        "⚠️ **`✅` にしたのは、これがプレイヤーの選ぶ設計判断だから**——"
        "⛔ **`📦` では編集できない**（`Editability::HeldOnly`）ので、"
        "**どの原因を見張るか選べなくなる**（Bedrock の `InferenceProfileName` で1度間違えた形）。"
        "⚠️ **`sim_effect` は 🔨**——**段4 で効かせる**",
    ),
    "ActionsEnabled": (
        "📦", "🔨", "actionsEnabled", "--actions-enabled",
        "⚠️ **アクションを出すかどうか**。⚠️ **`false` なら状態は変わるが何も起こさない**。"
        "⚠️ **EventBridge の `Rule.State: DISABLED` と同じ形**（docs/56）——"
        "**線を残して流量だけ 0** にする。⚠️ **段4 で効かせる**",
    ),

    # =========================================================================
    # しきい値の評価（このシムに「しきい値」の概念が無い）
    # =========================================================================
    "Threshold": (
        "📦", "🔨", "threshold", "--threshold",
        "⚠️ **しきい値そのもの**。⛔ **このシムに「しきい値」が無い**——"
        "**原因は出ているか出ていないかの2値**（`alarm::CauseKind`）である。"
        "⛔ **`➖` にしない**——**実物では確実に効く**（いつ鳴るかが変わる）",
    ),
    "ComparisonOperator": (
        "📦", "🔨", "comparisonOperator", "--comparison-operator",
        "⚠️ **しきい値の向き**（`GreaterThanThreshold` 等）。**`Threshold` と対**である",
    ),
    "Period": (
        "📦", "🔨", "period", "--period",
        "⚠️ **評価の粒度（秒）**。⚠️ **このシムの 1 tick ＝ 1分**なので、"
        "**基本5分／詳細1分の違いは「警報が何 tick 遅れるか」として表せる**。"
        "⛔ **いまは表していない**——📝 **料金と同じ段で再評価する**（docs/68 §2 ④）"
        "（**料金が無いと「常に細かいほうが得」で選択にならない**）",
    ),
    "EvaluationPeriods": (
        "📦", "🔨", "evaluationPeriods", "--evaluation-periods",
        "⚠️ **何期間ぶんで判定するか**。**`Period` と同じ段で再評価する**（docs/68 §2 ④）",
    ),
    "DatapointsToAlarm": (
        "📦", "🔨", "datapointsToAlarm", "--datapoints-to-alarm",
        "⚠️ **N 期間のうち M 個で鳴らす**（M-out-of-N）。**`Period` と同じ段**（docs/68 §2 ④）",
    ),
    "EvaluationInterval": (
        "📦", "🔨", "", "--evaluation-interval",
        "⚠️ **評価の間隔**。**`Period` と同じ段**（docs/68 §2 ④）",
    ),
    "TreatMissingData": (
        "📦", "🔨", "treatMissingData", "--treat-missing-data",
        "⚠️ **データが無い期間をどう扱うか**（`notBreaching` 等）。"
        "⛔ **このシムに「データが無い」が無い**——**毎 tick 必ず値が出る**",
    ),
    "EvaluationWindow": (
        "📦", "🔨", "", "--evaluation-window",
        "⚠️ **評価する時間帯の指定**（入れ子）。⛔ **シムに時刻帯の概念が無い**",
    ),
    "EvaluationCriteria": (
        "📦", "🔨", "", "--evaluation-criteria",
        "⚠️ **評価の条件**（入れ子）。**`Threshold` 系と同じ扱い**",
    ),
    "WarmUpConfiguration": (
        "📦", "🔨", "", "--warm-up-configuration",
        "⚠️ **評価を始めるまでの助走**（入れ子）。⛔ **シムに助走の概念が無い**",
    ),

    # =========================================================================
    # どのメトリクスを見るか（①では固定なので選ばせない）
    # =========================================================================
    "Namespace": (
        "📦", "🔨", "namespace", "--namespace",
        "⚠️ **メトリクスの名前空間**。⚠️ **①では盤面が出す固定のカスタムメトリクス**なので、"
        "**選ばせない**（docs/68 §2 ① 論点1）",
    ),
    "Dimensions": (
        "📦", "🔨", "dimensions", "--dimensions",
        "⚠️ **どのリソースのメトリクスか**。⛔ **①は「`Dimensions` なし」と決めた**"
        "（docs/68 §2 ① 論点1）——**1台 = 1リージョン内の1つの警報原因**である。"
        "📝 **ノード単位の監視は `Dimensions` 対応の回へ**（同 §2 ① 案B）",
    ),
    "Statistic": (
        "📦", "🔨", "statistic", "--statistic",
        "⚠️ **集計方法**（`Sum` / `Average` 等）。⛔ **シムに集計の選択肢が無い**",
    ),
    "ExtendedStatistic": (
        "📦", "🔨", "extendedStatistic", "--extended-statistic",
        "⚠️ **パーセンタイル指定**（`p95` 等）。⛔ **`Statistic` と同じ理由**。"
        "⚠️ **シムの p95 とは別物**——**あちらは応答時間**で、こちらは**任意メトリクスの分位**",
    ),
    "EvaluateLowSampleCountPercentile": (
        "📦", "🔨", "evaluateLowSampleCountPercentile", "--evaluate-low-sample-count-percentile",
        "⚠️ **標本が少ないときに分位で判定するか**。**`ExtendedStatistic` と対**である",
    ),
    "Unit": (
        "📦", "🔨", "unit", "--unit",
        "⚠️ **メトリクスの単位**。⛔ **固定カスタムメトリクスなので選ばせない**",
    ),
    "Metrics": (
        "📦", "🔨", "metrics", "--metrics",
        "⚠️ **数式・複数メトリクスの合成**（`MetricDataQuery` の配列）。"
        "⛔ **メトリクスの汎用モデルは対象外**（docs/68 §3——**案い を採らなかった**）",
    ),
    "ThresholdMetricId": (
        "📦", "🔨", "thresholdMetricId", "--threshold-metric-id",
        "⚠️ **異常検知の band を指す**（`AWS::CloudWatch::AnomalyDetector` の結果）。"
        "⛔ **`AnomalyDetector` は v1 で扱わない**（docs/68 §1.5.2 の棚B）",
    ),

    # =========================================================================
    # 出口（直接経路。EventBridge 経路とは別）
    # =========================================================================
    "AlarmActions": (
        "📦", "🔨", "alarmActions", "--alarm-actions",
        "⚠️ **ALARM になったときの直接の宛先**（Lambda / SNS / ASG ポリシー / EC2 アクション）。"
        "⛔ **案えが採ったのは EventBridge 経路**なので、**このシムはここを読まない**"
        "（docs/68 §1.5.6・§2 ① 論点3）。"
        "⛔ **「受け手なし」とは言わない**——**有効な CFn であり、実物では届く**。"
        "✅ **無損失で保持し、診断は `Info` で「保持するがシムには反映しない」と言う**（同 §2 ⑦）",
    ),
    "OKActions": (
        "📦", "🔨", "okActions", "--ok-actions",
        "⚠️ **OK へ戻ったときの宛先**。**`AlarmActions` と同じ扱い**（直接経路）",
    ),
    "InsufficientDataActions": (
        "📦", "🔨", "insufficientDataActions", "--insufficient-data-actions",
        "⚠️ **データ不足のときの宛先**。**`AlarmActions` と同じ扱い**（直接経路）。"
        "⛔ **`INSUFFICIENT_DATA` はシムに現れない**（**毎 tick 必ず値が出る**）",
    ),

    # =========================================================================
    # 識別と説明（実物でも性能・料金に影響しない）
    # =========================================================================
    "AlarmName": (
        "📦", "➖", "alarmName", "--alarm-name",
        "⚠️ **アラームの名前**（`createOnly`——**変えると作り直しになる**）。"
        "⚠️ **盤面の呼び名は論理 ID から組む**（`naming::building`）ので、**ここは正本の値**である",
    ),
    "AlarmDescription": (
        "📦", "➖", "alarmDescription", "--alarm-description",
        "⚠️ **人向けの説明**。**性能にも料金にも影響しない**",
    ),
    "Tags": (
        "📦", "🔨", "tags", "--tags",
        "⚠️ **コスト配分タグ**（全サービス共通の扱い）",
    ),
}

# 感度（docs/17 §6）。秘密の本文を持つ欄は無い——`AlarmActions` 等は宛先の ARN（参照）。
# `Arn` は readOnly（生成器が 📥 を振る）だが、感度は全プロパティに要る。
SENS: dict[str, str] = dict.fromkeys([
    "ActionsEnabled", "AlarmActions", "AlarmDescription", "AlarmName", "Arn",
    "ComparisonOperator", "DatapointsToAlarm", "Dimensions",
    "EvaluateLowSampleCountPercentile", "EvaluationCriteria", "EvaluationInterval",
    "EvaluationPeriods", "EvaluationWindow", "ExtendedStatistic",
    "InsufficientDataActions", "MetricName", "Metrics", "Namespace", "OKActions",
    "Period", "Statistic", "Tags", "Threshold", "ThresholdMetricId",
    "TreatMissingData", "Unit", "WarmUpConfiguration",
], "normal")

# パス単位の感度は無い——秘密の本文を持つ欄が無いため。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
