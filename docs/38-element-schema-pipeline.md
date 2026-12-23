# docs/38 要素スキーマの取得・再生成・検証

**日付**: 2026-08-12（実機確認 2026-08-13） ／ **状態**: ✅ **段1〜段3 完了・実機確認済み**

> **決定を求めること**: ネスト型の中身（＝**要素スキーマ**）を**どこに置くか**。
> 台帳TSVに列を足す（案 X）／ ⚠️ **第2のコミット済み中間物にする（案 Y・推奨）**／
> 生スキーマから直接 Rust を作る（案 Z）。§5.1。

⚠️ **実装は docs/14 実行順4（RouteTable 等の所有・更新SoW）の後**である（§7）。
この文書は**調査と設計だけ**で、コードは1行も変えていない。

⚠️ **AWS へは一度もアクセスしていない。** 読んだのは**手元に既に在る `.schemas/`**
（`fetched_at_utc=2026-08-12T02:05:27Z`）だけである。

---

## 1. 何が待っているのか——docs/27 の「3件」の正確な中身

### 1.1 文書に書かれていること（引用）

[docs/27 §6](history/27-structured-editing-inventory.md) の「⚠️ **残りは着手できない項目だけ**である」表が、
その「3件」の正本である。**そのまま引く**:

| 保留 | なぜ着手しないか（原文） |
|---|---|
| ①**型名・必須フィールド名**（§3.2 ①） | ⚠️ **要素スキーマの出どころが未決**（§5）。台帳は要素型の中身を持っていない |
| ②**スキーマ上の妥当性**（§3.2 ②） | **プロパティ検証段**（docs/14 §6）の話で、この文書の範囲外 |
| `array<TagProperty>`（1件・§5） | 別のフォームにするかを先に決める |

docs/14 側は同じ3件を **「要素スキーマの出どころ」待ちの3件**（§1 順位3・実行順4の前段・§2.3）
と呼び、`docs/README.md` は docs/27 の状態を
**「生JSON欄の型名表示は要素スキーマの出どころ待ち」**と書いている。

### 1.2 ⚠️ 「3件」のうち、要素スキーマ待ちは**1件だけ**である（実測）

⚠️ **文書の言い回しと中身が食い違っている。** 表の理由欄を読むと:

| | 実際に何を待っているか | この SoW の担当か |
|---|---|---|
| ① 型名・必須フィールド名 | ⚠️ **要素スキーマの出どころ**——本当にこれ | ✅ **これがこの SoW の対象** |
| ② スキーマ上の妥当性 | **プロパティ検証段**（docs/14 §6）。⚠️ **要素スキーマは前提の1つだが、待っているのは別の段の着手** | 🔺 **材料は供給する。判定は作らない**（§9） |
| ③ `array<TagProperty>`（1件） | ⚠️ **フォームを分けるかどうかの判断**。要素スキーマとは無関係（形は既に分かっている——`Key` / `Value` / `PropagateAtLaunch`） | ➖ **対象外** |

⚠️ **「3件が開く」と言うと嘘になる。** この SoW が開けるのは **①だけ**で、
②は材料が揃うだけ、③は**そもそも待っていない**。docs/14 と docs/27 の文言は
**この SoW が閉じるときに直すべき**である（⚠️ **今回は触っていない**・§10）。

### 1.3 コードでどこが該当するか（実測）

| 場所 | いまの姿 |
|---|---|
| `crates/game_app/src/play/ui/inspector.rs:307-309` | `PropType::Named(_) \| Opaque \| Union` → `Widget::RawJson`。**構造を解釈しない** |
| `crates/game_app/src/play/project/edit.rs:314-347`（`hint_for`） | ⚠️ **`Tags` だけ実物の形**を出し、他の並びは `[{…}, {…}]`、名前付きは `{"…": "…"}` |
| 同 326-329 のコメント | ⚠️ **「プロパティ名で見分けるのは、台帳が `array<Tag>` の中身まで持っていないため」**——出どころが無いことが、コード側にも書かれている |
| `crates/game_app/src/play/ui/hud.rs:2767-2793` | 欄の**下**に `ui.weak` で理由・注意書きを出す既存の場所（**型名の行はここへ入る**） |
| `crates/iac_core/src/ledger.rs:127-129` | `Named` の doc に ⚠️ **「中身は展開しない」**と書いてある |

---

## 2. いまの仕組み（実測・2026-08-12）

### 2.1 段は2つある。⚠️ **境目は「コミットされているか」**

```text
AWS CloudFormation Registry
   │  tools/fetch_schemas.sh          ⚠️ aws-vault が要る（読み取り専用）
   ▼
.schemas/*.json  + fetch-manifest.txt ⚠️ **gitignore**（/.gitignore）
   │  tools/property_ledger.py <schema_dir> assets/property-ledger.tsv
   │    ＋ tools/judgements/*.py（判断の正本）
   ▼
assets/property-ledger.tsv            ✅ コミット済み（548行）
   │  tools/property_defs.py assets/property-ledger.tsv crates/iac_core/src/ledger_generated.rs
   ▼
crates/iac_core/src/ledger_generated.rs  ✅ コミット済み（生成物・手で編集しない）
```

⚠️ **この2段構造は意図された設計**である。`tools/property_defs.py` の冒頭が理由を書いている
——`.schemas/` は gitignore なので、同居させると
**Rust 定義を作り直すだけで AWS からの再取得が要る**。
⚠️ **要素スキーマを足すときに、この性質を壊してはいけない**（§5.1 案 Z）。

### 2.2 `tools/fetch_schemas.sh`（取得）

| | 実測 |
|---|---|
| コマンド | `aws cloudformation describe-type --type RESOURCE --type-name <T> --region ap-northeast-1`（**読み取り専用**） |
| 取得する型 | `TYPES` 配列に**28型**。⚠️ **`tools/property_ledger.py::SERVICE_RESOURCES` と一致させる契約**（コメントに明記。ずれは `property_ledger.py` 側の検査で落ちる） |
| 出力 | `<型名を `-` へ置換>.json` ＋ `fetch-manifest.txt`（`fetched_at_utc` / `method` / `api_endpoint` / `doc` / `cli_version` / `resource_types`） |
| manifest の行き先 | ⚠️ **台帳TSVのヘッダへそのまま転記される**（`property_ledger.py::main`）。監査用 |
| 手元の実物 | 28型＋manifest。`resource_types=28`・`fetched_at_utc=2026-08-12T02:05:27Z` |

### 2.3 ⚠️ 取得に失敗しても既存の生成物を壊さない仕組み（実測）

⚠️ **これが `fetch_schemas.sh` のいちばん大事な部分**である。3重になっている:

| 段 | 何をしているか | ⚠️ 壊れ方をどう防ぐか |
|---|---|---|
| 1 | **一時ディレクトリ（`mktemp -d`）へ全型を取る**。`trap 'rm -rf "$TMP"' EXIT` | 途中で死んでも出力先に触れていない |
| 2 | **1つでも `FAIL` なら `failed` に積み、最後に `exit 1`** | ⚠️ **部分的に古いスキーマが混ざった台帳**を作らせない——コメントが理由を書いている: **「取れなかった型のプロパティが消えた」ことに気付けない**（2026-07-30レビュー指摘。当時は**失敗してもスクリプト全体は成功しうる**状態だった） |
| 3 | 全部揃ってから `STAGE` を作って `mv "$OUT" "$OUT.old"` → `mv "$STAGE" "$OUT"` | ⚠️ **同じ親ディレクトリへの `mv`** なので、中断されても中途半端な状態が残らない（コメント: **`rm`→`cp` は厳密には原子的でない**） |

⚠️ **成功判定は `[ -s "$f" ]` まで見る**（空ファイルを成功にしない）。

⚠️ **この形は要素スキーマの段でもそのまま使う**——「全部揃ってから確定する」を崩さない。

### 2.4 `tools/property_ledger.py`（骨＋判断の適用）

| 要素 | 実測 |
|---|---|
| `SERVICE_RESOURCES` | **28件**の `(service, cfn_resource, なぜ含めるか)`。⚠️ **台帳の対象境界そのもの**。1サービス=1リソースではない（alb は4型・vpc は9型） |
| `EXCLUDED_RESOURCES` | **28件**の `(service, cfn_resource, 理由)`。⚠️ **「調べた上で持たない」と言えるようにするための記録**で、台帳ヘッダへ書き出される（`tests/ledger.rs::the_ledger_records_which_related_types_were_excluded` が固定） |
| `EXPAND` | ⚠️ **1段展開するのは2つだけ**——`Distribution.DistributionConfig` と `CachePolicy.CachePolicyConfig`。`tests/ledger.rs::only_the_declared_nested_types_are_expanded` が「2段以上（`A.B.C`）は作らない」まで固定 |
| 自動で決まる列 | ⚠️ **`readOnly` だけ**（→ 📥）。**`deprecated` は自動で決めない**（2026-07-31変更） |
| 判断の適用 | `apply_judgements` が `tools/judgements/` から毎回適用し直す。⚠️ **自動で決まる行に判断が書かれていたら誤りとして報告する** |
| 感度の検査 | `SENSITIVITY_BY_SERVICE` のキー集合一致・**1キーが複数行に効いていないか**・`SENSITIVE_PATHS` が**実スキーマ上に在り秘密の本文であること**まで。⚠️ **感度の抜け・余りは終了コードを落とす** |
| `summarize_nested` | ⚠️ **ここが「いま台帳が持っている要素スキーマ」の全部**（§3.2） |

### 2.5 `tools/property_defs.py`（TSV → Rust）

| 要素 | 実測 |
|---|---|
| 入力 | 台帳TSV ＋ `tools/judgements/`（**パス単位の感度**は行を持たないのでTSVに載らない）。⚠️ **生スキーマは要らない** |
| 出力 | `ledger_generated.rs` の `DEFS`（548件）と `SENSITIVE_PATHS` |
| 型の解析 | `prop_type()`。⚠️ **解析できない字面は受け皿へ落とさず生成を止める**（`Named("")` を静かに通さない） |
| 整形 | ⚠️ **`rustfmt` を必ず通す**。無ければ落とす——整形なしで書くと **`--check` が常にずれて目的そのものが死ぬ** |
| 書き出し | 一時ファイル → `os.replace`（⚠️ **半分だけ書けた生成物を残さない**） |
| `--check` | 書かずに突き合わせ、ずれたら unified diff を出して 1 で落ちる |
| ⚠️ `--check` の限界 | ⚠️ **見るのは TSV → Rust の段だけ**。判断を直してTSVを再生成し忘れたずれは**ここでは見つからない**（実際 `Function.Timeout` の note が数コミット古いまま緑だった） |

### 2.6 判断の正本と番人

| | |
|---|---|
| 判断の正本 | `tools/judgements/<service>.py`（**10ファイル**: alb / asg / cloudfront / ec2 / fargate / lambda_ / rds / s3 / sqs / vpc）＋ `__init__.py`（`key_for` / `BY_SERVICE` / `SENSITIVITY_BY_SERVICE` / `SENSITIVE_PATHS_BY_SERVICE`） |
| 判断 → TSV の番人 | `tools/judgement_check.py`。⚠️ **`.schemas/` を読まない**——「手元では走らない番人」は番人ではない、と冒頭に書いてある |
| ⚠️ `EXPECTED_JUDGEMENTS` | ⚠️ **`466`**（現在値）。**`>=` にしない**——**1件も照合せずに緑**という一番まずい壊れ方を許すため。⚠️ **判断を増減したら同じコミットで直す**（履歴コメント: 399 → 463 → **466**） |
| キーの解決 | ⚠️ **生成器と番人が `judgements.key_for` という同じ関数を呼ぶ**。写すと**番人が自分自身のずれを持つ**（2026-08-04レビュー指摘） |
| 番人の番人 | `tools/test_judgement_check.py` / `tools/test_property_defs.py`（**わざと壊した入力を拒否するか**）。`tests/ledger.rs` から両方走る |

### 2.7 台帳TSVの列（実測）

`assets/property-ledger.tsv` の**104行目**が列見出しで、**11列**:

```text
service  cfn_resource  cfn_property  type  flags  sensitivity  state  sim_effect  cdk_prop  cli_flag  note
```

⚠️ **この並びは4箇所で宣言されている**——`property_ledger.py::COLUMNS` /
`property_defs.py::COLUMNS` / `judgement_check.py::COLUMNS` /
`crates/game_app/tests/ledger.rs::EXPECTED_COLUMNS`。
⚠️ **列を足すと4箇所を同時に直すことになる**（§5.1 案 X）。

行数の実測: **548行**（`readOnly` 82 ／ 編集しうる **466**）・**28リソース型**。

---

## 3. 要素スキーマの正体（実測）

### 3.1 ⚠️ ネスト型の定義は `definitions` に在る

`describe-type` の応答は `{Arn, TypeName, Schema, ProvisioningType, …}` で、
⚠️ **`Schema` は JSON の文字列**である（`property_ledger.py` が `json.loads` し、
**その文字列の SHA-256** を台帳ヘッダへ書く）。

その中の構造は:

| キー | 中身 |
|---|---|
| `properties` | ⚠️ **台帳の行になるのはここだけ** |
| **`definitions`** | ⚠️ **要素スキーマの正体。ここに在る**。`{型名: {type, properties, required, additionalProperties, description}}` |
| `required` / `readOnlyProperties` / `createOnlyProperties` / `writeOnlyProperties` / `deprecatedProperties` | フラグの出どころ（`/properties/Foo/Bar` 形式のポインタ） |

`properties` 側は `{"$ref": "#/definitions/Environment"}` あるいは
`{"type":"array","items":{"$ref":"#/definitions/Tag"}}` の形で `definitions` を指す。
`property_ledger.py::type_of` が**末尾の名前だけ**を取って `Environment` / `array<Tag>` にする。

実例（`AWS::EC2::Subnet` の `definitions.Tag`）:

```json
{"type":"object","additionalProperties":false,
 "properties":{"Value":{"type":"string",…},"Key":{"type":"string",…}},
 "required":["Value","Key"]}
```

### 3.2 いま台帳が持っている／持っていないもの

`summarize_nested` が作る note が全部である:

```text
ネスト型（2項目: Key, Value）
ネスト型（27項目: Aliases, AnycastIpListId, …, ConnectionMode …他19件）
```

| | いまの台帳 |
|---|---|
| 要素型の**名前** | ✅ 持っている（`type` 列） |
| フィールド**名** | 🔺 ⚠️ **8件で打ち切り**（`keys[:8]` ＋「…他N件」）。**146定義のうち13定義が打ち切られている**（最大42項目） |
| **必須**フィールド | ⚠️ **持っていない**——`summarize_nested` は `d["properties"]` しか読まず、`required` を見ない |
| フィールドの**型** | ⚠️ 持っていない |
| 置き場所 | ⚠️ **`note` 列の散文**。しかも `apply_judgements` が判断の note を ` / ` で**継ぎ足す**ので、**判断文と同じセルに混ざる** |

⚠️ **「note を画面に出す」で①を済ませてはいけない。** 散文を機械が解釈することになり、
`judgement_check.py::note_matches` が守っている「note の継ぎ足しは末尾」という契約に、
**表示側が依存し始める**。しかも**必須が入っていない**ので、①の要件を満たせない。

### 3.3 ⚠️ 要素型の名前は一意ではない——**同名で中身が違う**（実測）

⚠️ **これが設計上いちばん危ない事実**である。148組の `(リソース型, 要素型)` を数えると、
**5つの名前が型をまたいで別物**だった:

| 要素型名 | リソース型 | 中身（実測） |
|---|---|---|
| **`Volume`** | `EC2::Instance` | `{Device, VolumeId}`・required `[VolumeId, Device]` |
| | `ECS::TaskDefinition` | ⚠️ **6項目**（`Name, Host, DockerVolumeConfiguration, …`）・required 無し |
| **`EphemeralStorage`** | `Lambda::Function` | `{Size}`・required `[Size]` |
| | `ECS::TaskDefinition` | ⚠️ **`{SizeInGiB}`**（フィールド名すら違う）・required 無し |
| **`Tag`** | 14型 | `{Key, Value}`・required `[Key, Value]` |
| | `Lambda::Function` / `RDS::DBInstance` / `ELBv2::LoadBalancer` | ⚠️ **required は `[Key]` だけ** |
| | `ECS::Service` / `TaskDefinition` / `Cluster` | ⚠️ **required 無し** |
| `LaunchTemplateSpecification` | `ASG` / `EC2::Instance` | 項目は同じだが required が `[Version]` / 無し |
| `NotificationConfiguration` | `ASG` | `{NotificationTypes, TopicARN}` |
| | `S3::Bucket` | ⚠️ **まったく別物**（`LambdaConfigurations` ほか4項目） |

⚠️ **要素スキーマは `(リソース型, 要素型名)` で引く。名前だけで引く実装にしてはいけない。**
名前で引くと **ECS のタスクに `Lambda` の `Size` を必須と出す**——**嘘の必須**である。

⚠️ **番人はこれで作れる**（§5.4）——`EphemeralStorage` は
**同じ名前で必須フィールドが違う**ので、名前引きへ劣化した瞬間に噛む。

### 3.4 ⚠️ 名前付きなのにオブジェクトでないものが**2件**ある（実測）

| リソース型 | プロパティ | 台帳の `type` | ⚠️ 実物の `definitions` |
|---|---|---|---|
| `AWS::Lambda::Function` | `RecursiveLoop` | `RecursiveLoop` | ⚠️ **`{"type":"string","enum":["Allow","Terminate"]}`** |
| `AWS::CloudFront::Distribution` | `DistributionConfig.ConnectionMode` | `ConnectionMode` | ⚠️ **`{"type":"string","enum":["direct","tenant-only"]}`** |

⚠️ **`type_of` は `$ref` を見たら中身を確かめずに名前を返す**ので、
**文字列の列挙が `PropType::Named` になっている**。結果、いま画面では:

- ⚠️ `Widget::RawJson` になり、`hint_for` が **`{"…": "…"}`** を出す
  ——⚠️ **オブジェクトを打てと言っているが、実物は `"Allow"` という文字列**である
- ⚠️ **選べる値が2つと分かっているのに `Select` になっていない**

⚠️ **①を実装すると、この2件は「フィールドが0件の型」として出る**——嘘が増える。
**要素スキーマ表を作る段で、`properties` を持たない `$ref` は「列挙」として別に扱う**こと（§5.3）。

### 3.5 1段で止めるか、辿るか（実測: **146 → 387**）

| | 組数 |
|---|---|
| 台帳の行から**1段**で要る `(リソース型, 要素型)` | **146** |
| その子の `$ref` を**再帰的に**辿ったとき | ⚠️ **387**（**2.65倍**） |
| 1段の定義に含まれるフィールド総数 | **564**（うち required **138**・enum を持つもの **36**） |
| ⚠️ 子にさらに `$ref` を持つ定義 | **51 / 146** |

⚠️ **1段で止める。** 台帳が「配列要素より下の再帰展開はしない」と決めており
（`property_ledger.py::EXPAND` のコメント・`tests/ledger.rs` が固定）、
**要素スキーマだけ再帰すると、台帳の規律と別の規律が2つ並ぶ**。

### 3.6 いま画面に出ているもの（実測）

| 行の型 | 件数（編集しうる466行のうち） | いまの欄 | いまのヒント |
|---|---:|---|---|
| スカラー・列挙とその並び | **309** | Text / Number / Checkbox / Select | （出さない） |
| **要素スキーマが取れる名前付き** | **147** | ⚠️ `RawJson` | `[{…}, {…}]` / `{"…": "…"}`（`Tags` だけ実物の形） |
| `object`（名前すら無い） | **6** | `RawJson` | `{"…": "…"}` |
| ⚠️ 名前付きだが列挙（§3.4） | **2** | ⚠️ `RawJson` | ⚠️ **`{"…": "…"}`（嘘）** |
| `object\|string` | **2** | `RawJson` | `{"…": "…"}` |

具体例——`AWS::EC2::SecurityGroup.SecurityGroupIngress`（⚠️ **実行順4 で真っ先に触る欄**）:

| | |
|---|---|
| いま画面に出ているもの | `[{…}, {…}]` **だけ** |
| 実物 | `Ingress`・**10フィールド**・⚠️ **必須は `IpProtocol` ひとつだけ** |

---

## 4. 再生成を決定的にする

### 4.1 2026-08-12 の並べ替え（実測・コメントに経緯が在る）

`property_ledger.py::summarize_nested` に、この日**キー順の並べ替え**が入った:

```python
# ⚠️ **並べ替える**——スキーマ側のキー順は上流の都合で入れ替わり、
# 中身が同じでも台帳に差分が出る（2026-08-12: S3 の8行が順序だけで動いた）。
# **意味のない差分は「再生成しても変わらない」という信頼を壊す**。
keys = sorted(d["properties"].keys())
```

⚠️ **理由は「差分の意味」である**——**中身が変わっていないのに差分が出ると、
本物の変化が読めなくなる**。要素スキーマ表も**同じ理由で並べ替える**（§5.4）。

### 4.2 ⚠️ ほかに非決定になりうる箇所（実測・**まだ塞がっていない**）

| | 箇所 | ⚠️ どう出るか | 評価 |
|---|---|---|---|
| **a** | `type_of` の **`enum` は並べ替えていない**（`prop["enum"][:6]`） | ⚠️ **上流が列挙の順を変えると `type` 列が動く**。しかも**先頭6件で打ち切り**なので、**順序が変わると「見える値」自体が変わる** | ⚠️ **§4.1 と同じ穴が残っている**。ただし `…` 付きは `PropType::Scalar(Str)` へ落ちるので**Rust 側の意味は変わらない**（`property_defs.py::prop_type`） |
| **b** | `fetch-manifest.txt` の `fetched_at_utc` / `cli_version` | ⚠️ **取り直すたびに台帳ヘッダが必ず動く** | **意図どおり**（監査）。ただし ⚠️ **「再生成しても変わらない」は本文だけの話**である |
| **c** | 型ごとの `sha256`（`Schema` 文字列のハッシュ） | 上流がスキーマの空白1つ変えても動く | **意図どおり**（変化の検出そのもの） |
| **d** | `summarize_nested` の **8件打ち切り**（`keys[:8]`） | 並べ替え済みなので**打ち切り自体は決定的**。⚠️ **ただし9件目以降が見えない**（§3.2） | 要素スキーマ表では**打ち切らない**（§5.2） |

⚠️ **a は今回の範囲外だが、要素スキーマ表で列挙を扱うなら同時に踏む**——
`definitions` 側の `enum` も**並べ替えずに読むと同じ穴になる**（§5.4 の番人で塞ぐ）。

---

## 5. 設計案

### 5.1 置き場所の3案

| | 案 | 取得なしで Rust を作り直せるか | ⚠️ 代償 |
|---|---|---|---|
| **X** | 台帳TSVに列を足す（`element_fields` 等） | ✅ | ⚠️ **列の宣言が4箇所**（§2.7）／⚠️ **粒度が合わない**——要素スキーマは146組・台帳は548行なので、**`Tag` の中身が19行に重複して書かれる**／⚠️ **564フィールドを1セルへ詰める区切り文字**を設計することになる／人が埋める判断列と混ざる |
| **Y** | ⚠️ **第2のコミット済み中間物**（`assets/element-schema.tsv`・**1行=1フィールド・564行**） | ✅ | 生成物と番人が1つずつ増える |
| **Z** | 生スキーマから直接 Rust を作る | ⚠️ **できない** | ⚠️ **`.schemas/` は gitignore**。Rust を作り直すたびに **AWS 取得**が要る＝ `property_defs.py` が docs/18 §7 から変えた理由を**丸ごと巻き戻す** |

### 5.2 ⚠️ 推奨 = 案 Y

**`.schemas/` → `assets/element-schema.tsv` → Rust** と、**既存と同じ2段**にする。

| | |
|---|---|
| 生成 | `property_ledger.py` を**同じ実行の中で**もう1つ書き出す（スキーマは既に読み込み済み・`summarize_nested` の隣） |
| 変換 | `property_defs.py` が第2の入力として読み、`ledger_generated.rs` へ `ELEMENT_SCHEMAS` を足す |
| 形 | `cfn_resource ⇥ element_type ⇥ field ⇥ required ⇥ type` の**564行**。⚠️ **打ち切らない**（§3.2） |
| 並び | ⚠️ **`(cfn_resource, element_type, field)` で整列**（`DEFS` と同じ規律。二分探索の前提もそのまま） |
| 引き方 | ⚠️ **`(cfn_resource, element_type)`**（§3.3） |

⚠️ **スクリプトを増やさない**——道具が増えると「どれを走らせ忘れたか」が増える。
既存の2本に足せば、**再生成手順も番人も1組のまま**である。

### 5.3 画面に出す形（docs/27 §3.2 ①）

| | 決め |
|---|---|
| 置き場所 | ⚠️ **欄の下**（`hud.rs:2767-2793` の `ui.weak` の並び）。⚠️ **`hint_for` の中に入れない**——2026-08-05実機の教訓（欄幅200pxで折り返せず「シムが再現できるのは t3.mic…」と切れた） |
| 文言 | `EphemeralStorage ・必須: Size ・1項目` のような**1行**。⚠️ **必須が複数なら1件＋残数**（`必須: AuthorizationEndpoint ほか4`）——⚠️ **全部並べると最長125文字**で、**必須が2件以上の型は 79/206**（2026-08-12実測・レビュー指摘） |
| 必須が無い型 | ⚠️ **54/146 は `required` が空**。⚠️ **「必須: なし」と書く**——欄を出さないと「読み込み中」に見える |
| ⚠️ 列挙の2件（§3.4） | ⚠️ **`{"…": "…"}` を出さない**。**別の欄（`Select`）にできるかは別の判断**として残す（§9） |
| `object` / `object\|string`（8件） | ⚠️ **名前が無いので何も出さない**。いまのまま |

### 5.4 番人（⚠️ **わざと壊して噛むことを実測する**）

| | 番人 | ⚠️ 何を壊したら噛むか |
|---|---|---|
| 1 | 台帳の全 `Named` / `List(Named)` 行に要素スキーマが在るか（**列挙の2件を除く**） | 抽出から型を1つ落とす |
| 2 | ⚠️ **`(リソース型, 要素型)` で引いているか** | ⚠️ **名前だけで引く実装へ変える**——`EphemeralStorage` が Lambda `{Size}` / ECS `{SizeInGiB}` で**必ず食い違う**（§3.3） |
| 3 | 必須の取り違え | `Tag` の required を全型 `[Key, Value]` に固定する——⚠️ **ECS の3型と Lambda 等3型で落ちる** |
| 4 | 件数の期待値（`EXPECTED_JUDGEMENTS` と同じ考え方） | ⚠️ **抽出を空にする**。`>=` にしない——**0件で緑**が一番まずい壊れ方 |
| 5 | 再生成の決定性 | ⚠️ **並べ替えを外す**（§4.1・§4.2 a）。同じ入力で2回作って**同じ字面**になること |
| 6 | `--check`（再生成し忘れ） | TSV を1文字直して Rust を作り直さない |

⚠️ **番人 2 と 3 は「この設計でしか書けない番人」**である——
§3.3 の実データが無ければ、名前引きの誤りは**永久に緑のまま通る**。

### 5.4.1 ⚠️ 実装して分かったこと（2026-08-12）

| | 見積り（調査時） | ⚠️ **実測** |
|---|---|---|
| 行数 | 564 | ⚠️ **1301** |
| 組数 | 146 | ⚠️ **385** |

⚠️ **`definitions` を全部出したから**である。調査時の 146 は
「**台帳が直接指している要素型だけ**」の数で、⚠️ **深いネストの内側は含まれていなかった**。

⚠️ **全部出すほうを採った**——理由:

1. ⚠️ **抽出の規則が「`definitions` の全部」の1行で済む**——
   「なぜこれは在ってこれは無いのか」を説明しなくてよい
2. **深いネストの内側も実在する**（後で使える）
3. 差は 737行で、⚠️ **人が読む表ではない**（機械が引く）

#### ⚠️ 名前付きなのに実物が文字列——**3件**（調査時は2件）

番人が見つけた3件目は **`AWS::S3::Bucket / Arn`**（ただの文字列）。
⚠️ **台帳の `type` 列は `$ref` の末尾の名前を取るだけ**なので、
中身が `{"type":"string"}` でも「名前付き」に見える。

| 型 | 実物 |
|---|---|
| `ConnectionMode` | `enum(direct, tenant-only)` の**文字列** |
| `RecursiveLoop` | `enum(Allow, Terminate)` の**文字列** |
| ⚠️ **`Arn`** | ただの**文字列**（調査時に見落としていた） |

⚠️ **番人で名指しして通している**——黙って除外しない。**直すのは段3**。

#### ⚠️ 同名で中身が違う要素型は **13種**（実測）

`EphemeralStorage` は **Lambda が `{Size}`（必須）・ECS が `{SizeInGiB}`（必須なし）**。
⚠️ **名前だけで引くと嘘の必須が出る**——番人がこの実データで固定している。

### 5.4.2 ⚠️ 段2 で確かめたこと（2026-08-12）

⚠️ **番人2（`(リソース型, 要素型)` で引く）が実データで噛む**——
「名前だけで引く」変異にすると、`EphemeralStorage` の
**Lambda `{Size}` と ECS `{SizeInGiB}`** が入れ替わって落ちる。
⚠️ **この表が無ければ、名前引きの誤りは永久に緑のまま通る。**

| 変異 | 落ちる番人 |
|---|---|
| 名前だけで引く | `the_lookup_uses_the_resource_type_not_just_the_name` |
| `required` を無視して全部必須にする | `required_fields_come_from_the_resource_not_a_fixed_table` |
| ⚠️ **TSV を直して Rust を作り直さない** | `the_generated_rust_matches_the_element_table` |

⚠️ **`--check` は1コマンドのまま**（`property_defs.py --check`）——
台帳と要素スキーマの**両方**を1回で見る。**走らせ忘れを増やさない。**

### 5.4.3 ⚠️ 段3 で塞いだ穴（2026-08-12）

⚠️ **「画面から消す」変異が素通りした**——純関数と番人だけ在って、
**`hud` が呼ばなくても誰も落ちなかった**。
⚠️ **docs/30 で実際に踏んだ形と同じ**（`play/simulation/observed.rs` を `hud` が1つも呼んでいなかった）。

→ **繋がっていることの番人**を足した
（`structure.rs::the_element_shape_line_is_wired_to_the_screen`）。
⚠️ **「作った」と「見える」は別**である。

出る形:

| 場合 | 出るもの |
|---|---|
| 必須が1件 | `EphemeralStorage ・必須: Size ・1項目` |
| ⚠️ **必須が複数** | ⚠️ **`InventoryConfiguration ・必須: Destination ほか4 ・7項目`**——⚠️ **全部並べない** |
| ⚠️ **必須が無い** | `EphemeralStorage ・必須なし ・1項目`（⚠️ **同じ名前でも中身が違う**） |
| ⚠️ **要素スキーマが無い** | ⚠️ **何も出さない**（`ConnectionMode` 等・§3.4） |

⚠️ **推測で `{"…": "…"}` を出さない**——**出せないなら出さない**のが正しい。

### 5.5 段の割り方

| 段 | 中身 | ⚠️ AWS 取得 |
|---|---|---|
| **1** | ✅ **済み**（2026-08-12）。要素スキーマの抽出 → `assets/element-schema.tsv`。⚠️ **実測は 1301行・385組**（下記） | 不要 |
| **2** | ✅ **済み**（2026-08-12）。TSV → `ELEMENT_FIELDS` ＋ `ledger::element_fields` / `required_element_fields` ＋ 番人 2・3・6 | 不要 |
| **3** | ✅ **済み**（2026-08-12）。`edit::element_shape` → **欄の下**に1行。✅ **実機確認済み**（2026-08-13・`AWS::EC2::Instance` の `BlockDeviceMappings`）——⚠️ **1行に収まって読めた**。必須が複数のとき（`NetworkInterfaces` は14項目）も⚠️ **`ほかN` で畳まれており、折り返していない** | 不要 |

⚠️ **取得が要るのは「取得対象の型を増やすとき」だけ**である（docs/35 §6 段1と同じ形で、
**`aws-vault` を使う操作なので事前確認が要る**）。⚠️ **この SoW の段1〜3では型を増やさない。**

---

## 6. 検証コマンド（⚠️ **実際に走らせた結果**・2026-08-12）

| コマンド | 何を見る | 実測 |
|---|---|---|
| `python3 tools/property_defs.py --check assets/property-ledger.tsv crates/iac_core/src/ledger_generated.rs` | **TSV → Rust** の段 | ✅ `crates/iac_core/src/ledger_generated.rs: 台帳と一致（548件 / 28リソース型）`・**終了コード 0** |
| `cargo test -p game_app --test structure ledger::`（⚠️ **2026-08-13 に `--test ledger` から変わった**・docs/42 §1.4） | 台帳の構造契約＋**判断 → TSV** の段（`judgement_check.py` を子プロセスで呼ぶ） | ✅ **32 passed; 0 failed**（0.15秒）・**終了コード 0** |

⚠️ **生成（`--check` 無し）は実行していない。** ⚠️ **`aws` / `aws-vault` も実行していない。**

⚠️ **スコープを固定する**（docs/11 §2.3・2026-08-12実測）——
`-p game_app --test X` と `--workspace` を行き来すると**切替のたびに271秒**かかる。
節目（コミット前）だけ `--workspace` へ切り替える。

追加で走らせるべきもの（実装時）:

| | |
|---|---|
| `python3 tools/judgement_check.py` | 単体でも走る（上のテストが内部で呼んでいる） |
| ⚠️ 要素スキーマ表の `--check` | **段2で新設**。⚠️ **`property_defs.py --check` と同じ1コマンドに畳む**（走らせ忘れを増やさない） |

---

## 7. 依存関係——⚠️ **実行順4 の後**

docs/14 の実行順は **4 = RouteTable 等の所有・更新SoW ／ 5 = この SoW** である。

| 依存 | 中身 |
|---|---|
| ⚠️ **実行順4（前提）** | **作る・更新する器**がここで決まる。⚠️ **docs/34・35 は「読む」だけ**なので、いまネットワーク部品のプロパティを人が編集する経路が無い。⚠️ **編集できない欄のヒントを先に作っても、誰も見ない** |
| 実行順4 が作る需要 | `SecurityGroupIngress` / `Egress`（**必須は `IpProtocol` だけ・10フィールド**）・`NatGateway.AvailabilityZoneAddresses`——⚠️ **vpc の編集しうる67行のうち10行が名前付き要素型**で、**Tags 以外の4件は形が画面から一切読めない** |
| 台帳への依存 | ⚠️ **無い**（型は増やさない）。⚠️ **実行順4 が新しい CFn 型を足すなら、`fetch_schemas.sh` と `SERVICE_RESOURCES` の両方に足して取り直す**——docs/35 §6 段1と同じ順序（**台帳を通してから使う**） |
| docs/27 | ⚠️ **①だけが開く**（§1.2）。②は docs/14 §6 の段、③は別の判断 |
| docs/18 §4.1 | `PropType` の一覧に触らない——⚠️ **`Named` の中身は展開しないまま**で、要素スキーマは**別の表**として横に置く |

---

## 8. ⚠️ 事実と推測

### 8.1 実測（ファイルを読んだ・コマンドを走らせた）

| | 事実 |
|---|---|
| 1 | `fetch_schemas.sh` の取得対象は **28型**。失敗が1つでもあれば `exit 1` し、⚠️ **出力先に触れない**（§2.3） |
| 2 | `.schemas/` は **28 JSON ＋ `fetch-manifest.txt`**。`fetched_at_utc=2026-08-12T02:05:27Z`・`resource_types=28`・`cli_version=aws-cli/2.34.50` |
| 3 | ⚠️ **ネスト型の定義は `Schema.definitions`**（§3.1）。`properties` 側は `$ref` で指すだけ |
| 4 | 台帳は **548行 / 28リソース型**。編集しうる **466行**、うち **147行**が要素スキーマの取れる名前付き型 |
| 5 | 要る `(リソース型, 要素型)` は **146組・564フィールド**（required 138）。⚠️ **再帰すると387組** |
| 6 | ⚠️ **同名で中身が違う要素型が5つ**（`Volume` / `EphemeralStorage` / `Tag` / `LaunchTemplateSpecification` / `NotificationConfiguration`）。§3.3 |
| 7 | ⚠️ **`RecursiveLoop` と `DistributionConfig.ConnectionMode` は `Named` だが実物は文字列の列挙**（§3.4） |
| 8 | ⚠️ **`summarize_nested` は `required` を読まない**・**8件で打ち切る**（146定義中13件が該当・最大42項目） |
| 9 | 並べ替えは 2026-08-12 に入った。⚠️ **理由は「S3 の8行が順序だけで動いた」**（コメント） |
| 10 | `EXPECTED_JUDGEMENTS = 466`。`>=` にしていない |
| 11 | 台帳の列の並びは **4箇所**で宣言されている（§2.7） |
| 12 | ⚠️ **検証2本とも緑**（§6）。終了コード 0 を目視した |

### 8.2 ⚠️ 未確認（推測）

| | ⚠️ 確かめていないこと |
|---|---|
| a | ⚠️ **上流（AWS）が実際に `definitions` のキー順や `enum` の順を変えるか**——§4.1 のコメントは**プロパティのキー順**で起きた事故を記録しているが、**`definitions` 内で起きた実例は見ていない**。「同じ理由で起きうる」は**推測**である |
| b | ⚠️ **564行のTSVと `ELEMENT_SCHEMAS` がビルド時間・バイナリサイズにどれだけ効くか**。`DEFS` は既に548件あるので**同程度**と踏んでいるが、**測っていない** |
| c | ⚠️ **`required` を出すことが実際に「白紙から書ける」を満たすか**——docs/27 §3.2 ①の狙いは実機で確かめていない。⚠️ **必須だけでは足りず型（`FromPort` は数）も要る可能性**がある |
| d | ⚠️ **列挙の2件（§3.4）を `Select` にしてよいか**——`plan::field_choices` との役割分担を読んでいない。**この SoW では触らない**（§9） |
| e | ⚠️ **`patternProperties` だけを持つ定義**（`Lambda::Function` の `Environment.Variables` など）が抽出でどう見えるか——**`properties` を持つ定義だけを数えた**ので、**取りこぼしの有無を数えていない** |
| f | ⚠️ **実行順4 がどの型を新たに正本へ入れるか**——SoW が無いので**台帳の追加が要るかどうかは未確定** |
| g | ⚠️ **`.schemas/` を持たない環境（他マシン・CI）での挙動**。段1の生成は `.schemas/` が要るが、⚠️ **番人（段2・3）は要らない**という前提は、**実装して確かめていない** |

---

## 9. ⚠️ この段でやらないこと

- ⚠️ **AWS からの再取得をしない**——手元の 2026-08-12 取得ぶんで足りる。⚠️ **取得対象の型も増やさない**
- ⚠️ **CFn スキーマ上の妥当性検証を作らない**（docs/27 §3.2 ②・docs/14 §6）。⚠️ **材料を置くだけ**で、**判定はここでは書かない**——書き始めると「どこまで検証するか」の線引きが要り、この SoW の10倍になる
- ⚠️ **`array<TagProperty>`（1件）を扱わない**（docs/27 §3.0・§5）。⚠️ **要素スキーマとは無関係の判断**である（§1.2）
- ⚠️ **名前付き型のフォーム化をしない**——docs/27 §1.1 の数え（**D は48種でほぼ1件1種**）は今回の再計測でも変わっていない。⚠️ **共通フォームは作れない**
- ⚠️ **`Named` を `PropType` として展開しない**（docs/18 §4.1・`ledger.rs:127-129`）。要素スキーマは**横に置く別の表**
- ⚠️ **列挙の2件（§3.4）を `Select` へ変えない**——⚠️ **穴として記録するだけ**（§10）。欄の種類を変えるのは往復契約に触るので、**別の判断**にする
- ⚠️ **`type_of` の `enum` 並べ替え（§4.2 a）を直さない**——台帳の `type` 列が動き、**548行の再生成と判断の再照合**を巻き込む。⚠️ **要素スキーマ側は最初から並べ替える**
- ⚠️ **再帰展開しない**（§3.5・146 → 387）
- ⚠️ **`docs/README.md` に索引を足していない**——⚠️ **この文書はまだどこからも参照されていない**

---

## 10. 調査中に見つけた穴（⚠️ **今回は触っていない**）

| | ⚠️ 穴 | 実測 |
|---|---|---|
| **1** | ⚠️ **docs/15 に `vpc` の節が無い** | 「サービス別の判断」の見出しは9サービス（合計460行）。⚠️ **台帳の `vpc` 88行が丸ごと文書に無い**。`tests/ledger.rs::the_design_doc_states_the_same_counts_as_the_ledger` は ⚠️ **「文書に在る見出し」しか照合しない**ので、**サービスが丸ごと欠けていると緑で通る** |
| **2** | ⚠️ **docs/14 の行数が古い** | 「**544行・27リソース型**」（§1 順位3・§2.3）。実測は **548行・28リソース型**（docs/35 の `VPCGatewayAttachment` 追加ぶん）。⚠️ **番人は総数を見ていない** |
| **3** | ⚠️ **列挙が生JSON欄になっている**（§3.4） | `RecursiveLoop`（`Allow`/`Terminate`）と `ConnectionMode`（`direct`/`tenant-only`）に **`{"…": "…"}`** が出る。**打つべきものと違う** |
| **4** | ⚠️ **docs/11 §2.1.1 の `.schemas` リンク契約は未実装** | ⚠️ **`tools/mutate.py` に `schemas` の文字列も `workspace` の実装も無い**（設計として書かれている段階）。⚠️ **さらに `regenerate_ledger` は `property_defs.py` を呼ぶだけ**なので、**いまの変異に `.schemas` は要らない**——文書の「台帳を作り直す変異はこれが要る」は**実装と食い違う** |
| **5** | ⚠️ **`enum` の順序が並べ替えられていない**（§4.2 a） | `type_of` は `prop["enum"][:6]`。**上流の順序変更で `type` 列が動きうる**（§8.2 a のとおり**実例は未確認**） |

⚠️ **1・2 は「この SoW を閉じるとき」に直す**（§1.2 の文言修正と同じコミットで）。
⚠️ **3・5 は別の判断**、**4 は docs/11 の話**である。
