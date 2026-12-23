"""CloudFront（`AWS::CloudFront::{Distribution,CachePolicy}`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## この判断の核心: **`hit_ratio` は結果であって設定ではない**

シムの variant は `basic`（`hit_ratio: 0.6`）/ `tuned`（`hit_ratio: 0.85`）で、
**hit率を直接置いている**。しかし実物では:

    TTL（DefaultTTL / MaxTTL / MinTTL）＋ キャッシュキー ＋ コンテンツの性質
        → その結果として hit率が決まる

つまり **hit率は原因ではなく結果**。docs/16 が `CacheModel.hit_ratio` を
`CapacityFact` にしなかったのも同じ理由（AWSが決める事実ではない）。

したがって **TTLとキャッシュポリシーが✅**（実物の原因側）で、
`hit_ratio` はそれらから導かれるべき値。**これがCloudFrontで一番大きな学び**——
「TTLを伸ばすとhit率が上がり、オリジンへの負荷とコストが下がる」を盤面で見せられる。
いまは効かせていないので🔨（docs/16 §11.6 でS3が保留中）。

## `Origins` はゲームの辺そのもの

CloudFront → S3 の接続を、ゲームは**辺**で表している。`Origins` がまさにそれ。
ALBの `TargetGroup.Targets` と同じ構図なので**同じ扱い（✅・部分対応）**にした。

## scope=Global の影響

CloudFrontは `scope: Global`（docs/07 §10.2-6）で、**料金係数の適用外**・
**hitは距離なし / missはオリジンまでの距離を受ける**。
`PriceClass`（配信するエッジロケーションの範囲）は**実物では単価が変わる**が、
グローバル扱いの前提と噛み合わないので📦（`sim_effect` は🔨——実物では効く）。

cli_flag は `aws cloudfront {create-distribution,create-cache-policy} help` で照合。
**CLIはJSON1個を渡す形**（`--distribution-config`）でプロパティ単位のフラグが無いので、
ほとんどの行は空欄になる。これは「照合できていない」ではなく「**CLIにその粒度が無い**」。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ モデル化
    # =========================================================================
        # TTLを親行に埋もれさせない（2026-07-31レビュー指摘）。`CachePolicyConfig` を1段展開し、
        # TTLとキャッシュキーを行として立てた——6項目の親1行に「✅モデル化」と付けると実態より強く見える
    "CachePolicyConfig.MinTTL": ("✅", "🔨", "minTtl", "",
        "**キャッシュの最小保持時間（秒）**。`MinTTL ≤ DefaultTTL ≤ MaxTTL` の順序制約があり、"
        "型側（`resource::TtlPolicy`）で検証する。hit率を決める原因の一つ"),
    "CachePolicyConfig.DefaultTTL": ("✅", "🔨", "defaultTtl", "",
        "**既定の保持時間（秒）**。オリジンが `Cache-Control` を返さないときに使われる。"
        "**これを伸ばすとhit率が上がり、オリジンの負荷とコストが下がる**"
        "——CloudFrontで一番見せたい因果"),
    "CachePolicyConfig.MaxTTL": ("✅", "🔨", "maxTtl", "",
        "**最大保持時間（秒）**。オリジンの `Cache-Control` が長くてもここで頭打ちになる"),
    "CachePolicyConfig.ParametersInCacheKeyAndForwardedToOrigin": ("✅", "🔨", "", "",
        "**キャッシュキーの定義**（どのクエリ文字列・ヘッダ・Cookieを鍵に含めるか）。"
        "**キーを細かくするほどhit率は下がる**ので、TTLと並ぶ原因側。"
        "圧縮の有無（`EnableAcceptEncodingGzip`/`Brotli`）もここに入る"),
    "CachePolicyConfig.Name": ("📦", "➖", "cachePolicyName", "",
        "ポリシー名＝**参照される識別子**。`DefaultCacheBehavior.CachePolicyId` から引かれる"),
    "CachePolicyConfig.Comment": ("📦", "➖", "comment", "", "説明文。表示のみ"),
    "CachePolicy.CachePolicyConfig": ("📦", "➖", "", "--cache-policy-config",
        "**設定の器そのもの**（子は展開済み）。この行自体に判断は無く、"
        "往復のために親として保持する（`Distribution.DistributionConfig` と同じ扱い）"),
    "DistributionConfig.DefaultCacheBehavior": ("✅", "🔨", "defaultBehavior", "",
        "既定の振る舞い。**キャッシュポリシーの参照（`CachePolicyId`）と旧形式のTTL**を持ち、"
        "`Compress`・`AllowedMethods`・`ViewerProtocolPolicy` も入る。"
        "**部分対応**——ゲームが対応しているのは実質 `hit_ratio` 相当だけで、"
        "メソッド制限・圧縮・HTTPS強制は未表現。"
        "**この行は20項目の親のまま**にしてある（`CachePolicyConfig` と違って展開していない）"
        "——**子の保持・UI・検証はS3以降**。ここを展開するなら `CachePolicyId` 経由の"
        "参照解決とセットで決める必要がある（旧形式のTTLと新形式のポリシー参照が両方在るため）"),
    "DistributionConfig.Origins": ("✅", "🔨", "", "",
        "**オリジン＝ゲームの辺そのもの**（CloudFront→S3）。"
        "ALBの `TargetGroup.Targets` と同じ構図。**部分対応**——`Origin` は "
        "`DomainName`/`OriginPath`/`CustomOriginConfig`/`OriginShield` 等を持つが、"
        "ゲームの辺が対応しているのは**接続先そのもの**だけ。"
        "**`OriginShield` は実物ではオリジン負荷を下げる**（未表現）"),
    "Distribution.Tags": ("✅", "🔨", "", "",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う"),

    # =========================================================================
    # 📦 保持のみ — 実物では効くが未実装（sim_effect = 🔨）
    # =========================================================================
    "DistributionConfig.PriceClass": ("📦", "🔨", "priceClass", "",
        "配信するエッジロケーションの範囲（All / 200 / 100）。**実物では単価が変わる**が、"
        "CloudFrontは `scope: Global` で**料金係数の適用外**にしてある（07 §10.2-6）ので"
        "噛み合わない。エッジの範囲を表すなら、リージョンモデルの側を先に決める必要がある"),
    "DistributionConfig.CacheBehaviors": ("📦", "🔨", "additionalBehaviors", "",
        "**パス別のキャッシュ設定**（`/api/*` は短いTTL、`/static/*` は長いTTL 等）。"
        "**実物では最も効く使い方の一つ**だが、**v1にパス・URLの概念が無い**"
        "（1ノード＝1つの振る舞い）。パスを持つなら辺の定義（docs/07 §11）と一緒に決める"),
    "DistributionConfig.OriginGroups": ("📦", "🔨", "", "",
        "オリジンのフェイルオーバー。**実物では可用性に効く**が、v1に障害・切替の概念が無い"),
    "DistributionConfig.CustomErrorResponses": ("📦", "🔨", "errorResponses", "",
        "エラー時の応答とその**キャッシュ時間**（`ErrorCachingMinTTL`）。"
        "**実物ではオリジンの負荷に効く**（エラーをキャッシュすれば繰り返し叩かない）が未実装"),

    # =========================================================================
    # 📦 保持のみ — シムに概念が無い
    # =========================================================================
    "Distribution.DistributionConfig": ("📦", "➖", "", "--distribution-config",
        "**設定の器そのもの**（子は展開済み）。この行自体に判断は無く、"
        "往復のために親として保持する（ASGの `LaunchTemplateData` と同じ扱い）"),
    "DistributionConfig.Enabled": ("📦", "🔨", "enabled", "",
        "配信の有効/無効。**無効にすると配信可否が変わる**（実物の挙動に効く）が、"
        "**ゲームに停止状態が無い**（建物は在るか無いか）ので未実装"),
    "DistributionConfig.Aliases": ("📦", "➖", "domainNames", "",
        "代替ドメイン名（CNAME）。v1に名前解決の概念が無い"),
    "DistributionConfig.CNAMEs": ("📦", "➖", "", "", "`Aliases` の旧名。同じもの"),
    "DistributionConfig.DefaultRootObject": ("📦", "➖", "defaultRootObject", "",
        "ルートアクセス時に返すオブジェクト。パスの概念が無い"),
    "DistributionConfig.Comment": ("📦", "➖", "comment", "", "説明文。表示のみ"),
    "DistributionConfig.HttpVersion": ("📦", "➖", "httpVersion", "",
        "HTTP/2・HTTP/3の有効化。**プロトコルの概念がv1に無い**"
        "（ポート3層分離＝docs/14 §2 が決まったら再評価）"),
    "DistributionConfig.IPV6Enabled": ("📦", "➖", "enableIpv6", "",
        "IPv6。v1にアドレスの概念が無い"),
    "DistributionConfig.Logging": ("📦", "➖", "logBucket / logFilePrefix", "",
        "アクセスログの出力先（S3の**参照**）。**S3の保管料はかかる**が、"
        "provenance §3 の方針でログ系の料金は載せていない"),
    "DistributionConfig.Restrictions": ("📦", "🔨", "geoRestriction", "",
        "**地理制限**（国単位の許可/拒否）。**許可・拒否された地域からのリクエストは結果が変わる**"
        "ので実物の挙動に効く（2026-07-31レビュー指摘で ➖ から 🔨 へ）。"
        "リージョン・距離のモデル（07 §10）と**同じ「地理」を扱う**が、"
        "v1は需要の発生元1つと配置先しか持たないので未実装"),
    "DistributionConfig.ViewerCertificate": ("📦", "➖", "certificate", "",
        "TLS証明書の**参照**（ACMのARN）とTLSポリシー。"
        "**参照であって秘密の本文ではない**（docs/15の線引き）"),
    "DistributionConfig.ViewerMtlsConfig": ("📦", "➖", "", "",
        "クライアント証明書による相互TLS。**信頼ストアの参照**を持つ。ALBの `MutualAuthentication` と同じ扱い"),
    "DistributionConfig.WebACLId": ("📦", "➖", "webAclId", "",
        "WAFの**参照**。docs/07 のセキュリティ章と関係するが、v1にWAFが無い"),
    "DistributionConfig.Staging": ("📦", "➖", "", "",
        "ステージング配信かどうか。**段階デプロイ**の仕組みで、v1にデプロイの概念が無い"),
    "DistributionConfig.ContinuousDeploymentPolicyId": ("📦", "➖", "", "",
        "継続的デプロイポリシーの**参照**。同上"),
    "DistributionConfig.AnycastIpListId": ("📦", "➖", "", "",
        "Anycast静的IPリストの**参照**。固定IPで配信する機能で、v1にアドレスの概念が無い"),
    "DistributionConfig.CacheTagConfig": ("📦", "➖", "", "",
        "キャッシュタグ（タグ単位の無効化に使う）。**無効化（invalidation）の概念がv1に無い**"),
    "DistributionConfig.ConnectionFunctionAssociation": ("📦", "➖", "", "",
        "接続時に走らせる関数の**参照**。エッジ関数はv1に無い"),
    "DistributionConfig.ConnectionMode": ("📦", "➖", "", "",
        "接続モード（直接 / テナント）。マルチテナント配信の話でv1の粒度に無い"),
    "DistributionConfig.TenantConfig": ("📦", "➖", "", "",
        "マルチテナント配信の設定。同上"),

    # =========================================================================
    # 📦 保持のみ — 非推奨（設定はできるので往復させる）
    # =========================================================================
    "DistributionConfig.CustomOrigin": ("📦", "➖", "", "",
        "**非推奨**（旧形式のカスタムオリジン。後継は `Origins`）。"
        "非推奨でも設定はできるので、古いテンプレートに書かれていれば往復させる（docs/17 §4）"),
    "DistributionConfig.S3Origin": ("📦", "➖", "", "",
        "**非推奨**（旧形式のS3オリジン。後継は `Origins`）。同上"),
}


# 秘密の感度（docs/17 §6.1）。全プロパティを明示する。`Id` が Distribution と CachePolicy の
# 両方に在るので修飾必須。スキーマ走査（Secret|Password|Credential|PrivateKey|Passphrase）で
# 秘密の本文に分類できる葉は無かった——`ViewerCertificate` はACMのARN＝参照。
SENS: dict[str, str] = dict.fromkeys([
    "CachePolicy.CachePolicyConfig",
    "CachePolicyConfig.Comment",
    "CachePolicyConfig.DefaultTTL",
    "CachePolicyConfig.MaxTTL",
    "CachePolicyConfig.MinTTL",
    "CachePolicyConfig.Name",
    "CachePolicyConfig.ParametersInCacheKeyAndForwardedToOrigin",
    "CachePolicy.Id",
    "CachePolicy.LastModifiedTime",
    "Distribution.DistributionConfig",
    "Distribution.DomainName",
    "Distribution.Id",
    "Distribution.Tags",
    "DistributionConfig.Aliases",
    "DistributionConfig.AnycastIpListId",
    "DistributionConfig.CNAMEs",
    "DistributionConfig.CacheBehaviors",
    "DistributionConfig.CacheTagConfig",
    "DistributionConfig.Comment",
    "DistributionConfig.ConnectionFunctionAssociation",
    "DistributionConfig.ConnectionMode",
    "DistributionConfig.ContinuousDeploymentPolicyId",
    "DistributionConfig.CustomErrorResponses",
    "DistributionConfig.CustomOrigin",
    "DistributionConfig.DefaultCacheBehavior",
    "DistributionConfig.DefaultRootObject",
    "DistributionConfig.Enabled",
    "DistributionConfig.HttpVersion",
    "DistributionConfig.IPV6Enabled",
    "DistributionConfig.Logging",
    "DistributionConfig.OriginGroups",
    "DistributionConfig.Origins",
    "DistributionConfig.PriceClass",
    "DistributionConfig.Restrictions",
    "DistributionConfig.S3Origin",
    "DistributionConfig.Staging",
    "DistributionConfig.TenantConfig",
    "DistributionConfig.ViewerCertificate",
    "DistributionConfig.ViewerMtlsConfig",
    "DistributionConfig.WebACLId",
], "normal")


# パス単位の感度（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
