# docs/55 IAM を足す——**建物にせず、関係と設定として扱う**

**日付**: 2026-08-18 ／ **状態**: ✅ **完了**（2026-08-18・**段1〜6 すべて。実機確認済み**） ／ **順位19**（[docs/14 §1](../14-feature-backlog.md)）

> ⚠️ **AWS を扱うのに、権限だけが盤面から完全に欠けている。**
> ⚠️ **台帳に IAM の型は1つも無い**（実測）——**取り込んだ Role は「未対応」と表示される。**

---

## 1. なぜいまか

⚠️ **既に8つのプロパティが IAM を指している**（実測・§6.1）——**Lambda の `Role`、EC2 の
`IamInstanceProfile`、ECS の `ExecutionRoleArn` / `TaskRoleArn` など**。
⚠️ **指した先の型が台帳に無い**ので、**取り込むと Role の全プロパティが「未対応」と出る**。

⚠️ **`inspector.rs` 自身が「台帳に在るものを『未対応』と呼ぶのは、いちばん質の悪い嘘」**と
書いている（`iac_details_with_related` の注記）。⚠️ **いまは台帳に**無い**ので嘘ではないが、
**画面の意味は同じ**——**「このゲームは IAM を知らない」**と読める。

⚠️ **もう1つ、実務の穴がある**——**ゲーム内で組んだ構成は Lambda の `Role` が空**なので、
⚠️ **そのままでは CFn でデプロイできない**（[docs/61 §2](../61-feature-requests.md) の
「CFn で実デプロイできるか確認したい」に直接効く）。

---

## 2. ✅ 決まっていること（**2026-08-18 決定・6件**）

| | 決定 | 根拠 |
|---|---|---|
| **建物にしない** | ✅ **関係・設定として扱う** | ⚠️ **技術的に無理がある**（§3）——**1リソース1ノードの縛り**に、**共有される Role** が入らない |
| **対象の型** | ✅ **`Role` / `InstanceProfile` / `ManagedPolicy` / `Policy` の4型** | ⚠️ **既存の参照先をすべて覆う**（§4）。**User / Group / AccessKey は入れない**——**人のアカウントは別軸**で、**`AccessKey` は秘密を含む** |
| **見せ方** | ✅ **関連欄（自動）＋ 建物に付く印** | ⚠️ **囲いにすると VPC の枠と重なる**うえ、**ECS は Role を2つ持つ**ので1つの枠に入らない（§5） |
| **ポリシー本文** | ✅ **opaque 保持の生 JSON ＋ 1行の要約** | ⚠️ **往復は [docs/17](17-roundtrip-contract.md) の opaque 保持で守る**。**構造を解釈する責任は負わない**（§7） |
| **ゲーム内で Role を作らない** | ✅ **取り込み・表示・書き出しだけ** | 利用者指定。⚠️ **代償は §12 に書いた**（**印が出るのに盤面内で作れない**） |
| **IAM を指す8件を編集可にする** | ✅ **`📦保持のみ` → `✅設定できる`** | ⚠️ **「シムに効かない」と「設定できない」は別**——`createOnly` で同じ判断をしたばかりである（[docs/54 §11](54-api-gateway.md)） |

---

## 3. ⚠️ なぜ建物にしないか（**実測した3つの事実**）

### 3.1 ⚠️ 1リソースは1ノードしか持てない

`NodeBindings::bind` は **`BindError::ResourceAlreadyBound`** で断る（`iac_core/src/model.rs`）。
⚠️ **IAM Role は複数の Lambda が共有するのが普通**なので、**2台目を置いた瞬間に結べない。**

⚠️ **このリポジトリで2度、同じ理由で同じ結論を出している**:

| DB Subnet Group | 「**共有できるものを1ノードの持ち物にしない**」（[docs/52 §3.1](52-rds-in-vpc.md)）——⚠️ **実測で「1台目を撤去したら共有中の Group まで消えた」** |
|---|---|
| Security Group | 同じ理由で**建物にしていない**（**IAM と同じ「関係・設定」の側**） |

### 3.2 ⚠️ シムの `Role` 7つに IAM は無い

`sim_core::Role` は **LoadBalancer / Compute / Database / Cache / Queue / Storage / Serverless**。
⚠️ **建物にするには、カタログに `capacity_rps` と `pricing` を書く必要がある**——
⚠️ **嘘の容量と嘘の単価を書くことになる。**

⚠️ **名前も衝突する**——**`sim_core::Role`（盤面の役割）と `AWS::IAM::Role`** は別物である。

### 3.3 ⚠️ 盤面の文法は「リクエストが通るもの」

⚠️ **IAM はトラフィックを運ばない。** 建物にすると**全項目が「予測に未反映」の死んだ建物**になり、
⚠️ **「線が繋がっていない建物」の印まで出続ける**（`unconnected_badge` は Role を知らない）。

> ⚠️ **建物にしたければ、先に「1ノード1リソースの縛り」「容量と単価の書き方」
> 「撤去と共有の規則」を決めること。** ⚠️ **この SoW はそこへは踏み込まない。**

---

## 4. ✅ 対象の4型（**スキーマを実測**・2026-08-18）

`aws-vault exec default -- aws cloudformation describe-type` で取得（**読み取りのみ**）。

| 型 | props | required | createOnly | readOnly |
|---|---|---|---|---|
| `AWS::IAM::Role` | **11** | `AssumeRolePolicyDocument` | `Path` / `RoleName` | `Arn` / `RoleId` |
| `AWS::IAM::InstanceProfile` | **4** | `Roles` | `InstanceProfileName` / `Path` | `Arn` |
| `AWS::IAM::ManagedPolicy` | **15** | `PolicyDocument` | `ManagedPolicyName` / `Description` / `Path` | **8件** |
| `AWS::IAM::Policy` | **6** | `PolicyDocument` / `PolicyName` | （無し） | `Id` |

⚠️ **素で36行**（ネスト展開でもう少し増える。`SecurityGroup` は8行）。

⚠️ **秘密は1件も無い**（実測）——**4型のどのプロパティも `secret` に当たらない**。
⚠️ **`PolicyDocument` に ARN とアカウントIDが入る**が、⚠️ **`normal` として扱う**——
**ARN は正本の一部で、伏せると往復が壊れる**（[docs/17 §6.1](17-roundtrip-contract.md) の
`may-secret` は「**自由記述に秘密が混ざりうる**」ものに限る）。

### 4.1 ⚠️ 「5つで1単位」は当てはまらない

[docs/46 §12.10](46-next-service.md) の **台帳 → 主リソース表 → カタログ → variant規則 → シムの流路**は
**建物を足すときの単位**である。⚠️ **IAM は建物にならない**ので、**主リソース表にもカタログにも
variant にもシムにも足さない。** ⚠️ **足すのは台帳と、参照の表（§6）と、表示だけ。**

⚠️ **台帳の `service` 列には `iam` を使い、`NOT_IN_CATALOG` へ理由つきで足す**——
**`vpc` が既に同じ扱い**（カタログに無いが台帳に在る）。

---

## 5. ✅ 見せ方

### 5.1 ⚠️ 関連欄——**コード無しでは済まない**（2026-08-18 レビュー指摘）

`related_with_reason` は**参照を辿って関連リソースを出す**（`Ref` / `Fn::GetAtt` / `Fn::Sub`）。
⚠️ **台帳に4型を入れれば、Lambda を選ぶと `Role` が「関連」に出る**ところまでは正しい。

⚠️ **しかし、そこで止まらない。** **探索は双方向・幅優先**である
（`inspector.rs` の `related_with_reason`——`r.to == Resource(current)` の枝で**逆向きに辿る**）。
⚠️ **`Role` は共有される**ので、**`Lambda A → Role ← Lambda B` と辿って
`Lambda B` とその関連まで並ぶ。**

⚠️ **これは既に一度踏んでいる失敗と同じ形**である——**囲いを素通りして
「どの建物を選んでもほぼ同じ顔ぶれ」になった件**（[docs/34 段1](34-related-network-resources.md)）。
⚠️ **関連欄は「辿れるもの一覧」ではなく、選択対象の直接の構成・所属を読む場所**である。

#### 5.1.1 ✅ 止め方（**囲いとは別の規則が要る**）

⚠️ **囲いは「辿り着いたら止まる」だが、IAM は止めきれない**——
**`AWS::IAM::Policy` は Role を指す側**なので、**Role に付いたインラインポリシーは
逆向きにしか辿れない**。

> ✅ **IAM へ辿り着いたら、そこから先に辿れるのは IAM の型だけ。**

> ⚠️ **決定だけ書いて実装していなかった**（2026-08-21 に気付いて入れた・docs/60 §5.8）——
> **`relation::is_iam` に呼び出し元が1つも無く**、**受入12（別の Lambda が出ない）が
> 通らない状態だった**。⚠️ **番人はいま `arriving_at_an_iam_role_does_not_lead_back_out_to_other_buildings`**。

| 辿る | `Role.ManagedPolicyArns` → `ManagedPolicy`（順） / `Policy.Roles` → `Role`（逆・**IAM 発**） |
|---|---|
| ⚠️ **辿らない** | ⚠️ **`Role` を指している IAM 以外の型**——**それが横展開の正体**である |

⚠️ **判定は型の集合1本から引く**（`IAM_TYPES`）——**型名をここに並べない。**

### 5.2 ✅ 建物に付く印——**円の中の鍵**（2026-08-18 決定）

⚠️ **仕組みは既存**（`unconnected_badge` と同じ形——**線の無い建物に印を出している**）。
⚠️ **印が言うのは「権限が要るのに付いていない」**。⚠️ **理由が2つあるので文言を分ける**（§6）。

#### 5.2.1 ⚠️ 盤面の印は、いままで「色の付いた四角」だけだった（実測）

| 未接続 | **黄** `(0.95, 0.78, 0.20)` / **7×7** / 建物の上・やや右 |
|---|---|
| 門（開） | 緑 / 10×4 / タイル前端の下 |
| 門（閉） | **赤** / 18×6 / 同上 |

⚠️ **絵を使う印はこれが初めて**である。⚠️ **絵文字は使えない**——**同梱フォントに1つも無い**
（docs/50 §4.1 B-14 で `✅📦📥➖🔨` が別の書体へ落ちていたのを直した）。

#### 5.2.2 ✅ 決めたこと

| 絵 | ✅ **円の中に金の鍵**——⚠️ **円があるので建物の上でも輪郭が立つ** |
|---|---|
| 大きさ | ✅ **20×20**（2026-08-18・実機の1.4倍で 16 と並べて決めた）——⚠️ **16 では鍵の歯がぎりぎり**だった。**建物は 64px 幅なので主張は強すぎない** |
| 枚数 | ✅ **1枚だけ**（`badge_key_blocked.png`）——**白い円・金の鍵・赤い斜線**（下記 §5.2.2c） |
| 鍵 | ⚠️ **金 `#F5CC55`**（**両方で共通**）——⚠️ **2026-08-18 実機で `#D4A017` から明るくした**（**赤い円の上で沈んで読めなかった**）。⚠️ **未接続の黄 `#F2C733` とほぼ同じ明るさ**だが、**見分けは円と形が担う**（**あちらは 7×7 の裸の四角**） |

#### 5.2.3a ⚠️ 「置くたび必ず出る印」にしない（2026-08-18実機・**方針を分けた**）

⚠️ **実機で「Lambda を置くと最初から鍵が付く。違いはあるのか」**と問われた。

> ⚠️ **置いた直後に `Role` が空なのは設計どおり**である——docs/20 §1.2 が
> **「誰も選んでいない必須プロパティは正本へ書かない」**と決めている。

⚠️ **そこに印を出すと、置くたび必ず出る＝読まれなくなる印**になる。
⚠️ **同じ判断が `inspector::missing_required` に既に在った**（**見落として実装していた**）:

> ⚠️ **ここで鳴らすと常に鳴る警告になり、読まれなくなる。**
> **「人が書いたのに欠けている」ときだけ直すべき問題になる。**

✅ **同じ関所（`ImportSource`）を通す**:

| `Missing`（未設定） | ⚠️ **取り込んだ構成のときだけ**出す |
|---|---|
| `WrongTarget`（指し先が違う） | ⚠️ **いつでも**出す——**人が書いた値が間違っている**ので、**常に鳴る警告にはならない** |

#### 5.2.3c ⚠️ 取り込んだ文書へ足した建物にも出ていた（2026-08-18実機・**2度目**）

⚠️ **`ImportSource` は「文書ごと」に1つ**しかない——**取り込んだあとに置いた建物も
「取り込んだもの」と見なされ、鍵が出ていた**。
⚠️ **実際の遊び方（取り込んでから足す）では、こちらが普通**である。

> ✅ **`Properties` がまったく無い資源には「欠けている」と言わない。**

⚠️ **`author::place` はプロパティを1つも書かない**（docs/20 §1.2「誰も選んでいない値は
書かない」）ので、**「誰も何も書いていない」が正本から読める**。
⚠️ **新しい状態を持たない**ので、**保存・読み直し・併合のどれでも同じ答え**になる。

⚠️ **`ImportSource` の関所も残す**——**外すと、まっさらな盤で `MemorySize` を触っただけで
鍵が起きる**（**関係のない編集で「常に鳴る」へ戻る**）。
⚠️ **条件の半分ずつを別の番人が守っている**（**どちらを外しても鳴る**）。

| 採らなかった案 | ⚠️ **セッション中に置いた論理IDを覚える**——**正確だが、セーブ・読み直し・併合の3箇所すべてに手当てが要る**。⚠️ **忘れた瞬間に鍵が戻る** |
|---|---|

#### 5.2.3b ⚠️ 事実と方針を混ぜない（**レビュー指摘で分けた**）

⚠️ **抑制を判定（`iac_core`）に入れなかった**——**`crate::relation` は正本しか知らない**ので、
**「ゲーム内で置いた直後は未設定が正しい」はそこの知識ではない**。

| `permission_problems`（`iac_core`・純関数） | ⚠️ **`Missing` / `WrongTarget` を区別して全部返す**——**事実だけ** |
|---|---|
| `permission_badge_wanted`（`game_app`） | ⚠️ **`ImportSource` で `Missing` を抑制し、印を出すかを決める**（強さは返さない・§5.2.2c）——**方針** |

#### 5.2.2b ⚠️ 判定と描画を分けた（段4）

| 判定 | `iac_core::relation::permission_problems`——**純関数**（2026-12-21 docs/71 R8-1: いちばん強い理由を返していた `permission_badge` は、本番が強さを使わないので消し、畳み方は試験の側へ移した）。⚠️ **`IamExpectation` を返さない**（**`Optional` は印にならないので、型が「起きない値」を許してしまう**）。**専用の `BadgeLevel`（`Required` / `Expected`）を返す** |
|---|---|
| 描画 | `city::sync_permission_badges`——⚠️ **未接続の印と同じ形**（生成・更新・撤去を1つの純関数 `permission_badge_wanted` から出す） |

⚠️ **Bevy のシステムのタプルは20個まで**で、**素で足したら上限に当たった**——
**未接続の印と2つまとめて1要素にしてある**（2026-08-18）。

#### 5.2.2c ⚠️ 強さで色を分けるのをやめた（2026-08-18実機・**1枚に統合**）

⚠️ **実機で「赤い鍵が NG、灰色の鍵が OK？」**と問われた。⚠️ **どちらも問題**である
（**OK は「鍵が無い」**）が、**灰色は「無効・中立」に読める**——
⚠️ **設計した本人が読み違えるなら、遊ぶ人は必ず読み違える。**

> ✅ **印は「権限に問題がある」の1種類。** ⚠️ **強さは、選んだときの文言が言う**（§6.1）。

⚠️ **`鍵にバッテン` を試したが、20px では×が鍵を食い潰した**（**3案とも鍵に見えなくなった**）。
✅ **斜線1本**にした——**線1本のほうが情報が少なく、潰れにくい**。
⚠️ **禁止記号の語彙**なので、**「この鍵は効いていない」と1つに定まる**。

| 円 | 白 `#F2F2F4` |
|---|---|
| 鍵 | 金 `#F5CC55` |
| 斜線 | 赤 `#D62E22` |

⚠️ **判定も `bool` に変えた**——**強さを返すと、描画に使われない枝を呼び側に書かせる**
（`createOnly` の `IamExpectation` 流用で踏んだのと同じ形）。

#### 5.2.2a ⚠️ 色掛けをやめた理由（**測って決めた**）

⚠️ **当初は「白い絵1枚 ＋ ゲーム側で色を掛ける」**だった。⚠️ **鍵を金にした瞬間に崩れた。**

> ⚠️ **Bevy の色掛けは乗算**——**白は染まるが、金 × 赤 = 暗いオレンジ**になり、
> ⚠️ **赤い円に鍵が埋もれて見えなくなる**（**3案を並べて実測**）。

⚠️ **代償**: **状態が3つ目に増えたら3枚目が要る**。⚠️ **利点**: **見えるものがそのまま
ファイルに在る**ので、**目で確かめられる**（**色掛けだと「絵」と「実際の見え方」が
別の場所に散る**）。
| 位置 | ✅ **建物の左上**（`-0.46W, +0.95H`）——⚠️ **未接続の印（右肩）と重ならない**。**新しく置いた Lambda は両方出る**（線も権限も無い） |
| ⚠️ **外へ寄せた** | ⚠️ **2026-08-18 実機「建物が隠れる」**——**20×20 は未接続の点（7×7）より大きい**ので、**同じ寄せ幅では食い込む**。⚠️ **建物の高さはまちまち**（48〜96）なので、**高さに合わせず、タイル基準で横へ半タイル近く出す**。⚠️ **API Gateway（横に広い四阿）だけ屋根の左端にわずかに掛かる**が、**鍵も円も欠けない**（4つの背丈で確認） |

⚠️ **絵が無ければ四角で出す**（docs/45 の撤去可能性）——**`assets/sprites/` を外しても
盤面の意味が別物にならない**こと。⚠️ **`unconnected_badge` が既にそうなっている**
（`sprite_handle` が `None` の腕だけが色を読む）。

#### 5.2.3 ✅ 絵は入った（2026-08-18）

`assets/sprites/badge_key_required.png` / `badge_key_expected.png`（**各20×20**）。
⚠️ **AI 生成は1回きり**で、**2枚とも同じ元画像からの機械的な派生**である。
⚠️ **プロンプトと手順は
[`assets/sprites/README.md`](../../assets/sprites/README.md) の「印の絵は扱いが違う」に記録**
——**共通プリアンブルは使わない**（**アイソメトリックを要求しているため**）。

⚠️ **実物にして初めて分かったこと**: **生成された絵は線画で円の中が透明**だった。
⚠️ **色掛けは乗算なので黒×赤は黒**——**赤い円にならなかった**。**内側を白で塗って直した。**

#### 5.2.4 ⚠️ 参考（旧・共通プリアンブルの後ろに足す案）

```
a small circular badge token with a key symbol in the middle,
the badge is a filled solid disc with a clean thick outline,
a simple old-fashioned key with a round bow and two square teeth,
drawn in a darker shade of the same colour as the disc,
pure white and light grey only, no other hues, no gradients,
the key must stay readable as a silhouette when scaled to 16x16 pixels,
few but large shapes, no thin 1-pixel lines, no text, no letters,
flat front-facing icon, NOT isometric, no perspective
```

⚠️ **`NOT isometric` を明示する**——**他の素材はすべてアイソメトリック**なので、
**同じプリアンブルのままだと斜めの鍵が出てくる**。
⚠️ **白と淡いグレーだけにする**——**色を掛けて2状態を作る**ので、**元が色付きだと濁る**。
⚠️ **できたら `assets/sprites/README.md` の台帳へ記録する**（生成ツール名・日付・プロンプト）。

---

## 6. ⚠️ 参照の表（`IAM_REFS`）——**手書きだが機械照合する**

⚠️ **CFn スキーマに関係の宣言（`relationshipRef`）は在るが、IAM の参照元には1件も無い**
（2026-08-18 実測・レビュー指摘で測り直した）。

| 在る | ⚠️ **2ファイル・7件**——`DynamoDB::Table` の `KMSMasterKeyId`（KMS 3件）と、`ELBv2::Listener` の `UserPoolClientId`（Cognito 2件）・`CertificateArn`（ACM と `IAM::ServerCertificate` 2件） |
|---|---|
| ⚠️ **無い** | ⚠️ **`Lambda.Role`・`EC2.IamInstanceProfile`・ECS の2件など、§6.1 の参照元すべて** |

⚠️ **どれも `/definitions/…` の入れ子に在る**（**トップレベルの `properties` を見るだけでは
0件に見える**——最初にそう測って間違えた）。

⚠️ **したがって IAM の参照は導出できない**ので表にするが、
**`TRAFFIC_HOPS` / `PRIMARY_RESOURCES` / `VARIANT_RULES` と同じ「手書き＋機械照合」**にする。

### 6.1 ⚠️ 期待は3値（**「CFn が拒否する」と「実務であり得ない」は別の軸**）

| 参照 | 期待 | 無いとどうなるか |
|---|---|---|
| `AWS::Lambda::Function.Role` | ⚠️ **`Required`** | **CFn がデプロイを拒否する**（スキーマの `required`） |
| `AWS::ECS::TaskDefinition.ExecutionRoleArn` | ⚠️ **`Expected`** | ⚠️ **ECR から取得できず `awslogs` も書けない**——**AWS 公式が `conditional` と明記**（[ECS security-iam-roles](https://docs.aws.amazon.com/AmazonECS/latest/developerguide/security-iam-roles.html)）。**Fargate は実質起動しない** |
| `AWS::EC2::Instance.IamInstanceProfile` | ⚠️ **`Expected`** | ⚠️ **AWS API を1つも呼べない**（SSM でのログインも不可）。⚠️ **通信は流れる**ので、**壊れているように見えない** |
| `AWS::ECS::TaskDefinition.TaskRoleArn` | `Optional` | アプリが AWS を呼ぶときだけ要る |
| `AWS::ECS::Service.Role` | `Optional` | ⚠️ **旧世代専用**（Classic ELB＋EC2 起動タイプ）。**今どき書かないほうが普通** |
| `AWS::RDS::DBInstance.MonitoringRoleArn` | `Optional` | 拡張モニタリングを使うときだけ |
| `AWS::RDS::DBInstance.CustomIAMInstanceProfile` | `Optional` | RDS Custom のときだけ |
| `AWS::AutoScaling::AutoScalingGroup.ServiceLinkedRoleARN` | `Optional` | ⚠️ **省略すると AWS が自動で作る** |

⚠️ **印を出すのは `Required` と `Expected` だけ。**
⚠️ **`Optional` に印を出すと、`ECS Service.Role` のように「書かないのが正しい」ものまで警告する。**

### 6.1.1 ✅ 参照先の型と、期待する式の形（2026-08-18 レビュー指摘で追加）

⚠️ **「値が入っているか」だけで判定してはいけない。** ⚠️ **別の型を指していても印が消える**一方、
⚠️ **外部 ARN・パラメータ・クロススタック参照は、内部に Role が見えなくても正当**である。

⚠️ **`Ref` と `GetAtt` は返すものが違う**（**公式で実測**）:

| 型 | `Ref` が返すもの | `Fn::GetAtt(Arn)` |
|---|---|---|
| `AWS::IAM::Role` | ⚠️ **ロール名**（[公式](https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/aws-resource-iam-role.html)） | ARN |
| `AWS::IAM::InstanceProfile` | ⚠️ **プロファイル名**（[公式](https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/aws-resource-iam-instanceprofile.html)） | ARN |
| `AWS::IAM::ManagedPolicy` | ポリシー ARN（⚠️ **未実測**） | —— |

⚠️ **したがって `Lambda.Role: {"Ref": "MyRole"}` は間違い**——**ARN が要るのに名前が入る。**
⚠️ **これは実際によくある書き間違いで、デプロイして初めて落ちる**。**印で言える。**

| 参照元 | 指すべき型 | 期待する式 |
|---|---|---|
| `Lambda.Function.Role` | `AWS::IAM::Role` | ⚠️ **`GetAtt(Arn)`**（`Ref` は名前なので不正） |
| `EC2.Instance.IamInstanceProfile` | `AWS::IAM::InstanceProfile` | ⚠️ **`Ref`**（名前）。**`GetAtt(Arn)` も可**（EC2 は両方受ける・⚠️ **未実測**） |
| `ECS.TaskDefinition.ExecutionRoleArn` / `TaskRoleArn` | `AWS::IAM::Role` | `GetAtt(Arn)` |
| `ECS.Service.Role` | `AWS::IAM::Role` | `Ref`（名前）または ARN（⚠️ **未実測**） |
| `RDS.DBInstance.MonitoringRoleArn` | `AWS::IAM::Role` | `GetAtt(Arn)` |
| `ASG.ServiceLinkedRoleARN` | `AWS::IAM::Role` | `GetAtt(Arn)` |
| `Role.ManagedPolicyArns[]` | `AWS::IAM::ManagedPolicy` | `Ref`（ARN を返すため） |

### 6.1.2 ✅ 判定は4状態（**印の出し方が状態ごとに違う**）

| 状態 | 何が起きているか | 印 |
|---|---|---|
| ⚠️ **未設定** | プロパティが無い／空 | ⚠️ **出す**（`Required` / `Expected` のみ）——**文言は §6.1 の2種** |
| ⚠️ **内部参照だが不正** | テンプレート内を指しているが、⚠️ **型が違う**か⚠️ **属性が違う**（`Ref` と `GetAtt` の取り違え） | ⚠️ **出す**（⚠️ **別の文言**——「**指し先が違う**」。`Optional` でも出す) |
| **外部または未解決** | ⚠️ **その形をした**素の文字列・`Ref` でパラメータ・`Fn::ImportValue` | ⚠️ **出さない**——**テンプレートの外に在るだけで、正当である** |
| **有効** | 期待する型・期待する属性 | 出さない |

⚠️ **「外部または未解決」を不正と見なさない**のが要点である——**実テンプレートでは
パラメータ渡しとクロススタック参照が普通**で、**そこに印を出すと印が信用されなくなる。**

#### 6.1.4 ⚠️ 素の文字列は「形が合っていれば外部」（2026-08-18実機）

⚠️ **実機で「`Role` に何を入力しても鍵が消える」**と報告された。
⚠️ **素の文字列を無条件に「外部＝正当」としていた**のが原因である——**`hello` でも消えた。**

> ⚠️ **「外部に在るかもしれない」で通してよいのは、字面がその形をしているときだけ。**

| `Arn` / `RefIsArn` を要求する欄 | ⚠️ **`arn:` で始まり `:iam:` を含む**こと。**でなければ `WrongTarget`**（**ゲーム内でも出る**） |
|---|---|
| `Name` / `NameOrArn` の欄 | ⚠️ **字面から真偽を判定できない**——**`demo-profile` も `hello` も実アカウントに在りうる**。**空でなければ通す**（**弾くと「外部の名前を書けない」ことになる**） |

⚠️ **パーティションは複数在る**ので、**`arn:aws:` と決め打たない**（`arn:aws-cn:` / `arn:aws-us-gov:`）。

⚠️ **`未実測` と書いた3件は、段3 の着手時に公式で確かめてから表を確定する。**

⚠️ **`Required` は台帳の `required` と一致していなければならない**（番人が照合する）——
**手書きの期待が、スキーマの事実と食い違ったまま残らないようにする。**
⚠️ **`Expected` は台帳から導けない**（**AWS の運用知識**）ので、**表に理由を必ず書く。**

### 6.2 IAM どうしの参照（**関連欄を繋ぐため**）

`Role.ManagedPolicyArns` / `Role.PermissionsBoundary` → `ManagedPolicy` ／
`InstanceProfile.Roles` → `Role` ／ `Policy.Roles` → `Role` ／ `ManagedPolicy.Roles` → `Role`。

⚠️ **これは印には使わない**——**関連を辿るためだけ**である。

---

## 7. ✅ ポリシー本文の扱い

⚠️ **`AssumeRolePolicyDocument` / `PolicyDocument` は自由形の JSON。**

| 保持 | ✅ **opaque のまま**（[docs/17](17-roundtrip-contract.md)）——⚠️ **合格条件は「意味上の一致」**（下記） |
|---|---|
| 表示 | ✅ **生 JSON ＋ その上に1行の要約** |
| 要約の中身 | ✅ **文の数・許可の数・拒否の数・主な Action** |

```
AssumeRolePolicyDocument
  ※ 1文・許可1・拒否0・sts:AssumeRole
  { "Version": "2012-10-17", "Statement": [ …
```

⚠️ **要約は純関数にする**（`policy_summary`）——**画面で組まない。**
⚠️ **読めなければ「読めません」と言う**——**推測で数えない**（`Statement` が単一オブジェクトの形も、
`Action` が文字列と配列の両方を取る形も在る）。⚠️ **読めなかったことは要約行に出す。**

#### 7.1 ⚠️ 「1文字も変えない」とは書かない（2026-08-18 レビュー指摘）

⚠️ **往復契約は文字列一致を保証していない**（[docs/17 §3](17-roundtrip-contract.md)——
**「文字列一致は保証しない。正規化してから比較する」**）。
⚠️ **`CfnValue::Map` は `BTreeMap`** なので、**キー順は読み込んだ時点で正規化される**
（`iac_core/src/cfn.rs`）。**`PolicyDocument` の `Version` / `Statement` の並びは変わりうる。**

> ✅ **合格条件**: **構造・JSON の型・参照式が保たれ、正規化した後に一致すること。**

⚠️ **番人も実機確認も、この言い方で書く**（§10・§11）。

⚠️ **Statement を表で見せるのは v1 ではやらない**——**`NotAction` / `Condition` / `Principal` の
5形まで読むことになり、見積りが倍以上になる。**（§12 に積む）

---

## 8. ✅ 台帳の判断

### 8.1 新規4型

✅ **全36件が `📦保持のみ` か `📥取り込みのみ`**（`sim_effect` は全件 `➖効かない`）。
⚠️ **`readOnly` の12件は自動で `📥`**（`Arn` / `RoleId` / `ManagedPolicy` の8件など）。

> ⚠️ **初版は「参照の先は `✅` にする」と書いたが、間違いだった**（2026-08-18・段1で判明）。

| ⚠️ 誤り1 | **関連の辿りは台帳を読まない**——`related_with_reason` は `derive_references(props)`＝**正本の参照だけ**を見る。⚠️ **`📦` のままでも Role は関連欄に出る**ので、`✅` にする理由が無かった |
|---|---|
| ⚠️ 誤り2 | ⚠️ **`✅➖` は契約で禁じられている**——`a_row_that_does_not_affect_anything_is_not_the_same_as_one_we_have_not_built`（**➖なら写像先が無いということ**）。⚠️ **`✅🔨` へ逃げると「実物では効くが未実装」の意味**になり、**権限を予測に入れる気が無い以上、嘘になる**（§12） |

⚠️ **`state` の `✅` が実際に変えるのは「編集できるか」だけ**であり、
**ゲームは IAM を書かないと決めた**（§2）。**だから全件 `📦` でよい。**

### 8.2 ⚠️ 既存8件を `📦` → `✅` へ上げる

⚠️ **いま IAM を指す8プロパティは全部 `📦保持のみ`＝編集できない**（実測）。
⚠️ **このままでは、取り込んだ Role を手で Lambda に指せない**——
⚠️ **印が出ても、盤面の中に直す手段が無い。**

> ⚠️ **「シムに効かない」と「設定できない」は別である。**

⚠️ **[docs/54 §11](54-api-gateway.md) で `createOnly` について出したのと同じ判断**である。

✅ **`sim_effect` は `➖`（実物でも性能・料金に影響しない）**。

> ⚠️ **一度 `🔨` にして、レビューで差し戻した**（2026-08-18）。

⚠️ **`✅➖` を番人が禁じていた**ので `🔨` へ逃げたが、⚠️ **それは
`SimEffect` の注記が名指しで禁じている「`NoEffect` と `NotImplemented` を混ぜる」**である。
⚠️ **`🔨` は「実物では効くが、このシムがまだ見ていない」**——
**権限を予測に入れる気が無い以上、8件を将来の実装漏れとして嘘で登録していた。**
⚠️ **`ECS Service.Role`（旧世代専用）や `CustomIAMInstanceProfile`（v1範囲外）にまで
「実物では効く」と言うのは、`Optional` に印を出さない判断とも矛盾する。**

### 8.3 ⚠️ 番人のほうを直した（**禁止が広すぎた**）

⚠️ **`State::Modeled` の定義は「シムか*ゲーム*の概念に写像されている」**なのに、
**番人は「➖なら写像先が無い」と書いていた**——⚠️ **定義と番人が食い違っていた。**

> ✅ **`✅➖` ＝「ゲームで設定でき正本へ書けるが、実物でも性能・料金には効かない」。**

| 直したもの | |
|---|---|
| `State::Modeled` の注記 | ⚠️ **「シムか**ゲームの操作**に写像されている」**と書き直した——**画面に出る字が `設定できる` である以上、そちらが本義** |
| 番人 | **禁止をやめ、`EXPECTED_MODELED_WITHOUT_EFFECT = 8` で数を固定**——⚠️ **「編集させたいから ✅ にする」が無自覚に増えるのを止める** |
| 追加の検査 | ⚠️ **`✅✅`（現に効いている）が1件も無くなっていないこと**——**緩めた結果「✅ は全部 ➖ でよい」に倒れていないか**を見る |

⚠️ **無関係な行（`S3.BucketName`）を `✅➖` にする変異で鳴る**ことを確認済み（**顔ぶれも出る**）。

⚠️ **段2 で分かったこと**: **`Lambda.Role` が既定表示に入った**——
⚠️ **`required` なのに `📦` で隠れていた**ので、**「このままではデプロイできない」が
既定の画面から見えていなかった**（**7行 → 8行**）。

---

## 9. 段取り

| 段 | 中身 |
|---|---|
| **1** | ✅ **完了**（2026-08-18）——`fetch_schemas.sh` に4型／`tools/judgements/iam.py`（36件）／`property_ledger.py` の `SERVICE_RESOURCES`／`NOT_IN_CATALOG` に `iam`。⚠️ **`iam` は「主リソースを1つも持たない初めてのサービス」**だったので、`relation.rs` に `NO_PRIMARY_RESOURCE` の例外を足した（§9.1） |
| **2** | ✅ **完了**（2026-08-18）——**既存8件を `📦➖` から `✅➖` へ**（§8.2）。⚠️ **一度 `🔨` にしてレビューで差し戻した**（§8.3）——**禁止していた番人のほうが広すぎた**。番人 `an_imported_role_can_be_pointed_at_by_hand` |
| **3** | **参照の表 `IAM_REFS`**（§6）＋**機械照合の番人**（台帳に在る型・在るプロパティか／`Required` がスキーマと一致するか） |
| **4** | ✅ **完了**（2026-08-18）——判定は `iac_core::relation::permission_badge`（**純関数**）、描画は `city::sync_permission_badges`。⚠️ **絵が無ければ四角**（docs/45）。⚠️ **`is_shown` を最初から入れた**（§10.3） |
| **5** | ✅ **完了**（2026-08-18）——`iac_core::policy::summarize`（**純関数**）＋ 行の下に1行出す（`property_edit::policy_note`）。⚠️ **同梱デモ `assets/fixtures/iam-demo.json` を足した** |
| **6** | **実機確認**（§11） |

⚠️ **段2 は段1 と分ける**——**台帳の生成と、判断の変更を1コミットに混ぜない。**

### 9.1 ⚠️ 段1 で分かったこと

| ⚠️ **主リソースを持たないサービス** | **台帳のサービスと主リソース表は一致する**という契約が在った（`every_placeable_service_has_exactly_one_primary_resource`）。⚠️ **`iam` は4型とも「参照から辿って出す型」**なので、**どれも主にならない**。⚠️ **例外表 `NO_PRIMARY_RESOURCE` を足し、余った例外も落ちるようにした** |
|---|---|
| ⚠️ **古い例外を1件見つけた** | ⚠️ **`NOT_IN_CATALOG` に `elasticache` が残っていた**——**カタログへ足した回（docs/46 段3）で外し忘れ**、⚠️ **`known \|\| NOT_IN_CATALOG` の or なので番人が捕まえなかった**。**同じ轍を踏まないよう、新しい例外表は「余っていたら落ちる」形にした** |
| ⚠️ **番人が5件の更新を要求した** | 判断の期待数（614→638）・`readOnly` の件数（96→108）・要素スキーマの行数（1407→1411）と組数（430→432）・**docs/15 のサービス節**。⚠️ **最後の1件が効いた**——**節を書かないと、そのサービスは内訳を1件も照合されない** |

---

## 10. ⚠️ 番人（**わざと壊して鳴ることを確かめる**）

### 10.1 ✅ 段3 で実装した6本（**すべて変異で鳴ることを確認済み**）

| 番人 | 何を見るか |
|---|---|
| `every_iam_ref_points_at_a_property_that_exists` | ⚠️ **台帳に在る型・在るプロパティを指しているか**／**指す先が IAM か**。⚠️ **名前を打ち間違える変異で鳴る** |
| `a_required_expectation_matches_the_schema` | ⚠️ **両方向を見る**——`Required` なら台帳も `required`／**台帳が `required` なら `Required` と書いてある**。⚠️ **後者が私の書き間違いを捕まえた**（§6.1.3） |
| `all_three_expectations_are_in_use` | ⚠️ **`Optional` が消えると「書かないのが正しいもの」に印を出すことになる**。⚠️ **`Optional` を全部 `Expected` にする変異で鳴る** |
| `the_iam_types_match_the_ledger` | `IAM_TYPES` と台帳の4型がちょうど一致する |
| `no_iam_ref_is_declared_twice` | ⚠️ **重複すると `permission_problems` が同じ欄の理由を2度返す** |
| `no_iam_pointing_property_is_missing_from_the_table` | ⚠️ **台帳の側から数える**——**IAM を指していそうなプロパティが表に在るか**。⚠️ **1行落とす変異で鳴る**——ただし ⚠️ **配列長を直さないとコンパイルで先に落ちる**ので、**番人を試すには両方いじる**（**最初それに気付かず「鳴らなかった」と誤読した**） |

### 10.2 ✅ 段4 で実装した判定の番人8本（**すべて変異で鳴ることを確認済み**）

| 番人 | 何を見るか |
|---|---|
| `a_lambda_without_a_role_raises_the_badge` | ⚠️ **`Required` が空なら印が出る** |
| `an_optional_reference_never_raises_the_badge` | ⚠️ **`ECS Service.Role` / `ASG.ServiceLinkedRoleARN` が空でも印が出ない**。⚠️ **`Optional` にも印を出す変異で鳴る**（**いちばん危ない緩み**） |
| `an_expected_reference_raises_a_weaker_badge` | `EC2` は `Expected` の強さで出る |
| `a_role_reference_of_the_wrong_shape_raises_the_badge` | ⚠️ **`Lambda.Role: {"Ref": …}` は ARN の欄に名前**——**値が在るのに動かない**。⚠️ **取り違えを見逃す変異で鳴る** |
| `pointing_at_the_wrong_type_raises_the_badge` | ⚠️ **S3 の ARN を Role の欄に入れても通らない** |
| `an_external_arn_or_a_parameter_never_raises_the_badge` | ⚠️ **素の ARN・パラメータは正当**。⚠️ **外部を不正と見なす変異で鳴る** |
| ⚠️ `a_plain_string_that_is_not_an_arn_is_not_an_excuse` | ⚠️ **実機報告「何を入力しても鍵が消える」を固定**（§6.1.4）——**`hello` では消えない／ARN の形なら消える**。⚠️ **直す前の姿へ戻す変異で、報告そのままの字が出る** |
| `a_name_shaped_reference_accepts_any_non_empty_name` | ⚠️ **名前を受ける欄は通す**——**弾くと外部の名前を書けない** |
| `a_mixed_list_of_policies_is_not_a_problem` | ⚠️ **AWS 管理ポリシーと自作を混ぜて書くのが普通**——**混在を不正に倒さない** |
| `an_empty_string_counts_as_missing` | ⚠️ **`""` を書いても実物は動かない** |

### 10.3 ✅ 段4 で実装した描画の番人8本

| 番人 | 何を見るか |
|---|---|
| `a_permission_badge_is_not_wanted_for_a_node_we_are_not_showing` | ⚠️ **映していない建物に印を出さない**——⚠️ **同じ穴を2度踏んでいる**（**未接続の印**が地面に浮いた件・**配線ハンドルの `◯`** が残った件）。**3度目を作らないよう最初から入れた** |
| `the_square_fallback_is_one_look_and_not_the_unconnected_yellow` | ⚠️ **絵が無くても印は出る**（docs/45）。⚠️ **未接続の黄とは違う色**であること |
| `the_two_badges_sit_on_opposite_shoulders` | ⚠️ **権限は左上・未接続は右肩**——**重なると読めない**。⚠️ **外・上へ寄せたこと**も見る（2026-08-18実機「建物が隠れる」） |
| ⚠️ `a_freshly_placed_building_gets_no_badge_for_a_missing_role` | ⚠️ **置いた直後の Lambda / EC2 に印が出ない**（§5.2.3a）。⚠️ **抑制をやめる変異で鳴る** |
| ⚠️ `a_building_added_to_an_imported_document_still_gets_no_badge` | ⚠️ **実機報告2度目**（§5.2.3c）——**取り込んだ文書へ足した建物にも出ていた**。⚠️ **「人が書いた形跡」の条件を外す変異で鳴る** |
| ⚠️ `an_unrelated_edit_in_a_fresh_sandbox_does_not_wake_the_badge` | ⚠️ **`MemorySize` を触っただけで鍵が起きない**。⚠️ **`ImportSource` の関所を外す変異で鳴る**（**条件の半分ずつを別の番人が守る**） |
| `an_imported_building_still_gets_a_badge_for_a_missing_role` | **取り込んだ構成の欠陥には出る** |
| ⚠️ `a_wrong_target_shows_even_in_game` | ⚠️ **ゲーム内でも誤参照には出る**。⚠️ **抑制しすぎる変異で鳴る**（**両方向で捕まる**） |
| `an_external_arn_gets_no_badge_in_either_source` | **外部 ARN はどちらの source でも出ない** |
| `filling_in_the_role_clears_an_imported_badge` | ⚠️ **ARN を入れると消える**——**印を出すだけで直せないと「消せない警告」になる** |

### 10.4 ✅ 段5 で実装した番人8本

| 番人 | 何を見るか |
|---|---|
| `a_trust_policy_reads_as_one_statement` | **1文・許可1・拒否0・`sts:AssumeRole`** と読める |
| `a_single_statement_object_is_read_too` | ⚠️ **`Statement` は単一オブジェクトでもよい**（IAM の文法） |
| `the_actions_are_deduplicated_and_capped` | ⚠️ **重複を出さず、先頭3件で止める**——**行が伸びると他を押し出す** |
| `a_negated_statement_is_called_out` | ⚠️ **`NotAction` が在ることを言う**——**数だけ読むと意味が逆に取れる** |
| `an_unreadable_policy_says_so_instead_of_guessing` | ⚠️ **この段のいちばんの要点**——**読めなかったときに 0 と数えない**。⚠️ **読めない文を飛ばす変異で鳴る** |
| `the_policy_rows_are_named_explicitly` | ⚠️ **台帳の型は `object｜string`** で、**ポリシーかどうかを型から引けない** |
| `every_policy_row_in_the_ledger_is_recognised` | ⚠️ **名前が台帳と食い違うと要約は永遠に出ない**——**台帳の側から3件を数えて突き合わせる** |
| `the_bundled_iam_demo_shows_who_is_missing_a_permission` | ⚠️ **同梱デモが手順どおりに動く**（印が出る3件・出ない5件・要約2件） |

### 10.5 段6以降で足すもの

| 番人 | 何を見るか |
|---|---|
| `pointing_at_an_imported_role_clears_the_badge` | ⚠️ **本番と同じ経路で編集 → 印が消える**（**欄が出るだけで終わらせない**・docs/54 §11.4 の教訓） |
| `an_imported_role_shows_up_in_the_related_list` | ⚠️ **`Ref` / `GetAtt` / `Sub` の3形とも辿れる** |
| ⚠️ `selecting_one_lambda_does_not_show_the_other_lambda_that_shares_the_role` | ⚠️ **横展開が止まっている**（§5.1.1）——**`Lambda A → Role ← Lambda B` を辿らない**。⚠️ **止め方を外す変異で鳴ることを見る** |
| ⚠️ `an_inline_policy_attached_to_the_role_still_shows_up` | ⚠️ **止めすぎていない**——**`Policy → Role` は逆向きだが IAM 発なので辿る**。⚠️ **「IAM 以外へ戻らない」を「一切戻らない」にすると鳴る** |
| ⚠️ `a_role_reference_of_the_wrong_shape_raises_the_badge` | ⚠️ **`Lambda.Role: {"Ref": …}` は名前が入るので不正**（§6.1.1）——**値が在るだけで印を消さない** |
| ⚠️ `an_external_arn_or_a_parameter_never_raises_the_badge` | ⚠️ **素の ARN・パラメータ・`Fn::ImportValue` は正当**——**印を出さない** |
| `a_policy_document_survives_the_round_trip` | ⚠️ **構造・JSON の型・参照式が保たれ、正規化後に一致する**（§7.1——**文字列一致では見ない**） |
| `an_unreadable_policy_says_so_instead_of_guessing` | ⚠️ **要約が読めないときに 0 と数えない** |

---

## 11. ⚠️ 実機で見ること（段6）

**`cargo run -p game_app` → `SANDBOX`**。⚠️ **同梱テンプレートは
[`assets/fixtures/iam-demo.json`](../../assets/fixtures/iam-demo.json)**——
**手で書かなくていいように足したもの**で、**中身は番人で固定してある**
（`the_bundled_iam_demo_shows_who_is_missing_a_permission`）。

### 11.1 取り込む前（**まっさらな盤**）

| 1 | **Lambda を置く** → ⚠️ **鍵は出ない**（§5.2.3a——**置いた直後に `Role` が空なのは設計どおり**） |
|---|---|
| 2 | **その Lambda の `MemorySize` を触る** → ⚠️ **それでも鍵は出ない**（§5.2.3c——**関係のない編集で起こさない**） |
| 3 | **`Role` に `hello` と打つ** → ⚠️ **鍵が出る**（**ARN の形ではない＝人が書いた値が間違っている**・§6.1.4） |
| 4 | **`Role` を `arn:aws:iam::123456789012:role/x` にする** → ⚠️ **鍵が消える**（**外部の Role**） |

### 11.2 取り込んだあと

| 5 | **`iam-demo.json` を取り込む** → ⚠️ **鍵はちょうど3つ**——`MissingRoleFunction`（未設定）／`WrongShapeFunction`（`Ref` で ARN の欄）／`NoProfileInstance`（プロファイル無し） |
|---|---|
| 6 | ⚠️ **`ExternalRoleFunction` に鍵が出ない**——**素の ARN はテンプレートの外に在るだけで正当**（**ここが出ると印が信用されなくなる**） |
| 7 | ⚠️ **そのまま Lambda を新規に置く** → **鍵は出ない**（§5.2.3c——**文書は取り込み済みでも、誰も何も書いていない**） |
| 8 | **`MissingRoleFunction` を選ぶ** → ⚠️ **`Role` の行の下に `※ 必須です。空のままでは…`** |
| 9 | **`WrongShapeFunction` を選ぶ** → ⚠️ **文言が `※ 指し先が違います。ARN が要ります——…`** に変わる（**理由ごとに違う**・§6.1） |
| 10 | **`WrongShapeFunction` の `Role` を `{"Fn::GetAtt": ["ExecRole", "Arn"]}` にする** → **鍵が消える** |

### 11.3 関連欄とポリシー

| 11 | **Lambda を選ぶ** → ⚠️ **「関連」に `ExecRole` が出て、プロパティが「未対応」でない**（段1 の目的） |
|---|---|
| 12 | ⚠️ **同じ `ExecRole` を使う別の Lambda が、関連欄に出ない**（§5.1.1——**横展開が止まっている**） |
| 13 | **`ExecRole` の `AssumeRolePolicyDocument`** → ⚠️ **`※ 1文・許可1・拒否0・sts:AssumeRole`** |
| 14 | **`ReadBucketPolicy` の `PolicyDocument`** → ⚠️ **`※ 2文・許可1・拒否1・…・⚠️ NotAction/NotResource あり`** |

### 11.4 書き出しと撤去可能性

| 15 | **書き出す** → ⚠️ **IAM の構造・JSON の型・参照式が保たれている**（⚠️ **キー順は正規化されるので、字面の一致では見ない**・§7.1） |
|---|---|
| 16 | ⚠️ **`assets/sprites/badge_key_blocked.png` を一時的に外す** → **赤い四角に落ちるだけで、印は消えない**（docs/45） |

---

## 12. ⚠️ やらないこと・積み残し

| | |
|---|---|
| ⚠️ **印が出るのに盤面内で作れない** | ⚠️ **ゲーム内で Role を作らないと決めた**ので、**新規に置いた Lambda の印は消せない**（取り込んだ Role を指すしかない）。⚠️ **種まき（`sandbox_network`）に共通の実行ロールを1つ置く案**を積む——**「CFn で実デプロイできるか確認したい」に効く** |
| **Statement を表で見せる** | §7。**北極星（設定の網羅×可視化）には効く**が、**IAM の文法を全部読むことになる** |
| **User / Group / AccessKey** | **人のアカウントは別軸**。⚠️ **`AccessKey` を入れるなら秘密の判断（`➖持たない`）を先に決める** |
| **権限をシムに効かせる** | ⚠️ **やらない**——**「権限が無いから落ちる」を予測に入れると、実物の IAM 評価を再現することになる** |
| **REST API（v1）の IAM** | `AWS::ApiGateway::RestApi` 系は[docs/54 §2](54-api-gateway.md) で対象外にしてある |
| **`PermissionsBoundary` の意味** | ⚠️ **参照としては辿る**が、**「上限を課す」意味は画面に出さない**（誤解を招く） |
