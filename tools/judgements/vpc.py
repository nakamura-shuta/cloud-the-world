"""ネットワークの境界（VPC・Subnet・ルート・IGW・NAT・SG）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

設計は [docs/28](../../docs/history/28-network-boundaries.md)。**8型をまとめて入れる**——
`SubnetRouteTableAssociation` を外すと「RouteTable は VPC に属し、Subnet との
結び付きは別リソース」という**1対多の構造が台帳から落ちる**（§2.3）。

## 判断の3群

| 群 | 型 | v1での扱い |
|---|---|---|
| **囲いの主リソース候補** | `VPC` / `Subnet` | 盤面の**囲い**になる（§2.1）。境界そのものを決める項目は✅ |
| **建物表示のみ** | `NatGateway` | ⚠️ **課金される実体**なので建物として描くが、**v1では作れない**（§2.3.1） |
| **関係表示のみ** | `RouteTable` / `SubnetRouteTableAssociation` / `Route` / `InternetGateway` | 取り込んで囲いの近くに出すだけ。**作成・所有・自動関連付けはやらない** |
| **保持・表示のみ** | `SecurityGroup` | ⚠️ **到達判定に使わない**（§3.3）——ポートの概念が盤面にまだ無い |

## ✅ にした基準——**境界と到達性を決めるものだけ**

このプロジェクトの `✅` は「**シムかゲームの概念に写像されている**」意味である
（docs/15）。ネットワークで写像先が在るのは次の2つに限る:

1. **どの囲いに属するか**（`Subnet.VpcId` / `NatGateway.SubnetId` 等）
   ——盤面の入れ子がこれで決まる
2. **その Subnet が public か private か**（`Route` の行き先・`MapPublicIpOnLaunch`）
   ——docs/28 §3.2 の到達判定が読む

⚠️ **CIDR は ✅ にしない。** `CidrBlock` はネットワークの中心概念に見えるが、
**v1のシムにはIPアドレスという概念が無い**——到達性は「同じVPCか」「同じリージョンか」
で決めており、アドレスの重なりを計算していない。効かないものを ✅ にすると
**設定した効果があると学ばせて嘘を教える**（docs/18 §5.5.1）。📦 で保持する。

## ⚠️ `SecurityGroup` を対象外から昇格させた

これまで `EXCLUDED_RESOURCES` に「SGは**門**として実装済み（docs/07）」として
入れていた。⚠️ **その「門」は `gate_open` という盤面の真偽値**であって、
**SGとは別物**である——SGはリソースとして正本に在り、取り込みで落としてはいけない。

昇格させるが、**到達判定には使わない**（📦保持のみ）。SGを効かせるには
「どのポートを誰に開けるか」が要り、**ポートという概念が盤面にまだ無い**。
無い概念の上に判定を作ると、**画面に出せない理由で線が引けなくなる**（docs/28 §3.3）。

## `Route` の行き先が9通りある件

`GatewayId` / `NatGatewayId` / `TransitGatewayId` / `VpcPeeringConnectionId` …と、
行き先を指すプロパティが9つ並ぶ。**v1が読むのは `GatewayId`（IGW）と `NatGatewayId` の
2つだけ**で、これが「その Subnet が public か private か」を決める。
残りは 📦 ——**保持はするが、公開判定には使わない**（Transit Gateway や
ピアリングは docs/28 §5 で「後段」と決めた対象）。

cli_flag は埋めていない。EC2のネットワーク系は `aws ec2 create-subnet` のように
**操作API単位**で、プロパティ名とフラグが1対1に対応しない（SQSの `--attributes` と同じ事情）。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # AWS::EC2::VPC —— 囲いの主リソース候補
    # =========================================================================
    "VPC.Tags": ("✅", "🔨", "", "",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う"),

    "VPC.CidrBlock": ("📦", "➖", "cidrBlock", "",
        "VPCのアドレス範囲。⚠️ **✅にしない**——**v1のシムにIPアドレスの概念が無い**。"
        "到達性は「同じVPCか」で決めており、アドレスの重なりを計算していない。"
        "実物でも性能・料金には影響しないので `sim_effect` は ➖"),
    "VPC.EnableDnsHostnames": ("📦", "➖", "enableDnsHostnames", "",
        "VPC内でDNSホスト名を割り当てるか。名前解決の表現がv1に無い"),
    "VPC.EnableDnsSupport": ("📦", "➖", "enableDnsSupport", "",
        "VPC内のDNS解決。同上"),
    "VPC.InstanceTenancy": ("📦", "🔨", "defaultInstanceTenancy", "",
        "**専有ホストにするか**（`default` / `dedicated`）。⚠️ **料金が変わる**ので "
        "`sim_effect` は 🔨 ——専有は割高だが、v1の料金モデルに占有の軸が無い"),
    "VPC.Ipv4IpamPoolId": ("📦", "➖", "ipv4IpamPoolId", "",
        "IPAMプールからCIDRを自動割当。アドレス管理の表現がv1に無い"),
    "VPC.Ipv4NetmaskLength": ("📦", "➖", "ipv4NetmaskLength", "",
        "IPAM割当時のマスク長。同上"),
    "VPC.VpcEncryptionControl": ("📦", "➖", "", "",
        "VPC内通信の暗号化制御。⚠️ **保持だけする**——暗号化の有無を表す概念がv1に無く、"
        "落とすと往復で消える（docs/17 §4）"),

    # =========================================================================
    # AWS::EC2::Subnet —— 囲いの主リソース候補
    # =========================================================================
    "Subnet.VpcId": ("✅", "🔨", "vpc", "",
        "⚠️ **どのVPCに属するか**——**盤面の入れ子がこれで決まる**（docs/28 §2.1）。"
        "Subnetの囲いをVPCの囲いの中に描く根拠であり、到達判定（§3.2 段3）が読む"),
    "Subnet.MapPublicIpOnLaunch": ("✅", "🔨", "mapPublicIpOnLaunch", "",
        "⚠️ **publicサブネットかどうかの手掛かり**（docs/28 §3.2）。"
        "厳密にはルート表の行き先で決まるが、**この旗が立っていれば公開前提**として描く。"
        "⚠️ **これだけでpublicと断定しない**——`Route.GatewayId` と併せて判断する"),
    "Subnet.AvailabilityZone": ("📦", "➖", "availabilityZone", "",
        "⚠️ **AZをどう出すかは未決**（docs/28 §8）。層に入れると VPC ⊃ AZ ⊃ Subnet の3段になる。"
        "v1は**Subnetに字で書く**想定なので、保持まで"),
    "Subnet.AvailabilityZoneId": ("📦", "➖", "availabilityZoneId", "",
        "AZのID表記（`apne1-az1`）。⚠️ **`AvailabilityZone` と同じものを別の綴りで指す**——"
        "どちらも来るので両方保持する"),
    "Subnet.CidrBlock": ("📦", "➖", "cidrBlock", "",
        "サブネットのアドレス範囲。VPCの `CidrBlock` と同じ理由で📦（IPの概念が無い）"),
    "Subnet.AssignIpv6AddressOnCreation": ("📦", "➖", "assignIpv6AddressOnCreation", "",
        "IPv6アドレスの自動割当。IPの概念が無い"),
    "Subnet.EnableDns64": ("📦", "➖", "enableDns64", "",
        "IPv6専用サブネットからIPv4へ出るためのDNS変換。同上"),
    "Subnet.EnableLniAtDeviceIndex": ("📦", "➖", "", "",
        "Outpost のローカルネットワークインタフェース。v1にOutpostの表現が無い"),
    "Subnet.Ipv6CidrBlock": ("📦", "➖", "ipv6CidrBlock", "",
        "IPv6のアドレス範囲。IPの概念が無い"),
    "Subnet.Ipv6IpamPoolId": ("📦", "➖", "", "",
        "IPAMプールからIPv6 CIDRを自動割当。同上"),
    "Subnet.Ipv6Native": ("📦", "➖", "ipv6Native", "",
        "IPv6専用サブネットにするか。同上"),
    "Subnet.Ipv6NetmaskLength": ("📦", "➖", "", "",
        "IPAM割当時のIPv6マスク長。同上"),
    "Subnet.Ipv4IpamPoolId": ("📦", "➖", "", "",
        "IPAMプールからIPv4 CIDRを自動割当。同上"),
    "Subnet.Ipv4NetmaskLength": ("📦", "➖", "", "",
        "IPAM割当時のIPv4マスク長。同上"),
    "Subnet.OutpostArn": ("📦", "➖", "", "",
        "Outpost上のサブネット。v1にOutpostの表現が無い"),
    "Subnet.PrivateDnsNameOptionsOnLaunch": ("📦", "➖", "", "",
        "起動するインスタンスのDNS名の付け方。名前解決の表現がv1に無い"),
    "Subnet.Tags": ("✅", "🔨", "", "",
        "**コスト配分タグ**（docs/15）。CDKは `Tags.of(...)`"),

    # =========================================================================
    # AWS::EC2::RouteTable —— 関係表示のみ
    # =========================================================================
    "RouteTable.VpcId": ("✅", "🔨", "vpc", "",
        "⚠️ **RouteTable は VPC に属する**（Subnetではない・docs/28 §2.3）。"
        "Subnet との結び付きは `SubnetRouteTableAssociation` という別リソースで、"
        "**1つのRouteTableが複数Subnetに関連しうる**。ここを取り違えると1対多を1対1へ潰す"),
    "RouteTable.Tags": ("✅", "🔨", "", "", "**コスト配分タグ**（docs/15）"),

    # =========================================================================
    # AWS::EC2::SubnetRouteTableAssociation —— 関係そのもの
    # =========================================================================
    "SubnetRouteTableAssociation.RouteTableId": ("✅", "🔨", "routeTable", "",
        "⚠️ **この型が「RouteTable ↔ Subnet」の関係そのもの**である（docs/28 §2.3）。"
        "囲いの近くに「このSubnetに関連しているRouteTable」を出す根拠がここ"),
    "SubnetRouteTableAssociation.SubnetId": ("✅", "🔨", "subnet", "",
        "同上（関係の片側）。**参照から導出する**ので、v1では作らず読むだけ"),

    # =========================================================================
    # AWS::EC2::Route —— 公開判定に使うのは2つだけ
    # =========================================================================
    "Route.RouteTableId": ("✅", "🔨", "routeTable", "",
        "⚠️ **Route は RouteTable に属する**（Subnetでも VPCでもない・docs/28 §2.3）"),
    "Route.GatewayId": ("✅", "🔨", "gateway", "",
        "⚠️ **公開判定の要**（docs/28 §3.2）——`0.0.0.0/0` の行き先がIGWなら**publicサブネット**。"
        "`Subnet.MapPublicIpOnLaunch` だけでは断定できないので、こちらと併せて読む"),
    "Route.NatGatewayId": ("✅", "🔨", "natGateway", "",
        "⚠️ **公開判定の要**——`0.0.0.0/0` の行き先がNATなら**privateサブネットの外向き**。"
        "IGW行きと区別できないと、privateをpublicと読み違える"),
    "Route.DestinationCidrBlock": ("📦", "➖", "destinationCidrBlock", "",
        "⚠️ **`0.0.0.0/0` かどうかだけは公開判定で見る**が、"
        "アドレス範囲としての意味（重なり・経路長）はv1に無いので📦"),
    "Route.DestinationIpv6CidrBlock": ("📦", "➖", "destinationIpv6CidrBlock", "",
        "IPv6側の行き先範囲。IPの概念が無い"),
    "Route.DestinationPrefixListId": ("📦", "➖", "destinationPrefixListId", "",
        "AWSサービスのIP範囲をまとめた一覧を宛先にする。同上"),
    "Route.EgressOnlyInternetGatewayId": ("📦", "➖", "egressOnlyInternetGateway", "",
        "IPv6の外向き専用ゲートウェイ。**v1の公開判定には使わない**（IPv6の表現が無い）"),
    "Route.InstanceId": ("📦", "➖", "instanceId", "",
        "NATインスタンス等へルーティングする古い形。**NAT Gatewayを対象にしたので使わない**"),
    "Route.NetworkInterfaceId": ("📦", "➖", "networkInterfaceId", "",
        "ENIへ直接ルーティング。v1にENIの表現が無い"),
    "Route.TransitGatewayId": ("📦", "➖", "transitGateway", "",
        "⚠️ **後段の対象**（docs/28 §5）——VPC間・オンプレ接続はv1で実装しないと決めた"),
    "Route.VpcPeeringConnectionId": ("📦", "➖", "vpcPeeringConnection", "",
        "⚠️ **後段の対象**（docs/28 §5）——VPC間は「境界の上に門を描く」と決めたが実装しない"),
    "Route.VpcEndpointId": ("📦", "➖", "vpcEndpoint", "",
        "VPCエンドポイント（PrivateLink）。docs/14 §2.5 の後段対象"),
    "Route.CarrierGatewayId": ("📦", "➖", "carrierGateway", "",
        "Wavelength（通信事業者網）向け。v1の対象外"),
    "Route.CoreNetworkArn": ("📦", "➖", "coreNetworkArn", "",
        "Cloud WAN のコアネットワーク。同上"),
    "Route.LocalGatewayId": ("📦", "➖", "localGatewayId", "",
        "Outpost のローカルゲートウェイ。同上"),
    "Route.OdbNetworkArn": ("📦", "➖", "", "",
        "Oracle Database@AWS 向けネットワーク。同上"),

    # =========================================================================
    # AWS::EC2::InternetGateway —— 関係表示のみ
    # =========================================================================
    "InternetGateway.Tags": ("✅", "🔨", "", "", "**コスト配分タグ**（docs/15）"),

    # =========================================================================
    # AWS::EC2::VPCGatewayAttachment —— IGW と VPC を結ぶ唯一の型（2026-08-12追加）
    # =========================================================================
    # IGW は `VpcId` を持たない（プロパティは readOnly の `InternetGatewayId` と `Tags` だけ）ので、
    # 「この VPC の IGW」はこの型を経由しないと言えない（docs/35 §1）。
    "VPCGatewayAttachment.VpcId": ("✅", "🔨", "vpc", "",
        "⚠️ **この型が「VPC ↔ IGW」の関係そのもの**である。"
        "IGW側に `VpcId` が無いので、**ここを落とすとIGWがどのVPCの物か言えなくなる**"),
    "VPCGatewayAttachment.InternetGatewayId": ("✅", "🔨", "internetGateway", "",
        "同上（関係の片側）。⚠️ **公開判定の前提**——"
        "`0.0.0.0/0` の `Route` がこのIGWを指していて初めて publicサブネットと言える（docs/35 §6.2）"),
    "VPCGatewayAttachment.VpnGatewayId": ("📦", "➖", "vpnGateway", "",
        "オンプレ接続用の仮想プライベートゲートウェイ。⚠️ **後段の対象**（docs/28 §5）——"
        "`Route.TransitGatewayId` と同じ理由でv1では実装しない"),

    # =========================================================================
    # AWS::EC2::NatGateway —— 建物として描くが v1では作れない
    # =========================================================================
    "NatGateway.SubnetId": ("✅", "🔨", "subnet", "",
        "⚠️ **どのSubnetに置くか**——**建物として描く位置がこれで決まる**（docs/28 §2.3.1）。"
        "NATは**単一の `SubnetId`** を持つので、囲いをまたいで動かせる側に入る（§4.2.1）"),
    "NatGateway.ConnectivityType": ("✅", "🔨", "connectivityType", "",
        "⚠️ **`public` か `private` か**——publicなら外向き（IGW経由）、privateならVPC内だけ。"
        "**課金も挙動も変わる**ので、建物として描くときに見せる必要がある"),
    "NatGateway.Tags": ("✅", "🔨", "", "", "**コスト配分タグ**（docs/15）"),
    "NatGateway.AllocationId": ("📦", "➖", "allocationId", "",
        "public NATに付けるElastic IP。⚠️ **EIP自体もv1に無い**（`AWS::EC2::EIP` は対象外）"),
    "NatGateway.VpcId": ("📦", "➖", "", "",
        "⚠️ **`SubnetId` から辿れる**（Subnet が VpcId を持つ）ので、囲いの入れ子には使わない。"
        "取り込んだ値は落とさず保持する"),
    "NatGateway.AvailabilityMode": ("📦", "🔨", "", "",
        "AZ冗長の持ち方。⚠️ **可用性は料金と障害挙動に効く**ので `sim_effect` は 🔨 だが、"
        "v1のシムにAZ障害の表現が無い"),
    "NatGateway.AvailabilityZoneAddresses": ("📦", "➖", "", "",
        "AZごとのアドレス割当。IPの概念が無い"),
    "NatGateway.MaxDrainDurationSeconds": ("📦", "➖", "maxDrainDurationSeconds", "",
        "削除時に既存接続を待つ秒数。**接続の寿命という概念がv1に無い**"),
    "NatGateway.PrivateIpAddress": ("📦", "➖", "privateIpAddress", "",
        "private NATのアドレス。IPの概念が無い"),
    "NatGateway.SecondaryAllocationIds": ("📦", "➖", "secondaryAllocationIds", "",
        "追加のElastic IP。⚠️ **ポート枯渇を避けるための設定**だが、"
        "ポートの概念が盤面に無い（docs/28 §3.3 と同じ理由）"),
    "NatGateway.SecondaryPrivateIpAddressCount": ("📦", "➖", "", "",
        "追加のプライベートアドレス数。同上"),
    "NatGateway.SecondaryPrivateIpAddresses": ("📦", "➖", "", "",
        "追加のプライベートアドレス。同上"),

    # =========================================================================
    # AWS::EC2::SecurityGroup —— 保持・表示のみ（到達判定には使わない）
    # =========================================================================
    "SecurityGroup.VpcId": ("✅", "🔨", "vpc", "",
        "⚠️ **どのVPCのSGか**。SGは**建物に付く設定**（docs/28 §2.3）なので囲いにはしないが、"
        "VPCをまたいで付けられないことは正本から読める必要がある"),
    "SecurityGroup.Tags": ("✅", "🔨", "", "", "**コスト配分タグ**（docs/15）"),
    "SecurityGroup.GroupDescription": ("📦", "➖", "description", "",
        "**必須**の説明文。実物でも性能・料金に影響しない"),
    "SecurityGroup.GroupName": ("📦", "➖", "securityGroupName", "",
        "SGの名前。同上"),
    "SecurityGroup.SecurityGroupIngress": ("📦", "🔨", "", "",
        "⚠️ **到達判定には使わない**（docs/28 §3.3）——「どのポートを誰に開けるか」であり、"
        "**ポートという概念が盤面にまだ無い**。無い概念の上に判定を作ると、"
        "**画面に出せない理由で線が引けなくなる**。ポートを扱うと決めた時点で✅へ昇格する"),
    "SecurityGroup.SecurityGroupEgress": ("📦", "🔨", "", "",
        "同上（外向き）。⚠️ **既定で全許可**なので、書かれていないことが「閉じている」を意味しない"),
}


# =============================================================================
# 秘密の感度（docs/17 §6.1）
# =============================================================================
# 全プロパティを明示する（理由は `__init__.py`）。ネットワーク系に秘密は無い——
# どの型も「アドレスと関係」しか持たない。SG の `SecurityGroupIngress` も `normal`
# （「どこから来てよいか」であって、見えて困る値ではない）。
SENS: dict[str, str] = dict.fromkeys([
    "VPC.CidrBlock",
    "VPC.CidrBlockAssociations",
    "VPC.DefaultNetworkAcl",
    "VPC.DefaultSecurityGroup",
    "VPC.EnableDnsHostnames",
    "VPC.EnableDnsSupport",
    "VPC.InstanceTenancy",
    "VPC.Ipv4IpamPoolId",
    "VPC.Ipv4NetmaskLength",
    "VPC.Ipv6CidrBlocks",
    "VPC.Tags",
    "VPC.VpcEncryptionControl",
    "VPC.VpcId",
    "Subnet.AssignIpv6AddressOnCreation",
    "Subnet.AvailabilityZone",
    "Subnet.AvailabilityZoneId",
    "Subnet.BlockPublicAccessStates",
    "Subnet.CidrBlock",
    "Subnet.EnableDns64",
    "Subnet.EnableLniAtDeviceIndex",
    "Subnet.Ipv4IpamPoolId",
    "Subnet.Ipv4NetmaskLength",
    "Subnet.Ipv6CidrBlock",
    "Subnet.Ipv6CidrBlocks",
    "Subnet.Ipv6IpamPoolId",
    "Subnet.Ipv6Native",
    "Subnet.Ipv6NetmaskLength",
    "Subnet.MapPublicIpOnLaunch",
    "Subnet.NetworkAclAssociationId",
    "Subnet.OutpostArn",
    "Subnet.PrivateDnsNameOptionsOnLaunch",
    "Subnet.SubnetId",
    "Subnet.Tags",
    "Subnet.VpcId",
    "RouteTable.RouteTableId",
    "RouteTable.Tags",
    "RouteTable.VpcId",
    "SubnetRouteTableAssociation.Id",
    "SubnetRouteTableAssociation.RouteTableId",
    "SubnetRouteTableAssociation.SubnetId",
    "Route.CarrierGatewayId",
    "Route.CidrBlock",
    "Route.CoreNetworkArn",
    "Route.DestinationCidrBlock",
    "Route.DestinationIpv6CidrBlock",
    "Route.DestinationPrefixListId",
    "Route.EgressOnlyInternetGatewayId",
    "Route.GatewayId",
    "Route.InstanceId",
    "Route.LocalGatewayId",
    "Route.NatGatewayId",
    "Route.NetworkInterfaceId",
    "Route.OdbNetworkArn",
    "Route.RouteTableId",
    "Route.TransitGatewayId",
    "Route.VpcEndpointId",
    "Route.VpcPeeringConnectionId",
    "InternetGateway.InternetGatewayId",
    "InternetGateway.Tags",
    "VPCGatewayAttachment.AttachmentType",
    "VPCGatewayAttachment.InternetGatewayId",
    "VPCGatewayAttachment.VpcId",
    "VPCGatewayAttachment.VpnGatewayId",
    "NatGateway.AllocationId",
    "NatGateway.AutoProvisionZones",
    "NatGateway.AutoScalingIps",
    "NatGateway.AvailabilityMode",
    "NatGateway.AvailabilityZoneAddresses",
    "NatGateway.ConnectivityType",
    "NatGateway.EniId",
    "NatGateway.MaxDrainDurationSeconds",
    "NatGateway.NatGatewayId",
    "NatGateway.PrivateIpAddress",
    "NatGateway.RouteTableId",
    "NatGateway.SecondaryAllocationIds",
    "NatGateway.SecondaryPrivateIpAddressCount",
    "NatGateway.SecondaryPrivateIpAddresses",
    "NatGateway.SubnetId",
    "NatGateway.Tags",
    "NatGateway.VpcId",
    "SecurityGroup.GroupDescription",
    "SecurityGroup.GroupId",
    "SecurityGroup.GroupName",
    "SecurityGroup.Id",
    "SecurityGroup.SecurityGroupEgress",
    "SecurityGroup.SecurityGroupIngress",
    "SecurityGroup.Tags",
    "SecurityGroup.VpcId",
], "normal")

# 子に感度があるものは無い（上の理由）
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
