"""EC2（`AWS::EC2::Instance`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない

**EC2でモデル化されているのは実質「インスタンスタイプ」だけ**。
`catalog.ron` の variant（`t3.micro` / `t3.small`）が容量と料金を決めており、
それ以外のプロパティはシムに何も効いていない。だから✅は4件しかない。

**`state` と `sim_effect` は別の軸**（2026-07-31レビュー指摘で訂正）。
以前ここに「📦 ⇒ ➖」と書いていたが、それはデータの偶然であって規約ではない。
docs/15 の定義が正——**`➖` は「実物でも性能・料金に影響しない」**、
**`🔨` は「効くはずだが未実装」**。だから **📦（保持のみ）でも 🔨 はありうる**:
実物では効くが、盤面の設計判断としてはまだ前面に出さない、という状態。
✅へ昇格するのは「効かせると決めた」ときで、それとは別の話。

**docs/16 の決定に依存する2件**（どちらも「v1では効かせない」と決めたので📦）:

| プロパティ | 依存する決定 |
|---|---|
| `CreditSpecification` | §11.3——T3の既定は Unlimited モードだが、**本作は追加CPUクレジット料金を未実装**なので「基本料金内で持続できる容量」＝ベースラインとして扱う |
| `BlockDeviceMappings` | §11.3a——`disk_io` は**インスタンス側の持続ベースライン**を使い、**ボリューム構成は未モデル化**する |

**秘密の感度**（docs/17 §6.1）は `tools/judgements/__init__.py` の `SENSITIVITY` が正本。
EC2では `UserData` と `LaunchTemplate` を `may-secret` にしている——**自由記述に資格情報が
入りうる**ため。保持はするがマスクする。**中身を走査して検出する方式は採らない**
（見逃すと「安全だと表示された秘密」ができる）。

cli_flag は `aws ec2 run-instances help` をローカル実行して照合した。
**cdk_prop は今回機械照合できなかった**（CDKドキュメント検索ツールがエラー）ので、
`aws-cdk-lib.aws_ec2.Instance` で確実なものだけ書き、**自信の無いものは空欄**にしている。
推測で埋めると「照合済み」に見えてしまうため（docs/15 の方針）。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ モデル化 — 盤面の設計判断として意味がある
    # =========================================================================
    "InstanceType": ("✅", "✅", "instanceType", "--instance-type",
        "**variant そのもの**（`t3.micro` / `t3.small`）。容量と料金の両方がここで決まる"
        "——EC2で**実際にシムへ効いている唯一のプロパティ**。"
        "docs/16 §11.3 で t3系の容量を**ベースライン**（micro=2vCPU×10%、small=2vCPU×20%）と"
        "決めたが、**実単位の投入はS3が保留中**なので現状は `LegacyRps`"),
    "SecurityGroupIds": ("✅", "🔨", "securityGroup", "--security-group-ids",
        "**CDKは部分対応（変換が要る）**: CFnは**配列**だがCDKの `InstanceProps.securityGroup` は"
        "**単数**（追加は `instance.addSecurityGroup()`）。"
        "**近似**: 現行の門（docs/07）はSGの概念を開閉2値で表すだけで、グループIDも"
        "ポート単位の許可も持たない（RDSの `VPCSecurityGroups`・ALBの `SecurityGroups` と同じ扱い）。"
        "3層分離（docs/14 §2——ノードのlisteners / 辺の宛先 / SGルール）が決まったら値を持つ"),
    "DisableApiTermination": ("✅", "🔨", "disableApiTermination", "--disable-api-termination",
        "誤終了の防止。**盤面では『撤去できない建物』として効かせる**（シムの数値ではなく操作の可否に効く）。"
        "RDSの `DeletionProtection` と同じ扱いに揃えたが、**近似であって同じものではない**——"
        "EC2のこれは **API経由の終了しか防がない**（OS内からのシャットダウン・"
        "Auto Scalingによる終了・AWS側の予定イベントによる終了は防げない）。"
        "盤面で「絶対に消えない」と見せると実物より強い保証を与えることになる"),
    "Tags": ("✅", "🔨", "", "--tag-specifications",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う。"
        "※CLIは `run-instances` では `--tag-specifications`（`--tags` ではない）"),

    # =========================================================================
    # 📦 保持のみ — 実物には在るが、v1では盤面の判断にならない
    # =========================================================================
    # ---- 容量・性能に関わるが、docs/16 で「v1では効かせない」と決めたもの ----
    "CreditSpecification": ("📦", "🔨", "creditSpecification", "--credit-specification",
        "**T3のクレジットモード**（standard / unlimited）。**効かせると決めたら✅へ昇格する**。"
        "docs/16 §11.3 の決定——既定の unlimited は追加料金でベースライン超過を継続できるが、"
        "**本作は追加CPUクレジット料金を未実装**なので、容量は「基本料金内で持続できる分」＝"
        "ベースラインとして扱う。ここを効かせるにはクレジット残高という状態量が要る（§10）"),
    "BlockDeviceMappings": ("📦", "🔨", "blockDevices", "--block-device-mappings",
        "**EBSボリュームの構成**（サイズ・種類・IOPS）。docs/16 §11.3a で"
        "**ボリューム構成は未モデル化**と決めた——`disk_io` にはインスタンス側の持続ベースライン"
        "（t3.micro 500 / t3.small 1,000 IOPS）を使う。実効は `min(インスタンス, ボリューム)` なので、"
        "ここを効かせると細いボリュームで詰まる盤面が作れる。**その判断をした時点で✅へ昇格**"),
    "EbsOptimized": ("📦", "➖", "ebsOptimized", "--ebs-optimized",
        "EBS最適化。**t3は既定で有効**で選択の余地が実質無い。"
        "ボリューム未モデル化（上記）と同じ理由でシムに効かない"),
    "CpuOptions": ("📦", "🔨", "", "--cpu-options",
        "コア数・スレッド/コアの上書き（vCPU数を減らせる）。**容量に効きうる**が、"
        "v1は**variantが容量を決める**モデルなので、ここを効かせると2つの正が並ぶ。"
        "variantの外で容量を変える話＝docs/14の「能力オーバーライド」（💡）と同じ論点"),
    "Volumes": ("📦", "➖", "", "",
        "**既存EBSボリュームの追加アタッチ**（`BlockDeviceMappings` は作成時の定義で別物）。"
        "ボリューム未モデル化。CLIは `run-instances` に無い（`attach-volume` が別コマンド）"),

    # ---- ネットワーク・配置 ----
    "SubnetId": ("📦", "➖", "vpcSubnets", "--subnet-id",
        "配置先サブネット。**v1にVPC/サブネットの概念が無い**（リージョンまで。docs/07 §10）。"
        "§11のパブリック/プライベート可視化を作るときに要る"),
    "NetworkInterfaces": ("📦", "➖", "", "--network-interfaces",
        "ENIの明示指定。**`AssociatePublicIpAddress` を含むので §11 の公開/非公開判定に要る**が、"
        "EC2は単一プロパティで決まらない（サブネットの属性との組み合わせ）。"
        "ALBの `Scheme`・RDSの `PubliclyAccessible` に相当するものがEC2には無い"),
    "SecurityGroups": ("📦", "➖", "", "--security-groups",
        "**名前でのSG指定**（default VPC / EC2-Classic 向けの旧経路）。"
        "VPCでは `SecurityGroupIds`（✅）を使うので、こちらは往復のために保持するだけ"),
    "AvailabilityZone": ("📦", "➖", "availabilityZone", "",
        "**v1にAZの概念が無い**（リージョンまで）。ASGの `AvailabilityZones` と同じ扱い。"
        "CLIは `run-instances` では `--placement` の中"),
    "PlacementGroupName": ("📦", "➖", "placementGroup", "",
        "クラスタ/スプレッド配置。AZ以下の物理配置なのでv1の粒度に無い。CLIは `--placement` の中"),
    "Tenancy": ("📦", "➖", "", "",
        "共有/専有/専有ホスト。**料金の前提**（provenance §2 で「共有テナンシー」に固定）だが、"
        "選ばせると実額の前提が崩れるのでv1では固定。CLIは `--placement` の中"),
    "Affinity": ("📦", "➖", "", "",
        "専有ホストへの再配置の親和性。専有ホスト（`HostId`）とセットで、v1の粒度に無い"),
    "HostId": ("📦", "➖", "", "",
        "専有ホストのID。**参照**（docs/15の線引きで識別子は📦）"),
    "HostResourceGroupArn": ("📦", "➖", "", "",
        "専有ホストのリソースグループARN。**参照**"),
    "PrivateIpAddress": ("📦", "➖", "privateIpAddress", "",
        "プライベートIPの固定指定。v1にアドレスの概念が無い"),
    "PrivateDnsNameOptions": ("📦", "➖", "", "--private-dns-name-options",
        "プライベートDNS名の形式（IPベース/リソース名ベース）。名前解決の細部"),
    "Ipv6AddressCount": ("📦", "➖", "", "--ipv6-address-count",
        "IPv6アドレスの割り当て数。v1にアドレスの概念が無い"),
    "Ipv6Addresses": ("📦", "➖", "", "--ipv6-addresses", "同上（明示指定版）"),
    "SourceDestCheck": ("📦", "➖", "sourceDestCheck", "",
        "送信元/宛先チェック。**NATインスタンスを作るときに無効化する**もので、"
        "v1にルーティングの概念が無い"),

    # ---- 起動時の中身（何が動いているか） ----
    "ImageId": ("📦", "➖", "machineImage", "--image-id",
        "**CDKは部分対応（変換が要る）**: `machineImage` は `IMachineImage`（ルックアップ）で、"
        "AMI IDの文字列を直接渡す口ではない（`MachineImage.genericLinux()` 等を経由する）。"
        "AMI。**RDSの `Engine` と同じ構図**——v1では選ばせない（ゲームは『EC2の上で何が動くか』を"
        "持たず、Roleで振る舞いが決まる）。中身を選ばせると決めたら✅へ昇格する"),
    "UserData": ("📦", "➖", "userData", "--user-data",
        "起動スクリプト。**ゲームに『何をインストールするか』の概念が無い**。"
        "往復では保持する（base64のまま落とさない）が、**`sensitivity=may-secret`**——"
        "**自由記述なので資格情報やトークンが入りうる**（docs/17 §6.1）。"
        "UI・ログ・スクリーンショットではマスクし、通常セーブには入れない。"
        "**中身を走査して秘密を検出する方式は採らない**（見逃すと「安全だと表示された秘密」ができる）"),
    "IamInstanceProfile": ("✅", "➖", "role", "--iam-instance-profile",
        "**CDKは部分対応（変換が要る）**: CFnは**既存インスタンスプロファイルの名前**だが、"
        "CDKの `role` は `IRole`（プロファイルはCDKが作る）。**別物**。"
        "⚠️ **無いと AWS API を1つも呼べない**（SSM でのログインも不可）が、**通信は流れる**ので"
        "**壊れているように見えない**——**鍵の印を出す**（docs/55 §6.1 の `Expected`）。"
        "⚠️ **`Ref` はプロファイル名を返し、EC2 は名前を受ける**ので `Ref` が正しい形。"
        "⚠️ **2026-08-18 に 📦 から ✅ へ上げた**（docs/55 §8.2 段2）——"
        "**📦 は編集できない**ので、**取り込んだプロファイルを手で指せなかった**。"
        "⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**"
        "参照であって秘密の本文ではないので保持する（docs/15の線引き）"),
    "KeyName": ("📦", "➖", "keyPair", "--key-name",
        "**CDKは部分対応（変換が要る）**: `keyPair` は `IKeyPair` で、名前の文字列とは別物"
        "（`keyName` は非推奨）。"
        "SSHキーペアの**名前＝参照**（秘密鍵の本文ではない）。ゲームに接続手段の概念が無い"),
    "SsmAssociations": ("📦", "➖", "", "",
        "SSM State Manager の関連付け。構成管理はv1の対象外。CLIは `run-instances` に無い"),
    "MetadataOptions": ("📦", "➖", "requireImdsv2", "--metadata-options",
        "IMDSの設定（v2必須化・ホップ数）。**セキュリティ章と関係する**が、"
        "v1にインスタンスメタデータの概念が無い。CDKの `requireImdsv2` は一部だけ対応"),
    "AdditionalInfo": ("📦", "➖", "", "--additional-info",
        "予約済み（AWS内部用）。`writeOnly` なので実状態からは読めない（docs/17 §2）"),

    # ---- 運用・ライフサイクル ----
    "InstanceInitiatedShutdownBehavior": ("📦", "➖", "instanceInitiatedShutdownBehavior",
        "--instance-initiated-shutdown-behavior",
        "OS内シャットダウン時に stop するか terminate するか。"
        "**ゲームに停止状態が無い**（建物は在るか無いか）"),
    "HibernationOptions": ("📦", "➖", "", "--hibernation-options",
        "休止状態。停止状態そのものがv1に無い"),
    "Monitoring": ("📦", "➖", "detailedMonitoring", "--monitoring",
        "詳細モニタリング（1分粒度）。**追加料金は発生するが、それはCloudWatchの料金**で、"
        "`catalog-provenance.md` §3 が **⬜v1除外**（理由: 本作に監視サービスが無い）と"
        "決めている。Fargateの `EphemeralStorage` を✅にしたのは**同一サービス内の課金**"
        "だからで、基準は食い違っていない。さらにASGの `MetricsCollection` と同じく"
        "**v1にメトリクスという概念が無い**（利用率は需要shareから直接出している）。"
        "**性能そのものには影響しない**ので `sim_effect` は ➖ が正確（料金は別サービスで対象外）。"
        "⚠️ **2026-09-08 に据え置きと決めた**（docs/68 §2 ③④）——**CloudWatch は入れるが料金を入れない**ので、**昇格しても選ぶ理由が画面に出ない**。**メトリクスの粒度による警報遅延と、その料金をモデル化する段で再評価する**"),
    "PropagateTagsToVolumeOnCreation": ("📦", "➖", "propagateTagsToVolumeOnCreation", "",
        "タグをボリュームへ伝播するか。ボリューム未モデル化。`writeOnly`"),
    "LaunchTemplate": ("📦", "➖", "", "--launch-template",
        "起動テンプレートの**参照**。ASGの `LaunchTemplate` と同じ構図で、"
        "テンプレート側に実際の設定が入る（＝この行だけでは中身が分からない）。"
        "**参照なので `may-secret` にはしない**（2026-07-31レビュー指摘）——秘密が入りうるのは**参照先の `LaunchTemplateData`**（ASG側で `may-secret`）。ここまでマスクすると無害な参照が往復で壊れる。"
        "`createOnly|writeOnly`"),
    "LicenseSpecifications": ("📦", "➖", "", "--license-specifications",
        "License Manager の設定。持ち込みライセンスはv1の対象外"),

    # ---- 旧世代・廃止済み ----
    "KernelId": ("📦", "➖", "", "--kernel-id",
        "**準仮想化（PV）時代のカーネルID**。現行世代では使わないが、"
        "古いテンプレートに書かれていれば往復させる"),
    "RamdiskId": ("📦", "➖", "", "--ramdisk-id", "同上（RAMディスク）"),
    "ElasticGpuSpecifications": ("📦", "➖", "", "--elastic-gpu-specification",
        "**Elastic Graphics は新規利用不可**。往復のために保持する"),
    "ElasticInferenceAccelerators": ("📦", "➖", "", "--elastic-inference-accelerators",
        "**Elastic Inference は新規利用不可**（Fargateの `InferenceAccelerators` と同じ）"),
    "EnclaveOptions": ("📦", "➖", "", "--enclave-options",
        "Nitro Enclaves。隔離実行環境はv1の対象外"),
}

# 秘密の感度（docs/17 §6.1）。readOnly も含め全プロパティを明示する（理由は `__init__.py`）。
SENS: dict[str, str] = dict.fromkeys([
    "AdditionalInfo",
    "Affinity",
    "AvailabilityZone",
    "BlockDeviceMappings",
    "CpuOptions",
    "CreditSpecification",
    "DisableApiTermination",
    "EbsOptimized",
    "ElasticGpuSpecifications",
    "ElasticInferenceAccelerators",
    "EnclaveOptions",
    "HibernationOptions",
    "HostId",
    "HostResourceGroupArn",
    "IamInstanceProfile",
    "ImageId",
    "InstanceId",
    "InstanceInitiatedShutdownBehavior",
    "InstanceType",
    "Ipv6AddressCount",
    "Ipv6Addresses",
    "KernelId",
    "KeyName",
    "LaunchTemplate",
    "LicenseSpecifications",
    "MetadataOptions",
    "Monitoring",
    "NetworkInterfaces",
    "PlacementGroupName",
    "PrivateDnsName",
    "PrivateDnsNameOptions",
    "PrivateIp",
    "PrivateIpAddress",
    "PropagateTagsToVolumeOnCreation",
    "PublicDnsName",
    "PublicIp",
    "RamdiskId",
    "SecurityGroupIds",
    "SecurityGroups",
    "SourceDestCheck",
    "SsmAssociations",
    "State",
    "SubnetId",
    "Tags",
    "Tenancy",
    "Volumes",
    "VpcId",
], "normal") | {
    "UserData": "may-secret",
}

# パス単位の秘密（docs/17 §6.1）。スキーマ走査で該当なし。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}


# どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。型の末尾 -> 組の並び。
# 生スキーマの `required` には載らない（2026-11-16 に5型で確認）ので、人が書く判断である。
# 根拠: https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-ec2-instance.html（2026-11-16 確認）——AMI はここか Launch Template のどちらかで指定する
REQUIRED_ANY: dict[str, list[tuple[str, ...]]] = {
    "Instance": [("ImageId", "LaunchTemplate")],
}
