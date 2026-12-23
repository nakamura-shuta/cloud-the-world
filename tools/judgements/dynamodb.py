"""DynamoDB（`AWS::DynamoDB::Table`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/51）

⚠️ **`Role::Database` にサービスが1つ（RDS）しか無かった。**
⚠️ **順位10（ElastiCache）で `Role::Cache` が2つになったが、あれは
「同じ Role が2つの位置に立つ」話**（入口／アプリ層）だった。
⚠️ **今回は位置は同じで、性質だけが違う**——**そこが試せていない。**

| | RDS | DynamoDB |
|---|---|---|
| 容量の決まり方 | **インスタンスの大きさ** | ⚠️ **確保した読み書きの単位**か**従量** |
| 課金 | **時間**（動かしている間ずっと） | ⚠️ **リクエスト**か**確保した容量** |

## ✅ にしたのは `BillingMode` **1件だけ**

⚠️ **variant を決めるのは `BillingMode`**（docs/51 §4.1 決定）——
`PAY_PER_REQUEST` → `on-demand` ／ `PROVISIONED` → `provisioned`。
⚠️ **`iac_core::plan` の `VariantShape::Lookup` で双方向に引く。**

### ⚠️ 確保容量（RCU/WCU）は ✅🔨

⚠️ **`ProvisionedThroughput` は「盤面の設計判断として意味を持つ」ので ✅**
（`rds.DBInstanceClass` や `elasticache.NumCacheNodes` と同じ形）が、
⚠️ **variant は `BillingMode` だけで決まる**ので**射影する経路が無い**——**effect は 🔨**。

⚠️ **RCU の数で variant を切る案は落とした**（docs/51 §4.1 案C）——
**実テンプレートの RCU は任意の数**なので、**宣言した字面以外が来ると variant が決まらない。**

## ⚠️ `KeySchema` は ✅ にしない

⚠️ **必須**（スキーマ実測）だが、⚠️ **シムに「キー設計」の概念が無い**。
⚠️ **実物では最重要の設計判断**（ホットパーティション）だが、
**このゲームの負荷モデルはノード単位**で、**キーの偏りを表せない。**
⚠️ **📦 で往復だけ守る**——**知らないふりをしない。**

## 📦 が多い理由

**バックアップ・暗号化・TTL・インサイト・ストリームは、シムに計測点が無い。**
⚠️ **持つが効かない**——**往復で落とさない**ために📦にしてある。

## ⚠️ Streams は 順位6a の題材（docs/51 §6）

`StreamSpecification` / `KinesisStreamSpecification` は**発火源になりうる**が、
⚠️ **既存 IaC のイベント設定を辺へ復元する話**（順位6a）と**混ぜない**。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化: 実装と1対1で対応する ----
    "BillingMode": (
        "✅", "✅", "billingMode", "--billing-mode",
        "⚠️ **variant の出どころ**（docs/51 §4.1）。`PAY_PER_REQUEST` → `on-demand` ／ "
        "`PROVISIONED` → `provisioned`。**課金の仕方と詰まり方の両方がここで変わる**——"
        "**従量は事実上詰まらず高い／確保は安いが超えると弾かれる**。"
        "⚠️ **`capacity_rps` は公開されていない**ので、ゲーム側のモデリング判断である（docs/16 §2）",
    ),
    "ProvisionedThroughput": (
        "✅", "🔨", "readCapacity/writeCapacity", "--provisioned-throughput",
        "**確保した読み書きの容量**（RCU/WCU）。**1 RCU ≒ 4KB の強整合読み取り1回/秒**・"
        "**1 WCU ≒ 1KB の書き込み1回/秒**。⚠️ **書きは読みの5倍の単価**"
        "（実測: 0.000742 / 0.0001484）。"
        "⚠️ **まだ効かない**——**variant は `BillingMode` だけで決まる**ので、"
        "**この数を `capacity_rps` へ写す経路が無い**（docs/51 §4.1 案C を落とした）",
    ),
    "OnDemandThroughput": (
        "✅", "🔨", "maxReadRequestUnits/maxWriteRequestUnits", "--on-demand-throughput",
        "⚠️ **従量の上限**（付けなければ無制限）。"
        "**「事実上詰まらない」という前提の唯一の例外**なので、"
        "**盤面の設計判断としては意味を持つ**。"
        "⚠️ **まだ効かない**——**シムは variant の `capacity_rps` しか見ない**",
    ),
    "TableClass": (
        "✅", "🔨", "tableClass", "--table-class",
        "**`STANDARD` / `STANDARD_INFREQUENT_ACCESS`**。⚠️ **単価が変わる**"
        "（実測: IA は読み書きとも約1.25倍・保管は安い）。"
        "⚠️ **まだ効かない**——**variant は `BillingMode` だけ**で、"
        "**カタログの単価は STANDARD のもの**である",
    ),
    # =========================================================================
    # ---- 📦 保持のみ: 往復では落とさないが、シムに計測点が無い ----
    "TableName": (
        "📦", "➖", "tableName", "--table-name",
        "**名前**。⚠️ **createOnly**（変えると作り直し）。**性能にも料金にも効かない**",
    ),
    "KeySchema": (
        "📦", "➖", "partitionKey/sortKey", "--key-schema",
        "⚠️ **必須**（スキーマ実測）。⚠️ **実物では最重要の設計判断**"
        "（偏るとホットパーティションで詰まる）だが、"
        "⚠️ **このゲームの負荷モデルはノード単位**で、**キーの偏りを表せない**。"
        "⚠️ **表せないものを ✅ にしない**——**📦 で往復だけ守る**",
    ),
    "AttributeDefinitions": (
        "📦", "➖", "attribute", "--attribute-definitions",
        "**キーに使う属性の型宣言**。`KeySchema` と対で必要。**シムに写す先が無い**",
    ),
    "GlobalSecondaryIndexes": (
        "📦", "🔨", "globalSecondaryIndexes", "--global-secondary-indexes",
        "⚠️ **GSI は独自の容量を持ち、実物では課金も増える**。"
        "⚠️ **1つのノードに複数の容量を持たせる形がシムに無い**ので、"
        "**いまは持つだけ**（docs/51 §6 で「やらないこと」に入れてある）",
    ),
    "LocalSecondaryIndexes": (
        "📦", "➖", "localSecondaryIndexes", "--local-secondary-indexes",
        "**LSI はテーブルの容量を共有する**（GSI と違い独自の容量を持たない）。"
        "⚠️ **createOnly**。**シムに写す先が無い**",
    ),
    "PointInTimeRecoverySpecification": (
        "📦", "➖", "pointInTimeRecovery", "--point-in-time-recovery-specification",
        "**継続的バックアップ**。⚠️ **保管に課金される**が、"
        "**シムはデータ量を持たない**ので写せない（S3 の保管と同じ構図）",
    ),
    "SSESpecification": (
        "📦", "➖", "encryption", "--sse-specification",
        "**保管時の暗号化**。**KMS を使うと鍵の利用料が別に掛かる**が、"
        "**シムに計測点が無い**。⚠️ **秘密そのものではない**（鍵の参照だけ）",
    ),
    "TimeToLiveSpecification": (
        "📦", "➖", "timeToLive", "--time-to-live-specification",
        "**期限切れ項目の自動削除**。⚠️ **削除ぶんは課金されない**のが実物の利点だが、"
        "**シムはデータ量を持たない**",
    ),
    "StreamSpecification": (
        "📦", "🔨", "stream", "--stream-specification",
        "⚠️ **変更ストリーム**——**発火源になりうる**（S3 → Lambda と同じ形）。"
        "⚠️ **順位6a の題材**（既存 IaC のイベント設定を辺へ復元する）なので、"
        "**この回では繋がない**（docs/51 §6）",
    ),
    "KinesisStreamSpecification": (
        "📦", "🔨", "kinesisStreamSpecification", "--kinesis-streaming-destination",
        "**Kinesis への変更配信**。⚠️ **Kinesis がカタログに無い**ので繋ぐ先が無い",
    ),
    "ContributorInsightsSpecification": (
        "📦", "➖", "contributorInsightsSpecification", "--contributor-insights-specification",
        "**アクセスの偏りを可視化する診断**。⚠️ **別料金**だが、"
        "**シムに計測点が無い**。⚠️ **2026-09-08 に対象外と決めた**（docs/68 §1.5.5）——"
        "**`AWS::CloudWatch::InsightRule` は v1 では扱わない管理用リソース**に分類した",
    ),
    "DeletionProtectionEnabled": (
        "📦", "➖", "deletionProtection", "--deletion-protection-enabled",
        "**誤削除の防止**。**運用の設定で、性能にも料金にも効かない**",
    ),
    "ResourcePolicy": (
        "📦", "➖", "resourcePolicy", "--resource-policy",
        "**リソースベースのポリシー**。⚠️ **権限はシムに無い**（IAM は docs/14 §4 段3）",
    ),
    "WarmThroughput": (
        "📦", "🔨", "warmThroughput", "--warm-throughput",
        "⚠️ **急な増加に備えて温めておく容量**。**実物では「詰まり方」に効く**が、"
        "⚠️ **シムに暖機の概念が無い**（Lambda の `cold_start_ms` は在るが、"
        "**あれは1回ぶんの遅延**で、容量の話ではない）",
    ),
    "ImportSourceSpecification": (
        "📦", "➖", "importSource", "--s3-bucket-source",
        "**S3 からの初期取り込み**。⚠️ **createOnly かつ writeOnly**——**作成時だけの指示**で、"
        "**定常の性能にも料金にも効かない**",
    ),
    "Tags": (
        "📦", "➖", "tags", "--tags",
        "**タグ**。**課金の内訳を分けるのに使われる**が、**シムの計算には効かない**",
    ),
}


# 感度（docs/17 §6）。DynamoDB に秘密の本文を持つ欄は無い——`SSESpecification` は鍵の参照、
# `ResourcePolicy` はポリシー文書。readOnly の `Arn` / `StreamArn` も表に要る（感度は行ごとに必ず1つ）。
SENS: dict[str, str] = dict.fromkeys([
    "Arn",
    "AttributeDefinitions",
    "BillingMode",
    "ContributorInsightsSpecification",
    "DeletionProtectionEnabled",
    "GlobalSecondaryIndexes",
    "ImportSourceSpecification",
    "KeySchema",
    "KinesisStreamSpecification",
    "LocalSecondaryIndexes",
    "OnDemandThroughput",
    "PointInTimeRecoverySpecification",
    "ProvisionedThroughput",
    "ResourcePolicy",
    "SSESpecification",
    "StreamArn",
    "StreamSpecification",
    "TableClass",
    "TableName",
    "Tags",
    "TimeToLiveSpecification",
    "WarmThroughput",
], "normal")

# パス単位の感度は無い——秘密の本文を持つ欄が無いため。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
