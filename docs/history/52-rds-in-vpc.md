# docs/52 RDS を VPC の中に置く——**DB Subnet Group をゲームの中で作る**

**日付**: 2026-08-16 ／ **状態**: ✅ **完了**（段1〜4 実装・**実機確認済み** 2026-08-17・§11） ／ 由来: [docs/50 §3.4 D-19](50-ui-ux-review.md)・2026-08-16 実機

> ⚠️ **RDS は「Subnet の中」ではなく、DB Subnet Group を介して VPC の中に居る。**
> ⚠️ **いまは VPC の中へ落としても、何も言わずに VPC の外（`Loose`）へ置かれる。**

---

## 1. いまどうなっているか

⚠️ **`AWS::RDS::DBInstance` は `SubnetId` を持たない**——持つのは **`DBSubnetGroupName`**（別リソース経由）。
⚠️ **`subnet_move::can_move` が `NoSingleSubnetId` を返す**ので、**入り先を選ばせない。**

⚠️ **判断は正しいが、画面に出ていない**（docs/50 §3.4 D-19）:

| | |
|---|---|
| 理由の文言 | ⚠️ **`NotMovable::when_placing()` に在る**（`DBSubnetGroupName は複数のサブネットを持つので、入り先は選べません`） |
| 画面 | ⚠️ **`placement.rs` が `CannotHold(_)` で捨てている**——**無言で `Loose` 配置** |

⚠️ **docs/50 §4.3 では「正常な配置に毎回報せを出すと本物の拒否が埋もれる」として直さないと決めた。**
⚠️ **だがそれは「VPC の外に置くのが正しい」前提**だった——**RDS については前提が違う。**

---

## 2. ⚠️ 何を作るか

> ⚠️ **座標だけ VPC 内に置く変更は採らない**（2026-08-16 決定）。
> ⚠️ **CloudFormation 上の所属も同時に成立させる。**

| 段 | |
|---|---|
| **1** | ⚠️ **VPC の余白へ RDS を落とせるようにする**（どの Subnet 枠にも属さない位置） |
| **2** | ⚠️ **その VPC 内の Subnet を2つ以上選んで DB Subnet Group を作る／既存を選ぶ**——**入口が要る** |
| **3** | ⚠️ **正本へ書く**——`AWS::RDS::DBSubnetGroup.SubnetIds` と `DBInstance.DBSubnetGroupName` |
| **4** | ⚠️ **盤面では VPC 内・Subnet 枠の外**に描く |

⚠️ **取り込み側は既に追える**——`DBSubnetGroupName` → `SubnetIds` → VPC の道は
`vpc_reach.rs` が持っている。⚠️ **足りないのは「ゲームの中で作る／選ぶ」入口**である。

### 2.1 ⚠️ **段1 を単独で完了扱いにしない**（2026-08-16 決定）

⚠️ **VPC の余白へ落とせても、DB Subnet Group の選択／作成と正本への記録が無ければ、
画面だけが先行する。**

| | |
|---|---|
| ⚠️ **段1〜3 は一体で入れる** | **利用者に見える変更としては1回ぶん**——**「置けるが正本に何も書かれない」状態を作らない** |
| **段4** | **描画を揃える**（段1〜3 の後） |

⚠️ **これは docs/43 で直した往復断絶と同型**である——**盤面が先に進み、正本が付いてこない形。**

---

## 3. ⚠️ 決めること（**推しつき**・2026-08-16 実測）

### 3.1 ✅ `DBSubnetGroup` は**盤面ノードにしない独立した正本リソース**（2026-08-16 決定）

⚠️ **台帳に `AWS::RDS::DBSubnetGroup` の行は無い**（**コメントに1行あるだけ**・実測）。

⚠️ **当初「RDS ノードが付属して持つ」（`bind(node, vec![DBInstance, DBSubnetGroup])`）を推したが、
これは不可である**（2026-08-16 レビュー指摘・実測で裏を取った）:

| なぜ不可か | 実測 |
|---|---|
| ⚠️ **1リソースは1ノードにしか結べない** | `NodeBindings::bind` が **`ResourceAlreadyBound` で拒否**（`iac_core/src/model.rs`）——⚠️ **「既存の Group を選ぶ」2台目の RDS を足せない** |
| ⚠️ **撤去は結ばれた全リソースを消す** | `author::remove` が `owned` を**全部 `doc.resources.remove`**（`iac/author.rs`）——⚠️ **最初の RDS を撤去すると、共有中の Group まで消える** |
| ⚠️ **ALB は根拠にならない** | ⚠️ **`owner_of` の doc 自身が「主リソース以外（Listener・TargetGroup・Cluster）は結ばない」と書いている**——**ALB は複数リソースを結んでいない** |

> ⚠️ **DB Subnet Group は複数の RDS で共有できる**——**所有ではなく参照である。**

| ✅ 採る形 | |
|---|---|
| `DBSubnetGroup` | ⚠️ **どのノードにも結ばない独立した正本リソース**（`NodeBindings` に載せない） |
| `DBInstance` | ⚠️ **`DBSubnetGroupName` で参照するだけ** |
| ⚠️ **消すとき** | ⚠️ **この SoW では消さない**（2026-08-16 決定） |

#### ⚠️ 参照が0件になっても自動で消さない

⚠️ **当初「参照0件のときだけ消す」としたが、これも危うい**（レビュー指摘）:

| 消してはいけないもの | |
|---|---|
| ⚠️ **取り込んだ既存の Group** | **利用者が作ったのではない**——**盤面の操作で消えてよい理由が無い** |
| ⚠️ **先に作っておいた Group** | **これから使うために作った**ものを、**RDS を1台消しただけで失う** |

⚠️ **したがって「作りっぱなし」になる**——**それは承知のうえで受ける。**
⚠️ **明示的な削除と安全な掃除は別作業**（§6 へ送る）。

### 3.2 ✅ 作る／選ぶ入口は**配置のときに訊く**（2026-08-16 決定）

⚠️ **VPC の余白へ落とした時点で訊く**:

| 選択肢 | |
|---|---|
| **既存の Group を選ぶ** | ⚠️ **同じ VPC に属するものだけに絞る**（利用者指定） |
| **Subnet 群から新規作成** | §3.3 の条件を満たす組み合わせ |

⚠️ **いま `SubnetPicker::CannotHold` を返して黙っている枝**が、**そのまま第3の枝になる。**
⚠️ **「置く → 訊かれる → 正本に書かれる」が1つの流れ**になり、**§2.1 の「一体で入れる」と噛み合う。**

#### ⚠️ 抽象は「複数 Subnet を選ぶ配置」にする（2026-08-16 指摘）

⚠️ **`RdsSubnetGroupPicker` のような RDS 専用の名前にしない。**

⚠️ **Lambda も VPC の中に置ける**——**`VpcConfig.SubnetIds` と `SecurityGroupIds` を直接持つ形**
（[AWS::Lambda::Function VpcConfig](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-lambda-function-vpcconfig.html)）。
⚠️ **いま Lambda を Subnet に入れられないのは、`SubnetId: string` だけを扱う共通経路だから**である。

| | 選んだ Subnet 群をどこへ書くか |
|---|---|
| **RDS** | ⚠️ **`DBSubnetGroup` を作り、`DBSubnetGroupName` で参照する**（間接） |
| **Lambda** | ⚠️ **`VpcConfig.SubnetIds` へ直接**（⚠️ **`SecurityGroupIds` の選択も要る**） |
| **Fargate** | ⚠️ **`NetworkConfiguration.AwsvpcConfiguration.Subnets` へ直接**（**2段の入れ子**・2026-08-27） |

⚠️ **書き先は違うが「複数 Subnet を選ぶ」ところまでは同じ**——**そこを共通の契約として切る。**
⚠️ **Lambda の VPC 化そのものは別 SoW**（[docs/53](53-lambda-in-vpc.md)）——**Security Group の選択が要るため。**

### 3.3 ✅ **AZ の条件は課さない・そのことを画面で言う**（2026-08-16 決定）

⚠️ **当初「Subnet が2つ以上」を条件に推したが、これでは足りない**（レビュー指摘）。

> ⚠️ **AWS の条件は「同一リージョン内で、異なる AZ の少なくとも2 Subnet」**である
> （[AWS::RDS::DBSubnetGroup](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-rds-dbsubnetgroup.html)）。

⚠️ **このゲームは AZ を概念として持っていない**ので、**条件を証明できない。**

⚠️ **スキーマを取って確かめた**（2026-08-16・実測）——**判断材料は増えなかった**:

| | |
|---|---|
| プロパティ | **5件**（`DBSubnetGroupDescription` / `DBSubnetGroupName`(createOnly) / `SubnetIds` / `Tags` / `DBSubnetGroupArn`(readOnly)） |
| 必須 | ⚠️ **`DBSubnetGroupDescription` と `SubnetIds`** |
| `SubnetIds` | `array of string`・⚠️ **`minItems` なし** |
| ⚠️ **AZ への言及** | ⚠️ **スキーマに1件も無い** |

| ✅ 採る形 | |
|---|---|
| **条件** | ⚠️ **課さない**——**何個でも作れる** |
| ⚠️ **性質を明示する** | ⚠️ **「作成可能」を保証しない**——**AZ 未検証の近似である**と言い切る |
| ⚠️ **残す場所は2つ** | ⚠️ **選択の窓**と、⚠️ **書き出しの前**——**片方だけだと、もう片方の経路で気付けない** |

⚠️ **文言の骨**（実装時に整える）:

> ⚠️ **AZ は見ていません。**実物では**異なる AZ の Subnet が2つ以上**必要です。

⚠️ **「2つ以上あるから作れる」とは言わない**——**このゲームは AZ を持たないので、
作れるかどうかを判定できない。**

⚠️ **「2つ以上」だけを課す案は採らない**——⚠️ **必要条件でしかないのに「満たせば作れる」と誤解させる。**
⚠️ **AZ を Subnet の属性として入れる案は、この SoW の枠を超える**（**盤面・台帳・囲いに波及する**）。

⚠️ **`SubnetIds` は ✅🔨**——**囲いの所属を決めるが、シムはまだ読んでいない**
（**`Subnet.VpcId` / `RouteTable.VpcId` と同じ形**）。
⚠️ **✅ と ➖ は両立しない**（`iac_core/tests/ledger.rs` の番人）——**写像先が在るなら「効かない」ことはない。**

### 3.3.1 ✅ `DBSubnetGroupDescription` は**自動生成の固定文**（2026-08-16 決定）

⚠️ **必須**（スキーマ実測）なのに**意味を持たない**——**訊く価値が無い。**

| | |
|---|---|
| **入れる字** | ⚠️ **`Created by game_app`**（**固定・事実だけ**） |
| **なぜ訊かないか** | ⚠️ **利用者が選んだのは「RDS を VPC に置く」**であって、**補助リソースの説明文ではない**——**必須だから作るだけ**である |

⚠️ **利用者に文言を考えさせない**——**入れないとテンプレートが通らない、それだけの欄**である。

### 3.4 ⚠️ 既存のセーブ・取り込みとの互換

| | ⚠️ 見立て |
|---|---|
| **いま `Loose` に居る RDS** | ⚠️ **そのままにする**——**読み直しても位置は変わらない** |
| **書き出し** | ⚠️ **いまも `DBSubnetGroupName` を書いていない**ので**悪化しない**（⚠️ **未確認**——**ゲーム内で置いた RDS の書き出しを見ていない**） |
| ⚠️ **後から VPC へ入れ直せるか** | ✅ **この SoW ではやらない**（2026-08-16 決定）——⚠️ **新しい Group 選択の流れとして後で足す**。**掴んで移す道（`subnet_move`）は「単一の `SubnetId`」前提**なので、**そのままでは通らない** |

## 4. ✅ 順位（**2026-08-16 決定**）

⚠️ **これ（14）が先、DynamoDB（[docs/51](51-dynamodb.md)）が15。**

⚠️ **配置の見せ方が変わる作業の後ろに、その見せ方を使う新サービスを置くほうが、やり直しが少ない**
——**DynamoDB は VPC に属さない**ので、**「VPC の中の RDS」と「外の DynamoDB」の違いが最初から見える。**

---

## 5. ⚠️ やらないこと

| | なぜ |
|---|---|
| ⚠️ **座標だけ VPC 内へ置く** | ⚠️ **正本と食い違う**——**docs/43 で直した往復断絶と同型**になる |
| ⚠️ **`SubnetId` を RDS に持たせる** | ⚠️ **実物に無い**——**書き出したテンプレートがデプロイできない** |
| **Multi-AZ の待機系を盤面に出す** | **別の話**（可用性のモデルが要る） |

---

## 6. ⚠️ 未確認

- ✅ **スキーマは取得済み**（2026-08-16・読み取り専用・31型）——**§3.3 に実測を書いた。**
- ✅ **AZ は課さない・画面で言う**（§3.3・2026-08-16 決定）。
- ✅ **`DBSubnetGroupDescription` は `Created by game_app` の固定文**（§3.3.1・2026-08-16 決定）。
- ✅ **参照0件でも自動削除しない**（§3.1・2026-08-16 決定）——⚠️ **作りっぱなしになるのは承知**。
  ⚠️ **明示的な削除と安全な掃除は別作業**（この SoW では扱わない）。
- ✅ **`enclosure` は「Subnet に属さないが VPC には属す」を既に表せる**（2026-08-16 実測）——**§7 に測った結果。**
- ⚠️ **DynamoDB も `Loose` になる**（docs/51 §7）——⚠️ **「VPC の外」と「VPC の中だが Subnet の外」を
  盤面で描き分けられるか未確認。**

---

## 7. ✅ 事前検証——**読み取りも描画も、既に「VPC の中・Subnet の外」を持っている**（2026-08-16 実測）

⚠️ **段1 の前に確かめた**（§6 の未確認だったもの）。⚠️ **RDS の正本を組んで純関数へ通した実測**である。

| 見たもの | 結果 |
|---|---|
| `vpc_reach::vpc_of(Db)` | ✅ **`Vpc`**——⚠️ **`DBSubnetGroupName` → `SubnetIds[0]` → `VpcId` を既に辿る** |
| `enclosure::subnet_of(Db)` | ✅ **`None`**——**単一の `SubnetId` では表せない**（契約どおり） |
| `vpc_reach::vpc_members` | ✅ **`Db` を含む** |

⚠️ **盤面側にも同じ扱いが在った**——`play/rendering/enclosures.rs` にそのままの説明が書いてある:

> ⚠️ **Subnet に属さないが VPC には居るもの**（ALB の `Subnets` 配列など・§4.8）。
> **囲わないと VPC の枠の外に出て「この VPC に居ない」と読めてしまう**

⚠️ **取り込みの席順にも段が在る**（`iac/build.rs`）——**`subnet_of` → `vpc_only` → どちらでもない**の3段。

### 7.1 ⚠️ したがって、足すのは「書く側」だけ

| | |
|---|---|
| ✅ **読む・描く** | ⚠️ **手を入れない**（ALB が同じ道を通っている） |
| ⚠️ **書く** | ⚠️ **ゲーム内で `DBSubnetGroup` を作り、`DBSubnetGroupName` を書く**——**ここだけが無い** |

⚠️ **見立てが外れたら §6 へ書く**——**ALB は取り込みでこの道を通るが、
ゲーム内で置いた ALB が `Subnets` を書くわけではない**（**書く側は未確認**）。

---

## 8. ✅ 段1〜3 の実装（2026-08-16・⚠️ **実機は未確認**）

⚠️ **一体で入れた**（§2.1）——**「置けるが正本に何も書かれない」状態を作っていない。**

| 段 | 何をしたか |
|---|---|
| **0** | `AWS::RDS::DBSubnetGroup` を台帳へ（別コミット） |
| **1** | ⚠️ **帯に落ちたとき何を訊くかを純関数 `play::band_ask` の1本に**——`Nothing` / `One` / **`Many`** |
| **2** | ⚠️ **窓を「複数選ぶ」形に**——**既存の Group を選ぶ**（同じ VPC のものだけ）／**Subnet を選んで作る** |
| **3** | ⚠️ **正本へ書く**——**Group を作り `Ref` で参照**。⚠️ **Group はどのノードにも結ばない** |

### 8.1 ⚠️ 契約は RDS 専用にしていない

`iac_core::subnet_move::many_subnets(cfn_type) -> Option<ManySubnets>`

⚠️ **`ViaGroup { group_type, subnets_property, name_property }`** を返す。
⚠️ **Lambda の `VpcConfig.SubnetIds` は同じ関数の別の腕になる**（docs/53）——
✅ **2026-08-17 に `ManySubnets::Nested` として入った**（順位15）。
⚠️ **契約を RDS 専用にしなかったのが効いた**——**呼び側の分岐を1つも増やさずに済んだ。**

✅ **2026-08-28 に Fargate が3人目の利用者になった**（[docs/62](../62-known-issues.md) の
「Subnet へ置けない」）。⛔ **原因は判断表の1語**——`subnet_move::OTHER_SHAPES` に
`NetworkConfiguration` が無く、`band_ask` が `Nothing` を返していた。

⚠️ **`Nested` の `container` を `container_path: &'static [&'static str]` へ変えた**
——**深さは型ごとに違う**（**Lambda は1段の `["VpcConfig"]`、Fargate は2段の
`["NetworkConfiguration", "AwsvpcConfiguration"]`**）。⚠️ **1段だと決め打つと、
`NetworkConfiguration.Subnets` へ潰れて実物では通らない。**

⚠️ **CFn のキーは `AwsvpcConfiguration`**（**`v` が小文字**）で、
**スキーマの定義名 `AwsVpcConfiguration` とは綴りが違う**
（`.schemas/AWS--ECS--Service.json` 実測）。**上限は Subnets 16・SecurityGroups 5。**

✅ **RDS も枠へ落とせるようになった**（2026-08-28・docs/62 の「ドロップできない」）——
⚠️ **コードは1行も変えていない**。**Fargate の修正**（`decide_into` と `watch_refused_cell` を
**書き先の形で分け、`Many` の型は窓へ回す**）が**そのまま波及した**。

⚠️ **契約を型ごとに分けず `ManySubnets` の1本にしていたおかげ**である
——**§8.1 の「RDS 専用にしなかったのが効いた」が、3人目でもう一度効いた。**

✅ **実機で両方の道を確認した**（素材: `assets/fixtures/rds-into-subnet.json`）:

| **この Subnet で作る** | **新しい `DBSubnetGroup` を作り、`Ref` で参照**（`SubnetIds: [SubnetA]`） |
|---|---|
| ✅ **既存の Group を選ぶ** | **Group は1つのまま**——**2つの `DBInstance` が同じ `SharedDbSubnets` を指す**。⚠️ **既存 Group の `SubnetIds` を書き換えない**（共有するだけ） |

⚠️ **素材に `DBSubnetGroup` が無いと「既存を選ぶ」が窓に出ない**ので、
**素材の十分性を `the_rds_fixture_offers_an_existing_group_to_share` で先に見る**
——⚠️ **実機の時間を、素材の不備の発見に使わない。**

⚠️ **表示は変えていない**（利用者判断・2026-08-28）——**`Subnets` は配列である以上、
要素が1つでも VPC 直下**である。**要素数によって所属表示を変えない。**

✅ **実機で確かめた**（2026-08-28）——**書き出しは次のとおり**:

```json
"Service1": { "Type": "AWS::ECS::Service", "Properties": { "NetworkConfiguration": {
  "AwsvpcConfiguration": {
    "Subnets":        [ { "Ref": "SandboxPrivateSubnet" } ],
    "SecurityGroups": [ { "Ref": "SandboxLambdaSecurityGroup" } ] } } } }
```

⚠️ **枠へ落とせるようにするには、判断表のほかに2箇所要った**（実機で分かった）:

| `decide_into` | **枠へのドロップを無条件で `Into::Subnet` へ回していた**——**Fargate には何も書かれない** |
|---|---|
| `watch_refused_cell`（拒否プレビュー） | ⚠️ **同じ判断をするので、マスが「置けない顔」になり操作前に弾かれた** |

⚠️ **プレビューを直さないと、本番だけ直しても置けない**
——`the_refusal_preview_reads_the_same_judgement_as_the_real_one` が守ろうとしていた食い違いである。

📝 **素材の不足を実機で発見してしまった**——`two-vpcs-demo.json` は **Security Group を持たない**ので、
**awsvpc の窓は「この VPC に入れる」が最初から押せない**（窓は理由を出していた）。
✅ **`assets/fixtures/fargate-into-subnet.json` を足し、その十分性を
`the_manual_check_fixture_can_actually_hold_a_task` で機械的に確かめる**
——⚠️ **実機の時間を、素材の不備の発見に使わない。**

### 8.2 ⚠️ 番人（**すべてわざと壊して鳴ることを確かめた**）

| 番人 | |
|---|---|
| `rds_is_placed_through_a_subnet_group` | ⚠️ **`can_move` は失敗するが、書き先は在る** |
| `a_shape_we_cannot_write_yet_is_not_placeable` | ⚠️ **ALB・Lambda は `None`**——**黙って「置ける」ことにしない** |
| ⚠️ `a_database_is_asked_for_several_subnets` | ⚠️ **RDS=`Many` / EC2=`One` / S3・ALB=`Nothing`**。**枝を消すと `Nothing` に戻って鳴る**（実測） |
| `placing_an_rds_in_a_vpc_creates_a_subnet_group` | ⚠️ **Group が作られ、`Ref` で参照され、説明が固定文で、ノードに結ばれていない** |
| `choosing_an_existing_group_does_not_create_another` | ⚠️ **2台目は増やさない** |
| `placing_a_database_in_a_vpc_reaches_the_template` | 段1〜3 が繋がっている |

⚠️ **既存の番人を1本、契約ごと直した**——`placing_reads_only_the_drop_target` が
**`subnet_picker`（単一の Subnet を選べるか）で「訊くかどうか」を決めていた**ので、
**`band_ask` へ移した**（**あれは RDS を `CannotHold` に落とす**）。

### 8.3 ⚠️ この回で踏んだ穴

| | |
|---|---|
| ⚠️ **`jj restore` で未コミットの実装を消した** | **変異を戻すつもりで `author.rs` を親コミットへ戻し、その回の実装ごと失った**——**作り直した。**⚠️ **わざと壊す実験はコピーで戻す**（`cp`）のが安全 |
| ⚠️ **番人が字しか見ていなかった** | **段1 の判断を `&& false` で殺しても通った**——**判断を純関数（`band_ask`）へ出し、実測で固定し直した** |

### 8.4 ✅ 段4——**盤面は既に囲えていた**（2026-08-17 実測）

⚠️ **描画に手を入れる必要は無かった**（§7 の見立てどおり）——**実測で確かめた**:

| 見たもの | 結果 |
|---|---|
| `vpc_of(Db)` | ✅ **`Vpc`**（Group 経由で辿れる） |
| `subnet_of(Db)` | ✅ **`None`** |
| ⚠️ **VPC の枠** | ✅ **RDS のマスを含む** |
| ⚠️ **Subnet の枠** | ✅ **どれも含まない**——**「この Subnet に居る」と嘘をつかない** |

⚠️ **番人 `a_database_sits_inside_the_vpc_but_outside_every_subnet`**——
**VPC の囲いを殺すと鳴る**（実測）。

### 8.5 ✅ 書き出し前の但し書き（§3.3 の2箇所目）

⚠️ **窓だけだと、取り込んだ Group をそのまま書き出す人は一度も見ない。**

| | |
|---|---|
| **出す条件** | ⚠️ **書き出す中身に `DBSubnetGroup` が在るとき**——**ゲームで作ったものだけを見ない** |
| **文言** | ⚠️ **`AZ_NOT_CHECKED` の1本**（窓と同じ字）——**2箇所で別の字にすると、同じ制限が違って見える** |

⚠️ **番人 `not_checking_the_az_is_said_in_both_places`**——**片方を消すと鳴る**（実測）。

---

## 9. ✅ 実機で見つけた2件（2026-08-17）

### 9.1 ⚠️ 窓の選択が次の窓へ残っていた

⚠️ **掃除が「答えが出たとき」にしか走っていなかった**——
**`expire`（訊いている間に VPC が消えた・マスが埋まった・概要へ出た）で閉じると残る。**
⚠️ **次に開いた窓で、何も触っていないのに「この Subnet で作る」が押せる。**

✅ **開くときに空にする**（`place_into_ui::open`）——**番人 `the_window_opens_with_nothing_picked`。**

### 9.2 ⚠️ VPC の中へ動かしても、黙って何も起きなかった

⚠️ **一度 VPC の外に置いた RDS を掴んで VPC の余白へ動かすと、窓が出ない。**

⚠️ **これは §3.4 で決めた制限のとおり**（**入れ直す操作は後で足す**）——
**掴んで移す道は「単一の `SubnetId`」前提**で、`subnet_move::decide` は
**Subnet の枠の外なら `Nothing`** を返す。⚠️ **正本には何も書かれない。**

⚠️ **だが黙って動くのは良くない**——**VPC の中に居るように見えて中身が伴わない**
（**画面だけが先行する形**・§2.1 で禁じたもの）。

| ✅ 採った形 | |
|---|---|
| **入れ直す操作** | ⚠️ **作らない**（§3.4 のまま） |
| ⚠️ **せめて言う** | **`VPC には入っていません（置き直すと Subnet を選べます）`** |
| **出す条件** | ⚠️ **3つとも**——**Group 経由で属す種類** ／ **VPC の枠の中へ落ちた** ／ **まだどの VPC にも属していない**。⚠️ **関係ない移動に毎回出すと本物の拒否が埋もれる** |

⚠️ **番人 `moving_a_database_into_a_vpc_says_it_did_nothing`**——
**呼び出しを消しても、落ちた先の判定を変えても鳴る**（両方実測）。

---

## 10. ✅ 残り3件のために足した番人（2026-08-17・**実機の前に**）

⚠️ **3件とも、単体では通っているのに「そこまで繋がっているか」を誰も見ていなかった。**
⚠️ **実機で見る前に、実測で固定した。**

| 番人 | 何を見るか | ⚠️ わざと壊した結果 |
|---|---|---|
| ⚠️ `removing_the_first_database_keeps_the_group_the_second_one_uses` | ⚠️ **1台目を撤去しても、2台目が参照中の Group が残る** | ⚠️ **Group をノードに結ぶと鳴る**（`共有中の Group まで消えた`） |
| `a_database_placed_in_a_vpc_reaches_the_written_template` | ⚠️ **置いてから JSON の字面になるまで**——`SubnetIds` 2つ・固定文・`Ref` | ⚠️ **`check_integrity` の `report_unbound` を `true` にすると鳴る**（`UnboundResource`）／⚠️ **`SubnetIds` を1つに削っても鳴る** |
| `a_second_database_can_be_offered_the_group_the_first_one_made` | ⚠️ **窓に出す既存 Group の絞り込み** | ⚠️ **VPC の絞り込みを外すと鳴る**（別の VPC の Group が混ざる） |

### 10.1 ⚠️ 撤去の番人は「戻り値」で判定してはいけない

⚠️ **`author::remove` が返すのは消した中の1つ**で、⚠️ **Group まで消した回はそちらを返す**。
⚠️ **戻り値で見ると「消えた」ではなく「戻り値が違う」で落ち、症状が読めない**——
**正本に Group が在るか**と**2台目の `Ref` の指す先**で見る。

### 10.2 ⚠️ 既存 Group の絞り込みを純関数へ出した

⚠️ **`decide_into`（Bevy のシステムの中）に直書きされていた**ので、**試しようが無かった**。
⚠️ **`play::shareable_groups` へ出した**——**型名 `"AWS::RDS::DBSubnetGroup"` の直書きも消えた**
（**作る型は `many_subnets` の `ViaGroup { group_type }` が持つ**。⚠️ **docs/53 で Lambda を足すとき、片方だけ直る形にしない**）。

⚠️ **`vpc_of` が Group そのものを辿れることに依っている**（実測で確認）——
**辿れなければ候補が全滅し、「絞り込み」と見分けが付かない。**

### 10.3 ⚠️ 前置きの `if` を1つ消した

⚠️ **最初 `shareable_groups` の頭に `if band_ask(service) != Many { return 空 }` を置いた**が、
⚠️ **変異で壊しても鳴らなかった**——**`band_ask` が `Many` と答えるのは
`many_subnets` が `Some` のときちょうど**なので、**この `if` は絶対に成立しない**。
⚠️ **「守っているように読めるが守っていない検査」は消した**（§8.3 と同じ穴の別の形）。

---

## 11. ✅ 実機確認は済んだ（2026-08-17）

⚠️ **サンドボックス既定のネットワーク**（VPC 1・Subnet 2）で、**帯 `(4,2)` / `(5,2)`** に置いて確かめた。

| | 結果 |
|---|---|
| **窓が出る／複数選べる／AZ の但し書き** | ✅ |
| **盤面は VPC の枠の中・Subnet の外** | ✅ |
| **VPC へドラッグすると「VPC には入っていません」** | ✅ |
| ✅ **書き出しの中身** | ✅ **`SubnetIds` 2つ（`Ref`）／`Created by game_app`／`DBSubnetGroupName` は `{"Ref": ...}`**。⚠️ **`Resources` 10件・他の節なし** |
| ✅ **2台目の共有** | ✅ **窓に `既存の Group を選ぶ` が出て、選ぶと Group は1件のまま**（`DBInstance1` と `DBInstance3` が同じ `DBSubnetGroup2` を指す） |
| ✅ ⚠️ **撤去**（本丸） | ✅ **1台目を撤去しても `DBSubnetGroup2` は残り、2台目の `Ref` が生きている**。⚠️ **確認の窓は `DBInstance1` の1件だけを挙げた**——**Group を巻き込まない** |

### 11.1 ⚠️ 実機で分かった細部

| | |
|---|---|
| ⚠️ **`SubnetIds` の並び** | ⚠️ **窓でどの順に選んでも論理IDの昇順**（選択は `BTreeSet`）——**Private → Public**。⚠️ **2度目の書き出しが1度目と同じ字面**である側では、これが正しい |
| ⚠️ **`DBInstance` にプロパティが1つしか無い** | ⚠️ **`DBSubnetGroupName` だけ**。⚠️ **`place` はプロパティを書かない**（docs/20 §1.2）うえ、⚠️ **台帳上 `AWS::RDS::DBInstance` に必須は1件も無い**ので、**「有効化できません」は出ないのが正しい** |

### 11.2 ⚠️ 別の SoW へ送った1件

⚠️ **「書き出しボタンを押しても何も出ず、実行されたのか分からなかった」**——
⚠️ **書き出しUIの話**なので **[docs/26 §8](../26-file-dialog.md)** へ送った。
⚠️ **切り分け（字が出ていないのか、気付けないのか）は未了。**

---

## 12. ⚠️ 残り

| | |
|---|---|
| **実機** | ✅ **済んだ**（§11） |
| ⚠️ **既存の `Loose` な RDS** | **移行しない**（§3.4）——**VPC へ入れ直す操作は後で足す** |
| ⚠️ **Group の削除** | **この SoW では扱わない**（§3.1）——**作りっぱなしになる** |
