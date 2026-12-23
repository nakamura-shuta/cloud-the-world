# 16. リソースモデルと消費リソース表示（SoW）

> **この文書の役割**: 「容量」「消費」「rps」をどう持ち、**選択したオブジェクトの右パネルにどう出すか**を決める。
> データモデル（sim_core）・シム・UI にまたがるので独立させた。
>
> 関連: 実装時期の正= 開発計画 ／ 多軸リソースの機構= [07 §9](07-detailed-spec.md) ／
> 課金明細= [06](06-data-model.md) ／ 在庫= [14 §2](14-feature-backlog.md) ／
> プロパティ台帳= [15](15-property-ledger.md)
>
> 作成: 2026-07-31（ユーザー指示「全面的にSoW作成して」）。
> **2026-07-31レビューで2度改訂**——①型の共用・S2の内容・Role固有モデル ②移行用 `LegacyRps`・メモリの型分離。
> **2026-07-31 承認済み**。**S1・S2 完了**（`crates/sim_core/src/resource.rs` ／ `play/ui/hud.rs` の `capacity_lines`）。
> **⏸ S3は保留中**（2026-07-31ユーザー指示で優先度を下げた＝§11.6）——以降の作業は往復（import/export）へ回し、**Dα1-1 の C本体まで完了**（2026-08-01・開発計画）。
> **このSoWを再開するときの次段階はS3**（値の実単位化）。それまで `LegacyRps` は残る——取り込んだ構成の性能も「未移行」として扱う（docs/17 §9 の未決4）。

---

## 1. なぜ要るか

**`capacity_rps: 100` は AWS の事実ではない**（2026-07-31ユーザー指摘）。rps は割り算の結果:

```
rps = min over axes ( 容量[axis] ÷ 1リクエストあたりの消費[axis] )
```

いまは掛け合わせた結果だけを持っているので、**どちらの前提で100なのかが誰にも分からない**。
プレイヤーから見ても「t3.micro は 100rps」という数字が天から降ってきており、
**なぜそうなるのか・どうすれば変わるのか**が学べない。

同時に、**選択したオブジェクトが何をどれだけ食っているか**が画面から読めない。
インスペクタは `capacity: 100 rps` と `load: 42%` を出すだけで、
「CPUが足りないのか、メモリが足りないのか、そもそもこのサービスにCPUの概念があるのか」が分からない。

---

## 2. 「コストと同じ扱いか」への回答

**半分だけ同じ**。3つに分かれる。

| | 出所 | コストと同じ扱いか | `source_ref` / `fidelity` |
|---|---|---|---|
| **容量**（vCPU・GiB・IOPS・帯域） | **AWSの事実** | **同じ**。公式ドキュメントで裏取りし出典を記録する | **付ける** |
| **消費**（1リクエストのCPU-ms等） | **アプリ次第**。AWSは何も決めていない | **違う**。出典という概念が存在しない | **付けない** |
| **rps** | 上2つからの**導出値** | 表示専用。持たない | — |

混ぜると「出典付きの顔をした架空の数字」ができる。
★優先-2で `fidelity=Approximate` と `note` を必須にしたのは
「実額と近似が見分けられない状態を作らない」ためで、同じ失敗を別の場所で繰り返さない。

**この区別は型で守る**（§6）。書き手の注意力に頼らない。

---

## 3. 性能モデルは **Role ごとに別物**

ユーザー指摘「オブジェクトによってはrps、CPUとか関係ないオブジェクトもある」。
**現状の実装がそれを裏付けている**——課金の計測点がサービスごとに違う（`assets/catalog.ron` 実測）:

| service | Role | 計測点 |
|---|---|---|
| alb | LoadBalancer | `Received` / `UnitUptime` |
| ec2 / asg / fargate | Compute | `AxisConsumption` / `UnitUptime` |
| lambda | Serverless | `AxisConsumption` / `Served` |
| sqs | Queue | `Enqueued` |
| s3 | Storage | `OriginRequest` |
| cloudfront | Cache | `AxisConsumption` / `Received` |
| rds | Database | `UnitUptime` |

### 3.1 決定: **軸別（cpu/disk_io/net）のrps式に載せるのは Compute / Database / Serverless だけ**

**SQS・S3・CloudFront・ALB を軸別の式へ無理に押し込まない**（2026-07-31レビュー指定）。
※現行の `AxisValues` は cpu/mem/disk_io/net の4軸だが、**rpsを決めるのは mem を除く3軸**（§3.2）。
Role固有の性能モデルへ分ける:

| Role | 性能モデル | 中身 | S1〜S3で扱うか |
|---|---|---|---|
| **Compute**（ec2/asg/fargate） | `AxisCapacityModel` | cpu / disk_io / net の3軸（**mem は別枠**。§3.2） | ✅ |
| **Database**（rds） | `AxisCapacityModel` | 同上。`disk_io` は**ストレージIOPS**（gp3/io2で上限が変わる） | ✅ |
| **Serverless**（lambda） | `AxisCapacityModel` | cpu は**メモリ設定から導出**（§3.3）。net。**同時実行数は別SoW** | 部分 |
| **LoadBalancer**（alb） | **`ServiceManagedScale`** | **固定の性能上限を持たない**（AWSがスケールを管理）。**LCUは課金量の正規化単位であって性能天井ではない**（2026-07-31レビュー指摘） | ✅ |
| **Cache**（cloudfront） | **`CacheModel`** | hit率・エッジ転送量。オリジンへ抜ける量が下流の入力 | ✅ |
| **Queue**（sqs） | **`QueueQuota`** | スループット上限・滞留（**`backlog_total` と `backlog_settled` の2本**として実装済み。判定に使うのは後者＝直近tickの投入を除いたぶん。docs/19 §10）・保持期間 | ✅ |
| **Storage**（s3） | **`StorageRequestModel`** | リクエスト種別（GET/PUT）・保存量・転送量 | ✅ |
| **（移行用・全Role）** | **`LegacyRps { capacity_rps }`** | **実単位をまだ取得していない variant を表す一時的な形**（§3.5） | S1〜S2のみ |

> **なぜ分けるか**: SQSの上限はメッセージ/秒であって「CPU」ではないし、
> ALBに至っては**固定の性能上限そのものが無い**。
> **無理に共通化すると、どのサービスでも嘘になる。**
>
> **ALBを `LcuModel` にしかけて撤回した**（2026-07-31レビュー指摘）。LCUの4要素
> （新規接続・アクティブ接続・処理バイト・ルール評価）は**課金量を正規化する単位**であって、
> 「1 LCUで詰まる」という性能天井ではない。容量として持つと ①課金モデル（provenance §3のLCU近似）と
> 意味が重複し ②実物に無い上限を作る。**予約LCU（`MinimumLoadBalancerCapacity`）を
> 実装した段階で初めて**「予約した分は確保されている容量」として扱える。

### 3.2 決定: **メモリは「在庫」。rps の導出から型で外す**

CPU・IO・ネットは「毎秒いくら」だが、メモリは**同時に在るリクエスト数**で決まる:

```
必要メモリ = rps × レイテンシ × 1リクエストのMB     （リトルの法則）
```

**レイテンシが容量計算に入る**ので他の3軸と式の形が違い、レイテンシと容量が相互依存する。

- **rps の導出に使わない。これを型で守る**（2026-07-31レビュー指定）——
  記述だけだと将来の反復処理で誤って `min` に混ざりうる:

  ```
  ThroughputAxis = Cpu | DiskIo | Net        ← rpsを決める軸。**メモリは含まれない**
  MemoryCapacity                             ← 別枠。容量として保持・表示するが導出には渡さない
  DerivedThroughput(capacity, workload)      ← ThroughputAxis しか受け取れない
  ```

  メモリ容量（MiB）は**事実として保持し表示もする**が、`DerivedThroughput` に**渡せない**
- **OOM・同時実行数・リトルの法則は別SoWへ送る**——**明示的な in-flight 状態**
  （いま何リクエストが処理中か）を導入する話であり、
  tick内の収束と決定性の設計が要る。docs/07 §9.5 で見送ったOOM表現もそこで扱う
- Lambdaの**同時実行数**も同じ理由で別SoW（in-flightそのもの）

> **その別SoWは [docs/19](history/19-inflight-concurrency.md)**（2026-08-02に起票）。
> 範囲は `ReservedConcurrentExecutions` だけで、Provisioned Concurrency と OOM は更に分けた。
> **2026-08-03に手順2〜4まで完了**——S3を保留したまま、作業はそちらへ移っていた。
> 残るは `ProvisionedConcurrencyConfig`（別SoW）。**S3の再開は docs/14 の順位表**を見る。

### 3.3 決定: **Lambda の CPU はメモリ設定からの導出**

実物は「メモリ量に比例してCPU性能が上がる」。**独立したvCPUの事実として保存しない**——
そんな数字はAWSが公開していないので、保存すると「出典付きの顔をした架空の数字」になる。

- `resources` に vCPU を書かず、**導出規則**（メモリ→CPU）として持つ
- **導出規則そのものに出典と `fidelity: Approximate` を付ける**
  （比例関係は公式に明記されているが、係数はゲーム側の近似）

### 3.4 決定: **軸の有無は「カタログが宣言」。`Option` ではなく明示的な列挙**

```
Present(CapacityFact { value, unit, source_ref, fidelity })
Absent { reason }
```

`Option<f64>` にすると **「書き忘れ」と「概念が無い」が同じ `None` になる**。
`Absent { reason }` を必須にすれば、書き忘れは**ロード時に落ちる**し、
理由がそのままUIの「該当なし」表示に使える（§5.2）。

### 3.5 決定: 移行中は **`LegacyRps` で明示的に表す**（2026-07-31レビュー指定）

S1の時点では実単位の値をまだ取得していない。ここで **`capacity_rps` を `Present(CapacityFact)` へ
写すと架空の単位値になる**（「100」が vCPU-ms/s なのか IOPS なのか誰も言えない）。
出典を付けられない数字を出典付きの型に入れるのは、本SoWが避けようとしている失敗そのもの。

そこで**性能モデルの列挙に一時的な `LegacyRps { capacity_rps }` を置く**:

- **S1/S2**: 既存9サービスはすべて `LegacyRps` で保持する。
  **単位を持たない**ので、実単位のフィールドと取り違えようがない
- **S2の表示**: 「この値は移行前の legacy 値」と画面に明示する（§8）
- **S3**: 各Roleの実モデルへ移行 → **`LegacyRps` が全件ゼロであることをテスト** →
  **その同一コミットで `LegacyRps`・`Variant.capacity_rps`・`Variant.resources` をまとめて削除**する。
  `resources`（旧4軸・抽象pt）も**単位も出典も持たない**同じ問題を抱えているので、
  ここで一緒に消さないと「新旧2つの容量」が残る

> **型ごと消すのが要点**。「移行したが型は残っている」状態を許すと、
> 後から追加したサービスが再び `LegacyRps` に落ちても気付けない。
> 旧2フィールド（`cost_per_hour_usd`）を**併存禁止**にしたのと同じ扱い。

---

## 4. スコープ

### 4.1 やること

1. **`CapacityProfile` と `WorkloadProfile` を型として分離**（§6）
2. **Role固有の性能モデル**を導入（`ServiceManagedScale` / `CacheModel` / `QueueQuota` / `StorageRequestModel`）
3. **軸の有無を `Present`/`Absent{reason}` で宣言**できるようにする
4. **`resources` を実単位にする**（出典付き）
5. **`workload` を実単位にする**（1リクエストあたりの消費）
6. **`capacity_rps` を削除**（S3で移行と**同一コミット**。§11.5 の3項）
7. **右パネルに「消費リソース」を出す**（§5）
8. **サンドボックスで `workload` を編集できるようにする**（docs/14 §2で🔨昇格済み）
9. 既存5ミッションの `workload` を実単位で書き直す → **ゴールデンを1度更新**

### 4.2 やらないこと（別SoW・別タスク）

- **in-flight 状態の導入**——メモリの在庫扱い・Lambdaの同時実行数・OOM表現・リトルの法則。
  **本SoWの最大の切り出し**（§3.2）。docs/14 §2 に別タスクとして登録する
- **バースト（t3のCPUクレジット）**——状態変数が増えるので独立（§10）
- **オートスケールとスケーリングポリシーの表現**——docs/14 §2 に登録済み。
  容量の**時間変化**の話なので、本SoW（容量と消費の**単位**の話）とは分ける。
  ただし「ユニット数 × 1ユニットの容量」の掛け算は共通なのでS3の後
- **能力オーバーライド**（プレイヤーが**容量**を変える）——**docs/14 §2.4「シム設定の上書き層」（順位4）へ統合**
  （2026-08-05）。正本とシムを分ける方針が決まったので、独立した仕組みにせず**同じ層で扱う**
- **ミッションのバランス調整**——独立タスク（docs/14）

---

## 5. 右パネル「消費リソース」の設計

### 5.1 出す情報と優先順位

| # | 項目 | 中身 | 出典 |
|---|---|---|---|
| 1 | **いま詰まっているか** | ボトルネック軸＋利用率（既存のミニバーを流用） | シムの観測 |
| 2 | **容量** | 実単位。**該当しない軸は「—」と理由**（§3.4の `Absent.reason` をそのまま出す） | カタログ（AWSの事実） |
| 3 | **消費** | いま流れている負荷 | シムの観測 |
| 4 | **1リクエストあたりの消費** | `WorkloadProfile`。**サンドボックスでは編集可能** | ミッション/サンドボックス |
| 5 | **導出rps** | `min over axes(容量÷消費)` と**どの軸で決まったか**。**メモリは対象外**（§3.2） | 計算結果 |
| 6 | **Role固有モデル** | 固定上限の有無 / hit率 / 滞留 / リクエスト種別（**軸別の表に混ぜず別ブロック**） | シムの観測 |
| 7 | **このノードのコスト** | 既存の `node_costs`（Dα1-0④）を明細付きで | シムの観測 |

**#5 が本SoWの肝**。「100rps」ではなく
「**IOが先に尽きるので 100rps。CPUなら 400rps 出せる**」と出せば、何を増やせばいいか分かる。

### 5.2 「該当なし」の表示

```
CAPACITY                          CONSUMPTION
  cpu      2000 vCPU-ms/s           840 (42%)  ← ボトルネック
  disk_io  3000 IOPS                310 (10%)
  net      625 MB/s                  12 ( 2%)
  mem      1024 MiB                 （rpsの算出には使わない: 在庫として別枠）
  ─────
  該当なし: このサービスにCPUの概念はありません（AWSがスケールを管理します）
```

- **「—」と理由**を出す。空欄・0・N/A では「あるけど使っていない」と区別が付かない
- **メモリは「rpsの算出には使わない」と明記**（§3.2の決定を画面でも隠さない）
- Role固有量は**別ブロック**

### 5.3 実行中と設計中で出し分ける

- **設計フェーズ**: 容量・`workload`・導出rps（消費と利用率は「まだ流れていない」）
- **実行フェーズ**: 全項目

### 5.4 サンドボックスの編集

- **`workload` だけ編集可**（容量はAWSの事実なので触らせない）
- 編集すると**導出rpsが即座に動く**——これが「100rpsがどこから来たか」の教材
- 保持先は `SandboxSetup`。**ミッションでは編集不可**（★の前提が動くため）

---

## 6. データモデル: **容量と消費は別の型**

**`AxisValues` の共用をやめる**（2026-07-31レビュー指摘）。
共用したままだと、**出典付きの MiB とアプリ固有の CPU-ms/request が同じ型に入り、
混同を型で防げない**。次元が違うものは型で分ける。

```
CapacityProfile   … AWSの事実。軸ごとに Present(CapacityFact{value, unit, source_ref, fidelity})
                    または Absent{reason}。カタログが持つ
WorkloadProfile   … アプリ固有。1リクエストあたりの消費。source_ref を**持たない**
                    ミッション / Scenario / サンドボックスが持つ
```

**S1での実装名**（`crates/sim_core/src/resource.rs`）——「CapacityProfile」は総称で、
実体は**Role固有モデルの列挙 `PerfModel`** になった（§3.1でRoleごとに別物と決めたため、
1つの構造体にならない）:

| 本文の呼び名 | 実装 |
|---|---|
| `CapacityProfile` | `PerfModel` = `Legacy` \| `Axis(AxisCapacityModel)` \| `Lcu` \| `Cache` \| `Queue` \| `Storage` |
| 軸の有無 | `CapacityAxis` = `Present(CapacityFact)` \| `Absent{reason}` |
| メモリの別枠 | `MemoryCapacity`（`ThroughputAxis` に含めない） |
| 消費 | `WorkloadProfile{cpu, disk_io, net, memory_per_request}` |
| 導出 | `DerivedThroughput{rps, binding_axis: ThroughputAxis}`（フィールドは private・構築は `new` 1本） |

- **`source_ref`/`fidelity` は `CapacityProfile` にしか無い**——
  消費に出典を付けようとしても**型として書けない**
- 単位も型に持たせる（`vCPU-ms/s` と `MiB` を取り違えられない）
- 導出は `CapacityProfile × WorkloadProfile → DerivedThroughput{rps, binding_axis}` の関数1本に閉じる。
  **`binding_axis: ThroughputAxis` なのでメモリは原理的に返らない**（§3.2）

| 対象 | 変更 |
|---|---|
| `Variant.resources: Option<AxisValues>` | **旧形式**（単位を持たない抽象pt・出典を付けられない）。→ **`CapacityProfile`**（軸ごとに Present/Absent）。**`perf` との併存はロード時エラー** ✅S1 ／ **S3で `capacity_rps`・`LegacyRps` と同時に削除** |
| `Variant.capacity_rps` | **S1で `LegacyRps{capacity_rps}` へ**（単位を持たない一時的な形）→ **S3で実モデルへ移行し型ごと削除**（§3.5） |
| `Workload` | → **`WorkloadProfile`**（実単位・出典を持てない型） |
| Role固有モデル | `ServiceManagedScale` / `CacheModel` / `QueueQuota` / `StorageRequestModel` を新設 |
| `NodeStat` | 軸別の**容量・消費**とRole固有量を追加 |
| `SandboxSetup` | `WorkloadProfile` の編集値を保持 |
| `catalog-provenance.md` | **容量の出典**を追加（料金と同じ節構成） |

**既存の資産**: `AxisValues::tightest()`（Dα0-3）の**考え方**はそのまま使えるが、
型が変わるので `CapacityProfile × WorkloadProfile` 版へ書き直す。
`Node.workload` / `EdgeSpec.workload` / `Job.workload`（Dα1-0）は `WorkloadProfile` へ移行する。

---

## 7. 検証

| 何を | どう |
|---|---|
| 容量の値 | **一次資料で裏取り**し `catalog-provenance.md` に出典（料金と同じ流儀） |
| 型の分離 | `WorkloadProfile` に `source_ref`/`fidelity` の**フィールドが無い**こと（＝書こうとしても書けない）。テストは直列化して両者に現れる/現れないことを見る ✅S1 |
| 軸の有無 | `Absent{reason}` の理由が空でないこと・**書き忘れがロード時に落ちる**こと ✅S1 |
| 「概念が無い軸」への消費指定 | **ロード時にエラー**（黙って無視しない） |
| 導出rps | **メモリが最小軸に入らないことは型で保証**（`ThroughputAxis` に無い）✅S1。テストは「軸の反復でメモリ容量が引けない」で補強 ✅S1。S3で「メモリを細くしてもrpsが変わらない」を追加 |
| 移行の完了 | **`LegacyRps` が全件ゼロ**であることをS3でテストし、**同一コミットで型を削除**（§3.5） |
| ボトルネック軸 | 「IOを細くしたらIOが出る」を軸ごとに（`tests/axes.rs` の拡張） |
| Role固有モデル | **Roleと性能モデルの対応**がロード時に検査されること ✅S1 ／ 滞留・hit率がそれぞれのモデルで決まること（S3） |
| 表示 | 行の組み立てを**純関数に切り出してテスト**（`region_badge_lines` と同じ形） |
| ゴールデン | **S3で1度だけ更新**。S1・S2は**不変** |
| ミッション | 想定解で★3が成立すること（バランス調整は別タスク） |

---

## 8. 段階

| 段 | 内容 | ゴールデン |
|---|---|---|
| **S1** ✅ | **型の分離**（`CapacityProfile`/`WorkloadProfile`）＋ `Present`/`Absent{reason}` ＋ `ThroughputAxis`/`MemoryCapacity` の分離 ＋ Role固有モデルと **`LegacyRps` の器**。既存9サービスは**すべて `LegacyRps`**（値は移すだけ） | **不変** |
| **S2** ✅ | 右パネルに「**対応軸・該当なし・この値は legacy である**」を明示する。**軸別rpsはまだ出さない** | **不変** |
| **S3** ⏸ | `CapacityProfile` を実単位で埋める（**出典付き**）＋ `WorkloadProfile` を実単位へ ＋ **`LegacyRps`・`capacity_rps`・`resources` を同一コミットで削除**（全件ゼロを確認）＋ **導出rpsの表示を有効化** | **1度更新** |
| **S4** | サンドボックスの `workload` 編集UI | 不変 |
| **S5** | Role固有モデルの忠実化（予約LCU＝`MinimumLoadBalancerCapacity`・保存量など） | 都度更新 |

### S1 完了（2026-07-31）

実体= `crates/sim_core/src/resource.rs` ／ テスト= `crates/sim_core/tests/resource.rs`（21本）。

**やったこと**——器と検証だけ。値は1つも作っていない:

- `ThroughputAxis = Cpu | DiskIo | Net` と `MemoryCapacity` を分けた。
  `AxisCapacityModel::axis()` / `WorkloadProfile::axis()` は `ThroughputAxis` しか受け取らず、
  `DerivedThroughput` はフィールド private・構築経路が `new(rps, ThroughputAxis)` の1本なので、
  **「メモリが律速だった」という結果を型として作れない**
- `CapacityFact`（`source_ref`/`fidelity` を持つ）と `WorkloadProfile`（持たない）を分けた
- `CapacityAxis = Present | Absent{reason}` にした（`Option` にしない）
- Role固有モデルの器（`AxisCapacityModel`/`ServiceManagedScale`/`CacheModel`/`QueueQuota`/`StorageRequestModel`）
- 移行用 `LegacyRps{capacity_rps}`。`Variant::perf_model()` の既定がここ1箇所。
  **`perf` に `Legacy` を手書きするとロード時エラー**——`capacity_rps` と2つの正が並ぶため
  （`pricing` と旧フィールドの併存を禁止したのと同じ理由）
- 検証（`Catalog::validate` から呼ぶ）: Roleとの対応・**軸ごとの単位**（`cpu` に `MiB` を書けない）・
  `source_ref` 非空・`Approximate` の `note` 必須・`Absent` の `reason` 必須・数値の有限性
- **旧 `Variant.resources` と `perf` の併存をロード時エラーにした**（2026-07-31レビュー指摘）。
  **シムが読むのは `resources` 側**なので、併存を許すと**書いた `perf` が黙って無視される**——
  二重の正が静かにずれる経路だった。旧RON（`resources` のみ）は**無修正で読める**ことも固定してある

**動かしていないこと**: ゴールデン15本は**全tick一致で無変更**。`sim.rs` と `game_app` からの
`PerfModel` 参照は**0件**（S1の境界どおり、性能計算はS3）。

**検証**: テスト301本green・clippy 0・**16通りの変異をすべて検出**
（軸の反復からメモリが引ける／単位の対応表を無効化／各検証の撤去／`LegacyRps` の値の作り変え／
ロード経路から検証を外す 等）。

### S2 完了（2026-07-31）

実体= `crates/game_app/src/play/ui/hud.rs` の `capacity_lines()`（純関数）＋ `show_capacity()`（描画）。
`region_badge_lines` と同じ形——**判断は純関数側にあり、描画は見た目だけ**。

**受入条件**（2026-07-31レビュー指定）と対応:

| 条件 | どう守ったか |
|---|---|
| 現行カタログで**軸の有無や理由を捏造しない** | `Legacy` は**軸の行を1本も出さない**。出荷カタログ全variantで「legacy の2行だけ」をテストで固定 |
| Legacy は「legacy capacity: … rps／軸情報は未移行」だけ | `legacy capacity: 100 rps` ＋ 弱表示 `axis detail not migrated yet` |
| `Present`/`Absent` の表示は**専用フィクスチャ**で固定 | フィクスチャで単位・理由・近似の印・Role固有ブロックをテスト。**出荷カタログでは出ない**ことも別テストで固定 |

**S2で出さないもの**: 導出rps（S3）。「軸モデルでも `rps` 単位の行が出ない」ことをテストで固定した。

**hit率を容量欄から外した**——`hit_ratio` は容量ではなく振る舞いのパラメータで、
% へ換算するとゲーム層がシムの値を加工することになる。
`tests/structure.rs` の分離原則ガード（`hit_ratio *` の検出）が**正しく落ちた**ので、
ガードを緩めずに表示側を直した。hit率の扱いはS3。

**`QueueQuota` の保持期間を `CapacityFact` にした**（2026-07-31レビュー指摘）。
裸の `f64` のままだと、出典も忠実度も持たない数値が**画面で実額と同じ顔をして出る**——
S3でSQSを実モデルへ移した時点で、保持期間だけが根拠なしの実値表示になっていた。
`CapacityUnit::Minutes` を追加し、検査を `check_fact()` に切り出して
**`CapacityAxis` を経由しない値も必ず同じ規則を通る**ようにした。
キューには保持期間が必ずあるので `CapacityAxis`（Present/Absent）ではなく `CapacityFact`。

> **残る裸の `f64` は2つ**、いずれも意図的:
> `WorkloadProfile` の各軸（**消費なので出典という概念が無い**のが型分離の目的そのもの）と、
> `CacheModel.hit_ratio`（**容量ではなく振る舞いのパラメータ**。S2の容量欄には出さないことを
> テストで固定済み・扱いはS3）。

**検証**: テスト313本green・clippy 0・ゴールデン不変・**9通りの変異をすべて検出**
（legacyでも軸を並べる／S2で導出rpsを出す／`Absent` を0で濁す／近似の印を落とす／
ALBにcpuの行を出す 等）。

**テストできていないこと**: 右パネルが実際に `show_capacity()` を呼んでいることは
**目視のみ**（egui の描画そのものはテストできない）。`region_badge_lines` と同じ制約。

> **S2で軸別rpsを出さない**のが今回の修正点（2026-07-31レビュー指摘）。
> 実単位の容量も消費も未投入の段階で軸別rpsを出すと、**また根拠のない数字を出すことになる**。
> S2は「**このサービスにはどの軸があるか／無いか**」と
> 「**いま表示している100rpsは移行前のlegacy値である**」を明示する段階に留める。

---

## 9. 決定事項（2026-07-31レビューで確定）

| 項目 | 決定 |
|---|---|
| **メモリ** | **在庫**。rps の最小軸に**入れない——これを型で守る**（`ThroughputAxis = Cpu\|DiskIo\|Net` と `MemoryCapacity` を分け、`DerivedThroughput` がメモリを受け取れない形にする）。OOM・同時実行数・リトルの法則は**明示的な in-flight 状態を導入する別SoW**へ送る |
| **軸の有無** | **カタログが宣言**。`Option` ではなく **`Present(CapacityFact)` / `Absent{reason}`** で明示する |
| **`capacity_rps`** | **S1/S2は `LegacyRps{capacity_rps}` で明示的に保持**（`Present` へ写すと架空の単位値になる）。**S3で実モデルへ移行 → 全件ゼロをテスト → `LegacyRps`・`capacity_rps`・`resources` を同一コミットで削除**。移行後の**暗黙フォールバックは禁止**（旧2フィールド併存禁止と同じ罠） |
| **Lambda の CPU** | **メモリ設定からの導出**。独立したvCPUの事実として保存せず、**導出規則に出典と `Approximate` を付ける** |
| **ALB の LCU** | **容量にしない**（2026-07-31レビューで訂正）。LCUは**課金量の正規化単位**であって性能天井ではない。ALBは `ServiceManagedScale`（固定上限なし）とし、予約LCU（`MinimumLoadBalancerCapacity`）を実装した段で容量として扱う |

---

## 10. リスク

- **移行の規模**: カタログ9サービス＋ミッション5本＋型の入れ替え。**バランスが必ず崩れる**ので
  調整タスク（docs/14）と連動する
- **数字の裏取り**: 容量は「実額」と同じ扱いにする以上、**裏取りできない値を入れられない**。
  Lambdaの比例係数のように素直に出ない値は `Approximate` + `note` で明示する（§3.3）
- **Role固有モデルの増殖**: 4つ新設する。サービス追加のたびに増えると保守が重くなるので、
  **Role単位に留める**（サービス単位のモデルは作らない）
- **表示の情報量**: 右パネルに7項目は多い。折りたたみか実行中/設計中の出し分け（§5.3）が要る
- **「該当なし」の判定を間違えると嘘になる**: RDSのCPUは実物にあるがユーザーからは見えにくい。
  **「無い」と「見せない」を混同しない**——`Absent{reason}` の理由文がその判断の記録になる
- **バースト（t3）**: 持続性能は**ベースライン**で、「2 vCPU」を容量にすると過大評価になる。
  対象variantの式は公式表から——**t3.micro = 12クレジット/時 ÷ 2 vCPU ÷ 60分 = 10%/vCPU**、
  **t3.small = 24 ÷ 2 ÷ 60 = 20%/vCPU**（5%は t3.nano の例なので使わない）。
  なお **T3の既定は Unlimited モード**で、追加料金を払えばベースライン超過を継続できる。
  本作は**追加CPUクレジット料金を実装していない**ので、
  **基本料金内で持続できる容量**＝ベースラインとして扱う（この前提を `note` に書く）。
  クレジット残高は状態変数なのでS5以降（§4.2）

---

## 11. S3 の収集計画（2026-07-31・準備段）

レビュー助言に従い、**値と出典の収集を実装から分ける**。この節が収集の作業指示書になる。

### 11.1 収集対象（12 variant）

| service | variant | 必要なもの |
|---|---|---|
| ec2 | t3.micro / t3.small | cpu・mem・disk_io・net |
| asg | t3.micro-x1..6 | 同上（1ユニットあたり） |
| fargate | task-0.5vcpu | 同上 |
| rds | db.t3.small | 同上（disk_io は**ストレージIOPS**） |
| lambda | mem-128 / mem-1024 | mem（設定値）・cpu（**導出**）・net |
| alb | default | 新規接続/秒・アクティブ接続・処理バイト・ルール評価 |
| cloudfront | basic / tuned | エッジ転送量 |
| sqs | standard | スループット・保持期間 |
| s3 | standard | GET・PUT |

### 11.2 取得した事実（2026-07-31・すべて公式ドキュメントで確認済み）

| 対象 | 値 | 出典 |
|---|---|---|
| **t3.micro** | 2 vCPU・**ベースライン 10%/vCPU**（12クレジット/時）・1 GiB・**net 0.064 / burst 5.0 Gbps**・**EBS baseline 500 / max 11,800 IOPS**（16 KiB I/O） | [burstable-credits-baseline-concepts](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/burstable-credits-baseline-concepts.html) ／ [instancetypes/gp](https://docs.aws.amazon.com/ec2/latest/instancetypes/gp.html) |
| **t3.small** | 2 vCPU・**ベースライン 20%/vCPU**（24クレジット/時）・2 GiB・**net 0.128 / burst 5.0 Gbps**・**EBS baseline 1,000 IOPS** | 同上 |
| **Lambda** | 「**1,769 MB で 1 vCPU 相当**（1 vCPU-秒/秒）。CPUはメモリに比例して割り当て」 | [configuration-memory](https://docs.aws.amazon.com/lambda/latest/dg/configuration-memory.html) |
| **S3** | **5,500 GET/HEAD ・ 3,500 PUT/COPY/POST/DELETE**（パーティション化プレフィックスあたり。**上限ではなく「少なくとも達成可能」な目安**） | [optimizing-performance](https://docs.aws.amazon.com/AmazonS3/latest/userguide/optimizing-performance.html) |
| **RDS gp3** | **PostgreSQL 20–399 GiB → baseline 3,000 IOPS / 125 MiB/s**（400 GiB以上は striping で 12,000 IOPS / 500 MiB/s） | [CHAP_Storage](https://docs.aws.amazon.com/AmazonRDS/latest/UserGuide/CHAP_Storage.html) |
| **SQS 標準キュー** | スループットは**ほぼ無制限**。固定TPSではない（FIFOの300 TPSとは別物） | [sqs-queue-types](https://docs.aws.amazon.com/AWSSimpleQueueService/latest/SQSDeveloperGuide/sqs-queue-types.html) |

> **Lambdaの導出規則は `vCPU-秒/秒` という単位でそのまま公式に書かれている**——
> `CapacityUnit::VCpuMillisPerSec` と次元が一致するので、換算に恣意が入らない（§3.3の想定どおり）。

**ベースライン式の検算**（§10で使う）: `クレジット/時 ÷ vCPU数 ÷ 60分`
→ t3.micro `12÷2÷60 = 10%` ／ t3.small `24÷2÷60 = 20%`。公式表の値と一致する。

### 11.3 決定（2026-07-31・レビューで確定）

| # | 論点 | 決定 |
|---|---|---|
| 1 | **t3系のCPU容量** | **ベースライン**。t3.micro = 2×10% = **0.2 vCPU**、t3.small = 2×20% = **0.4 vCPU**。`fidelity=Exact` にできるのは「**ベースラインCPU割当量**という事実」に対して。**T3の既定は Unlimited モード**で追加料金を払えば超過を継続できるが、**本作は追加CPUクレジット料金を未実装**なので「**基本料金内で持続できる容量**」として扱う——この前提を `note` に必ず書く |
| 2 | **net** | **ベースラインを採る**（t3.micro `0.064 Gbps` / t3.small `0.128 Gbps`）。**CPUを定常ベースラインにしながらnetだけバースト上限にするのは不整合**（2026-07-31レビュー指摘）。**この判断はEC2/ASGだけに適用する**——Lambda・Fargate等へ「5 Gbps」を横展開しない。**公式の固定値が無ければ `Absent` が正しい** |
| 3 | **ALB** | **`ServiceManagedScale`（固定の性能上限なし）**。LCUを容量にしない（→ §3.1の注記）。予約LCU（`MinimumLoadBalancerCapacity`）を実装したら、そこで容量として扱う |
| 4 | **disk_io** | **EC2/ASG は `Approximate`**（t3.micro 500 / t3.small 1,000 IOPS・**持続ベースライン**）。**Fargate は `Absent`**（公開された固定IOPSが無い）。→ 11.3a |
| 5 | **RDS の disk_io** | **`Approximate` で 3,000 IOPS**。**前提を明記**: gp3・**PostgreSQL**・**20–399 GiB の容量帯**（400 GiB以上は 12,000 IOPS に変わる） |
| 6 | **SQS のスループット** | **`Absent`**。理由は「標準キューはスループットがほぼ無制限で、**固定TPSが公表されていない**」 |
| 7 | **S3** | **`Approximate`**。**上限ではなく「少なくとも達成可能な、プレフィックス単位の目安」**と記録する。シムにプレフィックスの概念が無いことも `note` に書く |

#### 11.3a 決定4の確定（2026-07-31レビューで修正版(B)を承認）

当初は「ボリューム構成を未モデル化だから `Absent`」としたが、収集中に
**ボリューム構成に依存しない値が公式表にある**ことが分かったため見直した。

| variant | 値 | fidelity |
|---|---|---|
| ec2 / asg `t3.micro` | **500 IOPS**（持続ベースライン・16 KiB I/O。最大は 11,800） | `Approximate` |
| ec2 / asg `t3.small` | **1,000 IOPS**（同上。最大は 11,800） | `Approximate` |
| **fargate** | **`Absent`** | — |

- **「インスタンス側の上限」ではなく「インスタンス側の持続ベースライン」**と書く（最大値は別に 11,800 IOPS ある）
- **Fargate は公開された固定IOPSが無いので `Absent` のまま**——EC2/ASGへの決定を横展開しない
- 採用する `note`（レビュー指定）:

  > EC2インスタンス側のEBS持続ベースライン（16 KiB I/O）。実効性能は接続ボリュームとの小さい方。
  > ボリューム構成は未モデル化し、バースト性能は含めない。

出典: [instancetypes/gp](https://docs.aws.amazon.com/ec2/latest/instancetypes/gp.html)

### 11.4 決定1・2が効く範囲（大きい）

ベースラインで採ると **t3.micro = 0.2 vCPU**、**t3.small = 0.4 vCPU**。
Fargate の `task-0.5vcpu` は**バーストしない 0.5 vCPU** なので、
持続性能では **Fargate > t3.small > t3.micro** の順になる。

**これは「本番でt3を避ける」という話ではない**（2026-07-31レビュー指摘。その言い方は強すぎる）——
AWS自身がT3を低〜中CPU負荷の業務用途に適するものとして挙げている。
**この題材で学べるのは「T3がどんな負荷に向くか」と「クレジットの経済」**であって、
T3が劣るという話ではない。ゲーム内の文言もその線で書く。

**影響**:

- rps 自体は `容量 ÷ 消費` なので、消費の値でどの水準にも寄せられる。**変わるのは相対関係**
- 現行は `t3.micro 100 rps` 対 `fargate 90 rps` で、**持続性能の順序と合っていない**。
  S3で順序が変わる
- したがって **★条件（ミッションのバランス）が崩れる可能性がある**。
  バランス調整は別タスク（§4.2）だが、**S3で★が成立しなくなったらそこで止めて報告する**

### 11.5 コミットの分け方（レビュー助言）

1. **準備1（この節）**: 収集計画・出典の枠組み（`catalog-provenance.md` §5）。**値は入れない**
2. **準備2**: 値と出典の収集 → `catalog-provenance.md` §5 に記入。**`catalog.ron` はまだ触らない**
3. **本体（1コミット）**: `catalog.ron` に `perf` を入れる ＋ シムを新モデルへ切替 ＋
   **`capacity_rps`・`resources`・`LegacyRps` を削除** ＋ 導出rps表示を有効化 ＋ **ゴールデン更新**

### 11.6 ⚠️ **S3（値の実単位化）は優先度を下げる**（2026-07-31ユーザー指示）

> 「各種値を細かく設定するのは、あとでもいいです。それより、**どういった選択肢があるのか**
> （SQSなら標準キューと順序をもったキューがあるとか、Lambdaならvpc lambda、通常のlambdaがあるとか）
> を把握して**ゲーム内で設定できるようになっていること**が重要です。
> （**ゲームのミッションより、より正確な実システムのimport、ゲームで設計したシステムをcdkなどに
> エクスポートできるようにする（したい）というほうが重要**）」

したがって **S3 の残り（値と出典の収集・実モデルへの切替・旧3要素の削除）は保留**する。

- **S1・S2 は完了済みで、そのまま生きる**——型の分離も `LegacyRps` の隔離も、
  値をいつ入れるかとは独立している。`LegacyRps` は保留のあいだ**移行前を明示し続ける**器として働く
- **§11.1〜11.5 の収集計画と決定は破棄しない**。S3を再開するときの作業指示書としてそのまま使える
- 代わりに優先するのは **[docs/15](15-property-ledger.md) の台帳の判断**（**2026-07-31に9サービス460行すべて完了**）と、
  **プロパティを保持する器**（docs/15 の段階「a（持つ）」）——**往復（import/export）の土台**

---

## 12. 対応サービスの優先順位（2026-07-31 ユーザー指定）

**一覧の正は [docs/15](15-property-ledger.md) の「対応サービスの優先順位」節**（カテゴリ別の全表）。
ここでは**このSoW（容量と消費のモデル）に効く分**だけを書く。

| 追加候補 | このSoWへの影響 |
|---|---|
| **EBS** | §11.3a で「**ボリューム構成は未モデル化**」と決め、`disk_io` はインスタンス側の持続ベースラインを使っている。EBSを入れるなら**実効IOPS = min(インスタンス, ボリューム)** をモデル化することになり、`BlockDeviceMappings` が📦から✅へ昇格する |
| **CloudWatch** | `Monitoring`・`MetricsCollection` を📦にした理由が「**本作に監視サービスが無い**」。入れると**メトリクスという概念**ができ、オートスケールの「何を見てスケールするか」（docs/14）も解ける |
| **ElastiCache** | **Cache Role が既にある**ので `CacheModel` をそのまま使える。ただし CloudFront と違い**容量（ノードタイプ）が効く**ので、`AxisCapacityModel` 側になる可能性がある。⚠️ **その容量は「キャッシュ1台の持ち物」で盤面が共有する**——**繋いだ worker の数では増えない**（2026-08-14実装・[docs/46](history/46-next-service.md) §12.11。worker ごとに飽和させていて上限が効かなかった） |
| **DynamoDB** | 容量モデルが**RCU/WCU**という独自の単位。§3.1 の「Role固有モデル」を1つ増やすことになる（`ServiceManagedScale` / `CacheModel` / `QueueQuota` / `StorageRequestModel` に並ぶもの） |
| **VPC** | 容量の話ではないが、**NAT Gateway の転送量課金**が入ると net 軸の消費に効く |

> **Role が無いサービスは、先にRoleを設計する**（docs/03 §6.1）。
> 容量モデルは Role ごとに別物（§3.1）なので、Roleを決めずに容量値だけ集めても置き場が無い。
