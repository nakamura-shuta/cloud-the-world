"""RDS（`AWS::RDS::DBInstance`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない

**➖にするのは「秘密の本文」だけ**（2026-07-30レビューで基準を明確化）。
識別子・ARN・参照は📦にして、扱いを次のように分ける:
  - 保持する（IaC往復・図鑑で意味を持つ）
  - UIではマスクする
  - **値を解決しない・外部へ送らない・秘密の本文を保存しない**
この分け方にすると「秘密かどうか」で迷わなくなる——迷うものは全部📦になる。

cdk_prop は `aws-cdk-lib.aws_rds.DatabaseInstanceProps`（公式APIリファレンス実読）、
cli_flag は `aws rds create-db-instance help`（ローカル実行）で裏取りした。
一対一対応しない箇所は空欄にして理由をnoteへ書く（正本はCFn仕様）。
"""

# IAM を指す行に共通の注記（docs/55 §8.2）。行ごとに写さず、ここから足す（写すと片方だけ古くなる）。
COMMON = (
    '⚠️ **2026-08-18 に 📦 から ✅ へ上げた**（docs/55 §8.2 段2）——⚠️ **📦 は編集できない**ので、**取り込んだ Role を手で指せなかった**。⚠️ **「シムに効かない」と「設定できない」は別**である（docs/54 §11 の `createOnly` と同じ判断）。⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**。⚠️ **🔨 にしない**（2026-08-18 レビュー指摘）——**🔨 は「実物では効くが、このシムがまだ見ていない」**であり、**権限を予測に入れる気は無い以上、将来の実装漏れとして登録するのは嘘**である。'
)

J: dict[str, tuple[str, str, str, str, str]] = {
    # ---- ✅ モデル化: 盤面で選ぶと結果が変わる ----
    "DBInstanceClass": ("✅", "🔨", "instanceType", "--db-instance-class",
        "インスタンスクラス。**現状はvariant（db.t3.small）がこれ相当**。ファミリー別の4軸プロファイルはbで効かせる"),
    "MultiAZ": ("✅", "🔨", "multiAz", "--multi-az",
        "可用性が上がり**料金は約2倍**。図鑑の定番題材。bで料金構造とAZ障害の表現に効かせる"),
    "StorageType": ("✅", "🔨", "storageType", "--storage-type",
        "gp2/gp3/io1/io2。gp3はIOPS/スループットが料金に含まれる（★-2で確認）。IO軸の容量に効かせる"),
    "Iops": ("✅", "🔨", "iops", "--iops",
        "プロビジョンドIOPS。**IO軸の容量そのもの**。gp3では3000超で追加課金"),
    "StorageThroughput": ("✅", "🔨", "storageThroughput", "--storage-throughput",
        "gp3のみ。IO軸のスループット側。IOPSと別枠で効く"),
    "AllocatedStorage": ("✅", "🔨", "allocatedStorage", "--allocated-storage",
        "確保するストレージ量(GiB)。**gp3ではサイズでIOPS既定値が変わる**。ストレージ課金の量（v1除外中→bで判断）"),
    "MaxAllocatedStorage": ("✅", "🔨", "maxAllocatedStorage", "--max-allocated-storage",
        "ストレージ自動拡張の上限。**容量のオートスケール**＝elasticのストレージ版"),
    "EngineVersion": ("✅", "🔨", "engineVersion", "--engine-version",
        "エンジンのバージョン。性能差の表現に使える（実値は要調査）。図鑑ではアップグレード運用の題材"),
    "PubliclyAccessible": ("✅", "🔨", "publiclyAccessible", "--publicly-accessible",
        "**§11「意図せずpublicに晒されているDB」の中核**。パブリック/プライベート可視化と直結"),
    "VPCSecurityGroups": ("✅", "🔨", "securityGroups", "--vpc-security-group-ids",
        "**近似**: 現行の門（docs/07）はSGの概念を開閉2値で表すだけで、"
        "**グループIDも関連付けも保持していない**ので厳密には未実装。"
        "『SGを表現している』という意味で✅、値を持つのはbから（2026-07-30レビュー指摘）"),
    "DeletionProtection": ("✅", "🔨", "deletionProtection", "--deletion-protection",
        "誤削除の防止。**盤面では『撤去できない建物』として効かせる**（シムの数値ではなく操作の可否に効く）"),
    "DBInstance.Tags": ("✅", "🔨", "", "--tags",
        "**コスト配分タグ→請求内訳をタグ別に切れる**（docs/15）。CDKはL2に専用propsが無く Tags.of(...) を使う"),
    "BackupRetentionPeriod": ("✅", "🔨", "backupRetention", "--backup-retention-period",
        "保持日数。**ストレージ課金に効く**（v1除外中）。0で無効化＝リードレプリカが作れなくなる罠が図鑑向き"),

    # ---- 📦 保持のみ: 実物では設定するが、v1では盤面の判断にならない ----
    "Engine": ("📦", "➖", "engine", "--engine",
        "エンジン種別。**v1はPostgreSQL固定で選ばせない**（catalog-provenance §3）。"
        "選択機構はサービス追加候補（Aurora・DynamoDB等）と併せて判断するので、いまは保持のみ"),
    "AutoMinorVersionUpgrade": ("📦", "➖", "autoMinorVersionUpgrade", "--auto-minor-version-upgrade",
        "マイナー自動更新。運用の設定で盤面の判断にならない"),
    "AllowMajorVersionUpgrade": ("📦", "➖", "allowMajorVersionUpgrade", "--allow-major-version-upgrade",
        "メジャー更新の許可。更新操作の設定"),
    "ApplyImmediately": ("📦", "➖", "applyImmediately", "--apply-immediately",
        "変更の即時反映。CFnの更新挙動の設定でゲームの盤面には現れない"),
    "PreferredBackupWindow": ("📦", "➖", "preferredBackupWindow", "--preferred-backup-window",
        "バックアップ時間帯。**ジョブ（07 §11.2-2）と役割が重なる**ので、bで自動ジョブ化するか判断する"),
    "PreferredMaintenanceWindow": ("📦", "➖", "preferredMaintenanceWindow", "--preferred-maintenance-window",
        "メンテナンス時間帯。同上"),
    "MonitoringInterval": ("📦", "➖", "monitoringInterval", "--monitoring-interval",
        "拡張モニタリングの間隔。" + "⚠️ **2026-09-08 に据え置きと決めた**（docs/68 §2 ③④）——**CloudWatch は入れるが料金を入れない**ので、**昇格しても選ぶ理由が画面に出ない**。**メトリクスの粒度による警報遅延と、その料金をモデル化する段で再評価する**"),
    "MonitoringRoleArn": ("✅", "➖", "monitoringRole", "--monitoring-role-arn",
        "モニタリング用ロールのARN。⚠️ **拡張モニタリングを使うときだけ要る**ので、"
        "**印は出さない**（docs/55 §6.1 の `Optional`）。"
        + COMMON),
    "EnablePerformanceInsights": ("📦", "➖", "enablePerformanceInsights", "--enable-performance-insights",
        "Performance Insights。**有効化で課金が増える**のでbで料金構造に効かせる候補"),
    "PerformanceInsightsRetentionPeriod": ("📦", "➖", "performanceInsightRetention", "--performance-insights-retention-period",
        "PIの保持期間。7日超で課金。同上"),
    "PerformanceInsightsKMSKeyId": ("📦", "➖", "performanceInsightEncryptionKey", "--performance-insights-kms-key-id",
        "PIの暗号化キーのID。**鍵の識別子であって鍵ではない**ので保持する"),
    "DatabaseInsightsMode": ("📦", "➖", "databaseInsightsMode", "--database-insights-mode",
        "Database Insightsのモード。ADVANCEDは課金増。監視系としてまとめて扱う"),
    "EnableCloudwatchLogsExports": ("📦", "➖", "cloudwatchLogsExports", "--enable-cloudwatch-logs-exports",
        "ログ出力先。**ログ保持のコスト**に効くのでbの候補"),
    "CopyTagsToSnapshot": ("📦", "➖", "copyTagsToSnapshot", "--copy-tags-to-snapshot",
        "タグのスナップショットへの複製。タグ運用の細部"),
    "DeleteAutomatedBackups": ("📦", "➖", "deleteAutomatedBackups", "--delete-automated-backups",
        "削除時にバックアップを消すか。削除操作の設定"),
    "StorageEncrypted": ("📦", "➖", "storageEncrypted", "--storage-encrypted",
        "保存時暗号化。**設計時に必ず決める項目**だがv1のシムには効かない（図鑑・IaC往復で意味を持つ）"),
    "KmsKeyId": ("📦", "➖", "storageEncryptionKey", "--kms-key-id",
        "暗号化キーのID/ARN。**鍵の識別子であって鍵そのものではない**ので保持する"),
    "AutomaticBackupReplicationKmsKeyId": ("📦", "➖", "", "--automatic-backup-replication-kms-key-id",
        "別リージョン複製用の鍵ID。**識別子なので📦**（2026-07-30レビューで➖から変更。"
        "UIではマスクし、値の解決も外部送信もしない）"),
    "DomainAuthSecretArn": ("📦", "➖", "domainAuthSecret", "--domain-auth-secret-arn",
        "AD認証のシークレット**ARN**。秘密の在り処を指す識別子であって本文ではないので📦"
        "（2026-07-30レビューで➖から変更）"),
    "MasterUserSecret": ("📦", "➖", "credentials", "",
        "Secrets Managerの**参照**（SecretArn/KmsKeyId）。**本文は含まない**ので📦"
        "（2026-07-30レビューで➖から変更）。実際の値は解決しない"),
    "EnableIAMDatabaseAuthentication": ("📦", "➖", "iamAuthentication", "--enable-iam-database-authentication",
        "IAMでのDB認証。§11のIAM章とセット"),
    "AvailabilityZone": ("📦", "➖", "availabilityZone", "--availability-zone",
        "AZ指定。**v1の地理階層はリージョンまで**（AZ=島の下位は§11）"),
    "DBInstance.DBSubnetGroupName": ("📦", "➖", "subnetGroup", "--db-subnet-group-name",
        "配置サブネット群。VPC=島（§11）。※`DBSubnetGroup` リソース型自体は対象外"),
    "NetworkType": ("📦", "➖", "networkType", "--network-type",
        "IPv4/デュアルスタック。v1にIP体系の表現が無い"),
    "Port": ("📦", "➖", "port", "--port",
        "接続ポート。v1の辺はポートを持たない（ALBのListenerが持つ概念）"),
    "DBName": ("📦", "➖", "databaseName", "--db-name",
        "作成するDB名。識別子であって性能・料金に効かない"),
    "DBInstanceIdentifier": ("📦", "➖", "instanceIdentifier", "--db-instance-identifier",
        "インスタンス名。ゲームのNodeIdが相当"),
    "LicenseModel": ("📦", "➖", "licenseModel", "--license-model",
        "ライセンス形態。PostgreSQL固定のv1では選択肢が無い"),
    "CACertificateIdentifier": ("📦", "➖", "caCertificate", "--ca-certificate-identifier",
        "CA証明書の識別子。ローテーション運用の題材だがv1に表現が無い"),
    "CertificateRotationRestart": ("📦", "➖", "", "--certificate-rotation-restart",
        "証明書更新時の再起動。CDKに対応propsが無い（caCertificate側で扱う）"),
    "DBParameterGroupName": ("📦", "➖", "parameterGroup", "--db-parameter-group-name",
        "エンジン内部設定の束。**中身（`DBParameterGroup` 型）は対象外**だが、参照は保持する"),
    "OptionGroupName": ("📦", "➖", "optionGroup", "--option-group-name", "同上（オプション群への参照）"),
    "CharacterSetName": ("📦", "➖", "characterSetName", "--character-set-name",
        "文字セット。エンジン内部設定"),
    "NcharCharacterSetName": ("📦", "➖", "", "--nchar-character-set-name",
        "NCHAR用文字セット（Oracle）。CDKに対応propsが無い"),
    "Timezone": ("📦", "➖", "timezone", "--timezone",
        "タイムゾーン（SQL Server）。エンジン内部設定"),
    "DedicatedLogVolume": ("📦", "🔨", "dedicatedLogVolume", "--dedicated-log-volume",
        "ログ専用ボリューム。IO軸に効きうるのでbで再評価する"),
    "EngineLifecycleSupport": ("📦", "➖", "engineLifecycleSupport", "--engine-lifecycle-support",
        "延長サポート。**課金に効く**のでbの候補"),
    "PromotionTier": ("📦", "➖", "", "--promotion-tier",
        "フェイルオーバー優先度（Aurora/レプリカ向け）。v1にレプリカ昇格の表現が無い"),
    "ReplicaMode": ("📦", "➖", "", "--replica-mode",
        "レプリカのモード（Oracle）。v1にリードレプリカが無い"),
    "AssociatedRoles": ("📦", "➖", "", "--associated-roles",
        "S3連携等のIAMロール。§11のIAM章"),
    "CustomIAMInstanceProfile": ("✅", "➖", "", "--custom-iam-instance-profile",
        "RDS Custom用。v1の範囲外なので**印は出さない**（docs/55 §6.1 の `Optional`）。"
        + COMMON),
    "DBSystemId": ("📦", "➖", "", "--db-system-id",
        "Oracle CDB用。v1の範囲外"),
    "DBSecurityGroups": ("📦", "➖", "", "--db-security-groups",
        "EC2-Classic時代のSG。VPCSecurityGroupsが後継"),
    "AdditionalStorageVolumes": ("📦", "➖", "", "",
        "追加ストレージボリューム。v1のストレージは単一"),
    "ProcessorFeatures": ("📦", "🔨", "", "--processor-features",
        "コア数・スレッド数の明示（一部エンジン）。**CPU軸に効きうる**のでbで再評価"),
    "UseDefaultProcessorFeatures": ("📦", "➖", "", "--use-default-processor-features", "同上"),
    "Domain": ("📦", "➖", "domain", "--domain",
        "Active Directory参加。認証基盤はv1の範囲外"),
    "DomainFqdn": ("📦", "➖", "domainFqdn", "--domain-fqdn", "同上（AD参加）"),
    "DomainOu": ("📦", "➖", "domainOu", "--domain-ou", "同上（AD参加）"),
    "DomainDnsIps": ("📦", "➖", "domainDnsIps", "--domain-dns-ips", "同上（AD参加）"),
    "DomainIAMRoleName": ("📦", "➖", "domainRole", "--domain-iam-role-name", "同上（AD参加）"),
    "MasterUsername": ("📦", "➖", "credentials", "--master-username",
        "**ユーザー名は秘密ではない**ので保持する（パスワード本文だけ➖）"),
    "ManageMasterUserPassword": ("📦", "➖", "manageMasterUserPassword", "--manage-master-user-password",
        "Secrets Manager管理に切り替えるフラグ。**フラグ自体は秘密ではない**。"
        "図鑑では「パスワードを持たない設計」の題材"),
    "MasterUserAuthenticationType": ("📦", "➖", "", "--master-user-authentication-type",
        "マスターユーザーの認証方式。方式名は秘密ではない"),
    "BackupTarget": ("📦", "➖", "", "--backup-target",
        "バックアップ先（Outposts等）。v1にOutpostsの表現が無い"),
    "AutomaticBackupReplicationRegion": ("📦", "➖", "", "--automatic-backup-replication-region",
        "バックアップの別リージョン複製。**リージョン機構（07 §10）と繋がる**のでbで再評価"),
    "AutomaticBackupReplicationRetentionPeriod": ("📦", "➖", "", "--automatic-backup-replication-retention-period", "同上"),
    "DBClusterIdentifier": ("📦", "➖", "", "--db-cluster-identifier",
        "Auroraクラスタへの所属。**Auroraはサービス追加候補**（docs/14 §4）"),
    "SourceDBInstanceIdentifier": ("📦", "➖", "sourceDatabaseInstance", "",
        "リードレプリカの元。CLIは別コマンド（create-db-instance-read-replica）"),
    "SourceDBClusterIdentifier": ("📦", "➖", "", "", "同上（クラスタから作る場合）"),
    "SourceDbiResourceId": ("📦", "➖", "", "", "復元元のリソースID。復元操作"),
    "SourceRegion": ("📦", "➖", "", "--source-region", "クロスリージョンレプリカの元リージョン"),
    "SourceDBInstanceAutomatedBackupsArn": ("📦", "➖", "", "", "復元元の自動バックアップARN。復元操作"),
    "DBSnapshotIdentifier": ("📦", "➖", "snapshotIdentifier", "",
        "スナップショットからの復元。CLIは別コマンド（restore-db-instance-from-db-snapshot）"),
    "DBClusterSnapshotIdentifier": ("📦", "➖", "", "", "同上（クラスタのスナップショット）"),
    "RestoreTime": ("📦", "➖", "restoreTime", "",
        "ポイントインタイム復元の時刻。CLIは別コマンド（restore-db-instance-to-point-in-time）"),
    "UseLatestRestorableTime": ("📦", "➖", "useLatestRestorableTime", "", "同上"),

    # ---- ➖ 持たない: 秘密の本文のみ ----
    "MasterUserPassword": ("➖", "➖", "credentials", "--master-user-password",
        "**パスワードの本文そのもの**。セーブファイルに書かない（庭園モードと同じ安全原則。docs/02 §1.3）。"
        "CFn/CDKへ書き出すときは Secrets Manager 参照にする"),
    # ---- 非推奨（2026-07-31・deprecated の自動➖をやめたため判断が要る）----
    "TdeCredentialArn": ("📦", "➖", "", "",
        "**非推奨**（TDE資格情報。Oracle/SQL Server向け）。**ARNは参照であって秘密の本文ではない**ので保持する（docs/15の線引き）"),
    "TdeCredentialPassword": ("➖", "➖", "", "",
        "**秘密の本文**（パスワード）。非推奨かどうかとは無関係に、`MasterUserPassword` と同じ理由で持たない。セーブに書かない（02 §1.3・docs/17 §6）。**非推奨だから➖なのではない**——理由を取り違えないこと"),
}

# 秘密の感度（docs/17 §6.1）。readOnly も含め全プロパティを明示する（理由は `__init__.py`）。
# =============================================================================
# `AWS::RDS::DBSubnetGroup`（docs/52・2026-08-16 に追加）
#
# RDS は `SubnetId` を持たず、`DBSubnetGroupName` で Subnet 群を参照する。この型が無いと
# どの Subnet 群に置いたかを正本に書けない。盤面の所属を決めるのは `SubnetIds` の1つだけ。
# AZ の条件（異なる AZ の2つ以上）はスキーマに無い（実測）。このゲームは AZ を扱わないので、
# 条件は課さず画面で言う（docs/52 §3.3）。
J_SUBNET_GROUP: dict[str, tuple[str, str, str, str, str]] = {
    # `Subnet.VpcId` / `RouteTable.VpcId` と同じ ✅🔨——囲いの所属を決めるが、
    # シムはまだ読んでいない（負荷も料金も変わらない）。
    "DBSubnetGroup.SubnetIds": ("✅", "🔨", "vpc.subnetIds", "--subnet-ids",
        "**RDS の所属を決める**（docs/52）。⚠️ **異なる AZ の2つ以上が実物の条件**だが、"
        "**このゲームは AZ を扱わない**ので条件は課さない"),
    # `DBInstance.DBSubnetGroupName` が指す名前。所属を決めるのは `SubnetIds` のほう
    "DBSubnetGroup.DBSubnetGroupName": ("📦", "➖", "name", "--db-subnet-group-name",
        "**この Group の名前**。`DBInstance.DBSubnetGroupName` が参照する"),
    # `DBInstance.Tags` と違って ✅ にしない——Group にコストは付かない
    "DBSubnetGroup.Tags": ("📦", "➖", "", "--tags",
        "ネスト型（2項目: Key, Value）。⚠️ **Group 自体に課金は無い**ので請求内訳に効かない"),
    # 必須なのに意味を持たない——書かないとテンプレートが通らないので保持する
    "DBSubnetGroup.DBSubnetGroupDescription": ("📦", "➖", "description", "--db-subnet-group-description",
        "**必須**（スキーマ実測）。⚠️ **ゲーム内で作るときは自動で入れる**（docs/52 §6）"),
}
J.update(J_SUBNET_GROUP)

SENS: dict[str, str] = dict.fromkeys([
    "AdditionalStorageVolumes",
    "AllocatedStorage",
    "AllowMajorVersionUpgrade",
    "ApplyImmediately",
    "AssociatedRoles",
    "AutoMinorVersionUpgrade",
    "AutomaticBackupReplicationKmsKeyId",
    "AutomaticBackupReplicationRegion",
    "AutomaticBackupReplicationRetentionPeriod",
    "AutomaticRestartTime",
    "AvailabilityZone",
    "BackupRetentionPeriod",
    "BackupTarget",
    "CACertificateIdentifier",
    "CertificateDetails",
    "CertificateRotationRestart",
    "CharacterSetName",
    "CopyTagsToSnapshot",
    "CustomIAMInstanceProfile",
    "DBClusterIdentifier",
    "DBClusterSnapshotIdentifier",
    "DBInstanceArn",
    "DBInstanceClass",
    "DBInstanceIdentifier",
    "DBInstanceStatus",
    "DBName",
    "DBParameterGroupName",
    "DBSecurityGroups",
    "DBSnapshotIdentifier",
    "DBInstance.DBSubnetGroupName",
    "DBSystemId",
    "DatabaseInsightsMode",
    "DbiResourceId",
    "DedicatedLogVolume",
    "DeleteAutomatedBackups",
    "DeletionProtection",
    "Domain",
    "DomainAuthSecretArn",
    "DomainDnsIps",
    "DomainFqdn",
    "DomainIAMRoleName",
    "DomainOu",
    "EnableCloudwatchLogsExports",
    "EnableIAMDatabaseAuthentication",
    "EnablePerformanceInsights",
    "Endpoint",
    "Engine",
    "EngineLifecycleSupport",
    "EngineVersion",
    "InstanceCreateTime",
    "Iops",
    "IsStorageConfigUpgradeAvailable",
    "KmsKeyId",
    "LatestRestorableTime",
    "LicenseModel",
    "ListenerEndpoint",
    "ManageMasterUserPassword",
    "MasterUserAuthenticationType",
    "MasterUserSecret",
    "MasterUsername",
    "MaxAllocatedStorage",
    "MonitoringInterval",
    "MonitoringRoleArn",
    "MultiAZ",
    "NcharCharacterSetName",
    "NetworkType",
    "OptionGroupName",
    "PercentProgress",
    "PerformanceInsightsKMSKeyId",
    "PerformanceInsightsRetentionPeriod",
    "Port",
    "PreferredBackupWindow",
    "PreferredMaintenanceWindow",
    "ProcessorFeatures",
    "PromotionTier",
    "PubliclyAccessible",
    "ReadReplicaDBClusterIdentifiers",
    "ReadReplicaDBInstanceIdentifiers",
    "ReplicaMode",
    "RestoreTime",
    "ResumeFullAutomationModeTime",
    "SecondaryAvailabilityZone",
    "SourceDBClusterIdentifier",
    "SourceDBInstanceAutomatedBackupsArn",
    "SourceDBInstanceIdentifier",
    "SourceDbiResourceId",
    "SourceRegion",
    "StatusInfos",
    "StorageEncrypted",
    "StorageThroughput",
    "StorageType",
    "DBInstance.Tags",
    "DBSubnetGroup.SubnetIds",
    "DBSubnetGroup.DBSubnetGroupDescription",
    "DBSubnetGroup.DBSubnetGroupArn",
    "DBSubnetGroup.DBSubnetGroupName",
    "DBSubnetGroup.Tags",
    "TdeCredentialArn",
    "Timezone",
    "UseDefaultProcessorFeatures",
    "UseLatestRestorableTime",
    "VPCSecurityGroups",
], "normal") | {
    "MasterUserPassword": "secret",
    "TdeCredentialPassword": "secret",
}

# パス単位の秘密（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
