# カタログの出典と、サービスごとの料金の扱い

> 対象: `assets/catalog.ron`（provider = aws）
> ステータス: **§1〜§3 = 扱いの分類（2026-07-30 確定）** ／ **§4 = 実測値の出典（★優先-2で記入）**
> 関連: [docs/06 課金明細モデル](../docs/06-data-model.md)

このファイルは2つの役割を持つ。**どちらも「実額」と「ゲーム内近似」の境界を明示するため**にある。

1. **扱いの分類（§3）**——各サービスの課金ディメンションを列挙し、v1で「実額として載せる / 近似で載せる / 載せない」を決めた記録。**値を入れる前にここを固定する**（分類が決まっていないと、載っていない料金と近似した料金の区別がつかなくなる）
2. **実測値の出典（§4）**——`PricingComponent.source_ref` から参照される安定IDごとに、同じ値を引き直せる情報（取得日時・全filters・SKU・rate code）を残す記録

---

## 1. 分類の定義

| 分類 | `fidelity` | 意味 | 必須の記録 |
|---|---|---|---|
| **実額** | `Exact` | 実際の課金ディメンションに1:1対応。Pricing APIの実測値をそのまま入れる | §4の出典エントリ |
| **近似** | `Approximate` | 実ディメンションは存在するが、**シムがその計測量を持たない**ため別の量から換算する | `note` に「何から近似したか・どちらに寄るか」＋§4の出典 |
| **延期** | —（載せない） | 計測に必要な仕組みが未実装。実装ステップが決まっているもの | §3にどのステップで入れるかを記載 |
| **v1除外** | —（載せない） | v1のモデルでは表現しない（状態量が無い等）。**将来やるとも決めていない** | §3に理由を記載 |

**「載せない」ものは請求に出ない＝プレイヤーには安く見える**。これは正直さの問題なので、§3をゲーム内の図鑑にも反映する（「このゲームで数えていない料金」の項）。

### 計測点が無い料金の扱い（重要）

コストは `usage_basis` の**完全一致**で明細を拾うため、シムに計測点が無い計測元を書くと**エラーにならず0円になる**。これを防ぐため `Catalog::validate()` が非対応の組み合わせを拒否する（→ docs/06 の対応表）。したがって:

- **近似で載せたい料金は、先に計測点を作る**。例: ALBのLCUを載せるために `LoadBalancer` の `Received` 計測点を追加した（2026-07-30）
- 計測点を作れない（＝量が存在しない）料金は「延期」か「v1除外」にする。**近似のために架空の量をでっち上げない**

---

## 2. 共通の前提

| 項目 | 値 |
|---|---|
| リージョン | **東京 `ap-northeast-1`**（`location` = "Asia Pacific (Tokyo)"）。他リージョンは `Region.price_factor` で近似 |
| 課金形態 | **オンデマンド**のみ（リザーブド/Savings Plans/Spotは扱わない） |
| OS / エンジン | EC2 = Linux・共有テナンシー・事前インストールSWなし ／ RDS = PostgreSQL・**Single-AZ** |
| 無料枠 | **適用しない**（`free_tier` は未実装。docs/06のTODO）。無料枠込みだと「1本目のミッションは全部0円」になり学びにならないため |
| 通貨 | USD（`pricePerUnit.USD` のまま。円換算はしない） |

---

## 3. サービスごとの扱い

凡例: 🟢実額 / 🟡近似 / ⏳延期 / ⬜v1除外

### alb — Application Load Balancer（Role: LoadBalancer）

出典: Pricing API `AWSELB` / 東京 ・ LCUの定義は [ELB料金ページ](https://aws.amazon.com/elasticloadbalancing/pricing/)

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| `LoadBalancerUsage` (Application) | Hrs | 🟢実額 | `UptimeHours` / `UnitUptime` | 東京 $0.0243/h |
| `LCUUsage` (Application) | LCU-Hrs | 🟡**近似** | `PerRequest` / `Received` | 東京 $0.008/LCU-h。下記の換算。`component_id` = `lcu`（時間額の `uptime` と別行になる） |
| Outposts / TS / CLB / NLB / GWLB の各Usage | — | ⬜v1除外 | — | 別プロダクト。本作はALBのみ扱う |

**LCUの近似（`fidelity = Approximate`・`note` 必須）**

LCUは**4つの次元の最大値**で課金される（公式）:

| 次元 | 1 LCU あたり |
|---|---|
| 新規接続 | 25 接続/秒 |
| アクティブ接続 | 3,000 接続/分（mTLS時は1,500） |
| 処理バイト | 1 GB/時（EC2・コンテナ・IP宛。Lambda宛は0.4 GB/時） |
| ルール評価 | 1,000 評価/秒（先頭10ルールは無料） |

v1のシムが持つのは**リクエスト量だけ**なので、**新規接続の次元のみ**で近似する:

```
1 LCU時間 = 25接続/秒 × 3600秒 = 90,000リクエスト（1リクエスト=1新規接続と仮定）
→ rate_usd = 0.008, quantity_per_rate = 90000, usage_basis = Received
```

- **どちらに寄るか**: keep-alive（接続の再利用）を考慮しないので**実際より高く出る**。逆に、処理バイト次元が支配的なワークロード（大きなレスポンス）では**実際より安く出る**
- 処理バイト次元は**Dα0-4のネット軸**が入ったら再検討する（そのときLCU = max(接続近似, バイト近似) にできる）
- ルール評価次元は本作にルールの概念が無いため扱わない（実物も10ルールまでは無料）

### ec2 — Amazon EC2（Role: Compute）

出典: Pricing API `AmazonEC2` / 東京 / Linux / Shared / preInstalledSw=NA / capacitystatus=Used

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| インスタンス時間（オンデマンド） | Hrs | 🟢実額 | `UptimeHours` / `UnitUptime` | variantごと（t3.micro / t3.small / t3.medium / c5.large / m5.large） |
| EBSボリューム（gp3等） | GB-Mo | ⬜v1除外 | — | **保存量という状態量をシムが持たない**。`StorageGbMonth` はスキーマ予約のまま |
| EBS IOPS / スループット | IOPS-Mo 等 | ⬜v1除外 | — | 同上。gp3の無料枠内（3,000 IOPS）に収まる前提 |
| データ転送OUT（インターネット） | GB | 🟡**近似（実装済 Dα0-4）** | `DataTransferOut` / `AxisConsumption(Net)` | $0.114/GB（Tier1）。`pt_to_unit=0.00002`（ネット1pt=20KB） |
| Elastic IP / NATゲートウェイ等 | — | ⬜v1除外 | — | 本作にネットワーク構成要素が無い |

> **`capacity_rps` / `base_latency_ms` に一次資料は無い**（2026-08-05・5種類へ拡張したときの注記）。
> AWSは `capacity_rps` に相当する値を**公開していない**ので、これは**こちらのモデリング判断**であって
> **実測ではない**。根拠にできるのは vCPU/メモリの差と「**t3系はバースト、m5/c5は持続性能**」の2つだけ。
>
> | variant | vCPU / メモリ | ファミリー | `capacity_rps` | `base_latency_ms` |
> |---|---|---|---|---|
> | t3.micro | 2 / 1 GiB | General purpose | 100 | 20 |
> | t3.small | 2 / 2 GiB | General purpose | 220 | 18 |
> | t3.medium | 2 / 4 GiB | General purpose | 400 | 16 |
> | m5.large | 2 / 8 GiB | General purpose | 650 | 14 |
> | c5.large | 2 / 4 GiB | **Compute optimized** | 700 | 12 |
>
> `c5.large` を `m5.large` より速く・低レイテンシにしたのは**コンピュート最適化だから**で、
> `m5.large` はメモリが倍あるぶん汎用寄り、という並びにしてある。
> ⚠️ **CPUクレジットの枯渇はモデル化していない**——t3系の持続性能は本来クレジット次第なので、
> ここの t3 の値は「**クレジットが尽きない**」前提のものである。

### asg — EC2 Auto Scaling（Role: Compute）

出典: [Auto Scaling 料金ページ](https://aws.amazon.com/autoscaling/pricing/)

| ディメンション | 扱い | 備考 |
|---|---|---|
| **Auto Scaling 自体** | 🟢**実額（＝無料）** | 公式明記: 「There is no additional charge for AWS Auto Scaling」。**課金はEC2インスタンス時間のみ** |
| データ転送OUT（インターネット） | 🟡**近似（実装済 Dα0-4）** | $0.114/GB（Tier1）。**EC2と同一の扱い**——片方だけ転送料が無いとM5の選択肢比較が歪む |
| CloudWatch 監視料 | ⬜v1除外 | 本作に監視サービスが無い |

- ユニット数×インスタンス時間で課金されるのは、シムの `elastic` が `units_for()` を `UnitUptime` に渡しているので**そのまま実額**になる
- 「オートスケール自体は無料で、増えたインスタンス代だけ払う」という事実は**図鑑の教材**にする（M5の題材）

### fargate — AWS Fargate（Role: Compute）

出典: [Fargate 料金ページ](https://aws.amazon.com/fargate/pricing/) ・ Pricing API `AmazonECS` / 東京 / Linux / X86

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| vCPU | vCPU-Hrs | 🟢実額 | `UptimeHours` / `UnitUptime` | **タスクサイズが固定なので時間額に畳める**（下記） |
| メモリ | GB-Hrs | 🟢実額 | `UptimeHours` / `UnitUptime` | 同上。**明細は2件に分ける** |
| エフェメラルストレージ（20GB超過分） | GB-Hrs | ⬜v1除外 | — | 既定20GBに収まる前提。保存量の状態を持たない |
| データ転送OUT（インターネット） | GB | 🟡**近似（実装済 Dα0-4）** | `DataTransferOut` / `AxisConsumption(Net)` | 公式に「You are billed at standard AWS data transfer rates.」と明記。EC2/ASGと同一の扱い |
| パブリックIPv4アドレス | 時間 | ⬜v1除外 | — | 本作にIPアドレスの概念が無い（公式の「Additional Charges」に記載あり） |

- **明細を2件に分ける理由**: 1件の時間額に合算しても金額は同じだが、「Fargateは**vCPUとメモリを別々に**課金する」という構造が請求から読み取れなくなる。忠実性ポリシー（構造=意味論に準拠）を優先して2件にする。
**`component_id` は `vcpu` / `memory`**——2件とも `UptimeHours` なので、これが無いと内訳で合算され画面で区別できず、出典IDも衝突する（2026-07-30レビュー指摘で追加）
- variant が `task-0.5vcpu`（vCPU=0.5・メモリ=1GB 等）のようにサイズを固定しているので、`rate_usd` は「**1タスク時間あたりの金額**」＝ 単価 × そのサイズ に換算して入れる（fidelity は `Exact`。サイズが確定しているため近似ではない）
- 課金は秒単位・1分最低（公式）。1tick=1分なので**tick粒度と実物の最低課金単位が一致**する

### lambda — AWS Lambda（Role: Serverless）

出典: [Lambda 料金ページ](https://aws.amazon.com/lambda/pricing/) ・ Pricing API `AWSLambda` / 東京

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| リクエスト | 1M requests | 🟢実額 | `PerRequest` / `Served` | $0.20/1M（グローバル一律） |
| Duration | GB-秒 | 🟡**近似（Dα0-4で軸ベースへ置換）** | `ComputeDuration` / `AxisConsumption(Cpu)` | 下記の換算。**Lambdaの請求はここが支配的**なので落とせない |
| 非同期イベント（256KB超のチャンク） | request | ⬜v1除外 | — | ペイロードサイズを持たない |
| Managed Instances / SnapStart / プロビジョニング済み同時実行 | — | ⬜v1除外 | — | 本作が扱う実行モデルではない |

**Durationの近似（`fidelity = Approximate`・`note` 必須）**

軸（シムv3）が入るまで実行時間の実測量が無いため、**variantの `base_latency_ms` を実行時間の代理**として使う:

```
1リクエストあたりGB秒 = (メモリGB) × (base_latency_ms / 1000)
→ quantity_per_rate = 1 / それ, rate_usd = GB秒あたり単価, usage_basis = Served
```

- **メーターは `ComputeDuration`・計測元は `Served`** にする。「何で課金するか（実行時間）」と「何を数えたか（処理成功数から近似）」は別の軸なので、メーター名は正しいまま近似できる
- **どちらに寄るか**: `base_latency_ms` は無負荷時のホップレイテンシで、実際の実行時間より短いことが多い（＝**実際より安く出る**）。混雑時の遅延も反映しない
- **Dα0-4でCPU軸の消費量ベース（`AxisConsumption(Cpu)`）へ差し替える**。そのとき `pt_to_unit` を使う。
  ただし**`fidelity` は Approximate のまま**——`pt_to_unit` はゲーム用に桁を合わせた換算係数で、実課金ディメンションへの1:1対応にはならない。変わるのは**近似の根拠**（base_latency代理 → 軸消費）で、精度は上がるが「実額」にはならない

### sqs — Amazon SQS（Role: Queue）

出典: [SQS 料金ページ](https://aws.amazon.com/sqs/pricing/) ・ Pricing API `AWSQueueService` / 東京

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| リクエスト（全アクション） | request | 🟡**近似** | `PerRequest` / `Enqueued` | 下記。**実物は1メッセージで3リクエスト以上** |
| ペイロード64KB超のチャンク | request | ⬜v1除外 | — | メッセージサイズを持たない |
| KMS / 拡張クライアント用S3 | — | ⬜v1除外 | — | 暗号化・大容量ペイロードを扱わない |

**近似の内容（`fidelity = Approximate`・`note` 必須）**

公式に「**すべてのSQSアクションが1リクエスト**」（send / receive / delete / 可視性タイムアウト操作）。v1のシムは**投入量（Enqueued）だけ**を計測しており、消費側の receive / delete を数えていない。

- 1メッセージのライフサイクルを **send + receive + delete = 3リクエスト**として `quantity_per_rate` を 1/3 にし、3アクション分を織り込む
- **どちらに寄るか**: ロングポーリングで空受信が発生すると実際はさらに増える（＝**実際より安く出る**）。バッチ送信（最大10メッセージ/リクエスト）を使う実装では逆に高く出る
- 計測点を増やして receive / delete を個別に数える案は採らない。**キューの消費は「ドレイン」という別の抽象で表現しており、アクション回数という概念がない**ため

### s3 — Amazon S3 Standard（Role: Storage）

出典: [S3 料金ページ](https://aws.amazon.com/s3/pricing/) ・ Pricing API `AmazonS3` / 東京 / storageClass=General Purpose

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| GETリクエスト | 1,000 requests | 🟢実額 | `PerRequest` / **`OriginRequest`** | **キャッシュミスがオリジンへ到達した量**＝GET |
| ストレージ | GB-Mo | ⬜v1除外 | — | 保存量という状態量が無い。`StorageGbMonth` はスキーマ予約のまま |
| PUT / COPY / POST / LISTリクエスト | 1,000 requests | ⬜v1除外 | — | 書き込み・一覧の経路をモデル化していない |
| DELETE | — | 🟢実額（＝無料） | — | 公式に課金なし |
| データ転送OUT（インターネット） | GB | ⬜**v1除外（かつ実物も0円）** | — | **CloudFront経由のオリジン取得は無料**（公式: "Origin fetches from AWS sources (S3, EC2, etc.) incur no charges"）。本作の経路は必ずCloudFront経由なので実物でも発生しない。**図鑑の教材**にする |

### cloudfront — Amazon CloudFront（Role: Cache・scope: Global）

出典: [CloudFront 従量課金ページ](https://aws.amazon.com/cloudfront/pricing/pay-as-you-go/) ・ Pricing API `AmazonCloudFront`

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| HTTP/HTTPSリクエスト | 10,000 requests | 🟢実額 | `PerRequest` / `Received` | **エッジ受信＝ヒット+ミス**。ヒット率に関係なく全部課金される（教材） |
| データ転送OUT（インターネット） | GB | 🟡**近似（実装済 Dα0-4）** | `DataTransferOut` / `AxisConsumption(Net)` | $0.114/GB（Tier1・日本エッジ）。`pt_to_unit=0.0001`（ネット1pt=100KB）。**実請求の最大要素**なので、この仮定がCDNの経済を支配する |
| オリジンへの転送（POST/PUT） | GB | ⬜v1除外 | — | 書き込み経路が無い |
| CloudFront Functions / Lambda@Edge / 無効化 / FLE / リアルタイムログ / KeyValueStore | — | ⬜v1除外 | — | 本作に該当機能が無い |

> ⚠️ **料金体系の変更に注意（2026-07-30確認）**: CloudFrontには**フラットレートプラン**（月額$0〜$1,000）が導入されている。**本作は従量課金（pay-as-you-go）を採用する**——箱庭の規模に応じてコストが動くことがゲームの中核であり、月額固定では学びにならないため。プラン制の存在自体は図鑑で触れる

### rds — Amazon RDS for PostgreSQL（Role: Database）

出典: [RDS PostgreSQL 料金ページ](https://aws.amazon.com/rds/postgresql/pricing/) ・ Pricing API `AmazonRDS` / 東京 / PostgreSQL / Single-AZ

| ディメンション | 単位 | 扱い | メーター / 計測元 | 備考 |
|---|---|---|---|---|
| DBインスタンス時間 | Hrs | 🟢実額 | `UptimeHours` / `UnitUptime` | db.t3.small・Single-AZ |
| 汎用SSDストレージ（gp2/gp3） | GB-Mo | ⬜v1除外 | — | 保存量の状態が無い |
| バックアップストレージ | GB-Mo | ⬜v1除外 | — | 同上。バックアップの概念も無い |
| プロビジョンドIOPS（io1/io2） | IOPS-Mo | ⬜**v1除外（かつ発生しない）** | — | **v1のvariantは汎用SSD前提なのでIOPS課金は元々発生しない**。`ProvisionedUnits` はスキーマ予約のまま |
| データ転送（インターネット） | GB | ⏳延期（Dα0-4） | `DataTransferOut` | DBを直接公開する構成は作らないので実質0になる見込み |

> **「RDSのI/O課金」について**: レビューで挙がった論点だが、**汎用SSD（gp3）ではIOPSとスループットが一定量まで料金に含まれる**ため、本作の構成（db.t3.small + 汎用SSD）では I/O 単体の課金は発生しない。したがって計測点の追加は不要。io1/io2 の variant を将来足すときに再検討する

---

## 4. 実測値の出典（★優先-2で記入）

`PricingComponent.source_ref` は **URLではなく安定ID**を持ち、そのIDの見出しがここに1つ対応する。

- ID規則: **`<provider>-<service>-<variant>-<component_id>`**（`.`・`_` は除去。`t3.micro` → `t3micro`）。組み立ては `sim_core::source_ref_for()` 1本で、`Catalog::validate()` が形式一致を検査する
- **メーターではなく `component_id` を使う**理由: Fargateは vCPU時間 と メモリGB時間 が**どちらも `UptimeHours`** なので、メーター単位ではIDが衝突する（2026-07-30レビュー指摘）
- 参照形式: `catalog-provenance.md#aws-ec2-t3micro-uptime`
- 検証: `sim_core::Catalog::validate()` が**形式**を検査し、`game_app::content` が起動時に**このファイルに同IDの見出しが在るか**を検査する（sim_coreはファイルを読まない＝アセットの場所を知らない純粋な層に保つ）

各エントリの必須項目:

| 項目 | 例 |
|---|---|
| 取得日時（UTC） | `2026-07-30T00:41:00Z` |
| service code | `AmazonEC2` |
| 適用した全filters | `instanceType=t3.micro, location=Asia Pacific (Tokyo), operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU / rate code | `XXXXXXXX.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | `0.0136 USD / Hrs` |
| effective date | レスポンスの `effectiveDate` |
| 前提 | 東京・Linux・オンデマンド・Single-AZ 等 |

> 参照: [GetProducts API](https://docs.aws.amazon.com/aws-cost-management/latest/APIReference/API_pricing_GetProducts.html)

### 出典エントリ（★優先-2で記入・2026-07-30）
すべて **AWS Pricing API `GetProducts`**（`aws-vault exec default` 経由・読み取り専用）で取得。
取得日時はまとめて記載する（同一セッションで連続取得したため）: **取得日時（UTC）= 2026-07-30T01:20:00Z**

> **段階単価（Tier）について**: Lambda duration と SQS リクエストには使用量に応じた段階単価がある。
> v1のシムは**月間使用量という概念を持たない**ので、いずれも**Tier-1（最も高い段）のみ**を採用している。
> 大量トラフィックのミッションでは実際より高く出る。

## aws-alb-default-uptime
| 項目 | 値 |
|---|---|
| service code | `AWSELB` |
| 適用した全filters | `location=Asia Pacific (Tokyo), operation=LoadBalancing:Application（usagetype=APN1-LoadBalancerUsage を選択）` |
| SKU | `98ZU8QNDMR4AS8FJ` |
| rate code | `98ZU8QNDMR4AS8FJ.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0243 USD / Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 東京・オンデマンド。Application LoadBalancer-hour（部分時間も1時間として課金）。CLB/NLB/GWLB・Outposts・TS は別usagetypeなので除外 |
| 参照 | https://aws.amazon.com/elasticloadbalancing/pricing/ |

## aws-alb-default-lcu
| 項目 | 値 |
|---|---|
| service code | `AWSELB` |
| 適用した全filters | `location=Asia Pacific (Tokyo), operation=LoadBalancing:Application（usagetype=APN1-LCUUsage を選択）` |
| SKU | `F2UQT6CZGM7BTWS8` |
| rate code | `F2UQT6CZGM7BTWS8.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.008 USD / LCU-Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 東京・オンデマンド。**近似**: 新規接続次元のみを採用し 1 LCU時間 = 25接続/秒 × 3600秒 = 90,000リクエストとして quantity_per_rate に入れる（→ §3 alb） |
| 参照 | https://aws.amazon.com/elasticloadbalancing/pricing/ |
| 補足 | LCUの4次元の定義（新規接続25/s・アクティブ接続3,000/min・処理バイト1GB/h・ルール評価1,000/s の最大値）は料金ページから。Pricing APIは単価と単位しか返さない |

## aws-ec2-t3micro-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonEC2` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=t3.micro, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | `DAPC5MD4ZQN9K67N` |
| rate code | `DAPC5MD4ZQN9K67N.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0136 USD / Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 東京・Linux・オンデマンド・共有テナンシー。EBS/データ転送/EIPは別ディメンションでv1除外（→ §3 ec2） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-t3small-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonEC2` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=t3.small, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | `7MJR4RD25PP93ENY` |
| rate code | `7MJR4RD25PP93ENY.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0272 USD / Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 同上 |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-t3medium-uptime
| 項目 | 値 |
|---|---|
| 取得日 | **2026-08-05**（上の一括取得とは別セッション。API・リージョンエンドポイントは同じ） |
| service code | `AmazonEC2`（`GetProducts`・エンドポイントは `us-east-1`） |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=t3.medium, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | **未記録**（取得時に控えていない。上のfiltersで `GetProducts` を叩けば同じ商品に当たる） |
| rate code | **未記録**（同上。オンデマンドのterm codeは全SKU共通で `JRTCKXETXF`） |
| 価格・単位 | **0.0544 USD / Hrs**（**オンデマンド**） |
| effective date | **未記録**（同上。同時に引き直した t3.micro=0.0136 / t3.small=0.0272 は既存エントリと一致した） |
| 前提・注記 | 東京・Linux・オンデマンド・共有テナンシー。EBS/データ転送/EIPは別ディメンションでv1除外（→ §3 ec2）。**2 vCPU / 4 GiB・General purpose**。`capacity_rps` / `base_latency_ms` は**この出典に無い**（→ §3 ec2 の注記） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-c5large-uptime
| 項目 | 値 |
|---|---|
| 取得日 | **2026-08-05** |
| service code | `AmazonEC2`（`GetProducts`・エンドポイントは `us-east-1`） |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=c5.large, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | **未記録**（t3.medium と同じ理由） |
| rate code | **未記録**（同上） |
| 価格・単位 | **0.107 USD / Hrs**（**オンデマンド**） |
| effective date | **未記録**（同上） |
| 前提・注記 | 同上。**2 vCPU / 4 GiB・Compute optimized**——vCPU/メモリは t3.medium と同じで、違うのは**ファミリー**だけ。`capacity_rps` / `base_latency_ms` は**この出典に無い**（→ §3 ec2 の注記） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-m5large-uptime
| 項目 | 値 |
|---|---|
| 取得日 | **2026-08-05** |
| service code | `AmazonEC2`（`GetProducts`・エンドポイントは `us-east-1`） |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=m5.large, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | **未記録**（t3.medium と同じ理由） |
| rate code | **未記録**（同上） |
| 価格・単位 | **0.124 USD / Hrs**（**オンデマンド**） |
| effective date | **未記録**（同上） |
| 前提・注記 | 同上。**2 vCPU / 8 GiB・General purpose**。`capacity_rps` / `base_latency_ms` は**この出典に無い**（→ §3 ec2 の注記） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-asg-t3micro-x16-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonEC2` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=t3.micro, operatingSystem=Linux, tenancy=Shared, preInstalledSw=NA, capacitystatus=Used` |
| SKU | `DAPC5MD4ZQN9K67N` |
| rate code | `DAPC5MD4ZQN9K67N.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0136 USD / Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | **Auto Scaling自体は無料**なので単価はEC2 t3.microと同一のSKUを参照する（1ユニットあたり）。これが「ASGは無料でインスタンス代だけ」という教材の根拠 |
| 参照 | https://aws.amazon.com/autoscaling/pricing/ |
| 補足 | 「There is no additional charge for AWS Auto Scaling」（Auto Scaling料金ページ） |

## aws-fargate-task-05vcpu-vcpu
| 項目 | 値 |
|---|---|
| service code | `AmazonECS` |
| 適用した全filters | `usagetype=APN1-Fargate-vCPU-Hours:perCPU` |
| SKU | `KBQ3Q6DY9J327G8N` |
| rate code | `KBQ3Q6DY9J327G8N.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.05056 USD / hours（1 vCPUあたり）** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 東京・Linux/X86・オンデマンド。**カタログには 0.5 vCPU 分に換算した 0.02528 を入れる**（タスクサイズ固定なので Exact） |
| 参照 | https://aws.amazon.com/fargate/pricing/ |

## aws-fargate-task-05vcpu-memory
| 項目 | 値 |
|---|---|
| service code | `AmazonECS` |
| 適用した全filters | `usagetype=APN1-Fargate-GB-Hours` |
| SKU | `JQEE6EF5FAF2AESH` |
| rate code | `JQEE6EF5FAF2AESH.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.00553 USD / hours（1 GBあたり）** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 同上。タスクは 1 GB なので換算後も 0.00553。**vCPUと別明細**にしてあるのは請求の構造を残すため（→ §3 fargate） |
| 参照 | https://aws.amazon.com/fargate/pricing/ |

## aws-lambda-mem-128-requests
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Requests` |
| SKU | `3BE8DYKG4FYSZGDW` |
| rate code | `3BE8DYKG4FYSZGDW.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000002 USD / Request（=$0.20/100万）** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | 無料枠（月100万リクエスト）は適用しない（→ §2） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## lambda-cold-start-representative-values（**価格ではない**）

> **価格の出典エントリ（`## aws-...`）ではない**ので、SKU / rate code / effective date は持たない——
> これは**レイテンシの代表値**で、Price List API から引く種類の数ではない。
> 価格の出典が満たすべき項目は `tests/provenance.rs` が `aws-` 見出しに対して検査している。

| variant | `cold_start_ms` | 根拠 |
|---|---|---|
| `lambda/mem-128` | 250 | **代表値**（実測ではない）。実物のコールドスタートはランタイム・パッケージサイズ・VPC構成で大きく変わる |
| `lambda/mem-1024` | 180 | 同上。メモリが大きいほど初期化が速い傾向を刻みとして表す |
| `lambda/mem-128-arm64` | 250 | **x86_64 と同値に据え置き**（docs/22 §4.2 決定5）——arm64 の性能差はワークロード次第で**一次資料に数値が無い**。推測で差を付けない |
| `lambda/mem-1024-arm64` | 180 | 同上 |

**`base_latency_ms` に足さない**（docs/21 §2.2）——足すとスロット需要（`rps × duration`）まで
太り、並行実行の上限の意味が変わる。**Provisioned から溢れた到着にだけ**乗せる。
画面でも「**追加レイテンシが発生しうる到着**」と説明し、
**実測のコールドスタート回数のように見せない**。

> **Provisioned の単価は未収録**（2026-08-03）——`ProvisionedUptime` の軸と
> シムの計上経路は入れたが、**SKU / rate code / effective date を取れなかったので
> 出荷カタログには載せていない**。数を作って載せると、この出典の作法が意味を失う。

## aws-lambda-mem-128-ephemeral-storage
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Storage-Duration` |
| SKU | `E7BUD4C7BEJ3ED26` |
| rate code | `E7BUD4C7BEJ3ED26.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000000370 USD / GB-Seconds** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | `aws pricing get-products --service-code AWSLambda`（2026-08-04取得。usagetype `APN1-Lambda-Storage-GB-Second`） |
| 前提・注記 | 実物の説明は「Invocation duration weighted by ephemeral storage assigned to function, measured in GB-s」。**512MBまでは追加課金なし**——シムは超過ぶんだけを GB秒 に換算する（docs/22 §2.3） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-ephemeral-storage
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Storage-Duration` |
| SKU | `E7BUD4C7BEJ3ED26` |
| rate code | `E7BUD4C7BEJ3ED26.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000000370 USD / GB-Seconds** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（**`/tmp` の単価はメモリ設定に依らず同一**——同じSKUを両variantが参照する） |
| 前提・注記 | 同上 |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-128-duration
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Duration（**Tier-1** の rate code を選択）` |
| SKU | `FSYUV9NMNDEXRJ5H` |
| rate code | `FSYUV9NMNDEXRJ5H.JRTCKXETXF.CUKFZ388N3` |
| 価格・単位 | **0.0000166667 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（Tier-2=$0.000015・Tier-3=$0.0000133334）。v1は使用量の段階を持たないので**Tier-1のみ**採用。**近似**: 1リクエストあたり 0.125GB × 0.045秒 = 0.005625 GB秒 として quantity_per_rate=177.78（→ §3 lambda） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-requests
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Requests` |
| SKU | `3BE8DYKG4FYSZGDW` |
| rate code | `3BE8DYKG4FYSZGDW.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000002 USD / Request** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | リクエスト単価はメモリサイズに依らない（mem-128と同一SKU） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-duration
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Duration（Tier-1）` |
| SKU | `FSYUV9NMNDEXRJ5H` |
| rate code | `FSYUV9NMNDEXRJ5H.JRTCKXETXF.CUKFZ388N3` |
| 価格・単位 | **0.0000166667 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | **近似**: 1.0GB × 0.015秒 = 0.015 GB秒/リクエスト → quantity_per_rate=66.67 |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-sqs-standard-requests
| 項目 | 値 |
|---|---|
| service code | `AWSQueueService` |
| 適用した全filters | `location=Asia Pacific (Tokyo), queueType=Standard（**Tier1** の rate code を選択）` |
| SKU | `5Q2SBURHPCGERHBD` |
| rate code | `5Q2SBURHPCGERHBD.JRTCKXETXF.VXGXCWQKTY` |
| 価格・単位 | **0.0000004 USD / Requests（=$0.40/100万）** |
| effective date | `2025-08-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（Tier2=$0.35/100万・Tier3=$0.32/100万）→ Tier1のみ採用。**近似**: 1メッセージ=send+receive+delete の3リクエストとして quantity_per_rate=1/3（→ §3 sqs） |
| 参照 | https://aws.amazon.com/sqs/pricing/ |

## aws-s3-standard-get-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonS3` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=S3-API-Tier2（GET等）` |
| SKU | `9C7873KU3ZQBD6BJ` |
| rate code | `9C7873KU3ZQBD6BJ.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.00000037 USD / Requests（=$0.0037/1万）** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | S3 Standard。**時間額は存在しない**（旧カタログの$0.01/hは実在しない料金だった）。保存量・PUT/LISTはv1除外（→ §3 s3） |
| 参照 | https://aws.amazon.com/s3/pricing/ |

## aws-cloudfront-basic-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonCloudFront` |
| 適用した全filters | `usagetype=JP-Requests-Tier2-HTTPS（**エッジロケーションが日本**のリクエスト）` |
| SKU | `EJZT492VM8J2VQTQ` |
| rate code | `EJZT492VM8J2VQTQ.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000012 USD / Requests（=$0.012/1万）** |
| effective date | `2025-04-01T00:00:00Z` |
| 前提・注記 | **HTTPS**を採用（HTTP=JP-Requests-Tier1は$0.009/1万）。CloudFrontはリージョンではなく**エッジロケーション**で価格が決まる。データ転送OUTはDα0-4へ延期・**時間額は存在しない**（→ §3 cloudfront） |
| 参照 | https://aws.amazon.com/cloudfront/pricing/pay-as-you-go/ |

## aws-cloudfront-tuned-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonCloudFront` |
| 適用した全filters | `usagetype=JP-Requests-Tier2-HTTPS` |
| SKU | `EJZT492VM8J2VQTQ` |
| rate code | `EJZT492VM8J2VQTQ.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000012 USD / Requests** |
| effective date | `2025-04-01T00:00:00Z` |
| 前提・注記 | **basicと同一SKU**——実物にキャッシュ設定のグレード課金は無い（下記の注意を参照） |
| 参照 | https://aws.amazon.com/cloudfront/pricing/pay-as-you-go/ |

## aws-rds-dbt3small-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonRDS` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=db.t3.small, databaseEngine=PostgreSQL, deploymentOption=Single-AZ` |
| SKU | `24MEJ248Y7KG2TF6` |
| rate code | `24MEJ248Y7KG2TF6.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.056 USD / Hrs** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | **docs/06 に記録していた $0.052 は誤り**（2026-07-30に再計測して訂正）。ストレージ・バックアップはv1除外、汎用SSDではI/O課金は発生しない（→ §3 rds） |
| 参照 | https://aws.amazon.com/rds/postgresql/pricing/ |

## aws-cloudfront-basic-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AmazonCloudFront` |
| 適用した全filters | `usagetype=JP-DataTransfer-Out-Bytes（beginRange=0 の段を選択）` |
| SKU | `CME9BRJSS2F5PBYE` |
| rate code | `CME9BRJSS2F5PBYE.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2025-04-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089→$0.086→$0.084→$0.080→$0.070→$0.060/GB）→ **Tier1のみ**採用。**近似**: バイト量はネット軸の消費量から算出し、`pt_to_unit = 0.0001`（ネット1pt = 100KB）。既定ワークロード(net:1.0)なら1リクエストのレスポンスが100KB相当。**この1つの仮定がCDNの請求を支配する**（→ §5の論点）。CloudFrontはリージョンではなく**エッジロケーション**で価格が決まる（`JP-` = 日本） |
| 参照 | https://aws.amazon.com/cloudfront/pricing/pay-as-you-go/ |

## aws-cloudfront-tuned-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AmazonCloudFront` |
| 適用した全filters | `usagetype=JP-DataTransfer-Out-Bytes（beginRange=0 の段を選択）` |
| SKU | `CME9BRJSS2F5PBYE` |
| rate code | `CME9BRJSS2F5PBYE.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2025-04-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089→$0.086→$0.084→$0.080→$0.070→$0.060/GB）→ **Tier1のみ**採用。**近似**: バイト量はネット軸の消費量から算出し、`pt_to_unit = 0.0001`（ネット1pt = 100KB）。既定ワークロード(net:1.0)なら1リクエストのレスポンスが100KB相当。**この1つの仮定がCDNの請求を支配する**（→ §5の論点）。CloudFrontはリージョンではなく**エッジロケーション**で価格が決まる（`JP-` = 日本）。**basicと同一SKU**（キャッシュ設定のグレードで転送単価は変わらない） |
| 参照 | https://aws.amazon.com/cloudfront/pricing/pay-as-you-go/ |

## aws-ec2-t3micro-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089以降）→ **Tier1のみ**採用。**近似**: `pt_to_unit = 0.00002`（ネット1pt = 20KB）で動的APIレスポンスを想定（静的配信のCloudFrontより小さい）。サービスコードは `AmazonEC2` ではなく **`AWSDataTransfer`**（転送は別サービスとして課金される） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |
| 補足 | t3.micro / t3.small で同一SKU（転送単価はインスタンスタイプに依らない） |

## aws-ec2-t3small-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089以降）→ **Tier1のみ**採用。**近似**: `pt_to_unit = 0.00002`（ネット1pt = 20KB）で動的APIレスポンスを想定（静的配信のCloudFrontより小さい）。サービスコードは `AmazonEC2` ではなく **`AWSDataTransfer`**（転送は別サービスとして課金される） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |
| 補足 | t3.micro / t3.small で同一SKU（転送単価はインスタンスタイプに依らない） |

## aws-ec2-t3medium-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **`aws-ec2-t3micro-transfer-out` と同一の根拠**——転送単価はインスタンスタイプに依らないので、SKU・rate code・段階単価・`pt_to_unit = 0.00002`（ネット1pt = 20KB）まで全部そちらと同じ。**Tier1のみ**採用。サービスコードは `AmazonEC2` ではなく **`AWSDataTransfer`** |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-c5large-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **`aws-ec2-t3micro-transfer-out` と同一の根拠**（同上） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-ec2-m5large-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **`aws-ec2-t3micro-transfer-out` と同一の根拠**（同上） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ |

## aws-asg-t3micro-x16-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089以降）→ **Tier1のみ**採用。**近似**: `pt_to_unit = 0.00002`（ネット1pt = 20KB）で動的APIレスポンスを想定。サービスコードは **`AWSDataTransfer`**（転送は別サービスとして課金される）。**EC2と同一SKU・同一の扱い**——同じRole(Compute)で同様にレスポンスを返すのに片方だけ転送料が無いと、M5のEC2/ASG/Fargate比較が歪む（2026-07-30レビュー指摘） |
| 参照 | https://aws.amazon.com/ec2/pricing/on-demand/ （ASG自体は無料なので転送もEC2と同じ扱い） |

## aws-fargate-task-05vcpu-transfer-out
| 項目 | 値 |
|---|---|
| service code | `AWSDataTransfer` |
| 適用した全filters | `fromLocation=Asia Pacific (Tokyo), transferType=AWS Outbound, usagetype=APN1-DataTransfer-Out-Bytes（beginRange=0）` |
| SKU | `9ESU2G5WSY6FMZR3` |
| rate code | `9ESU2G5WSY6FMZR3.JRTCKXETXF.Q3Z75P77EN` |
| 価格・単位 | **0.114 USD / GB（最初の10TB/月）** |
| effective date | `2026-06-01T00:00:00Z` |
| 前提・注記 | **段階単価あり**（10TB超で$0.089以降）→ **Tier1のみ**採用。**近似**: `pt_to_unit = 0.00002`（ネット1pt = 20KB）で動的APIレスポンスを想定。サービスコードは **`AWSDataTransfer`**（転送は別サービスとして課金される）。**EC2と同一SKU・同一の扱い**——同じRole(Compute)で同様にレスポンスを返すのに片方だけ転送料が無いと、M5のEC2/ASG/Fargate比較が歪む（2026-07-30レビュー指摘） |
| 参照 | https://aws.amazon.com/fargate/pricing/ ——公式に「You are billed at standard AWS data transfer rates.」と明記 |

---

## 5. 実額化で判明した設計上の論点（★優先-2・要判断）

実額へ差し替えた結果、**ゲームの経済が変わった**。値そのものは出典どおりなので、対処はミッション設計側で行う。

| 論点 | 内容 | 扱い |
|---|---|---|
| **CloudFrontのgradeが無料になった** | 旧カタログは basic $0.02/h・tuned $0.06/h で「良いキャッシュは高い」としていたが、**実物にキャッシュ設定のグレード課金は無い**（TTL・キャッシュポリシーの違いは無料）。実額では tuned が basic と同単価で hit_ratio だけ高い＝**完全な上位互換**になり、選択がパズルでなくなる | **Dα1のバランス調整で対処**。案: ①tunedへの変更に変更回数を使わせる（設定変更のコスト）②hit_ratioをミッション側の与件にする ③capacity差だけで差別化。※`capacity_rps` の basic 5000/tuned 8000 という差も実物には無い近似 |
| **コストが予算の制約として弱くなった** | 計算リソースが実額では非常に安いため、想定解と過剰投入の差が M1 で$3.18→$3.83（20%）しかない。予算を1.3倍に置いても「無駄な増設」を弾けない | **Dα1**。案: 予算を想定解+10%程度まで詰める / 期間を延ばして固定費の比重を上げる / 予算以外の制約（変更回数・レイテンシ）を主軸にする |
| **M3だけコストが4倍に増えた** | CloudFrontのリクエスト単価が実額では12倍（$0.0001/1k→$0.0012/1k）。時間額が消えた一方で従量が支配的になり $63.8。予算を$15→$75へ引き上げた | 対処済み（値の再調整）。**「CDNは転送とリクエストで課金される」という学びが強く出る**ので教材としては良い方向 |
| **転送料がコストの主役になった（Dα0-4）** | ネット軸ベースの `DataTransferOut` を載せた結果、全ミッションのコストが**2.2〜9.5倍**に。M3（CDN）は $63.8 → **$603.2** で、転送がリクエスト課金の約9倍。M1でもEC2の転送料が時間額を上回る | 予算は再調整済み（M1 $5→$25 / M2 $3→$16 / M3 $75→$700 / M4 $6→$14 / M5 $3.5→$22）。**バランス調整はDα1**。実物のCDN請求の姿としては正しい方向 |
| **1リクエストのバイト数という仮定が経済を支配する（Dα0-4）** | `pt_to_unit` = ネット1ptあたりのGB（CloudFront 100KB / EC2 20KB）。この1つの数字がCDNの請求を決めてしまう。ミッション側は `workload` の net で題材に合わせる（写真配信なら大きく・APIなら小さく）想定だが、**現状どのミッションも軸を宣言していない**ので全部が既定値 | **Dα1**（ミッションが軸を使い始めるときに題材ごとに設定）。それまでは既定値であることを自覚しておく |
| **転送料は同Roleで揃えないと選択肢比較が歪む（Dα0-4レビュー指摘）** | 当初EC2にだけ転送料を載せたため、ゲーム内で「t3.micro相当」として同じ時間額を使うASGが**転送料だけ無い**状態になり、M5のEC2/ASG/Fargate比較がASG有利に傾いた。Fargateも公式に「You are billed at standard AWS data transfer rates.」と明記されている | **ASG・Fargateにも同一の転送料を追加して解消**（同一SKU・同一 pt_to_unit）。片方だけ除外するなら理由をUI・図鑑に出せる状態が必要になるが、そもそも実物で課金されるので載せる方が正しい |
| **ALBのLCUが効くようになった** | M1で ALB時間額$0.58 に対し LCU$0.77——**トラフィック量がコストに反映される**ようになった（旧カタログでは固定費のみ） | 意図どおり。近似だが方向は正しい |

---

## 5. 容量の出典（docs/16 S3）

**料金（§4）と同じ流儀を容量にも適用する。** `CapacityFact.source_ref` は URL ではなく安定IDを持ち、
そのIDの見出しがここに1つ対応する。

- ID規則: **`<provider>-<service>-<variant>-capacity-<軸>`**（`.`・`_` は除去。組み立ては `sim_core::source_ref_for()`）
  - 例: `aws-ec2-t3micro-capacity-cpu` / `aws-alb-default-capacity-new-conn`
- **料金と違い、値の出所は Pricing API ではなく公式ドキュメント**（性能値はAPIで引けない）。
  したがって必須項目が §4 と異なる（下表）

各エントリの必須項目:

| 項目 | 例 |
|---|---|
| 取得日時（UTC） | `2026-07-31T00:00:00Z` |
| 出典URL | `https://docs.aws.amazon.com/...` （**AWS公式ドメイン限定**） |
| 該当箇所 | 見出し名・表名・引用文（1行） |
| 値・単位 | `2 vCPU / baseline 10% per vCPU` → `200 vCPU-ms/s` |
| 換算 | 生の記載からモデルの単位へどう直したか |
| `fidelity` と理由 | `Approximate`: シムがボリューム設定を持たないため gp3 既定を前提 |

> **`Absent{reason}` にはエントリを作らない**——値が無いのだから出典も無い。
> 理由文そのものが記録であり、それは `catalog.ron` に書く。

### 出典エントリ

（S3の収集フェーズで記入する。**値を入れる前に docs/16 §11 の未決6点を確定させること**）


## aws-lambda-mem-128-provisioned
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `group=AWS-Lambda-Provisioned-Concurrency, location=Asia Pacific (Tokyo)` |
| SKU | `ZVA2Z6TTQNFCXFSU` |
| rate code | `ZVA2Z6TTQNFCXFSU.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000053835 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | **環境×時間へ換算して載せている**——GB秒のままだとメモリ設定ごとに違う数になる。**0.125GB × 3600秒 × 0.0000053835 = 0.002422575 USD/環境/時間**。換算は厳密だが**単位がゲーム側の都合**なので `fidelity: Approximate`。**段階単価は無い**（Duration と違い Provisioned は単一レート） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-provisioned
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `group=AWS-Lambda-Provisioned-Concurrency, location=Asia Pacific (Tokyo)` |
| SKU | `ZVA2Z6TTQNFCXFSU` |
| rate code | `ZVA2Z6TTQNFCXFSU.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000053835 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 前提・注記 | mem-128 と**同じ SKU・同じレート**。メモリだけが違う——**1.0GB × 3600秒 × 0.0000053835 = 0.0193806 USD/環境/時間** |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-128-arm64-requests
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Requests-ARM`（usagetype `APN1-Request-ARM`） |
| SKU | `AA4Q79463N2JQHZA` |
| rate code | `AA4Q79463N2JQHZA.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000002 USD / Request（=$0.20/100万）** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | `aws pricing get-products --service-code AWSLambda --region us-east-1 --filters 'Type=TERM_MATCH,Field=location,Value=Asia Pacific (Tokyo)'`（読み取り専用・2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。**x86_64 と同額**だが **SKU は別**（`3BE8DYKG4FYSZGDW` ではない）——同額でも x86 側の出典を使い回さない（単価が別々に改定されうる）。無料枠（月100万リクエスト）は適用しない（→ §2） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-128-arm64-ephemeral-storage
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Storage-Duration-ARM`（usagetype `APN1-Lambda-Storage-GB-Second-ARM`） |
| SKU | `8DSSBVMYVUE4A85P` |
| rate code | `8DSSBVMYVUE4A85P.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000000370 USD / GB-Seconds** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。**512MBまでは追加課金なし**——シムは超過ぶんだけを GB秒 に換算する（docs/22 §2.3）。**x86_64 と同額**だが **SKU は別**（`E7BUD4C7BEJ3ED26` ではない） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-128-arm64-duration
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Duration-ARM（**Tier-1** の rate code を選択）`（usagetype `APN1-Lambda-GB-Second-ARM`） |
| SKU | `ZSE7CMBEBTMPH8ET` |
| rate code | `ZSE7CMBEBTMPH8ET.JRTCKXETXF.6NBUNBXSC3` |
| 価格・単位 | **0.0000133334 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。**arm64 も3段階単価**（Tier-2=$0.0000120001・Tier-3=$0.0000106667）で、v1は使用量の段階を持たないので **Tier-1 のみ**採用（既存規約）。⚠️ **arm64 の Tier-1 と x86_64 の Tier-3 が同じ数字**（0.0000133334）——**数字だけで取り違えない**。区別は rate code（x86_64 Tier-3 は `FSYUV9NMNDEXRJ5H.JRTCKXETXF.…`）。**x86_64 の Tier-1（0.0000166667）より20%安い**のが arm64 を選ぶ効果。**近似**: 1リクエストあたり 0.125GB × 0.045秒 = 0.005625 GB秒（pt_to_unit は x86_64 と同値＝**性能差は付けていない**・docs/22 §4.2 決定5） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-128-arm64-provisioned
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Provisioned-Concurrency-ARM`（usagetype `APN1-Lambda-Provisioned-Concurrency-ARM`） |
| SKU | `VZ2BZJB73ZRZTDTK` |
| rate code | `VZ2BZJB73ZRZTDTK.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000043068 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。⚠️ **これは「ウォームに保つぶん」**（`APN1-Lambda-Provisioned-Concurrency-ARM`）で、**その上で実行したぶんの duration**（`APN1-Lambda-Provisioned-GB-Second-ARM`）**ではない**——2つのSKUが在るので取り違えない。**環境×時間へ換算して載せている**——GB秒のままだとメモリ設定ごとに違う数になる。**0.125GB × 3600秒 × 0.0000043068 = 0.00193806 USD/環境/時間**（x86_64 の 0.002422575 より20%安い）。換算は厳密だが**単位がゲーム側の都合**なので `fidelity: Approximate`。**段階単価は無い** |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-arm64-requests
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Requests-ARM`（usagetype `APN1-Request-ARM`） |
| SKU | `AA4Q79463N2JQHZA` |
| rate code | `AA4Q79463N2JQHZA.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000002 USD / Request** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。リクエスト単価はメモリサイズに依らない（`mem-128-arm64` と同一SKU）。**x86_64 と同額だがSKUは別** |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-arm64-ephemeral-storage
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Storage-Duration-ARM`（usagetype `APN1-Lambda-Storage-GB-Second-ARM`） |
| SKU | `8DSSBVMYVUE4A85P` |
| rate code | `8DSSBVMYVUE4A85P.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000000370 USD / GB-Seconds** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（**`/tmp` の単価はメモリ設定に依らず同一**——同じSKUを両variantが参照する。2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。**512MBまでは追加課金なし**。**x86_64 と同額だがSKUは別** |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-arm64-duration
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Duration-ARM（Tier-1）`（usagetype `APN1-Lambda-GB-Second-ARM`） |
| SKU | `ZSE7CMBEBTMPH8ET` |
| rate code | `ZSE7CMBEBTMPH8ET.JRTCKXETXF.6NBUNBXSC3` |
| 価格・単位 | **0.0000133334 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。**Tier-1 のみ**採用（arm64 も3段階単価）。⚠️ **arm64 の Tier-1 と x86_64 の Tier-3 が同じ数字**（0.0000133334）——rate code で区別する。**近似**: 1.0GB × 0.015秒 = 0.015 GB秒/リクエスト（pt_to_unit は x86_64 と同値） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-lambda-mem-1024-arm64-provisioned
| 項目 | 値 |
|---|---|
| service code | `AWSLambda` |
| 適用した全filters | `location=Asia Pacific (Tokyo), group=AWS-Lambda-Provisioned-Concurrency-ARM`（usagetype `APN1-Lambda-Provisioned-Concurrency-ARM`） |
| SKU | `VZ2BZJB73ZRZTDTK` |
| rate code | `VZ2BZJB73ZRZTDTK.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.0000043068 USD / Lambda-GB-Second** |
| effective date | `2026-07-01T00:00:00Z` |
| 取得方法 | 同上（2026-08-04取得） |
| 前提・注記 | 対象リージョンは **Asia Pacific (Tokyo)**。⚠️ **「ウォームに保つぶん」**であり `APN1-Lambda-Provisioned-GB-Second-ARM`（その上で実行したぶんの duration）**ではない**。`mem-128-arm64` と**同じ SKU・同じレート**でメモリだけが違う——**1.0GB × 3600秒 × 0.0000043068 = 0.01550448 USD/環境/時間**（x86_64 の 0.0193806 より20%安い） |
| 参照 | https://aws.amazon.com/lambda/pricing/ |

## aws-elasticache-cachet3micro-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonElastiCache` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=cache.t3.micro, cacheEngine=Redis` |
| SKU | `RC387TR2QMA2X88J` |
| rate code | `RC387TR2QMA2X88J.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.026 USD / ノード時間** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得方法 | `aws pricing get-products --service-code AmazonElastiCache --region us-east-1 --filters 'Type=TERM_MATCH,Field=location,Value=Asia Pacific (Tokyo)' 'Type=TERM_MATCH,Field=instanceType,Value=cache.t3.micro' 'Type=TERM_MATCH,Field=cacheEngine,Value=Redis'`（読み取り専用・**2026-08-14取得**） |
| 前提・注記 | **オンデマンド・Redis**。⚠️ **`usagetype` が `APN1-NodeUsage:cache.t3.micro` のものを採った**——同じ問い合わせに ⚠️ **`APN1-Outpost-NodeUsage`（Outpost 版）と `APN1-ExtendedSupportYr*`（延長サポート）が混ざる**ので、**それらは除いてある**（`cache.m5.large` は Outpost 版が $0.077 で**安く見えるほう**なので、取り違えると請求が過小になる）。**Memcached は別SKU**（`cache.t3.micro` は同額 $0.026 だが SKU が違う——同額でも使い回さない） |
| 参照 | https://aws.amazon.com/elasticache/pricing/ |

## aws-elasticache-cachet3small-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonElastiCache` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=cache.t3.small, cacheEngine=Redis` |
| SKU | `Y4C9CJHSG7FUU6HJ` |
| rate code | `Y4C9CJHSG7FUU6HJ.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.052 USD / ノード時間** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得方法 | `aws pricing get-products --service-code AmazonElastiCache --region us-east-1 --filters 'Type=TERM_MATCH,Field=location,Value=Asia Pacific (Tokyo)' 'Type=TERM_MATCH,Field=instanceType,Value=cache.t3.small' 'Type=TERM_MATCH,Field=cacheEngine,Value=Redis'`（読み取り専用・**2026-08-14取得**） |
| 前提・注記 | **オンデマンド・Redis**。⚠️ **`usagetype` が `APN1-NodeUsage:cache.t3.small` のものを採った**——同じ問い合わせに ⚠️ **`APN1-Outpost-NodeUsage`（Outpost 版）と `APN1-ExtendedSupportYr*`（延長サポート）が混ざる**ので、**それらは除いてある**（`cache.m5.large` は Outpost 版が $0.077 で**安く見えるほう**なので、取り違えると請求が過小になる）。**Memcached は別SKU**（`cache.t3.micro` は同額 $0.026 だが SKU が違う——同額でも使い回さない） |
| 参照 | https://aws.amazon.com/elasticache/pricing/ |

## aws-elasticache-cachem5large-uptime
| 項目 | 値 |
|---|---|
| service code | `AmazonElastiCache` |
| 適用した全filters | `location=Asia Pacific (Tokyo), instanceType=cache.m5.large, cacheEngine=Redis` |
| SKU | `77TWJTWU7MAX247U` |
| rate code | `77TWJTWU7MAX247U.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | **0.201 USD / ノード時間** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得方法 | `aws pricing get-products --service-code AmazonElastiCache --region us-east-1 --filters 'Type=TERM_MATCH,Field=location,Value=Asia Pacific (Tokyo)' 'Type=TERM_MATCH,Field=instanceType,Value=cache.m5.large' 'Type=TERM_MATCH,Field=cacheEngine,Value=Redis'`（読み取り専用・**2026-08-14取得**） |
| 前提・注記 | **オンデマンド・Redis**。⚠️ **`usagetype` が `APN1-NodeUsage:cache.m5.large` のものを採った**——同じ問い合わせに ⚠️ **`APN1-Outpost-NodeUsage`（Outpost 版）と `APN1-ExtendedSupportYr*`（延長サポート）が混ざる**ので、**それらは除いてある**（`cache.m5.large` は Outpost 版が $0.077 で**安く見えるほう**なので、取り違えると請求が過小になる）。**Memcached は別SKU**（`cache.t3.micro` は同額 $0.026 だが SKU が違う——同額でも使い回さない） |
| 参照 | https://aws.amazon.com/elasticache/pricing/ |

## aws-dynamodb-on-demand-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonDynamoDB` |
| 適用した全filters | `location=Asia Pacific (Tokyo)`（⚠️ **groupで絞らず取得し、`usagetype` で選別**） |
| SKU | 読み `TX6BW4TWG2FZQMPQ` / 書き `HBK75W4NW4DYPFAC` |
| rate code | 読み `TX6BW4TWG2FZQMPQ.JRTCKXETXF.6YS6EN2CT7` / 書き `HBK75W4NW4DYPFAC.JRTCKXETXF.6YS6EN2CT7` |
| 価格・単位 | 読み **0.0000001425 USD / ReadRequestUnits**・書き **0.0000007150 USD / WriteRequestUnits** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得日時 | 2026-08-17（`aws pricing get-products --region us-east-1`） |
| ⚠️ カタログへの入れ方 | ⚠️ **読み:書き=1:1 で混ぜた `0.00000042875`**（`fidelity: Approximate`）——⚠️ **シムは読み書きを区別しない**ため。⚠️ **1:1 は根拠のある比ではない** |
| 参照 | https://aws.amazon.com/dynamodb/pricing/on-demand/ |

## aws-dynamodb-provisioned-rcu
| 項目 | 値 |
|---|---|
| service code | `AmazonDynamoDB` |
| 適用した全filters | `location=Asia Pacific (Tokyo)`（`usagetype=APN1-ReadCapacityUnit-Hrs` を選別） |
| SKU | `QS5WYUWZHW5DU5CA` |
| rate code | `QS5WYUWZHW5DU5CA.JRTCKXETXF.E63J5HTPNN` |
| 価格・単位 | **0.0001484 USD / ReadCapacityUnit-Hrs** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得日時 | 2026-08-17（`aws pricing get-products --region us-east-1`） |
| ⚠️ カタログへの入れ方 | ⚠️ **RCU 1000 ぶんを1つの時間単価に畳んだ `0.1484`**——**確保量はゲーム側のモデリング判断**（正本の `ProvisionedThroughput` は読んでいない） |
| 参照 | https://aws.amazon.com/dynamodb/pricing/provisioned/ |

## aws-dynamodb-provisioned-wcu
| 項目 | 値 |
|---|---|
| service code | `AmazonDynamoDB` |
| 適用した全filters | `location=Asia Pacific (Tokyo)`（`usagetype=APN1-WriteCapacityUnit-Hrs` を選別） |
| SKU | `GVBT7JN4X2B6STN4` |
| rate code | `GVBT7JN4X2B6STN4.JRTCKXETXF.E63J5HTPNN` |
| 価格・単位 | **0.0007420 USD / WriteCapacityUnit-Hrs** |
| effective date | `2026-08-01T00:00:00Z` |
| 取得日時 | 2026-08-17（`aws pricing get-products --region us-east-1`） |
| ⚠️ カタログへの入れ方 | ⚠️ **WCU 200 ぶんを1つの時間単価に畳んだ `0.1484`**——**書きは読みの5倍**なので、200 でも RCU 1000 と同額になる |
| 参照 | https://aws.amazon.com/dynamodb/pricing/provisioned/ |

## aws-sns-standard-uptime
| 項目 | 値 |
|---|---|
| service code | ⚠️ **まだ取得していない**（段3・docs/57 §4.5） |
| 適用した全filters | ⚠️ **未取得** |
| SKU | ⚠️ **未取得** |
| rate code | ⚠️ **未取得** |
| 価格・単位 | ⚠️ **`rate_usd: 0.0` で置いてある**——**時間額が無いのは確か**（SNS は従量だけ）だが、⚠️ **publish と配信で課金される**ので、**このままでは「配るほど高い」が出ない** |
| effective date | ⚠️ **未取得** |
| 取得日時 | ⚠️ **未取得**（**段3 で `AWSSimpleNotificationService`（東京）を公開の価格表 API から取る**） |
| ⚠️ カタログへの入れ方 | ⚠️ **段3 で必ず入れ替える**——**`UptimeHours` / `UnitUptime` に 0 を置いているのは、`Role::EventRouter` に受信量の計測点が無い**ため（docs/56 段4 と同じ理由）。⚠️ **数えるのはリクエスト数だけの概算**と決めてある（docs/57 §4.5）——**シムにメッセージサイズが無い** |
| ⚠️ 表に無い課金 | **データ転送料**・**受け側（SQS/Lambda）の料金**・**ペイロード型フィルタのスキャン料金**——⚠️ **`SQS`/`Lambda` 宛が「無料」なのは SNS の配信料金が加算されないだけ**である |
| 参照 | https://aws.amazon.com/sns/pricing/ |

## aws-sns-fifo-uptime
| 項目 | 値 |
|---|---|
| service code | ⚠️ **まだ取得していない**（段3・docs/57 §4.5） |
| 適用した全filters | ⚠️ **未取得** |
| SKU | ⚠️ **未取得** |
| rate code | ⚠️ **未取得** |
| 価格・単位 | ⚠️ **`rate_usd: 0.0` で置いてある**（上と同じ） |
| effective date | ⚠️ **未取得** |
| 取得日時 | ⚠️ **未取得**（段3） |
| ⚠️ カタログへの入れ方 | ⚠️ **FIFO は標準と課金の形が違う**——**publish 数・購読数・ペイロード量**で、⚠️ **フィルタで除外された購読も料金対象**である。⚠️ **段3 で別の単価として入れる** |
| ⚠️ 表に無い課金 | 上と同じ |
| 参照 | https://aws.amazon.com/sns/pricing/ |

## aws-cloudwatch-alarm-alarms
| 項目 | 値 |
|---|---|
| service code | ⚠️ **取得していない**（`AmazonCloudWatch`）——⛔ **v1 では課金しないと決めた**ので、**価格表を引く必要が無い**（docs/68 §2 ③・2026-09-08） |
| 適用した全filters | ⛔ **無し**（**価格表を引いていない**） |
| SKU / rate code | ⛔ **無し** |
| effective date | ⛔ **無し** |
| 価格・単位 | ⚠️ **`rate_usd: 0.0`**——⛔ **実額ではない**。**「このゲームでは課金しない」という判断の値**である |
| 取得日時 | ⛔ **取得していない**（2026-09-08 に「入れない」と決めた） |
| ⚠️ カタログへの入れ方 | ⚠️ **`UptimeHours` / `UnitUptime` の行に `rate_usd: 0.0`**（**EventBridge と同じ形**）。⛔ **ただし `component_id` は `"uptime"` ではなく `"alarms"`**——**`play::billing::bill_lines` が `component_id` をサービス横断で集約する**ので、**`"uptime"` にすると EC2 や RDS の時間額の行まで「≈」になり CloudWatch の注記が付く**（**2026-09-08 に実際に踏んだ**）——⛔ **`pricing` を空にできない**ため（番人 `shipped_catalog_is_fully_migrated_to_explicit_pricing`）。⚠️ **`UnitUptime` を選んだのは、`is_metered_for` が全 Role に真を返す唯一の計測元**だから——⛔ **他の計測元は `Role::Observability` に計測点が無く、`validate` が「黙って0円になる」と止める**（EventBridge が `Received` を避けたのと同じ理由）。⚠️ **`fidelity: Approximate`** としてあるのは、**実額ではないことを字で残す**ためである |
| ⚠️ 表に無い課金 | ⚠️ **実物の CloudWatch 料金はすべて**——**アラーム/月**・**カスタムメトリクス/月**・**API 要求**・**ログ取り込み GB**・**ログ保存 GB-月**・**ダッシュボード/月**。⛔ **`BillingMeter` の7つでは1つも表せない**（**取り込み GB を表す腕が無い**）。📝 **料金を入れる回に、この行ごと書き直す**（docs/68 §2 ③） |

## aws-eventbridge-rule-uptime
| 項目 | 値 |
|---|---|
| service code | ⚠️ **`AWSEvents`**（**`AmazonEventBridge` ではない**——**旧称のまま**） |
| 適用した全filters | `ap-northeast-1` の価格表全件（`.../offers/v1.0/aws/AWSEvents/current/ap-northeast-1/index.json`） |
| SKU | ⚠️ **`29C3758CBCYNXH8B`**（`APN1-ScheduledInvocation`・**1段目**）／`SG5BXRDK8SBA9Y57`（`APN1-Event-64K-Chunks`・`PutEvents`） |
| rate code | `29C3758CBCYNXH8B.JRTCKXETXF.W2M3TYBKHH` / `29C3758CBCYNXH8B.JRTCKXETXF.AGTZK4FFDN`（**1段目と2段目**）／`SG5BXRDK8SBA9Y57.JRTCKXETXF.6YS6EN2CT7`。⚠️ **価格表 JSON の `terms.OnDemand` から直接読んだ**——⚠️ **Pricing API は使っていない**（**keyring がロックされていたため公開の価格表 API を使った**） |
| effective date | `2026-01-01T00:00:00Z`（**両 SKU とも**） |
| 価格・単位 | ⚠️ **スケジュール実行: 最初の 14,000,000 回まで 0.0000000 USD / Invocations**、以降 **0.00000125**／⚠️ **自前 publish: 0.0000010 USD / 64K-Chunks**（**$1.00 per million EventBridge custom events received**） |
| publication date | `2026-05-29T20:53:01Z`（価格表の `publicationDate`） |
| 取得日時 | 2026-08-18（`curl https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AWSEvents/current/ap-northeast-1/index.json`） |
| ⚠️ カタログへの入れ方 | ⚠️ **`UptimeHours` / `UnitUptime` の行に `rate_usd: 0.0`**——⚠️ **`Received` にしなかったのは、`Role::EventRouter` に受信量の計測点がまだ無い**ため（**`Catalog::validate` が「黙って0円になる」と止める**。段4で作る）。⚠️ **時間額が無いのは実測**（価格表に固定費の行が1つも無い）で、——**この盤面で起きうる配り方はすべて無料**である。**AWS のサービスが出した出来事（S3 の通知）に課金の行が無く**、**スケジュール実行は1段目が $0**（API Gateway と同じく**段階の1段目だけを使う**——シムに累計の概念が無い）。⚠️ **自前 publish の $1.00/100万は入れていない**——**シムに publish する操作が無い**（docs/56 §10） |
| ⚠️ 表に無い課金 | **クロスアカウント配信**（$1.00/100万）・**API Destinations**（$0.24/100万）・**Archive**（$0.13/GB）・**Pipes**（$0.50/100万）——**どれも v1 の対象外**（docs/56 §10） |
| 参照 | https://aws.amazon.com/eventbridge/pricing/ |

## aws-sns-standard-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonSNS` |
| 適用した全filters | `ap-northeast-1` の価格表全件（`.../offers/v1.0/aws/AmazonSNS/current/ap-northeast-1/index.json`）。**33製品を全部読んでから選んだ** |
| SKU | `RFRANPTXHKXT5NFV`（`APN1-Requests-Tier1`・group `SNS-Requests-Tier1`） |
| rate code | ⚠️ **`RFRANPTXHKXT5NFV.JRTCKXETXF.VNJQCFJPS4`**（**2段目**）——⚠️ **1段目 `...SB2VSFF4TP` は「First 1,000,000 per month are free」＝無料枠**なので**採らない**（**§2 で「無料枠は適用しない」と決めてある**） |
| 価格・単位 | **0.0000005 USD / Requests**（**$0.50 per 1,000,000 Amazon SNS API Requests per month**） |
| effective date | `2026-02-01T00:00:00Z` |
| publication date | `2026-02-11T00:02:29Z` |
| 取得日時 | 2026-08-19（`curl https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws/AmazonSNS/current/ap-northeast-1/index.json`）。⚠️ **Pricing API は使っていない**（**公開の価格表 JSON を直接読んだ**——EventBridge と同じ道） |
| ⚠️ 配信側は $0（実測） | ⚠️ **`APN1-DeliveryAttempts-SQS`（`TFE22D59VVQ8SRXK`）と `APN1-DeliveryAttempts-LAMBDA`（`GZNUJ63SPZ7676HZ`）はどちらも 0.0000000000**——**価格表に "There is no charge for SQS/Lambda Notifications" と書いてある**。⚠️ **盤面で引ける配り先はこの2つだけ**なので、**配信の行はカタログに入れない**（**0円の行を置くと「数えている」と読める**） |
| ⚠️ カタログへの入れ方 | ⚠️ **`PerRequest` / `Received`** の1行。⚠️ **計測点は 2c の `load`**——**トピックへ届いた出来事の合計**で、**これが `Publish` API 要求に当たる**。⚠️ **`Received` を `Role::EventRouter` へ開けたのはこの回**（docs/57 §4.5）——**EventBridge の項が「段4で作る」と書いて先送りにしていたもの**である |
| ⚠️ 表に無い課金 | **HTTP/S・メール・SMS・モバイルプッシュへの配信**（`APN1-DeliveryAttempts-*`。**盤面に「街の外」が無い**）・**ペイロード型フィルタのスキャン**（`APN1-PL-Filter-Matched` / `APN1-PL-Filtered-Out`）・**メッセージデータ保護**（`APN1-MDP-*`）——**どれも v1 の対象外**（docs/57 §8） |
| 参照 | https://aws.amazon.com/sns/pricing/ |

## aws-sns-fifo-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonSNS` |
| 適用した全filters | 同上 |
| SKU | `96QCDK9FDR28E5QZ`（`APN1-F-Request-Tier1`・group `SNS-FIFO-Requests`） |
| rate code | `96QCDK9FDR28E5QZ.JRTCKXETXF.6YS6EN2CT7`。⚠️ **段が1つしかない**（**無料枠が無い**） |
| 価格・単位 | **0.00000039 USD / Requests**（**$0.39 per 1,000,000 SNS FIFO Publish API Requests**） |
| effective date | `2026-02-01T00:00:00Z` |
| 取得日時 | 2026-08-19（同上） |
| ⚠️ 標準との比較 | ⚠️ **1件あたりは FIFO のほうが安い**（$0.39 対 $0.50）——**直感と逆**。⚠️ **実際の請求で標準が安くなるのは月100万件までの無料枠のため**で、**§2 のとおり無料枠は適用しない**ので**シムでは FIFO のほうが安く出る**。⚠️ **capacity_rps が100分の1**（30,000 対 300）なので、**高負荷では FIFO が先に詰まる**——**安さと引き換えに詰まる**という形で盤面には出る |
| ⚠️ 表に無い課金 | ⚠️ **購読メッセージ**（`APN1-F-DA-SQS` `KUT889RPK4CH99FY` = **$0.013/100万**）——**購読数はノードの計測量ではない**ので、**いまの料金の器（`PricingComponent`）では掛けられない**。⚠️ **publish 料の 3% 弱**なので**概算としては小さい**が、**購読が多い構成ほど実際より安く出る**。**ペイロード量**（`APN1-F-Ingress-Tier1` = $0.0221/GB・`APN1-F-Egress-SQS` = $0.0013/GB）は**シムに大きさが無い**（docs/57 §4.5）。**アーカイブ**（`APN1-F-ArchiveProcessing`）・**ストレージ**（`APN1-F-Storage`）も対象外 |
| 参照 | https://aws.amazon.com/sns/pricing/ |

## aws-apigateway-http-requests
| 項目 | 値 |
|---|---|
| service code | `AmazonApiGateway` |
| 適用した全filters | `location=Asia Pacific (Tokyo)`（`usagetype=APN1-ApiGatewayHttpRequest` を選別） |
| SKU | `5TU3JKA59EGYZ8XY` |
| rate code | `5TU3JKA59EGYZ8XY.JRTCKXETXF.9NXBCPDZYR` |
| 価格・単位 | **0.00000129 USD / Requests**（**最初の3億リクエスト**。⚠️ **超えると 0.00000118**） |
| effective date | `2025-11-01T00:00:00Z` |
| 取得日時 | 2026-08-17（`aws pricing get-products --region us-east-1`） |
| ⚠️ カタログへの入れ方 | ⚠️ **段階の1段目だけを使う**——**シムに累計リクエスト数の概念が無い**（月をまたぐ集計を持たない） |
| ⚠️ REST との差 | ⚠️ **REST API は 0.00000425**（`APN1-ApiGatewayRequest`）——**HTTP API は約3分の1**。**REST は台帳に入れていない**（docs/54 §2） |
| 参照 | https://aws.amazon.com/api-gateway/pricing/ |

## aws-apigateway-websocket-messages
| 項目 | 値 |
|---|---|
| service code | `AmazonApiGateway` |
| 適用した全filters | `location=Asia Pacific (Tokyo)`（`usagetype=APN1-ApiGatewayMessage` を選別） |
| SKU | `WCCCNBAQNHARU2R6` |
| rate code | `WCCCNBAQNHARU2R6.JRTCKXETXF.ZN357FEBCK` |
| 価格・単位 | **0.00000126 USD / Messages**（**最初の10億メッセージ**。⚠️ **超えると 0.00000106**） |
| effective date | `2025-11-01T00:00:00Z` |
| 取得日時 | 2026-08-17（`aws pricing get-products --region us-east-1`） |
| ⚠️ カタログへの入れ方 | ⚠️ **メッセージ数だけ**（`fidelity: Approximate`）——⚠️ **接続時間の課金が入っていない** |
| ⚠️ 入れていないもの | ⚠️ **`APN1-ApiGatewayMinute` = 0.000000315 USD/分**（SKU `XX34H68EZCW4VEKD`・rate `XX34H68EZCW4VEKD.JRTCKXETXF.6YS6EN2CT7`）——**シムに「開いている接続の数」が無い**ので入れられない。⚠️ **常時接続が多い構成ほど実際より安く出る** |
| 参照 | https://aws.amazon.com/api-gateway/pricing/ |
## aws-bedrock-light-input-tokens
| 項目 | 値 |
|---|---|
| service code | `AmazonBedrock`（**公開の価格表 JSON**・`ap-northeast-1`。⚠️ **Pricing API は使っていない**——SNS と同じ道） |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Input tokens` の行 |
| SKU | ⚠️ **モデルごとに別**（**この帯は14モデルを畳んだもの**）——**生の抜き出しは `assets/measured/bedrock-prices-apne1.tsv`** |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `Gemma 3 4B`（`google.gemma-3-4b-it`）で 5e-05 USD / 1,000 tokens**。⚠️ **この帯の実測は入力 3e-05〜0.00012** |
| effective date | ⚠️ **価格表 JSON の `current`**（版は固定していない） |
| 取得日時 | **2026-08-20**（**736製品・うち `1K tokens` 単位が696件＝95%**） |
| ⚠️ カタログへの入れ方 | ⚠️ **`TokensThousand` × `InputTokens`**（`quantity_per_rate: 1000.0`）。⚠️ **量は「届いた呼び出し × 1呼び出しあたりの入力トークン数」**で、**トークン数はノードの設定**（`Node::tokens`・**AWS の設定ではない**）。⚠️ **`fidelity: Approximate`**——**36モデルを4つに畳んだ近似**である |
| ⚠️ どのモデルを見て決めたか | `amazon.nova-lite-v1:0` / `google.gemma-3-4b-it` / `google.gemma-3-12b-it` / `mistral.ministral-3-3b-instruct` / `mistral.voxtral-mini-3b-2507` / `mistral.voxtral-small-24b-2507` / `nvidia.nemotron-nano-3-30b` / `nvidia.nemotron-nano-9b-v2` / `nvidia.nemotron-nano-12b-v2` / `openai.gpt-oss-20b-1:0` / `openai.gpt-oss-safeguard-20b` / `openai.gpt-oss-safeguard-120b` / `qwen.qwen3-coder-30b-a3b-v1:0` / `zai.glm-4.7-flash` |
| ⚠️ 表に無い課金 | **Cache Read / Cache Write**（別課金・[公式](https://docs.aws.amazon.com/bedrock/latest/userguide/cost-mgmt-understanding-cur-data.html)）・**batch / flex / priority**・**Provisioned Throughput**・**画像 / 音声 / 動画のトークン**・**モデルごとの TPM/RPM クォータ**（docs/60 §8） |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |

## aws-bedrock-light-output-tokens
| 項目 | 値 |
|---|---|
| service code | 同上 |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Output tokens` の行 |
| SKU | 同上 |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `Gemma 3 4B` で 0.0001 USD / 1,000 tokens**——⚠️ **入力の 2.0 倍** |
| effective date | 同上 |
| 取得日時 | **2026-08-20** |
| ⚠️ カタログへの入れ方 | ⚠️ **入力と別の明細にする**（docs/60 §3.2）——⚠️ **出力は入力の 0.5〜15倍とばらつきが大きく**（実測: `Ministral 8B 3.0` は**出力のほうが安い**、`Nova 2.0 Lite` は**15倍**）、**1つに畳むと「出力が長い構成ほど高い」が出せない** |
| ⚠️ どのモデルを見て決めたか | 同上 |
| ⚠️ 表に無い課金 | 同上 |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |
## aws-bedrock-standard-input-tokens
| 項目 | 値 |
|---|---|
| service code | `AmazonBedrock`（**公開の価格表 JSON**・`ap-northeast-1`。⚠️ **Pricing API は使っていない**——SNS と同じ道） |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Input tokens` の行 |
| SKU | ⚠️ **モデルごとに別**（**この帯は9モデルを畳んだもの**）——**生の抜き出しは `assets/measured/bedrock-prices-apne1.tsv`** |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `gpt-oss-120b`（`openai.gpt-oss-120b-1:0`）で 0.00018 USD / 1,000 tokens**。⚠️ **この帯の実測は入力 0.000168〜0.00032** |
| effective date | ⚠️ **価格表 JSON の `current`**（版は固定していない） |
| 取得日時 | **2026-08-20**（**736製品・うち `1K tokens` 単位が696件＝95%**） |
| ⚠️ カタログへの入れ方 | ⚠️ **`TokensThousand` × `InputTokens`**（`quantity_per_rate: 1000.0`）。⚠️ **量は「届いた呼び出し × 1呼び出しあたりの入力トークン数」**で、**トークン数はノードの設定**（`Node::tokens`・**AWS の設定ではない**）。⚠️ **`fidelity: Approximate`**——**36モデルを4つに畳んだ近似**である |
| ⚠️ どのモデルを見て決めたか | `google.gemma-3-27b-it` / `mistral.ministral-3-8b-instruct` / `mistral.ministral-3-14b-instruct` / `nvidia.nemotron-super-3-120b` / `openai.gpt-oss-120b-1:0` / `qwen.qwen3-32b-v1:0` / `qwen.qwen3-235b-a22b-2507-v1:0` / `qwen.qwen3-next-80b-a3b` / `qwen.qwen3-vl-235b-a22b` |
| ⚠️ 表に無い課金 | **Cache Read / Cache Write**（別課金・[公式](https://docs.aws.amazon.com/bedrock/latest/userguide/cost-mgmt-understanding-cur-data.html)）・**batch / flex / priority**・**Provisioned Throughput**・**画像 / 音声 / 動画のトークン**・**モデルごとの TPM/RPM クォータ**（docs/60 §8） |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |

## aws-bedrock-standard-output-tokens
| 項目 | 値 |
|---|---|
| service code | 同上 |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Output tokens` の行 |
| SKU | 同上 |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `gpt-oss-120b` で 0.00036 USD / 1,000 tokens**——⚠️ **入力の 2.0 倍** |
| effective date | 同上 |
| 取得日時 | **2026-08-20** |
| ⚠️ カタログへの入れ方 | ⚠️ **入力と別の明細にする**（docs/60 §3.2）——⚠️ **出力は入力の 0.5〜15倍とばらつきが大きく**（実測: `Ministral 8B 3.0` は**出力のほうが安い**、`Nova 2.0 Lite` は**15倍**）、**1つに畳むと「出力が長い構成ほど高い」が出せない** |
| ⚠️ どのモデルを見て決めたか | 同上 |
| ⚠️ 表に無い課金 | 同上 |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |
## aws-bedrock-advanced-input-tokens
| 項目 | 値 |
|---|---|
| service code | `AmazonBedrock`（**公開の価格表 JSON**・`ap-northeast-1`。⚠️ **Pricing API は使っていない**——SNS と同じ道） |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Input tokens` の行 |
| SKU | ⚠️ **モデルごとに別**（**この帯は8モデルを畳んだもの**）——**生の抜き出しは `assets/measured/bedrock-prices-apne1.tsv`** |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `DeepSeek V3.1`（`deepseek.v3-v1:0`）で 0.000350833 USD / 1,000 tokens**。⚠️ **この帯の実測は入力 0.000350833〜0.00061** |
| effective date | ⚠️ **価格表 JSON の `current`**（版は固定していない） |
| 取得日時 | **2026-08-20**（**736製品・うち `1K tokens` 単位が696件＝95%**） |
| ⚠️ カタログへの入れ方 | ⚠️ **`TokensThousand` × `InputTokens`**（`quantity_per_rate: 1000.0`）。⚠️ **量は「届いた呼び出し × 1呼び出しあたりの入力トークン数」**で、**トークン数はノードの設定**（`Node::tokens`・**AWS の設定ではない**）。⚠️ **`fidelity: Approximate`**——**36モデルを4つに畳んだ近似**である |
| ⚠️ どのモデルを見て決めたか | `deepseek.v3-v1:0` / `minimax.minimax-m2` / `minimax.minimax-m2.1` / `minimax.minimax-m2.5` / `mistral.devstral-2-123b` / `mistral.magistral-small-2509` / `mistral.mistral-large-3-675b-instruct` / `qwen.qwen3-coder-480b-a35b-v1:0` |
| ⚠️ 表に無い課金 | **Cache Read / Cache Write**（別課金・[公式](https://docs.aws.amazon.com/bedrock/latest/userguide/cost-mgmt-understanding-cur-data.html)）・**batch / flex / priority**・**Provisioned Throughput**・**画像 / 音声 / 動画のトークン**・**モデルごとの TPM/RPM クォータ**（docs/60 §8） |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |

## aws-bedrock-advanced-output-tokens
| 項目 | 値 |
|---|---|
| service code | 同上 |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Output tokens` の行 |
| SKU | 同上 |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `DeepSeek V3.1` で 0.002032411 USD / 1,000 tokens**——⚠️ **入力の 5.8 倍** |
| effective date | 同上 |
| 取得日時 | **2026-08-20** |
| ⚠️ カタログへの入れ方 | ⚠️ **入力と別の明細にする**（docs/60 §3.2）——⚠️ **出力は入力の 0.5〜15倍とばらつきが大きく**（実測: `Ministral 8B 3.0` は**出力のほうが安い**、`Nova 2.0 Lite` は**15倍**）、**1つに畳むと「出力が長い構成ほど高い」が出せない** |
| ⚠️ どのモデルを見て決めたか | 同上 |
| ⚠️ 表に無い課金 | 同上 |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |
## aws-bedrock-frontier-input-tokens
| 項目 | 値 |
|---|---|
| service code | `AmazonBedrock`（**公開の価格表 JSON**・`ap-northeast-1`。⚠️ **Pricing API は使っていない**——SNS と同じ道） |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Input tokens` の行 |
| SKU | ⚠️ **モデルごとに別**（**この帯は5モデルを畳んだもの**）——**生の抜き出しは `assets/measured/bedrock-prices-apne1.tsv`** |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `GLM 5`（`zai.glm-5`）で 0.0012 USD / 1,000 tokens**。⚠️ **この帯の実測は入力 0.00072〜0.0012** |
| effective date | ⚠️ **価格表 JSON の `current`**（版は固定していない） |
| 取得日時 | **2026-08-20**（**736製品・うち `1K tokens` 単位が696件＝95%**） |
| ⚠️ カタログへの入れ方 | ⚠️ **`TokensThousand` × `InputTokens`**（`quantity_per_rate: 1000.0`）。⚠️ **量は「届いた呼び出し × 1呼び出しあたりの入力トークン数」**で、**トークン数はノードの設定**（`Node::tokens`・**AWS の設定ではない**）。⚠️ **`fidelity: Approximate`**——**36モデルを4つに畳んだ近似**である |
| ⚠️ どのモデルを見て決めたか | `deepseek.v3.2` / `moonshot.kimi-k2-thinking` / `moonshotai.kimi-k2.5` / `zai.glm-4.7` / `zai.glm-5` |
| ⚠️ 表に無い課金 | **Cache Read / Cache Write**（別課金・[公式](https://docs.aws.amazon.com/bedrock/latest/userguide/cost-mgmt-understanding-cur-data.html)）・**batch / flex / priority**・**Provisioned Throughput**・**画像 / 音声 / 動画のトークン**・**モデルごとの TPM/RPM クォータ**（docs/60 §8） |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |

## aws-bedrock-frontier-output-tokens
| 項目 | 値 |
|---|---|
| service code | 同上 |
| 適用した全filters | `usagetype` が `APN1-` で始まり、`inferenceType` が `Output tokens` の行 |
| SKU | 同上 |
| rate code | 同上 |
| 価格・単位 | ⚠️ **代表は `GLM 5` で 0.00384 USD / 1,000 tokens**——⚠️ **入力の 3.2 倍** |
| effective date | 同上 |
| 取得日時 | **2026-08-20** |
| ⚠️ カタログへの入れ方 | ⚠️ **入力と別の明細にする**（docs/60 §3.2）——⚠️ **出力は入力の 0.5〜15倍とばらつきが大きく**（実測: `Ministral 8B 3.0` は**出力のほうが安い**、`Nova 2.0 Lite` は**15倍**）、**1つに畳むと「出力が長い構成ほど高い」が出せない** |
| ⚠️ どのモデルを見て決めたか | 同上 |
| ⚠️ 表に無い課金 | 同上 |
| 参照 | https://aws.amazon.com/bedrock/pricing/ |
## ⚠️ aws-bedrock: 表に載せなかったモデル（**12件**・2026-08-20）

⚠️ **東京で `ON_DEMAND` が使えるのは48モデル**（`list-foundation-models` 実測）で、
⚠️ **価格帯の表に載せたのは36件**である。⚠️ **残り12件は「調べていない」のではなく
「対象外だと決めた」**——**理由を残す**。

| モデルID | なぜ載せないか |
|---|---|
| `anthropic.claude-3-haiku-20240307-v1:0` | 東京のオンデマンド価格表に入出力の行が無い（実測） |
| `amazon.rerank-v1:0` | rerank——トークン課金ではない |
| `cohere.rerank-v3-5:0` | rerank——トークン課金ではない |
| `amazon.titan-embed-text-v1` | embedding——生成ではない |
| `amazon.titan-embed-text-v2:0` | embedding——生成ではない |
| `cohere.embed-english-v3` | embedding——生成ではない |
| `cohere.embed-multilingual-v3` | embedding——生成ではない |
| `cohere.embed-v4:0` | embedding——生成ではない |
| `amazon.nova-canvas-v1:0` | 画像——1枚いくらの課金（docs/60 §6） |
| `amazon.nova-reel-v1:0` | 動画——同上 |
| `amazon.nova-sonic-v1:0` | 音声——同上 |
| `amazon.nova-2-sonic-v1:0` | 音声——同上 |

⚠️ **これらを取り込むと `VariantNotInCatalog` になる**（**黙って `standard` にしない**）——
**値段が出ているのに実は当てずっぽう、という状態を作らない**ため。

⚠️ **価格表側にあって `list-foundation-models` に出てこない名前も在る**
（`Nova Micro` / `Nova Pro` / `Titan Text G1 Express` など・実測）——
⚠️ **クロスリージョン推論プロファイル経由でしか呼べないもの**と見られるが、**確かめていない**。
