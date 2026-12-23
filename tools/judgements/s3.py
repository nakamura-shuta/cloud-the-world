"""S3（`AWS::S3::Bucket`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## S3でシムに効いているのは容量だけ——SQSと同じ構図

`catalog.ron` の variant は `standard`（`capacity_rps: 800`）1つで、課金は
`get-requests`（`PerRequest` / `OriginRequest`）のみ。**保存量の課金も無い**
（docs/14 に「DBの従量課金が無い」と同じ穴が S3 にもある）。

`capacity_rps` に対応するCFnプロパティは無い——S3のリクエストレートは
**「少なくとも達成可能な、プレフィックス単位の目安」**（5,500 GET / 3,500 PUT。
docs/16 §11.2 で確認済み）で、設定できるものではない。

## `NotificationConfiguration` の扱い（A-4の焦点）

**S3はイベント駆動でSQS/Lambda/SNSを起動できる**（2026-07-31ユーザーメモ）。
これは docs/14 に登録した「**イベント駆動の接続**」——07 §11 が分けた
「需要駆動＝辺 / 時刻駆動＝ジョブ」の**どちらでもない第3の種類**。

**📦にした**——**辺の器そのものが無い**（発火の単位・非同期であること・失敗と
リトライ・`EdgeSpec` と同じ器にするか、が全部未決）。決まった時点で✅へ昇格する。
CloudFrontの `Origins` を✅にしたのは**既存の辺に対応するから**で、
こちらは**まだ存在しない辺**なので扱いが違う。

## `PublicAccessBlockConfiguration` は✅

**「意図せず public に晒されている」は §11 のセキュリティ可視化の中核**で、
RDSの `PubliclyAccessible`・ALBの `Scheme` を✅にしたのと同じ理由。
S3では**バケットの公開が事故の代表例**なので、ここは前面に出す。

cli_flag は `aws s3api {create-bucket,put-bucket-acl,put-bucket-tagging} help` をローカル実行して照合した
（埋めた3件すべて実在）。**設定の大半は `put-bucket-*` の個別コマンド**で、
CFnの1プロパティ＝CLIの1コマンドになるため、多くの行は空欄になる。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ モデル化
    # =========================================================================
    "PublicAccessBlockConfiguration": ("✅", "🔨", "blockPublicAccess", "",
        "**バケットを公開させない4つのスイッチ**（`BlockPublicAcls` 等）。"
        "**「意図せず public に晒されている」は §11 のセキュリティ可視化の中核**で、"
        "S3では**これが事故の代表例**。RDSの `PubliclyAccessible`・ALBの `Scheme` と同じ扱い。"
        "門（`gate_open`）はノード単位の2値なので、**4スイッチの粒度は未表現**"),
    "Tags": ("✅", "🔨", "", "--tagging",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う"),

    # =========================================================================
    # 📦 保持のみ — 実物では効くが未実装（sim_effect = 🔨）
    # =========================================================================
    "NotificationConfiguration": ("📦", "🔨", "", "",
        "**イベント通知の送り先**（SQS / Lambda / SNS / EventBridge）。"
        "**S3をイベント駆動の起点にする仕組み**（2026-07-31ユーザーメモ）で、"
        "docs/14「イベント駆動の接続」に登録済み——07 §11 が分けた"
        "「需要駆動＝辺 / 時刻駆動＝ジョブ」の**どちらでもない第3の種類**。"
        "**辺の器そのものが無い**ので📦（発火の単位・非同期であること・失敗とリトライが未決）。"
        "CloudFrontの `Origins` を✅にしたのは**既存の辺に対応するから**で、"
        "こちらは**まだ存在しない辺**。決まった時点で✅へ昇格する"),
    "LifecycleConfiguration": ("📦", "🔨", "lifecycleRules", "",
        "**ストレージクラスの移行と失効**（30日でIA、90日でGlacier、365日で削除…）。"
        "**実物では保存料が桁で変わる**ので料金に大きく効くが、"
        "**v1に保存量の課金が無い**（`get-requests` だけ）。"
        "ここを効かせるなら、まず保存量メーターを足す必要がある"),
    "IntelligentTieringConfigurations": ("📦", "🔨", "intelligentTieringConfigurations", "",
        "アクセス頻度に応じて自動で階層を移す。**実物では保存料に効く**（監視料も別途かかる）。"
        "`LifecycleConfiguration` と同じく保存量メーターが要る"),
    "VersioningConfiguration": ("📦", "🔨", "versioned", "",
        "バージョニング。**旧バージョンも保存料がかかる**ので実物では料金に効く。"
        "v1にオブジェクトという単位が無い（rpsだけ）"),
    "ReplicationConfiguration": ("📦", "🔨", "replicationRules", "",
        "**クロスリージョンレプリケーション**。**リージョン間転送料と複製先の保存料**がかかり、"
        "docs/07 §10 のリージョンモデルと直結する。v1に複製の概念が無い"),
    "AccelerateConfiguration": ("📦", "🔨", "transferAcceleration", "",
        "Transfer Acceleration（CloudFrontのエッジ経由で転送を速める）。"
        "**追加料金がかかり転送速度も変わる**ので実物では効く。v1に転送の距離モデルがS3側に無い"),
    "BucketEncryption": ("📦", "🔨", "encryption / encryptionKey", "",
        "サーバ側暗号化（SSE-S3 / SSE-KMS / DSSE-KMS）。"
        "**SSE-KMSはKMS呼び出しの料金がかかる**（`BucketKeyEnabled` で減らせる）ので実物では料金に効く"),

    # =========================================================================
    # 📦 保持のみ — シムに概念が無い
    # =========================================================================
    "BucketName": ("📦", "➖", "bucketName", "--bucket",
        "バケット名。ゲームのNodeIdが相当（docs/15の線引きで識別子は📦）"),
    "BucketNamePrefix": ("📦", "➖", "", "",
        "名前の接頭辞（残りはCFnが生成する）。`createOnly|writeOnly`"),
    "BucketNamespace": ("📦", "➖", "", "",
        "名前空間（`global` / `account-regional`）。**docs/02 の誤解ポイントと直結**——"
        "「S3はグローバル」は誤解で、**世界共通なのは名前空間だけ**。"
        "バケット実体とデータは特定リージョンに属する（`scope: Regional`。07 §10.2-6）"),
    "AccessControl": ("📦", "➖", "accessControl", "--acl",
        "定義済みACL（`Private` 等）。**現在は `PublicAccessBlockConfiguration`（✅）が主**で、"
        "ACLは無効化するのが既定の運用。`writeOnly`"),
    "OwnershipControls": ("📦", "➖", "objectOwnership", "",
        "オブジェクト所有権（ACLを無効化するか）。ACL運用の細部"),
    "CorsConfiguration": ("📦", "➖", "cors", "",
        "ブラウザからの直接アクセスを許す設定。v1にブラウザ・オリジンの概念が無い"),
    "WebsiteConfiguration": ("📦", "➖", "websiteIndexDocument", "",
        "静的ウェブサイトホスティング。**S3をWebサーバとして使う**形だが、"
        "v1のStorage Roleは「Cacheのオリジン」としてしか振る舞わない"),
    "ObjectLockEnabled": ("📦", "➖", "objectLockEnabled", "",
        "オブジェクトロック（WORM）の有効化。`createOnly` 相当で後から変えられない"),
    "ObjectLockConfiguration": ("📦", "➖", "objectLockDefaultRetention", "",
        "ロックの既定保持期間。**削除できない期間**を作るが、v1に削除の概念が無い"),
    "LoggingConfiguration": ("📦", "➖", "serverAccessLogsBucket", "",
        "サーバアクセスログの出力先（別バケットの**参照**）。"
        "provenance §3 の方針でログ系の料金は載せていない"),
    "MetricsConfigurations": ("📦", "➖", "metrics", "",
        "CloudWatchリクエストメトリクスの対象。**v1にメトリクスという概念が無い**"
        "（ASGの `MetricsCollection`・EC2の `Monitoring` と同じ扱い）"),
    "AnalyticsConfigurations": ("📦", "➖", "", "",
        "ストレージクラス分析。**どのデータをIAへ移すべきか**を教えてくれるが、分析結果を使う側がv1に無い"),
    "InventoryConfigurations": ("📦", "➖", "inventories", "",
        "インベントリレポート（オブジェクト一覧の定期出力）。v1にオブジェクトという単位が無い"),
    "MetadataConfiguration": ("📦", "➖", "", "",
        "メタデータテーブルの設定（新機能）。同上"),
    "MetadataTableConfiguration": ("📦", "➖", "", "", "同上（旧形式）"),
    "AbacStatus": ("📦", "➖", "", "",
        "属性ベースのアクセス制御（ABAC）の有効化。**タグで権限を決める**仕組みで、"
        "docs/07 のセキュリティ章（IAM=バッジ）と関係するがv1にIAMが無い"),
}


# 秘密の感度（docs/17 §6.1）。全プロパティを明示する。スキーマ走査（Secret|Password|
# Credential|PrivateKey|Passphrase）で秘密の本文に分類できる葉は無かった——
# `BucketEncryption` の鍵は参照（KMS ARN）。
SENS: dict[str, str] = dict.fromkeys([
    "AbacStatus",
    "AccelerateConfiguration",
    "AccessControl",
    "AnalyticsConfigurations",
    "Arn",
    "BucketEncryption",
    "BucketName",
    "BucketNamePrefix",
    "BucketNamespace",
    "CorsConfiguration",
    "DomainName",
    "DualStackDomainName",
    "IntelligentTieringConfigurations",
    "InventoryConfigurations",
    "LifecycleConfiguration",
    "LoggingConfiguration",
    "MetadataConfiguration",
    "MetadataTableConfiguration",
    "MetricsConfigurations",
    "NotificationConfiguration",
    "ObjectLockConfiguration",
    "ObjectLockEnabled",
    "OwnershipControls",
    "PublicAccessBlockConfiguration",
    "RegionalDomainName",
    "ReplicationConfiguration",
    "Tags",
    "VersioningConfiguration",
    "WebsiteConfiguration",
    "WebsiteURL",
], "normal")


# パス単位の感度（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
