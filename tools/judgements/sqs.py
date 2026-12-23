"""SQS（`AWS::SQS::Queue`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## SQSでシムに効いているのは容量だけ——しかもCFnに対応プロパティが無い

`catalog.ron` の variant は `standard`（`capacity_rps: 100000`）1つ。
シムが持つのは**容量と滞留（`backlog`）**で、それを決める `capacity_rps` に
**対応するCFnプロパティは存在しない**——標準キューのスループットは
**「非常に高く、ほぼ無制限」でAWSが管理する**（docs/16 §11.2 で確認済み）。

つまり **SQSの✅は `Tags` だけ**になる。これは実態どおりで、
「シムに効いている項目が少ない」ことがそのまま出ている。

## `FifoQueue` の扱い（A-4の焦点）

**標準キューとFIFOキューは別物**（順序保証・重複排除・スループット上限）。
2026-07-31にユーザーが「**選択肢として重要**」と挙げた項目。

**📦にした**——v1のQueue Roleは**標準キュー相当のみ**で、FIFOを選ばせるには
①順序 ②重複排除 ③300 TPS（バッチ込み3000）の上限、という**別の挙動**が要る。
ALBの `Type`（application/network/gateway）・RDSの `Engine` と同じ構図で、
**効かせると決めた時点で✅へ昇格**する。

**📦の正確な意味は「Bで保持・詳細UIに出せるようにする対象」**であって、
**現時点でゲーム内設定が実装済みという意味ではない**（2026-07-31レビュー指摘）。
✅との差は「盤面の設計判断として前面に出すか」で、どちらもBで器を作る対象。

**Bでは依存制約を検証できる必要がある**（docs/15「Bが満たすべき制約」）——
FIFO専用プロパティは `FifoQueue=true` のときだけ有効・キュー名は `.fifo` 必須・
関連設定を単独で有効にしない。**プロパティ単位の型だけでは足りない**。

cli_flag は `aws sqs create-queue help` をローカル実行して照合した（埋めた2件すべて実在）。
**CLIは属性を `--attributes` にマップで渡す形**なのでプロパティ単位のフラグが無く、
ほとんどの行は空欄になる（CloudFrontの `--distribution-config` と同じ事情）。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ モデル化
    # =========================================================================
    "Tags": ("✅", "🔨", "", "--tags",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う。"
        "**SQSで✅はこれだけ**——容量（`capacity_rps`）に対応するCFnプロパティが存在しないため"),

    # =========================================================================
    # 📦 保持のみ — 実物では効くが未実装（sim_effect = 🔨）
    # =========================================================================
    "FifoQueue": ("📦", "🔨", "fifo", "",
        "**標準キューかFIFOキューか**（2026-07-31ユーザーが選択肢として指摘）。"
        "実物では**まったく別物**——①順序保証 ②重複排除 ③スループット上限"
        "（FIFOは300 TPS・バッチ込み3000。標準は**ほぼ無制限**）。"
        "v1のQueue Roleは**標準キュー相当のみ**なので📦。"
        "**効かせると決めた時点で✅へ昇格**（ALBの `Type`・RDSの `Engine` と同じ構図）。"
        "`createOnly`——後から切り替えられない"),
    "ContentBasedDeduplication": ("📦", "🔨", "contentBasedDeduplication", "",
        "**FIFO専用**。本文のハッシュで重複を排除する。`FifoQueue` とセットで、"
        "重複排除の概念がv1に無い"),
    "DeduplicationScope": ("📦", "🔨", "deduplicationScope", "",
        "**FIFO専用**。重複排除の単位（キュー全体 / メッセージグループ）。"
        "`FifoThroughputLimit` と組で**実効スループットが変わる**"),
    "FifoThroughputLimit": ("📦", "🔨", "fifoThroughputLimit", "",
        "**FIFO専用**。グループ単位の高スループットを使うか。"
        "**実物ではスループット上限が10倍変わる**（perQueue / perMessageGroupId）"),
    "MessageRetentionPeriod": ("📦", "🔨", "retentionPeriod", "",
        "**保持期間**（既定4日・最大14日）。docs/16 の `QueueQuota.retention` が受け皿だが、"
        "**シムに期限切れの概念が無い**（`backlog` は溜まるだけで消えない）。"
        "実物では溢れる前に古いメッセージが消える"),
    "VisibilityTimeout": ("📦", "🔨", "visibilityTimeout", "",
        "**可視性タイムアウト**。処理中のメッセージを他のワーカーから隠す時間で、"
        "**短すぎると二重処理・長すぎると再処理が遅れる**。"
        "v1にメッセージ単位の状態が無い（`backlog` は数だけ）"),
    "DelaySeconds": ("📦", "🔨", "deliveryDelay", "",
        "**遅延キュー**。投入から見えるまでの待ち時間で、実物では滞留の形が変わる"),
    "ReceiveMessageWaitTimeSeconds": ("📦", "🔨", "receiveMessageWaitTime", "",
        "**ロングポーリング**。0だとショートポーリングになり、**空の受信リクエストが増えて料金が上がる**"
        "——SQSはリクエスト数課金なので実物では効く。v1は受信をリクエストとして数えていない"),
    "MaximumMessageSize": ("📦", "🔨", "maxMessageSizeBytes", "",
        "最大メッセージサイズ（既定256KB）。**実物では64KB単位でリクエスト数が増える**ので料金に効く。"
        "v1にメッセージのサイズという概念が無い"),
    "RedrivePolicy": ("📦", "🔨", "deadLetterQueue", "",
        "**DLQへの退避条件**（`maxReceiveCount` と送り先の参照）。"
        "**失敗とリトライはイベント駆動の要点**（docs/14「イベント駆動の接続」）だが、"
        "v1に失敗・再試行の概念が無い"),

    # =========================================================================
    # 📦 保持のみ — シムに概念が無い
    # =========================================================================
    "RedriveAllowPolicy": ("📦", "➖", "redriveAllowPolicy", "",
        "**このキューをDLQとして使えるソース**の制限。DLQ運用の細部"),
    "QueueName": ("📦", "➖", "queueName", "--queue-name",
        "キュー名。ゲームのNodeIdが相当（docs/15の線引きで識別子は📦）。"
        "**FIFOでは `.fifo` 接尾辞が必須**という制約がある"),
    "KmsMasterKeyId": ("📦", "➖", "encryptionMasterKey", "",
        "暗号化に使うKMS鍵の**参照**。**参照であって秘密の本文ではない**（docs/15の線引き）"),
    "KmsDataKeyReusePeriodSeconds": ("📦", "➖", "dataKeyReuse", "",
        "データキーの再利用期間。**短いほどKMS呼び出しが増える**が、KMSはv1に無い"),
    "SqsManagedSseEnabled": ("📦", "➖", "encryption", "",
        "SQS管理の暗号化（SSE-SQS）。KMSを使わない簡易版で、追加料金なし"),
}


# 秘密の感度（docs/17 §6.1）。全プロパティを明示する。スキーマ走査（Secret|Password|
# Credential|PrivateKey|Passphrase）で秘密の本文に分類できる葉は無かった——
# `KmsMasterKeyId` は鍵の参照。
SENS: dict[str, str] = dict.fromkeys([
    "Arn",
    "ContentBasedDeduplication",
    "DeduplicationScope",
    "DelaySeconds",
    "FifoQueue",
    "FifoThroughputLimit",
    "KmsDataKeyReusePeriodSeconds",
    "KmsMasterKeyId",
    "MaximumMessageSize",
    "MessageRetentionPeriod",
    "QueueName",
    "QueueUrl",
    "ReceiveMessageWaitTimeSeconds",
    "RedriveAllowPolicy",
    "RedrivePolicy",
    "SqsManagedSseEnabled",
    "Tags",
    "VisibilityTimeout",
], "normal")


# パス単位の感度（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
