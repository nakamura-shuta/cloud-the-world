# docs/35 Subnet が「外に出られる」ことを読めるようにする

**日付**: 2026-08-12 ／ **状態**: ✅ **段1〜段3 完了・実機確認済み**（2026-08-12）

> **実機で確認したこと**（3点とも OK）:
> 1. Public Subnet の EC2 に **`外向き: あり（SandboxInternetGateway 経由）`**
> 2. Private へ移すと **`外向き: なし`** に変わる
> 3. ⚠️ **枠が3つとも出ている**（§6.3 の穴の再発が無い）

> **決定**: ⚠️ **`Public` を名乗るなら、名前ではなく `Route` → IGW の経路を正本として持つ。**
> ⚠️ **Private 側は「明示した `0.0.0.0/0` → IGW が無い」ことをもって private とする**
> ——Private 用の RouteTable / Association は**作らない**。
> NAT を扱う段で改めて設計する（§7）。

⚠️ **`SandboxPublicSubnet` が「Public」を名乗るのに、外へ出る経路が1つも無い。**
docs/34 段3 で「その VPC のネットワーク部品」を出せるようにした結果、
⚠️ **食い違いがかえって見えるようになった**（実機・2026-08-12）。

---

## 1. 実測した事実（2026-08-12）

| | 事実 |
|---|---|
| 種まき（docs/33） | `SandboxVpc` ＋ `SandboxPublicSubnet` ＋ `SandboxPrivateSubnet` の**3つだけ**。⚠️ **IGW もルートも作っていない**（docs/33 §4・docs/28 §2.3 の「器が無い」判断） |
| 実機の表示 | `属する VPC: SandboxVpc` ／ ⚠️ **「（この VPC にネットワーク部品はありません）」** |
| 同梱フィクスチャ | ⚠️ **経路を持つものが1枚も無い**——`enclosure-demo.json` の `Rt` は **`VpcId` だけ**で、`Route` も `Association` も持たない |
| 台帳 | ✅ `Route`（17件）・`InternetGateway`（2件）・`Association`（3件）は在る。⚠️ **`VPCGatewayAttachment` だけ0件——型ごと台帳に無い**（`tools/fetch_schemas.sh` の取得対象に入っていない） |
| ⚠️ `VPCGatewayAttachment` の登場箇所 | ⚠️ **docs/34 で私が書いた2ファイルだけ**（`network_panel.rs` と その番人）。**正本にも台帳にもフィクスチャにも存在したことがない** |

⚠️ **つまり「public/private」という言葉は、いまこのゲームのどこにも実体が無い。**
名前だけが名乗っている。

## 2. ⚠️ 実 AWS では何が public subnet を決めるか

| 段 | 条件 |
|---|---|
| 1 | VPC に **IGW がアタッチされている**（`VPCGatewayAttachment`）——⚠️ **必要条件でしかない** |
| 2 | その Subnet が関連づく **RouteTable** に **`DestinationCidrBlock: 0.0.0.0/0` → `GatewayId: <IGW>`** の `Route` がある |

⚠️ **2 が public subnet の定義**である。1 だけでは外に出られない。
⚠️ **名前は一切関係ない**——`PrivateSubnet` という名前でも、経路があれば public である。

---

## 3. 選択肢

### P: 種まきを「本物」にする（⚠️ **推奨**）

`sandbox_network()` に **IGW ＋ Attachment ＋ RouteTable ＋ Route ＋ Association** を足し、
`SandboxPublicSubnet` を**実際に外へ出られる**構成にする。

| | |
|---|---|
| ✅ | ⚠️ **名前と実体が一致する**——嘘が消える |
| ✅ | ⚠️ **バッジの材料が初期構成に揃う**（判定は `Association` ＋ `Route` から導出） |
| ✅ | **実 AWS の default VPC に近づく**（あちらも IGW とルートを持つ） |
| ✅ | 書き出したテンプレートが**そのまま動く構成**になる |
| ⚠️ | **docs/33 §4「IGW・ルートを作らない」の判断を覆す**（理由は「器が無い」だった） |
| ⚠️ | 種まきが **3 → 8リソース**に増える（既存3 ＋ `InternetGateway`・`VPCGatewayAttachment`・`RouteTable`・`Route`・`SubnetRouteTableAssociation` の5） |
| ⚠️ | ⚠️ **`0.0.0.0/0` などの値を設計として決める**ことになる（docs/20 §1.2 の例外の適用範囲が広がる） |
| ⚠️ | ⚠️ **`VPCGatewayAttachment` が台帳に無い**（下記） |

⚠️ **「器が無い」は撤回できる**——docs/34 で**器を作らずに済ませた**（表示だけ）。
種まきは**作るだけで更新しない**ので、⚠️ **所有・更新の器はやはり要らない**。

#### ⚠️ P を採ると台帳の穴に当たる（2026-08-12実測）

`AWS::EC2::VPCGatewayAttachment` は **`tools/fetch_schemas.sh` の取得対象に無い**ため、
⚠️ **台帳に1行も無い**。いま正本にこの型を入れると:

- ⚠️ **`missing_required` が何も言わない**——台帳が知らない型は
  `ledger::for_type` が空を返し、**必須欠けが黙って通る**
- ⚠️ **プロパティ編集で中身が出ない**（台帳が定義の出所）

塞ぐには `fetch_schemas.sh` に1行足して**スキーマを取り直す**が、
⚠️ **`aws-vault exec default` を使う操作なので事前確認が要る**（読み取り専用）。

⚠️ **これは P を否定しないが、「1コミットで終わる」話ではない**。
順序は **台帳を通してから種まきを足す**。逆にすると台帳の穴が本番に入る。

### Q: 名前から `Public`/`Private` を外す

`SandboxSubnetA` / `SandboxSubnetB` にする。

| | |
|---|---|
| ✅ | ⚠️ **嘘が消える**。変更は小さい（定数3つと番人） |
| ⚠️ | **遊びとしての分かりやすさが落ちる**——「どっちに置けばいいのか」の手掛かりが減る |
| ⚠️ | **既に固定した命名を変える**（2026-08-11決定） |
| ⚠️ | ⚠️ **バッジの材料は揃わない**——初期構成に経路が無いままなので、**バッジは常に付かない** |

### R: 記録だけして触らない

| | |
|---|---|
| ✅ | いま何も壊れていない（正本も往復も通る） |
| ⚠️ | ⚠️ **嘘が残る**——`Public` と名乗る枠に何も無い |
| ⚠️ | ⚠️ **今日の実機で見えてしまった**ので、**次に触る人が同じ疑問を持つ** |

---

## 4. バッジ（2026-08-12ユーザー提案）——⚠️ **P を選んだ場合のみ意味がある**

⚠️ **判定は名前でしない。** `Association` で Subnet ↔ RouteTable を辿り、
その RouteTable に **`0.0.0.0/0` → IGW** の `Route` があるかで決める。

| | 表現の候補 | ⚠️ 代償 |
|---|---|---|
| **a** | 枠のラベルに接尾辞（`Subnet X ・外向き`） | ⚠️ **ラベルは既に建物と衝突している**（2026-08-12実機） |
| **b** | 枠の**線の色**を変える | ⚠️ **色は「落とし先の強調（白）」で使用中**。docs/28 §4.7 は**線種で見分ける**方針 |
| **c** | ⚠️ **NETWORK 節に字で出す**（`外向き: あり（IGW 経由）`） | 盤面からは読めない。**ただし今日の仕組みでそのまま出せる** |

✅ **c を採用**（2026-08-12）——今日作った `network_panel` に1行足すだけである。
⚠️ **a・b（盤面のバッジ）は、ラベル衝突（docs/34 §6）を直してから別途判断する。**

---

## 5. ⚠️ 未確認・注意

- ⚠️ **同梱フィクスチャに経路が1枚も無い**——P を採っても、**取り込み側の確認材料が無い**。
  バッジを作るなら**経路を持つフィクスチャが要る**
- ⚠️ **`Route` の判定は `GatewayId` が IGW を指しているかまで見る**必要がある
  （NAT を指していれば private である）——⚠️ **`0.0.0.0/0` だけで判定すると嘘になる**
- ⚠️ **IPv6（`DestinationIpv6CidrBlock` / `::/0`）は v1 では見ない**と決めるべき
- 台帳に `Route` は17件あるが、⚠️ **どれを「経路」と見なすかは決めていない**

---

## 6. 実装の段（✅ 採用・2026-08-12）

| 段 | 中身 | 承認 |
|---|---|---|
| **1** | `fetch_schemas.sh` に `VPCGatewayAttachment` を足し、⚠️ **台帳を取り直す** | ✅ **承認済**（`aws-vault`。読み取り専用） |
| **2** | `sandbox_network()` に IGW＋Attachment＋RouteTable＋Route＋Association を足す | 不要 |
| **3** | NETWORK 節に **`外向き: あり（IGW 経由）`** の1行（案 c） | 不要 |

⚠️ **段1を飛ばして段2だけやると、台帳が知らない型が正本に入る**——
`missing_required` が黙る状態を自分で作ることになるので、**順序は入れ替えない**。

### 6.1 種まきの形（段2）

```
SandboxVpc                    10.0.0.0/16
SandboxPublicSubnet           10.0.1.0/24   VpcId: SandboxVpc
SandboxPrivateSubnet          10.0.2.0/24   VpcId: SandboxVpc
SandboxInternetGateway        （プロパティ無し）
SandboxGatewayAttachment      VpcId: SandboxVpc  InternetGatewayId: SandboxInternetGateway
SandboxPublicRouteTable       VpcId: SandboxVpc
SandboxDefaultRoute           RouteTableId: SandboxPublicRouteTable
                              DestinationCidrBlock: 0.0.0.0/0
                              GatewayId: SandboxInternetGateway
SandboxPublicAssociation      SubnetId: SandboxPublicSubnet
                              RouteTableId: SandboxPublicRouteTable
```

⚠️ **Private 側に RouteTable も Association も作らない**（§7）。

### 6.2 「外向き」の判定（段3）

⚠️ **名前で判定しない。** Subnet から次の順で辿り、**全部揃ったときだけ**「あり」と言う:

1. `SubnetRouteTableAssociation` が **その Subnet を指している**
2. その `RouteTableId` の RouteTable を指す `Route` がある
3. その `Route` の `DestinationCidrBlock` が **`0.0.0.0/0`**
4. ⚠️ **その `GatewayId` が指す先の型が `AWS::EC2::InternetGateway`**

⚠️ **4 を省くと嘘になる**——NAT を指していても「外向き」と出てしまう。

⚠️ **4条件それぞれに番人を置き、わざと壊して噛むことを実測した**（2026-08-12）:

| 壊した箇所 | 噛んだ番人 |
|---|---|
| ④ の IGW 型判定を外す | `a_default_route_to_a_nat_gateway_is_not_outbound` |
| ③ の `0.0.0.0/0` 判定を外す | `a_route_to_somewhere_else_is_not_outbound` |
| ① の Subnet 一致を外す | `the_association_of_a_sibling_subnet_never_counts` |
| 「追えない」を「なし」にする | `a_building_without_a_subnet_says_nothing_about_outbound` |

### 6.3 ⚠️ 種まきを足した瞬間、枠が2つ消えた（2026-08-12）

段2を入れた直後、⚠️ **Public Subnet と VPC の枠が画面から消えた**
（`the_seeded_network_goes_through_the_real_paths` が `(0,1)` を返した）。

原因は**囲いの「中身」の数え方**である:

- `SubnetRouteTableAssociation` は **`SubnetId` を持つ**ので `subnet_members` が中身に数えた
- `RouteTable` / `Attachment` は **`VpcId` を持つ**ので `vpc_members` が中身に数えた
- ⚠️ **どちらも盤面に描かれない**ので、**マスを1つも持たない**
- 枠を出す側は「**中身は在るのに1つも映っていない ⇒ 別の地面に在る**」と読み、
  ⚠️ **どの地面でも枠を出さなくなった**

→ **`iac_core::enclosure::NETWORK_PARTS`**（囲いでも建物でもない5型）を1本置き、
`subnet_members` / `vpc_members` / `network_panel` が**同じ一覧を読む**ようにした。

⚠️ **`NatGateway` は入れない**——**課金される実体**なので建物として描く（docs/28 §2.3.1）。
入れると NAT が枠の外へ出る（番人が噛むことを実測）。

⚠️ **同じ穴は台帳に無い型でも起きる**——`AWS::EC2::NetworkInterface` のように
`SubnetId` を持つが建物でもない型を取り込むと、同じことが起こる（§8）。

## 7. ⚠️ Private 側を「作らない」と決めた理由

⚠️ **実 AWS では、RouteTable を明示しない Subnet は VPC の main route table に付く**
——つまり**厳密には「関連付けが無い」わけではない**。
それでも作らないのは:

- ⚠️ **main route table は CloudFormation の正本に現れない**（VPC 作成時の暗黙物）
  ——⚠️ **書けないものを書いたことにしない**（docs/28 §2.1.2 と同じ規律）
- 判定は §6.2 の4条件なので、⚠️ **関連付けが無ければ素直に「なし」**になる。嘘は出ない

⚠️ **NAT を扱う段で、Private 用 RouteTable / Association を足すかを改めて設計する。**
そのとき §6.2 の判定は**そのまま使える**（`GatewayId` が IGW でなければ「あり」と言わない）。

---

## 8. ⚠️ この段でやらないこと

- ⚠️ **盤面のバッジ**（§4 の a・b）——ラベル衝突（docs/34 §6）が先
- ⚠️ **経路を持つフィクスチャの追加**——取り込み側の確認材料が無いままである（§5）
- ⚠️ **IPv6（`::/0`）を見ない**——`DestinationIpv6CidrBlock` は判定に使わない
- ⚠️ **Private 用 RouteTable / Association**（§7）
- ⚠️ **IGW・RouteTable 等をパレットに出さない**——docs/33 §4 のまま
- ⚠️ **`NETWORK_PARTS` に無い「描かれない型」**（§6.3）——`NetworkInterface` /
  `VPCEndpoint` 等を取り込むと、⚠️ **その Subnet の枠がどの地面にも出ない**。
  型の一覧ではなく「**建物として置かれたか**」で数える形が本筋だが、
  ⚠️ **`shown_cell` が「別の地面」と「そもそも描かれない」を区別できない**
  （2026-08-12・未着手。台帳に在る型では起きない）
