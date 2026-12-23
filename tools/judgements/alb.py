"""ALB（`AWS::ElasticLoadBalancingV2::{LoadBalancer,TargetGroup,Listener,ListenerRule}`）の判断。

**1サービスが4リソース型に跨る**ので、キーは `<型の短縮名>.<プロパティ>` にしてある
（`Port` のように複数の型に同名のプロパティがあるため）。

**ポート/プロトコルは📦で保留**（2026-07-30ユーザー指示）。
「任意の場所→任意のポートへの任意アクセス」（docs/14 §2）の設計が決まるまで✅にしない。
その設計では**3層を畳まない**ことが決まっている:
  ①ノード= listeners（protocol / port）… 何で待ち受けているか
  ②辺= 宛先 protocol / port          … どこへ繋ぎに行くか
  ③SGルール= 宛先 port範囲 + 送信元条件 … 誰を通すか
畳むと「80番で待ち受けているが特定の送信元しか通さない」が表せない。
現行の `Node.gate_open: bool` は③を1ビットに潰した近似。

cdk_prop は公式APIリファレンス（`ApplicationLoadBalancerProps` /
`ApplicationTargetGroupProps`）を実読、cli_flag は `aws elbv2 create-* help` をローカル実行。
**CDKはCFnと一対一ではない**: ヘルスチェックは `healthCheck` オブジェクトに畳まれ、
`LoadBalancerAttributes` は個別props（`idleTimeout` 等）に展開されている。
そういう箇所は `a.b` 形式で書くか空欄にして理由をnoteへ書く。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # LoadBalancer — ALB本体
    # =========================================================================
    # ---- ✅ モデル化 ----
    "LoadBalancer.Scheme": ("✅", "🔨", "internetFacing", "--scheme",
        "internet-facing / internal。**「この入口はインターネットに面しているか」そのもの**で、"
        "§11のパブリック/プライベート可視化の中核。RDSの `PubliclyAccessible` と対になる判断"),
    "LoadBalancer.SecurityGroups": ("✅", "🔨", "securityGroup", "--security-groups",
        "**近似**: 現行の門（docs/07）はSGの概念を開閉2値で表すだけで、グループIDも"
        "ポート単位の許可も持たない（RDSの `VPCSecurityGroups` と同じ扱い）。"
        "3層分離（docs/14 §2）が決まったら値を持つ"),
    "LoadBalancer.Type": ("📦", "➖", "", "--type",
        "application / network / gateway。**v1はALBのみで選ばせない**（NLB/GWLBの実装予定も未確定）。"
        "RDSの `Engine` と同じ構図なので📦に揃える（2026-07-30レビュー指摘で✅から変更）——"
        "Roleや挙動を足すと決めた時点で✅へ昇格する。CDKはコンストラクタ自体が別でpropsが無い"),
    "LoadBalancer.Tags": ("✅", "🔨", "", "--tags",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く Tags.of(...) を使う"),

    # ---- 📦 保持のみ ----
    # （`LoadBalancer.Type` は上の✅節の並びに置いてあるが📦。RDSの `Engine` と同じ
    #   「v1では選ばせない」判断で、Role追加が決まったら✅へ昇格する）
    "LoadBalancer.Name": ("📦", "➖", "loadBalancerName", "--name",
        "名前。ゲームのNodeIdが相当"),
    "LoadBalancer.Subnets": ("📦", "➖", "vpcSubnets", "--subnets",
        "配置サブネット。**v1の地理階層はリージョンまで**（AZ・サブネットは§11のVPC=島）"),
    "LoadBalancer.SubnetMappings": ("📦", "➖", "", "--subnet-mappings",
        "サブネットごとの固定IP割当。同上（VPC=島）"),
    "LoadBalancer.IpAddressType": ("📦", "➖", "ipAddressType", "--ip-address-type",
        "IPv4/デュアルスタック。v1にIP体系の表現が無い"),
    "LoadBalancer.Ipv4IpamPoolId": ("📦", "➖", "ipamPools", "--ipam-pools",
        "IPAMプールからのアドレス割当。同上"),
    "LoadBalancer.EnablePrefixForIpv6SourceNat": ("📦", "➖", "", "--enable-prefix-for-ipv6-source-nat",
        "IPv6のソースNAT。同上"),
    "LoadBalancer.LoadBalancerAttributes": ("📦", "🔨", "", "--attributes",
        "属性の配列（アイドルタイムアウト・HTTP/2・削除保護・クロスゾーン等）。"
        "**CDKでは個別props（`idleTimeout`/`http2Enabled`/`deletionProtection`/`crossZoneEnabled`）に展開**されており"
        "一対一でない。**中身のうちアイドルタイムアウトはレイテンシに効きうる**のでbで再評価する"),
    "LoadBalancer.MinimumLoadBalancerCapacity": ("📦", "➖", "minimumCapacityUnit", "--minimum-load-balancer-capacity",
        "**事前に確保する容量（LCU）**。Lambdaのプロビジョニング済み並行数と同じ性格"
        "（急増に備えて温めておく＋アイドルでも課金）。bで容量とコストに効かせる候補"),
    "LoadBalancer.EnforceSecurityGroupInboundRulesOnPrivateLinkTraffic": ("📦", "➖", "", "--enforce-security-group-inbound-rules-on-private-link-traffic",
        "PrivateLink経由のトラフィックにSGルールを適用するか。v1にPrivateLinkが無い"),
    "LoadBalancer.EnableCapacityReservationProvisionStabilize": ("📦", "➖", "", "",
        "容量予約の安定化待ち。更新操作の設定でCLI/CDKに対応が無い"),

    # =========================================================================
    # TargetGroup — 振り分け先とヘルスチェック
    # =========================================================================
    # ---- ✅ モデル化 ----
    "TargetGroup.HealthCheckEnabled": ("✅", "🔨", "healthCheck.enabled", "--health-check-enabled",
        "**ヘルスチェックの有無**。切ると壊れたワーカーへ流し続ける＝図鑑の定番題材。"
        "bで「不健全なノードを切り離す」挙動に効かせる"),
    "TargetGroup.HealthCheckIntervalSeconds": ("✅", "🔨", "healthCheck.interval", "--health-check-interval-seconds",
        "チェック間隔。**切り離しまでの時間 = 間隔 × 閾値**なので、障害時にどれだけ流し続けるかを決める"),
    "TargetGroup.HealthyThresholdCount": ("✅", "🔨", "healthCheck.healthyThresholdCount", "--healthy-threshold-count",
        "復帰と判定する連続成功回数。復旧の速さに効く"),
    "TargetGroup.UnhealthyThresholdCount": ("✅", "🔨", "healthCheck.unhealthyThresholdCount", "--unhealthy-threshold-count",
        "切り離すと判定する連続失敗回数。**大きいほど壊れたノードへ流し続ける**"),
    "TargetGroup.HealthCheckTimeoutSeconds": ("✅", "🔨", "healthCheck.timeout", "--health-check-timeout-seconds",
        "1回のチェックのタイムアウト。過負荷でチェックが遅れると健全なノードまで切り離される罠がある"),
    "TargetGroup.Targets": ("✅", "✅", "targets", "--targets",
        "振り分け先。**部分対応**——`TargetDescription` は `Id`/`Port`/`AvailabilityZone`/`QuicServerId` の"
        "4項目を持つが、ゲームの辺（LB→Compute。docs/06 §3）が対応しているのは"
        "**接続先ID（`Id`）に相当する部分だけ**。`Port` はポート3層分離（docs/14 §2）待ちで、"
        "`AvailabilityZone`（AZ単位の振り分け）と `QuicServerId` は未表現"
        "（2026-07-30レビュー指摘。『Targetsそのもの＝辺』と断定しない）"),
    "TargetGroup.TargetGroupAttributes": ("✅", "🔨", "", "--target-group-attributes",
        "属性の配列。**中身に `load_balancing.algorithm.type`（ラウンドロビン/最小未処理）がある**——"
        "v1のLBは容量加重で分配しており（07 §9.4b）、実物のアルゴリズム選択に対応させたい。"
        "CDKでは `loadBalancingAlgorithmType` 等の個別propsに展開されており一対一でない"),
    "TargetGroup.Tags": ("✅", "🔨", "", "--tags", "コスト配分タグ（LoadBalancer.Tagsと同じ）"),

    # ---- 📦 保持のみ（ポート/プロトコルは保留）----
    "TargetGroup.Port": ("📦", "➖", "port", "--port",
        "**ポートは保留**（docs/14 §2「任意の場所→任意のポート」の3層分離が決まるまで📦）。"
        "決まったら「辺の宛先ポート」として✅へ昇格する"),
    "TargetGroup.Protocol": ("📦", "➖", "protocol", "--protocol",
        "同上（プロトコルも3層分離の対象）"),
    "TargetGroup.ProtocolVersion": ("📦", "➖", "protocolVersion", "--protocol-version",
        "HTTP1/HTTP2/gRPC。同上"),
    "TargetGroup.HealthCheckPort": ("📦", "➖", "healthCheck.port", "--health-check-port",
        "ヘルスチェック先のポート。ポート保留の対象"),
    "TargetGroup.HealthCheckProtocol": ("📦", "➖", "healthCheck.protocol", "--health-check-protocol", "同上"),
    "TargetGroup.HealthCheckPath": ("📦", "➖", "healthCheck.path", "--health-check-path",
        "チェックするパス。**v1の辺はパスを持たない**（ListenerRuleと同じ理由で保留）"),
    "TargetGroup.Matcher": ("📦", "➖", "healthCheck.healthyHttpCodes", "--matcher",
        "健全と見なすHTTPコード。v1にHTTPステータスの表現が無い"),
    "TargetGroup.TargetType": ("📦", "➖", "targetType", "--target-type",
        "instance / ip / lambda。**v1では辺の相手Roleが実質これを決めている**ので値は持つが選ばせない"),
    "TargetGroup.Name": ("📦", "➖", "targetGroupName", "--name", "名前。識別子"),
    "TargetGroup.VpcId": ("📦", "➖", "vpc", "--vpc-id", "所属VPC。VPC=島（§11）"),
    "TargetGroup.IpAddressType": ("📦", "➖", "ipAddressType", "--ip-address-type",
        "ターゲットのIP種別。v1にIP体系の表現が無い"),
    "TargetGroup.TargetControlPort": ("📦", "➖", "", "--target-control-port",
        "ターゲット制御ポート（Gateway LB系）。ポート保留＋v1にGWLBが無い"),

    # =========================================================================
    # Listener — 受け口
    # =========================================================================
    "Listener.Port": ("📦", "➖", "port", "--port",
        "**受け口のポート。3層分離の①（ノード=listeners）そのもの**なので、"
        "docs/14 §2の設計が決まったら✅へ昇格する筆頭"),
    "Listener.Protocol": ("📦", "➖", "protocol", "--protocol", "同上（①の protocol 側）"),
    "Listener.DefaultActions": ("📦", "➖", "defaultAction", "--default-actions",
        "既定の転送先/固定応答/リダイレクト。**v1の辺は「転送」しか表せない**"
        "（固定応答・リダイレクトはリクエストが下流へ行かない＝新しい終端の概念が要る）"),
    "Listener.Certificates": ("📦", "➖", "certificates", "--certificates",
        "TLS証明書。v1にHTTPSの表現が無い（`ListenerCertificate` 型自体は対象外）"),
    "Listener.SslPolicy": ("📦", "➖", "sslPolicy", "--ssl-policy", "TLSのポリシー。同上"),
    "Listener.AlpnPolicy": ("📦", "➖", "", "--alpn-policy", "ALPN（NLB向け）。同上"),
    "Listener.MutualAuthentication": ("📦", "➖", "mutualAuthentication", "--mutual-authentication",
        "mTLS。§11のセキュリティ章"),
    "Listener.ListenerAttributes": ("📦", "➖", "", "--listener-attributes",
        "リスナー属性（TCPアイドルタイムアウト等）。ポート/接続の設計と一緒に判断する"),
    "Listener.LoadBalancerArn": ("📦", "➖", "loadBalancer", "--load-balancer-arn",
        "所属するALBへの参照。**ゲームでは「同じノードの一部」なので構造として持たない**が、"
        "IaC書き出しでは要るので保持する"),
    "Listener.Tags": ("📦", "➖", "", "--tags",
        "リスナー単位のタグ。**課金はALB本体に付く**ので請求の切り口にはならない"),

    # =========================================================================
    # ListenerRule — パス/ホストによる振り分け
    # =========================================================================
    "ListenerRule.Conditions": ("📦", "➖", "conditions", "--conditions",
        "**パス/ホスト/ヘッダによる振り分け条件**。「/api は別のワーカー群へ」を表せる強力な題材だが、"
        "**v1の需要は単一の流れ**（`DemandPoint` にパスの概念が無い）。"
        "docs/14 §2の「任意のアクセス」設計と一緒に判断する"),
    "ListenerRule.Actions": ("📦", "➖", "action", "--actions",
        "条件に合致したときの転送先。同上（`Listener.DefaultActions` と同じ制約）"),
    "ListenerRule.Priority": ("📦", "➖", "priority", "--priority",
        "ルールの評価順。条件が扱えるようになってから意味を持つ"),
    "ListenerRule.ListenerArn": ("📦", "➖", "listener", "--listener-arn",
        "所属リスナーへの参照。IaC書き出し用に保持する"),
    "ListenerRule.Transforms": ("📦", "➖", "", "",
        "ヘッダ書き換え等の変換。v1にヘッダの表現が無い（CLI/CDKに対応が見当たらない新しめの機能）"),
    "ListenerRule.Tags": ("📦", "➖", "", "--tags", "ルール単位のタグ。課金の切り口にはならない"),
}

# 秘密の感度（docs/17 §6.1）。readOnly も含め全プロパティを明示する（理由は `__init__.py`）。
SENS: dict[str, str] = dict.fromkeys([
    "AlpnPolicy",
    "CanonicalHostedZoneID",
    "Certificates",
    "Conditions",
    "DNSName",
    "EnableCapacityReservationProvisionStabilize",
    "EnablePrefixForIpv6SourceNat",
    "EnforceSecurityGroupInboundRulesOnPrivateLinkTraffic",
    "HealthCheckEnabled",
    "HealthCheckIntervalSeconds",
    "HealthCheckPath",
    "HealthCheckPort",
    "HealthCheckProtocol",
    "HealthCheckTimeoutSeconds",
    "HealthyThresholdCount",
    "Ipv4IpamPoolId",
    "IsDefault",
    "Listener.ListenerArn",
    "Listener.LoadBalancerArn",
    "Listener.Port",
    "Listener.Protocol",
    "Listener.Tags",
    "ListenerAttributes",
    "ListenerRule.ListenerArn",
    "ListenerRule.Tags",
    "LoadBalancer.IpAddressType",
    "LoadBalancer.LoadBalancerArn",
    "LoadBalancer.Name",
    "LoadBalancer.Tags",
    "LoadBalancerArns",
    "LoadBalancerAttributes",
    "LoadBalancerFullName",
    "LoadBalancerName",
    "Matcher",
    "MinimumLoadBalancerCapacity",
    "MutualAuthentication",
    "Priority",
    "ProtocolVersion",
    "RuleArn",
    "Scheme",
    "SecurityGroups",
    "SslPolicy",
    "SubnetMappings",
    "Subnets",
    "TargetControlPort",
    "TargetGroup.IpAddressType",
    "TargetGroup.Name",
    "TargetGroup.Port",
    "TargetGroup.Protocol",
    "TargetGroup.Tags",
    "TargetGroupArn",
    "TargetGroupAttributes",
    "TargetGroupFullName",
    "TargetGroupName",
    "TargetType",
    "Targets",
    "Transforms",
    "Type",
    "UnhealthyThresholdCount",
    "VpcId",
], "normal") | {
        # 中に秘密の本文がある。行は保持する（転送先・リダイレクト等が入っていて、
        # 捨てると往復が壊れる）が、下の SENSITIVE_PATHS の子だけを破棄する
    "Listener.DefaultActions": "has-sensitive-child",
    "ListenerRule.Actions": "has-sensitive-child",
}


# パス単位の秘密（docs/17 §6.1）。行を丸ごと落とさず、この子だけを破棄して
# SecretDropped で報告し、export を止める。
#
# ALBのOIDC認証アクションは `ClientSecret`（OAuth 2.0 クライアントシークレット）を本文として
# 持つ。行（`Actions`）を may-secret にするだけでは、在ると分かっている秘密を保持してしまう。
# ECSの `RepositoryCredentials.CredentialsParameter` と RDSの `MasterUserSecret.SecretArn` は
# 参照（ARN）なのでここには入れない（docs/15 の線引き）。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {
    "Listener.DefaultActions": {"[*].AuthenticateOidcConfig.ClientSecret": "secret"},
    "ListenerRule.Actions": {"[*].AuthenticateOidcConfig.ClientSecret": "secret"},
}


# どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。型の末尾 -> 組の並び。
# 生スキーマの `required` には載らない（2026-11-16 に5型で確認）ので、人が書く判断である。
# 根拠: https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-elasticloadbalancingv2-loadbalancer.html（2026-11-16 確認）——Subnets か SubnetMappings のどちらか（両方は不可）
REQUIRED_ANY: dict[str, list[tuple[str, ...]]] = {
    "LoadBalancer": [("Subnets", "SubnetMappings")],
}
