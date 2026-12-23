"""SNS（`AWS::SNS::*`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/57）

⚠️ **3つの文書が SNS を名指しで待っていた**——**台帳に1行も無いので、
`S3 の通知` の3本目（SNS 宛）が繋がらなかった**（`EVENT_HOPS` の doc・`judgements/s3.py`）。

⚠️ **`Role::EventRouter` の2つ目**（EventBridge に続く）——**同じ Role に2つ目が立つのは4度目**。

## ⚠️ EventBridge と配り先の決まり方が逆

| EventBridge | ⚠️ **規則が `Targets` に書く**（配る側が知っている） |
|---|---|
| ⚠️ **SNS** | ⚠️ **購読側が申し込む**——**トピックは誰が聞いているか書かなくてよい** |

⚠️ **だから `Subscription.TopicArn` が「参照の向き ≠ 流れの向き」になる**（docs/57 §4.1）。

## ⚠️ ✅ にしたのは6件

| CFn | 対応 | sim_effect |
|---|---|---|
| `Topic.FifoTopic` | ⚠️ **variant の出どころ**＋**接続の制約**（FIFO は SQS へしか配れない） | ⚠️ **🔨** |
| `Topic.Subscription` | ⚠️ **入れ子の配り先**——**これを読まないと「繋がっているのに線が出ない」** | ⚠️ **🔨** |
| `Topic.TopicName` | ⚠️ **FIFO は `.fifo` で終わる必要が在る**（診断で見る） | ⚠️ **➖** |
| `Subscription.TopicArn` | ⚠️ **どのトピックか**——**結合型の片割れ** | ⚠️ **🔨** |
| `Subscription.Endpoint` | ⚠️ **どこへ配るか**——**結合型のもう片方** | ⚠️ **🔨** |
| `Subscription.Protocol` | ⚠️ **宛先の型と照合する**——**`lambda` 以外で Lambda を指していたら辺にしない** | ⚠️ **🔨** |

⚠️ **6件とも 🔨 で、行き先は段2〜3**（docs/57 §7）——**IAM で「やる気の無い将来」を
登録したと指摘された形**（docs/55 §8.2）を繰り返さないため、**段の番号で書く**。

## ⚠️ `FilterPolicy` は 📦（**中身で分岐しない**）

⚠️ **同じ宛先への発火は、購読が何本あっても最大1倍**（docs/57 §4.4 の近似契約）——
⚠️ **`Events::Rule.Targets` とは逆**（あちらは設定の数だけ発火する）。
⚠️ **理由は「条件が付いているか」**——**`Targets` は無条件、購読は `FilterPolicy` を持てる**。

## ⚠️ 秘密の本文を持つ欄は無い

⚠️ **`PolicyDocument` は IAM のポリシー本文と同じ扱い**（docs/55 §7）——**`normal`**。
⚠️ **`KmsMasterKeyId` は鍵の識別子であって鍵ではない**。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化 ----
    "Topic.FifoTopic": (
        "✅", "🔨", "fifo", "--attributes FifoTopic=true",
        "⚠️ **variant の出どころ**（docs/57 §4.3）。⚠️ **createOnly**（後から変えられない＝別物）。"
        "⚠️ **接続の制約も持つ**——**FIFO トピックが盤面で配れるのは SQS だけ**"
        "（**Lambda を直接購読させる構成は実物では作れない**）。"
        "⚠️ **順序そのものはシムに無い**ので、**選べるが予測は変わらない**。段1・段3",
    ),
    "Topic.Subscription": (
        "✅", "🔨", "subscription", "（`Topic` の属性ではなく CFn 固有）",
        "⚠️ **トピックの中に書く配り先**（`Endpoint` と `Protocol` の2つだけ・実測）。"
        "⚠️ **別リソースの `Subscription` と2通りある**ので、**両方読まないと"
        "「繋がっているのに線が出ない」**（`Api.Target` で踏んだ形・docs/54 §3.1）。段2",
    ),
    "Topic.TopicName": (
        "✅", "➖", "topicName", "--name",
        "⚠️ **createOnly**。⚠️ **FIFO トピックは `.fifo` で終わる必要が在る**（公式）——"
        "**満たしていなければ診断で言う**（docs/57 §6）。"
        "⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**",
    ),
    "Subscription.TopicArn": (
        "✅", "🔨", "topic", "--topic-arn",
        "⚠️ **必須かつ createOnly**。⚠️ **どのトピックか**——**結合型の片割れ**（docs/57 §4.1）。"
        "⚠️ **参照の向きが流れと逆**（**購読側から指す**）ので、"
        "**`EventHop` の直接型では復元できない**。段2",
    ),
    "Subscription.Endpoint": (
        "✅", "🔨", "endpoint", "--notification-endpoint",
        "⚠️ **createOnly**。⚠️ **どこへ配るか**——**結合型のもう片方**。"
        "⚠️ **盤面の外を指すことが多い**（メール・HTTP・SMS）——"
        "**そのときは線にしないが、正本には残す**（docs/57 §4.2）。段2",
    ),
    "Subscription.Protocol": (
        "✅", "🔨", "protocol", "--protocol",
        "⚠️ **必須かつ createOnly**。⚠️ **宛先の型と照合する**（docs/57 §4.1）——"
        "**`lambda` 以外で Lambda を指していたら辺にしない**。"
        "⚠️ **照合しないと、実物では届かない線が盤面に出る**。段2",
    ),
    # =========================================================================
    # ---- 📦 保持のみ（Topic）----
    "Topic.DisplayName": (
        "📦", "➖", "displayName", "--attributes DisplayName=...",
        "**SMS の差出人名**。表示用",
    ),
    "Topic.KmsMasterKeyId": (
        "📦", "➖", "masterKey", "--attributes KmsMasterKeyId=...",
        "⚠️ **保管時の暗号化の鍵**。⚠️ **鍵そのものではなく識別子**なので `normal`。"
        "**シムに暗号化の概念が無い**",
    ),
    "Topic.DataProtectionPolicy": (
        "📦", "➖", "dataProtectionPolicy", "put-data-protection-policy",
        "⚠️ **本文の中の個人情報を見つけて隠す規則**。⚠️ **中身は読まない**（opaque 保持）——"
        "**シムに本文が無い**",
    ),
    "Topic.ContentBasedDeduplication": (
        "📦", "🔨", "contentBasedDeduplication", "--attributes ContentBasedDeduplication=true",
        "⚠️ **FIFO で本文から重複を判定する**。⚠️ **実物では配信数が減る**（＝料金に効く）が、"
        "**シムに本文も重複の概念も無い**",
    ),
    "Topic.ArchivePolicy": (
        "📦", "🔨", "archivePolicy", "--attributes ArchivePolicy=...",
        "⚠️ **FIFO で何日ぶん保持するか**。⚠️ **別料金**（保管量）だが、"
        "**シムに保存量の状態が無い**（S3 と同じ理由）",
    ),
    "Topic.FifoThroughputScope": (
        "📦", "🔨", "fifoThroughputScope", "--attributes FifoThroughputScope=...",
        "⚠️ **FIFO の上限をトピック単位で見るかメッセージグループ単位で見るか**。"
        "⚠️ **実物では捌ける量が変わる**が、**シムにメッセージグループが無い**",
    ),
    "Topic.SignatureVersion": (
        "📦", "➖", "signatureVersion", "--attributes SignatureVersion=...",
        "**署名の方式**（1 / 2）。**受け取る側が検証に使う**。**シムに署名が無い**",
    ),
    "Topic.TracingConfig": (
        "📦", "➖", "tracingConfig", "--attributes TracingConfig=...",
        "**X-Ray のトレースを通すか**。⚠️ **別料金**（X-Ray）だが、**シムに計測点が無い**",
    ),
    "Topic.DeliveryStatusLogging": (
        "📦", "➖", "loggingConfig", "--attributes ...FeedbackRoleArn=...",
        "**配信の成否をログへ出す**。⚠️ **別料金**（CloudWatch Logs）だが、"
        "**シムに計測点が無い**（API Gateway の `AccessLogSettings` と同じ扱い）",
    ),
    "Topic.Tags": ("📦", "➖", "tags", "--tags", "**タグ**。課金の内訳を分けるが、計算には効かない"),
    # ---- 📦 保持のみ（Subscription）----
    "Subscription.FilterPolicy": (
        "📦", "🔨", "filterPolicy", "--attributes FilterPolicy=...",
        "⚠️ **購読ごとの絞り込み**——**同じトピックでも購読ごとに違う**。"
        "⚠️ **中身では分岐しない**（docs/57 §4.4）——**1行の要約だけ出す**。"
        "⚠️ **同じ宛先への発火は、購読が何本あっても最大1倍**（**保守的な近似**）——"
        "**`Events::Rule.Targets` とは逆の判断**で、**理由は「条件が付いているか」**",
    ),
    "Subscription.FilterPolicyScope": (
        "📦", "🔨", "filterPolicyScope", "--attributes FilterPolicyScope=...",
        "⚠️ **属性で絞るか本文で絞るか**。⚠️ **本文で絞るとスキャン料金が別に掛かる**が、"
        "**シムに本文が無い**",
    ),
    "Subscription.RawMessageDelivery": (
        "📦", "➖", "rawMessageDelivery", "--attributes RawMessageDelivery=true",
        "**SNS の封筒を外して中身だけ渡すか**。**シムに本文が無い**",
    ),
    "Subscription.DeliveryPolicy": (
        "📦", "🔨", "deliveryPolicy", "--attributes DeliveryPolicy=...",
        "⚠️ **HTTP 宛の再試行の仕方**。⚠️ **実物では配信数が増える**（＝料金に効く）が、"
        "**シムに失敗と再試行が無い**",
    ),
    "Subscription.RedrivePolicy": (
        "📦", "🔨", "deadLetterQueue", "--attributes RedrivePolicy=...",
        "⚠️ **配れなかったものの行き先**（SQS）。⚠️ **実物では溜まるし料金も付く**が、"
        "**シムに「失敗した要求の行き先」が無い**（EventBridge の `DeadLetterConfig` と同じ）",
    ),
    "Subscription.ReplayPolicy": (
        "📦", "🔨", "replayPolicy", "--attributes ReplayPolicy=...",
        "⚠️ **保管したものを流し直す**。⚠️ **シムに時間の巻き戻しが無い**"
        "（docs/56 の `Archive` と同じ）",
    ),
    "Subscription.SubscriptionRoleArn": (
        "📦", "➖", "subscriptionRoleArn", "--attributes SubscriptionRoleArn=...",
        "⚠️ **Firehose 宛のときだけ要る IAM ロール**。⚠️ **ARN であって鍵ではない**。"
        "**権限はシムに無い**（docs/55）",
    ),
    "Subscription.Region": (
        "📦", "➖", "region", "（CFn 固有）",
        "⚠️ **トピックが別リージョンに在るときに書く**。⚠️ **writeOnly**（読み出せない）。"
        "**盤面の地域はノードが持つ**（docs/07 §10）",
    ),
    # ---- 📦 保持のみ（TopicPolicy）----
    "TopicPolicy.PolicyDocument": (
        "📦", "➖", "policyDocument", "--attributes Policy=...",
        "⚠️ **誰が publish してよいか**（リソースベースポリシー）。"
        "⚠️ **IAM のポリシー本文と同じく opaque 保持**（docs/55 §7）——**中身は解釈しない**。"
        "⚠️ **ARN とアカウントIDが入るが `normal`**（**伏せると往復が壊れる**）",
    ),
    "TopicPolicy.Topics": (
        "📦", "🔨", "topics", "--topic-arn",
        "⚠️ **どのトピックに付けるか**（**複数に付けられる**）。"
        "⚠️ **建物にはならない**（IAM のポリシーと同じ扱い）が、**関連としては辿れる**",
    ),
}

# 感度（docs/17 §6）。秘密の本文を持つ欄は無い——`PolicyDocument` はポリシー本文（ARN・
# アカウントIDは正本の一部）、`KmsMasterKeyId` は鍵の識別子であって鍵ではない。
SENS: dict[str, str] = dict.fromkeys([
    "Topic.ArchivePolicy", "Topic.ContentBasedDeduplication", "Topic.DataProtectionPolicy",
    "Topic.DeliveryStatusLogging", "Topic.DisplayName", "Topic.FifoThroughputScope",
    "Topic.FifoTopic", "Topic.KmsMasterKeyId", "Topic.SignatureVersion", "Topic.Subscription",
    "Topic.Tags", "Topic.TopicArn", "Topic.TopicName", "Topic.TracingConfig",
    "Subscription.Arn", "Subscription.DeliveryPolicy", "Subscription.Endpoint",
    "Subscription.FilterPolicy", "Subscription.FilterPolicyScope", "Subscription.Protocol",
    "Subscription.RawMessageDelivery", "Subscription.RedrivePolicy", "Subscription.Region",
    "Subscription.ReplayPolicy", "Subscription.SubscriptionRoleArn", "Subscription.TopicArn",
    "TopicPolicy.Id", "TopicPolicy.PolicyDocument", "TopicPolicy.Topics",
], "normal")

# パス単位の感度は無い——秘密の本文を持つ欄が無いため。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
