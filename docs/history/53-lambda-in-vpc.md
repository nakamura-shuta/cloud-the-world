# docs/53 Lambda を VPC の中に置く

**日付**: 2026-08-16 ／ **状態**: ✅ **完了**（段1〜4 実装・**実機確認済み** 2026-08-17・§9） ／ 由来: 2026-08-16 利用者提案

> ⚠️ **Lambda も VPC の中に置ける**——**`VpcConfig.SubnetIds` と `SecurityGroupIds` を直接持つ形**
> （[AWS::Lambda::Function VpcConfig](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-lambda-function-vpcconfig.html)）。

---

## 1. なぜいま置けないか

⚠️ **共通経路が `SubnetId: string`（単一）だけを扱っている**——
`subnet_move::can_move` が **`NoSingleSubnetId` を返す**ので、**入り先を選ばせない。**

⚠️ **`VpcConfig.SubnetIds` は配列**なので、**RDS と同じく「単一 Subnet の配置」には落とせない。**

---

## 2. ⚠️ RDS とは別物である

| | 選んだ Subnet 群をどこへ書くか | ほかに要るもの |
|---|---|---|
| **RDS**（[docs/52](52-rds-in-vpc.md)） | ⚠️ **`DBSubnetGroup` を作り、`DBSubnetGroupName` で参照**（間接） | — |
| ⚠️ **Lambda**（ここ） | ⚠️ **`VpcConfig.SubnetIds` へ直接** | ⚠️ **`SecurityGroupIds` の選択** |

⚠️ **「複数 Subnet を選ぶ」ところまでは同じ**——**docs/52 で切る共通の契約に乗る。**
⚠️ **分けた理由は Security Group**——**盤面に「門」は在るが、Security Group を選ぶ入口が無い。**

---

## 3. ✅ 決めた（2026-08-17・**実測のうえで利用者判断**）

### 3.1 ✅ 決定1: **種まきに Security Group を1つ足して、窓で選ばせる**

⚠️ **前提の実測**（2026-08-17）:

| | |
|---|---|
| ⚠️ **ゲームは SG を作れない** | `network_ops::NetworkOp` は**5種だけ**（RouteTable / Route / Associate / IGW / Delete） |
| ⚠️ **サンドボックス既定に SG が無い** | **種まきは8件**（VPC・Subnet×2・IGW・Attachment・RouteTable・Route・Association） |
| **読む側は在る** | `network_panel::security_groups_of` は**参照の行き先の型**で拾う（プロパティ名を並べていない） |
| **CFn スキーマ**（AWS 実測） | ⚠️ **`SecurityGroupIds` も `SubnetIds` も `Required: No`**（最大5 / 最大16）。⚠️ **だがコンソールも CLI も必ず両方を訊く** |

⚠️ **したがって「1つも無い」と、窓は必ず「入れられません」で終わる**——**逃げ道が無い。**

| ✅ 採った形 | |
|---|---|
| **種まき** | `SandboxLambdaSecurityGroup`（`GroupDescription` 固定文・`VpcId` で VPC に結ぶ）。⚠️ **8 → 9 件** |
| ⚠️ **実 AWS の default security group ではない** | ⚠️ **あちらは VPC を作れば勝手に在る暗黙物**で、**正本に現れないので書いたことにしない**（docs/35 §7 と同じ線引き）。⚠️ **ここで作るのは明示的に宣言する1つ** |
| **窓** | ⚠️ **Subnet と Security Group を両方選ばせる**——**どちらかが空なら押せない** |

#### ⚠️ 片方だけの `VpcConfig` は書かない——**これはアプリの方針**

> ⚠️ **2026-08-17 レビューで訂正した。**
> ⚠️ **当初「Subnet だけの `VpcConfig` はデプロイできない」と書いたが、根拠が無かった**
> ——**推測を事実として書いていた。**

⚠️ **[AWS Lambda VpcConfig] の API 定義**（2026-08-17 実測）:

| | |
|---|---|
| `SecurityGroupIds` | ⚠️ **`Required: No`**・**最小0件**・最大5件 |
| `SubnetIds` | ⚠️ **`Required: No`**・**最小0件**・最大16件 |

⚠️ **つまり AWS は片方だけを禁じていない。**

| ✅ それでも両方を要る側にする理由（**方針**） | |
|---|---|
| ⚠️ **明示 SG との関係を正本に残す** | ⚠️ **SG を空にしたときに実物で何が当たるかは、ここでは断定しない**（2026-08-17 レビュー指摘）——**公式が保証しているのは「任意・最小0件」までである**。⚠️ **書かなければ、どの SG と繋がるかが正本から読めない**という一点で足りる |
| ⚠️ **書き出しを自己完結させる** | ⚠️ **このゲームの北極星は「実 AWS との往復」**——**書き出したものが、それだけで何に繋がるか読める**必要がある |

⚠️ **ゲーム内で作るときは明示の SG を必ず選ぶ**（番人 `a_nested_placement_that_cannot_be_written_is_refused_outright`）。
⚠️ **取り込んだテンプレートには課さない**——**あちらは正本であって、こちらが直す対象ではない**（docs/17）。

[AWS Lambda VpcConfig]: https://docs.aws.amazon.com/lambda/latest/api/API_VpcConfig.html

### 3.4 ✅ **プロバイダの上限は課す**（2026-08-17 レビュー指摘）

⚠️ **§3.1 とは根拠の種類が違う**——**こちらは本物の AWS 制約**である。

| | 上限 | 出どころ |
|---|---|---|
| `VpcConfig.SubnetIds` | **16** | [AWS Lambda VpcConfig] の Array Members |
| `VpcConfig.SecurityGroupIds` | **5** | 同上 |
| `DBSubnetGroup.SubnetIds`（RDS） | ⚠️ **固定上限なし** | ⚠️ **超過は `DBSubnetQuotaExceededFault`＝アカウントのクォータ**（実測）。⚠️ **正本からは分からない**ので数で止めない |

⚠️ **「普通はそんなに増えない」を制約の代わりにしない**——
⚠️ **候補が 17 Subnet / 6 SG あれば全選択でき、超過したテンプレートを書けてしまう。**

| ✅ 採った形 | |
|---|---|
| **窓** | ⚠️ **上限に達したら、選んでいないものを押せなくする**。⚠️ **選んだものは外せるまま**（でないと選び直せない） |
| **理由** | ⚠️ **数を出す**（`※ Security Group は最大 5 個までです（AWS の制限）`）——**いくつまでか分からないまま外す作業にさせない** |
| ⚠️ **書く側でも見る** | ⚠️ **`Into::Nested` は誰でも呼べる**ので、**上限超えのテンプレートが出る道を1本も残さない**（`ManySubnets::within_limits`） |
| ⚠️ **上限ちょうどで閉じる** | ⚠️ **「超えたら」にすると次の1つで超える**——**番人は境界の両側を見る**（16/5 は通り、17/6 は通らない） |

### 3.5 ✅ **成立しない `Nested` は、置くことごと断る**（2026-08-17 レビュー指摘・P1）

> ⚠️ **当初は「`VpcConfig` を書かずに置く」だった。**
> ⚠️ **利用者は「VPC の中へ入れる」を選んでいるのに、
> 黙って VPC の外の普通の Lambda に化けていた。**

⚠️ **これは §2.1（画面だけが先行する形）の裏返しである**——**正本だけが黙って後退する形。**
⚠️ **`Into::Nested` を全呼び出し元から守る意図とも矛盾していた。**

| ✅ 採った形 | |
|---|---|
| **断る場所** | ⚠️ **`prepare` の入口**——**採番より前**。⚠️ **`place_properties` で `None` に落とさない** |
| **断り方** | ⚠️ **`AuthorError::NestedNotPossible { problem }`**——**既存の配置エラーと同じ道**で画面へ出る（`author_place` が `Notices` へ post 済み） |
| ⚠️ **不変なもの** | ⚠️ **盤面・正本・対応表・採番の4つすべて**（`prepare` は副作用を持たない・docs/20 §1.7） |

> ⚠️ **番人は最初 3つしか見ていなかった**（2026-08-17 レビュー指摘）——
> ⚠️ **「4状態が不変」とコメントに書きながら、`NodeBindings` を assert していなかった。**
> ⚠️ **`bind` は盤面ノードができた後に走る**ので、**断りが甘いとここだけ先に増える。**
> ⚠️ **検めより前に `bind` する変異で、両方の番人が「対応表が変わった」で鳴ることを確かめた。**
| **理由の粒度** | ⚠️ **5種を型で分ける**——`NotNested` / `NoSubnet` / `NoSecurityGroup` / `TooManySubnets` / `TooManySecurityGroups` |

⚠️ **「1つ以上選んでください」と「多すぎます」は、次にすることが逆向き**なので、
⚠️ **同じ文言に畳まない**。⚠️ **空を先に見る**——**「0個なのに上限超過」とは言わない。**

⚠️ **窓は元から止めている**（§3.4）ので、**これは二重の網である**——
⚠️ **`Into::Nested` は誰でも呼べる**以上、**入口が1つ増えるたびに同じ穴が空く。**

### 3.6 ✅ **`Into::Group` も同じ境界で塞いだ**（2026-08-17 レビュー指摘）

> ⚠️ **`Nested` を直した回に「対称な穴として残っている」と書いて先送りした。**
> ⚠️ **「窓から届かない」は防御しない理由にならない**——**同じ API 境界である。**

⚠️ **断る3つ**（`iac_core::subnet_move::check_group`）:

| | 理由 |
|---|---|
| ⚠️ **`ViaGroup` でない型に `Into::Group`** | `NotViaGroup`（呼び違い） |
| ⚠️ **新規なのに Subnet が0件** | `NoSubnet`——**空の `SubnetIds` を持つ Group を作らない** |
| ⚠️ **指した既存の Group が正本に無い／型が違う** | `ExistingMissing` / `ExistingWrongType`——**宙に浮いた `Ref` を書かない・別の型を名前で参照させない** |

| ⚠️ **通すもの** | |
|---|---|
| ⚠️ **`existing` を指したときの Subnet 0件** | ⚠️ **正当**——**既に在る Group を共有するだけ**で、**新しく作らない**（docs/52 §3.1）。⚠️ **「0件は常に誤り」と畳むと、順位14 で通した2台目の道が塞がる** |

⚠️ **`GroupProblem` は [`NestedProblem`] と別の型にした**（レビュー指摘）——
⚠️ **書き先の形が違うので、言うことも次にすることも違う。**

⚠️ **`Into::Subnet` は触っていない**——**「単一 Subnet を持てない型には書かない」は
既存の意図した契約**で、番人 `a_type_that_cannot_hold_one_subnet_gets_nothing` が固定している。

### 3.2 ✅ 決定2: **シムには反映しない**（`sim_effect` は 🔨 のまま）

⚠️ **実物では ENI 経由になり、コールドスタートと到達範囲が変わる**が、
⚠️ **このゲームに NAT が無い**（docs/37 §2.1 で経路は IGW だけ）。

⚠️ **到達範囲を反映すると「VPC に入れた瞬間に外へ出られなくなる」**ので、
⚠️ **判定できないものを判定しない**（docs/52 §3.3 の AZ と同じ扱い）。

### 3.3 ✅ 決定3: **描き分けない**——**RDS と同じ帯に落とす**

⚠️ **docs/52 で作った「VPC の中・Subnet の外」がそのまま使える**（実測）:

| 見たもの | 結果 |
|---|---|
| `vpc_of(Fn)` | ✅ **`Vpc`**（⚠️ **`VpcConfig.SubnetIds[0]` の入れ子の奥まで辿る**） |
| `subnet_of(Fn)` | ✅ **`None`**（1つに絞れない形） |
| **VPC の枠** | ✅ **Lambda のマスを含む** |
| **Subnet の枠** | ✅ **どれも含まない** |

⚠️ **描画に手を入れていない**（番人 `a_function_in_a_vpc_sits_inside_the_frame_but_outside_every_subnet`）。

---

## 4. ⚠️ やらないこと

| | なぜ |
|---|---|
| ⚠️ **docs/52 と同時に入れる** | ⚠️ **Security Group の選択が要る**ので、**1回ぶんが大きくなりすぎる**（2026-08-16 指摘） |
| **ENI の枯渇を模す** | **別の話**（在庫のモデルが要る） |

---

## 5. ✅ 未確認は潰した（2026-08-17）

- ✅ **台帳は要素型として持っている**——`VpcConfig` は `Named("VpcConfig")`・`State::Modeled`・`SimEffect::NotImplemented`。
  ⚠️ **要素スキーマにも3行在る**（`SubnetIds` / `SecurityGroupIds` / `Ipv6AllowedForDualStack`）。**台帳を触る必要は無かった。**
- ✅ **「門」とは並べない**（§3.1）——⚠️ **盤面の門（`gate_open`）は簡易表現**で、
  **正本の `SecurityGroup` と1対1ではない**。⚠️ **窓で選ぶのは正本の `SecurityGroup` のほう**で、
  **門には触っていない**（混ぜると、どちらを直せばいいのか分からなくなる）。

---

## 6. ✅ 段1〜4 の実装（2026-08-17）

⚠️ **一体で入れた**（docs/52 §2.1 の教訓）——**「置けるが正本に何も書かれない」状態を作っていない。**

| 段 | 何をしたか |
|---|---|
| **1** | ⚠️ **契約に第2の腕**——`ManySubnets::Nested { container, subnets_property, security_groups_property }` |
| **2** | ⚠️ **窓を形で分けた**——**`many: bool` → `shape: Option<ManySubnets>`** |
| **3** | ⚠️ **正本へ書く**——**`VpcConfig` の入れ子に `Ref` の配列を2本**。⚠️ **付属リソースは作らない** |
| **4** | ⚠️ **種まきに SG を1つ**（§3.1）。⚠️ **盤面は手を入れていない**（§3.3） |

### 6.1 ⚠️ `bool` では足りなかった

⚠️ **`PendingPlacement.many: bool` は `ViaGroup`（RDS）と `Nested`（Lambda）を見分けられない**——
⚠️ **そのままだと窓が Lambda にも「Subnet を選んで Group を作る」と言う。**
⚠️ **作らないものの名前を出すと、撤去したときに何が残るのか読めなくなる。**

✅ **書き先の形そのもの（`Option<ManySubnets>`）を持たせた**——
⚠️ **型で分けたので、腕を足したときに窓が黙って古い文言のまま出ることが無い。**

### 6.2 ⚠️ 型が呼び側を捕まえた

⚠️ **`ManySubnets` に腕を足した時点で、`author.rs` の2箇所がコンパイルエラーになった**
（`match` の非網羅・`let` の反証可能パターン）。⚠️ **列挙で持つ理由がここに出た**——
**`&str` で持っていたら、黙って `None` に落ちて「置けるのに何も書かれない」になっていた。**

---

## 7. ⚠️ 番人（**すべてわざと壊して鳴ることを確かめた**）

| 番人 | ⚠️ わざと壊した結果 |
|---|---|
| `a_function_is_placed_through_its_own_nested_config` | 契約の腕そのもの |
| `the_two_shapes_are_told_apart_by_the_type` | ⚠️ **`ViaGroup` と `Nested` が混ざらない** |
| `a_function_placed_in_a_vpc_reaches_the_written_template` | ⚠️ **平らに書くと鳴る**（`VpcConfig` が入れ子でない）／⚠️ **`SecurityGroupIds` を落としても鳴る** |
| `the_provider_limits_come_from_the_api_definition` | ⚠️ **上限の数そのもの**（16 / 5・RDS は `None`） |
| `the_window_stops_picking_at_the_provider_limit` | ⚠️ **`>=` を `>` にすると鳴る**（次の1つで超える） |
| `a_nested_placement_that_cannot_be_written_is_refused_outright` | ⚠️ **断りを外すと鳴る**——**盤面・正本・採番が動いていないことまで見る**（§3.5） |
| `a_nested_placement_at_the_exact_limit_still_goes_through` | ⚠️ **境界の内側**——**16/5 まで断る退行に気付く** |
| `a_nested_placement_on_a_type_that_writes_through_a_group_is_refused` | ⚠️ **RDS に `Nested` で来た呼び違いも黙って通さない** |
| `an_empty_pick_and_an_over_limit_pick_are_told_apart` | ⚠️ **空と超過を別の字で言う**（次にすることが逆向き） |
| `a_group_placement_that_cannot_be_written_is_refused_outright` | ⚠️ **断りを外すと鳴る**——**4状態が不変であることまで見る**（§3.6） |
| `sharing_an_existing_group_needs_no_subnets` | ⚠️ **既存の共有は Subnet 0件で通る**——**畳むと順位14 の2台目が置けなくなる** |
| `the_window_knows_which_shape_it_is_asking_for` | 窓の形が書き先から引かれている |
| `a_function_can_be_offered_the_security_groups_of_its_vpc` | ⚠️ **RDS・EC2 には出さない**（選んでも書けない選択を出さない） |
| `the_seeded_security_group_is_offered_to_a_function_in_the_sandbox` | ⚠️ **種まきの `VpcId` を落とすと鳴る**（辿れず候補から落ちる） |
| `a_function_in_a_vpc_sits_inside_the_frame_but_outside_every_subnet` | 盤面（§3.3） |

⚠️ **既存の番人を2本、意図した変更として直した**——
**種まきの顔ぶれ（8 → 9件）と、CDK 出力の件数**。⚠️ **どちらも理由を書き添えた。**

---

## 8. ✅ 実機確認は済んだ（2026-08-17）

⚠️ **サンドボックス既定のネットワーク**で、**帯 `(4,2)`** に置いて確かめた。
⚠️ **枠の座標は SG を足しても変わらない**（実測）——**SG は盤面に描かれない型**なので、
**囲いの中身に数えられない**（VPC `(0,0)-(9,4)` ／ Private `(1,1)-(3,3)` ／ Public `(6,1)-(8,3)`）。

| 見たもの | 結果 |
|---|---|
| ✅ **窓の文言** | ✅ **`Subnet を選ぶ` / `Security Group を選ぶ` / `この VPC に入れる`**——⚠️ **`Group を作る` とは出ない**（作らないものの名前を出していない） |
| ✅ **種まきの SG が出る** | ✅ **`SandboxLambdaSecurityGroup` が1件**——**これが無いと道が塞がる**（§3.1） |
| ✅ **押せない理由** | ✅ **足りないほうを名指しする**（Subnet だけ選ぶと `Security Group を1つ以上選んでください`） |
| ✅ **AZ の但し書き** | ✅ **出ない**——**Lambda は Group を作らないので、あの制限は掛からない**（§3.1） |
| ✅ ⚠️ **盤面**（決定3） | ✅ **「VPC の中に居るとは分かるが、Private Subnet の中には見えない」**（利用者判断）——**描画に手を入れずに済んだ** |
| ✅ **書き出しの `VpcConfig`** | ✅ **入れ子**・`SubnetIds` 2つ・`SecurityGroupIds` 1つ・**すべて `Ref`**。⚠️ **付属リソースは1件も作っていない**（10件＝種まき9＋Lambda） |
| ✅ **撤去** | ✅ **9件に戻り、`VpcConfig` の残骸ゼロ**。⚠️ **種まきの SG は巻き込まれずに残る** |

### 8.1 ⚠️ **RDS と逆に「有効化できません」が出る**——**これが正しい**

⚠️ **順位14 では出なかったので、初見だと退行に見える**:

| | 必須プロパティ | 書き出し時 |
|---|---|---|
| **RDS**（`DBInstance`） | ⚠️ **0件** | **出ない** |
| **Lambda**（`Function`） | ⚠️ **`Code` / `Role`** | ⚠️ **出るのが正しい** |

⚠️ **どちらも台帳の1本から出ている**——**型ごとに必須が違うだけ**である。
⚠️ **`Code` / `Role` を書かないのは方針**（docs/20 §1.2「誰も選んでいないものは書かない」）。

✅ **明細もプロパティ名まで出ていた**（`Function1: 必須の Code が未設定です`）——
⚠️ **件数だけだと、どこを見に行けばいいか分からない**ので、ここは直すところが無い。
✅ **「書き出しはできます」と併記される**のも設計どおり（docs/20 §1.5・**止まる理由と混ぜない**）。

---

## 9. ⚠️ 残り

| | |
|---|---|
| **実機** | ✅ **済んだ**（§8） |
| ⚠️ **既存の `Loose` な Lambda** | **移行しない**（docs/52 §3.4 と同じ）——**VPC へ入れ直す操作は無いまま** |
| ⚠️ **`Ipv6AllowedForDualStack`** | **書かない**——**誰も選んでいない**（docs/20 §1.2） |
| ⚠️ **SG を作る入口** | **無いまま**——**取り込むか、種まきの1つを使う**
| ⚠️ **取り込んだ `VpcConfig` の上限** | ⚠️ **検査していない**——**正本はこちらが直す対象ではない**（docs/17）。⚠️ **超過して取り込まれたものは、そのまま書き戻る** |
