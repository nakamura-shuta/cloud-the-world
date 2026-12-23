"""ElastiCache（`AWS::ElastiCache::CacheCluster` / `ReplicationGroup`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/46）

`Role::Cache` は在ったが、**置ける場所が「入口」しか無かった**（CloudFront）。
**アプリの手前に置くキャッシュ**——`Compute → Cache → Database`——が盤面で引けず、
**「DB が詰まる → 手前にキャッシュ」という王道の手が打てなかった**。

`CacheModel`（hit率・TTL）は**既に在る**ので、足すのは
**新しい仕組みではなく、既に在る仕組みの2つ目の置き場所**である。

## ✅ にしたのは「ノードの大きさと台数」だけ

| CFn | 対応 | sim_effect |
|---|---|---|
| `CacheCluster.CacheNodeType` | **variant**（`cache.t3.micro` 等）。容量・単価の出どころ | ✅ |
| `NumCacheNodes` / `NumCacheClusters` | **台数**。`ReplicasPerNodeGroup` と合わせて「何台ぶんの容量か」 | ⚠️ **🔨** |
| `Engine` | **Redis / Memcached**。**hit率の既定が違う**わけではないが、**variant の名前に出る** | ⚠️ **🔨** |

### ⚠️ 効いているのは `CacheCluster.CacheNodeType` **1件だけ**（2026-08-14レビュー指摘）

⚠️ **当初この8件すべてを ✅✅ にしたが、射影しているコードは
`iac_core::plan::variant_rules()` の `CacheNodeType` だけだった。**

| 効かない理由 | 対象 |
|---|---|
| ⚠️ **台数の概念がシムに無い**——`capacity_rps` は**1ノードぶん**で、正本の台数を掛ける経路が無い | `NumCacheNodes` / `NumCacheClusters` / `NumNodeGroups` / `ReplicasPerNodeGroup` |
| ⚠️ **`Engine` を読む場所が無い**——variant の名前は `CacheNodeType` だけで決まる | `CacheCluster.Engine` / `ReplicationGroup.Engine` |
| ⚠️ **`ReplicationGroup` は主リソースではない**（`iac_core::relation`）ので、**同型の `CacheNodeType` すら射影されない** | `ReplicationGroup.*` すべて |

⚠️ **`state` は ✅ のまま**——**盤面の設計判断として意味を持つ**ことは変わらない
（`rds.DBInstanceClass` が ✅🔨 なのと同じ形）。⚠️ **変えたのは「効いている」の主張だけ**である。

> ⚠️ **台帳が「効く」と言い、実際には効かない状態を作らない**——
> **docs/43 で直した往復断絶と同型**である。**射影を実装した回に ✅ へ戻すこと。**

**hit率そのものに対応するCFnプロパティは無い**——実物では
**TTL・キャッシュキー・アクセスパターンで決まる結果**であり、設定値ではない
（S3 の `capacity_rps` と同じ構図）。**ゲームは variant のモデル値として持つ。**

## 📦 が多い理由

**運用・保守・スナップショット・ログ配信は、シムに計測点が無い**。
持つが効かない——`AutoMinorVersionUpgrade` や `SnapshotWindow` は
**実物でも定常の性能・料金にほぼ影響しない**ので ➖ でもよいが、
**往復で落とさない**ために📦にしてある（docs/17 §4 の opaque 保持とは別に、
**台帳が知っている型は行を持つ**）。

## ⚠️ 囲いの所属は `enclosure::subnet_of` が見ない

`CacheSubnetGroupName` は **RDS の `DBSubnetGroupName` と同じ形**——
**単一の `SubnetId` では表せない**ので、`subnet_of` は `None` を返す。
**囲いの規則を1行も変えずに載る**（docs/46 §7）。**これは意図した結果である。**

## ⚠️ `AuthToken` は秘密

`ReplicationGroup.AuthToken` は **Redis AUTH のパスワードそのもの**——
**`secret`**（本文であって「混ざりうる」ではない）。**通常セーブに入れない。**
"""

# (state, sim_effect, cdk_prop, cli_flag, note)
J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化: 実装と1対1で対応する ----
    "CacheCluster.CacheNodeType": (
        "✅", "✅", "cacheNodeType", "--cache-node-type",
        "**variant の出どころ**（`cache.t3.micro` 等）。容量と時間単価がここで決まる。"
        "**`capacity_rps` は公開されていない**ので、ゲーム側のモデリング判断である（docs/16 §2）",
    ),
    "CacheCluster.NumCacheNodes": (
        "✅", "🔨", "numCacheNodes", "--num-cache-nodes",
        "**台数**。`CacheNodeType` と掛けて容量になる。**Memcached は複数ノード、"
        "Redis は 1 固定**（実物の制約）。"
        "⚠️ **まだ効かない**——`capacity_rps` は**1ノードぶん**で、台数を掛ける経路が無い",
    ),
    "CacheCluster.Engine": (
        "✅", "🔨", "engine", "--engine",
        "**Redis / Memcached**。**variant の名前に出る**。"
        "**hit率の既定を変えるものではない**——hit率は TTL とアクセスパターンで決まる結果。"
        "⚠️ **まだ効かない**——variant は `CacheNodeType` だけで決まる",
    ),
    "ReplicationGroup.CacheNodeType": (
        "✅", "🔨", "cacheNodeType", "--cache-node-type",
        "**同上**（`CacheCluster` と同じ variant の出どころ）。"
        "⚠️ **まだ効かない**——`ReplicationGroup` は**主リソースではない**"
        "（`iac_core::relation`）ので、**建物にならず variant も引かれない**",
    ),
    "ReplicationGroup.NumCacheClusters": (
        "✅", "🔨", "numCacheClusters", "--num-cache-clusters",
        "**プライマリ＋レプリカの合計台数**。`ReplicasPerNodeGroup` と**同時には指定しない**"
        "（実物の制約）ので、**読めたほうを使う**。"
        "⚠️ **まだ効かない**——台数の経路が無く、`ReplicationGroup` は主リソースでもない",
    ),
    "ReplicationGroup.ReplicasPerNodeGroup": (
        "✅", "🔨", "replicasPerNodeGroup", "--replicas-per-node-group",
        "**シャードあたりのレプリカ数**。`NumNodeGroups` と掛けて台数になる。"
        "⚠️ **まだ効かない**（同上）",
    ),
    "ReplicationGroup.NumNodeGroups": (
        "✅", "🔨", "numNodeGroups", "--num-node-groups",
        "**シャード数**（クラスタモード）。`ReplicasPerNodeGroup` と掛けて台数になる。"
        "⚠️ **まだ効かない**（同上）",
    ),
    "ReplicationGroup.Engine": (
        "✅", "🔨", "engine", "--engine",
        "**Redis のみ**（`ReplicationGroup` は Memcached を取らない）。"
        "⚠️ **まだ効かない**（同上）",
    ),

    # ---- 📦 保持のみ ----
    "CacheCluster.ClusterName": ("📦", "➖", "clusterName", "--cache-cluster-id",
        "識別子。**盤面の建物名には使わない**（論理IDが正本）"),
    "CacheCluster.EngineVersion": ("📦", "➖", "engineVersion", "--engine-version",
        "**性能差はモデル化していない**——同じ `CacheNodeType` なら同じ容量として扱う"),
    "CacheCluster.CacheSubnetGroupName": ("📦", "➖", "", "--cache-subnet-group-name",
        "**どの Subnet 群に置くか**。⚠️ **`enclosure::subnet_of` は見ない**——"
        "RDS の `DBSubnetGroupName` と同じく**単一の `SubnetId` では表せない**（docs/46 §7）"),
    "CacheCluster.VpcSecurityGroupIds": ("📦", "➖", "securityGroups", "--security-group-ids",
        "**SG は門（`gate_open`）で近似**しており、個別の SG は照合しない（docs/28）"),
    "CacheCluster.CacheSecurityGroupNames": ("📦", "➖", "", "--cache-security-group-names",
        "**EC2-Classic 時代の SG**。実質使われないが**往復で落とさない**"),
    "CacheCluster.CacheParameterGroupName": ("📦", "➖", "parameterGroup", "--cache-parameter-group-name",
        "**maxmemory-policy 等の調律**。**hit率へ効くはずだが、モデルに入力が無い**"),
    "CacheCluster.AZMode": ("📦", "➖", "azMode", "--az-mode",
        "単一AZか複数AZか。**可用性はモデル化していない**"),
    "CacheCluster.PreferredAvailabilityZone": ("📦", "➖", "", "--preferred-availability-zone",
        "**AZ はモデル化していない**（リージョンまで）"),
    "CacheCluster.PreferredAvailabilityZones": ("📦", "➖", "", "--preferred-availability-zones",
        "同上（複数指定）"),
    "CacheCluster.PreferredMaintenanceWindow": ("📦", "➖", "", "--preferred-maintenance-window",
        "保守時間帯。**シムに時刻の概念はあるが、保守は起きない**"),
    "CacheCluster.AutoMinorVersionUpgrade": ("📦", "➖", "", "--auto-minor-version-upgrade",
        "**定常の性能・料金に影響しない**"),
    "CacheCluster.NotificationTopicArn": ("📦", "➖", "notificationTopicArn", "--notification-topic-arn",
        "**イベント通知の宛先**（SNS）。⚠️ **SNS はカタログに無い**——docs/14 順位10 の次の段"),
    "CacheCluster.SnapshotArns": ("📦", "➖", "snapshotArns", "--snapshot-arns",
        "復元元。**初期状態はモデル化していない**"),
    "CacheCluster.SnapshotName": ("📦", "➖", "snapshotName", "--snapshot-name", "同上"),
    "CacheCluster.SnapshotRetentionLimit": ("📦", "➖", "snapshotRetentionLimit", "--snapshot-retention-limit",
        "**保存料金はモデル化していない**（ノード時間課金のみ）"),
    "CacheCluster.SnapshotWindow": ("📦", "➖", "snapshotWindow", "--snapshot-window", "同上"),
    "CacheCluster.LogDeliveryConfigurations": ("📦", "➖", "", "--log-delivery-configurations",
        "**ログ配信の料金・負荷はモデル化していない**"),
    "CacheCluster.TransitEncryptionEnabled": ("📦", "➖", "transitEncryption", "--transit-encryption-enabled",
        "**暗号化のCPU負荷はモデル化していない**"),
    "CacheCluster.IpDiscovery": ("📦", "➖", "", "--ip-discovery",
        "IPv4/IPv6 の探索。**アドレス体系はモデル化していない**"),
    "CacheCluster.NetworkType": ("📦", "➖", "", "--network-type", "同上"),
    "CacheCluster.Tags": ("📦", "🔨", "", "--tags", "**コスト配分タグ**（docs/15）"),

    "ReplicationGroup.ReplicationGroupId": ("📦", "➖", "replicationGroupId", "--replication-group-id",
        "識別子。**論理IDが正本**"),
    "ReplicationGroup.ReplicationGroupDescription": ("📦", "➖", "", "--replication-group-description",
        "**必須だが説明文**。シムに効かない"),
    "ReplicationGroup.EngineVersion": ("📦", "➖", "engineVersion", "--engine-version", "同 CacheCluster"),
    "ReplicationGroup.CacheSubnetGroupName": ("📦", "➖", "", "--cache-subnet-group-name",
        "**同 CacheCluster**——⚠️ **囲いの所属には効かない**"),
    "ReplicationGroup.SecurityGroupIds": ("📦", "➖", "securityGroups", "--security-group-ids", "同 CacheCluster"),
    "ReplicationGroup.CacheSecurityGroupNames": ("📦", "➖", "", "--cache-security-group-names", "同 CacheCluster"),
    "ReplicationGroup.CacheParameterGroupName": ("📦", "➖", "parameterGroup", "--cache-parameter-group-name",
        "同 CacheCluster"),
    "ReplicationGroup.ClusterMode": ("📦", "➖", "", "--cluster-mode",
        "**シャーディングの有無**。台数は `NumNodeGroups`×`ReplicasPerNodeGroup` で読む"),
    "ReplicationGroup.NodeGroupConfiguration": ("📦", "➖", "", "--node-group-configuration",
        "**シャードごとの細かい配置**。**AZ もスロット範囲もモデル化していない**"),
    "ReplicationGroup.PrimaryClusterId": ("📦", "➖", "", "--primary-cluster-id",
        "既存クラスタからの昇格。**取り込み時の関係はモデル化していない**"),
    "ReplicationGroup.SnapshottingClusterId": ("📦", "➖", "", "--snapshotting-cluster-id",
        "**スナップショットはモデル化していない**"),
    "ReplicationGroup.AutomaticFailoverEnabled": ("📦", "➖", "", "--automatic-failover-enabled",
        "**フェイルオーバーはモデル化していない**（可用性の題材になったら✅の候補）"),
    "ReplicationGroup.MultiAZEnabled": ("📦", "➖", "multiAz", "--multi-az-enabled", "同上"),
    "ReplicationGroup.PreferredCacheClusterAZs": ("📦", "➖", "", "--preferred-cache-cluster-azs",
        "**AZ はモデル化していない**"),
    "ReplicationGroup.PreferredMaintenanceWindow": ("📦", "➖", "", "--preferred-maintenance-window", "同 CacheCluster"),
    "ReplicationGroup.AutoMinorVersionUpgrade": ("📦", "➖", "", "--auto-minor-version-upgrade", "同 CacheCluster"),
    "ReplicationGroup.NotificationTopicArn": ("📦", "➖", "notificationTopicArn", "--notification-topic-arn",
        "同 CacheCluster（**SNS はまだ無い**）"),
    "ReplicationGroup.SnapshotArns": ("📦", "➖", "snapshotArns", "--snapshot-arns", "同 CacheCluster"),
    "ReplicationGroup.SnapshotName": ("📦", "➖", "snapshotName", "--snapshot-name", "同 CacheCluster"),
    "ReplicationGroup.SnapshotRetentionLimit": ("📦", "➖", "snapshotRetentionLimit", "--snapshot-retention-limit",
        "同 CacheCluster"),
    "ReplicationGroup.SnapshotWindow": ("📦", "➖", "snapshotWindow", "--snapshot-window", "同 CacheCluster"),
    "ReplicationGroup.LogDeliveryConfigurations": ("📦", "➖", "", "--log-delivery-configurations", "同 CacheCluster"),
    "ReplicationGroup.AtRestEncryptionEnabled": ("📦", "➖", "atRestEncryption", "--at-rest-encryption-enabled",
        "**保存時暗号化**。**性能差はモデル化していない**"),
    "ReplicationGroup.TransitEncryptionEnabled": ("📦", "➖", "transitEncryption", "--transit-encryption-enabled",
        "同 CacheCluster"),
    "ReplicationGroup.TransitEncryptionMode": ("📦", "➖", "", "--transit-encryption-mode", "同上"),
    "ReplicationGroup.KmsKeyId": ("📦", "➖", "kmsKey", "--kms-key-id",
        "**鍵の参照**（本文ではない）。KMS はカタログに無い"),
    "ReplicationGroup.UserGroupIds": ("📦", "➖", "userGroupIds", "--user-group-ids",
        "**Redis ACL**。**権限はモデル化していない**"),
    "ReplicationGroup.DataTieringEnabled": ("📦", "➖", "", "--data-tiering-enabled",
        "**SSD への階層化**。**容量モデルに階層は無い**"),
    "ReplicationGroup.Durability": ("📦", "➖", "", "--durability",
        "**永続性の宣言**。**シムは失われないものとして扱う**"),
    "ReplicationGroup.GlobalReplicationGroupId": ("📦", "➖", "", "--global-replication-group-id",
        "**リージョン間レプリケーション**。**跨ぎはモデル化していない**"),
    "ReplicationGroup.IpDiscovery": ("📦", "➖", "", "--ip-discovery", "同 CacheCluster"),
    "ReplicationGroup.NetworkType": ("📦", "➖", "", "--network-type", "同 CacheCluster"),
    "ReplicationGroup.Tags": ("📦", "🔨", "", "--tags", "**コスト配分タグ**（docs/15）"),

    # ---- 📥 取り込みのみ ----
    #
    # 1行も書かない——readOnly は生成器が自動で📥にし、書くと「自動で決まる行に判断が
    # 書かれている」と止まる。対象: `ConfigurationEndpoint` / `RedisEndpoint` /
    # `PrimaryEndPoint` / `ReadEndPoint` / `ReaderEndPoint` / `EffectiveDurability` ほか。
    # トップレベルの `Port` は readOnly ではなく `createOnly`（設定できる）——
    # `/properties/RedisEndpoint/Port` と同名なので取り違えやすい。📥 にすると「書き出せない」と嘘をつく
    "CacheCluster.Port": ("📦", "➖", "port", "--port",
        "**接続先の port**。**シムは port を見ない**（docs/25 §4——論理ラベルであって疎通判定はしない）"),
    "ReplicationGroup.Port": ("📦", "➖", "port", "--port", "同上"),
    # `Addresses` / `AddressesList` / `PortsList` は `ReadEndPoint` の子でトップレベルではない
    # （実測 2026-08-14）。台帳はトップレベルの行しか持たないので、書くと「台帳に無い」と止まる
}


# 秘密の感度（docs/17 §6.1）。
#
# `J` から作らない——readOnly の行は `J` に書かないので、`J` を種にすると readOnly のぶんの
# 感度が抜ける（生成器が「感度が未記載」と止まる）。スキーマのトップレベル全部に付ける。
SENS: dict[str, str] = {}
for _res, _props in [
    ("CacheCluster", [
        "AZMode", "AutoMinorVersionUpgrade", "CacheNodeType", "CacheParameterGroupName",
        "CacheSecurityGroupNames", "CacheSubnetGroupName", "ClusterName", "ConfigurationEndpoint",
        "Engine", "EngineVersion", "IpDiscovery", "LogDeliveryConfigurations", "NetworkType",
        "NotificationTopicArn", "NumCacheNodes", "Port", "PreferredAvailabilityZone",
        "PreferredAvailabilityZones", "PreferredMaintenanceWindow", "RedisEndpoint",
        "SnapshotArns", "SnapshotName", "SnapshotRetentionLimit", "SnapshotWindow", "Tags",
        "TransitEncryptionEnabled", "VpcSecurityGroupIds",
    ]),
    ("ReplicationGroup", [
        "AtRestEncryptionEnabled", "AuthToken", "AutoMinorVersionUpgrade",
        "AutomaticFailoverEnabled", "CacheNodeType", "CacheParameterGroupName",
        "CacheSecurityGroupNames", "CacheSubnetGroupName", "ClusterMode", "ConfigurationEndPoint",
        "DataTieringEnabled", "Durability", "EffectiveDurability", "Engine", "EngineVersion",
        "GlobalReplicationGroupId", "IpDiscovery", "KmsKeyId", "LogDeliveryConfigurations",
        "MultiAZEnabled", "NetworkType", "NodeGroupConfiguration", "NotificationTopicArn",
        "NumCacheClusters", "NumNodeGroups", "Port", "PreferredCacheClusterAZs",
        "PreferredMaintenanceWindow", "PrimaryClusterId", "PrimaryEndPoint", "ReadEndPoint",
        "ReaderEndPoint", "ReplicasPerNodeGroup", "ReplicationGroupDescription",
        "ReplicationGroupId", "SecurityGroupIds", "SnapshotArns", "SnapshotName",
        "SnapshotRetentionLimit", "SnapshotWindow", "SnapshottingClusterId", "Tags",
        "TransitEncryptionEnabled", "TransitEncryptionMode", "UserGroupIds",
    ]),
]:
    for _p in _props:
        SENS[f"{_res}.{_p}"] = "normal"

# Redis AUTH のパスワードそのもの——混ざりうるのではなく本文。通常セーブに入れない
# （`secret` は ➖ のみ＝行ごと持たない）
SENS["ReplicationGroup.AuthToken"] = "secret"
J["ReplicationGroup.AuthToken"] = (
    "➖", "➖", "", "--auth-token",
    "**Redis AUTH のパスワード本文**。**持たない**——秘密は器ごと置かない（docs/17 §6.1）",
)


# パス単位の感度（docs/17 §6.1）。子に秘密を持つネスト型は無い（実測）。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
