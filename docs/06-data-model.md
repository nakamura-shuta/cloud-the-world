# 06. データモデル設計

> ステータス: ✅ **レビュー通過（2026-07-29）**。プロトタイプ実装済みスキーマ+C2/Dα0の拡張予定を含む
> **実装状況（2026-07-29 C2-5〜7）**: provider名前空間・課金明細・リージョンの**型と検証は実装済み**（`crates/sim_core/src/{catalog,mission,graph}.rs`・適合テスト= `tests/schema.rs`）。
> ただし**器のみ**——コスト計算は旧2フィールド経路のまま、リージョンのレイテンシ/料金適用も未実装（どちらもDα0で切替）。
> 実体: `crates/sim_core/src/{catalog,mission,graph}.rs` / データ: `assets/catalog.ron`, `assets/missions/*.ron`

## 設計原則

1. **Role（振る舞い）はコード、性能・料金・名称はデータ**。同Roleのサービス/インスタンスタイプ追加は RON 編集のみ
2. ミッションも全てデータ（RON）。**ミッション追加にコード変更は不要**（→追加手順を本書末尾に記載）
3. serdeの `#[serde(default)]` で後方互換を維持（フィールド追加で既存RONを壊さない）
4. AWS実名はデータ側（`name`）にのみ持ち、商標問題時は差し替えで対応可能
5. **プロバイダ非特化（2026-07-29決定）**: Roleはクラウド共通の抽象。プロバイダ固有性（名称・料金・SDK）はデータとtrait境界モジュールに隔離する（→ §5、[03-architecture.md](03-architecture.md) §6）
6. **実サービス準拠（忠実性ポリシー。2026-07-29ユーザー方針で「値はバランスが正」から転換）**: 各クラウドのサービスは**できる限り詳細に実物へ準拠**する。準拠レベルを分けて管理する——
   - **料金 = 実額に準拠**: $/h・従量の実勢値をそのまま使う（`as_of`で基準時点、`sources`で出典を記録）
   - **構造・挙動 = 意味論に準拠**: インスタンスタイプ実名・課金体系の形（固定/従量/無料枠）・スケール挙動・キューの意味論など。シムで扱いきれない詳細は図鑑で補足し、挙動は段階導入（候補リスト=スペック§11）
   - **性能容量 = 近似**: rps等は公称値が存在せずワークロード依存のため、桁感を合わせた参考値（シミュレーター画面では免責表示）
   - **ゲームバランスの調整は原則ミッション側**（需要カーブ・予算・par）で行い、カタログ値の恣意的な改変は最小化する。改変した場合は理由をカタログにコメントで残す

### 現行カタログと実勢価格の差（2026-07-29 計測・Dα1の前提）

AWS Pricing API（東京リージョン・Linux・オンデマンド・Single-AZ）で実測した結果、**現行の値は実勢から大きく外れており、しかもズレ方が一様でない**:

| サービス | 旧カタログ | 実額（東京） | 倍率 |
|---|---|---|---|
| ALB | $0.03/h | **$0.0243/h** + LCU $0.008/LCU時間 | 1.2倍（+従量が新設） |
| EC2 t3.micro | $0.10/h | **$0.0136/h** | **7.4倍** |
| EC2 t3.small | $0.24/h | **$0.0272/h** | **8.8倍** |
| RDS db.t3.small | $0.25/h | **$0.056/h** | **4.5倍** |

> ※ RDSは当初 $0.052/h と記録していたが、2026-07-30の再計測（PostgreSQL・Single-AZ）で **$0.056/h** と判明したので訂正した。

**単なる桁のズレではなく、サービス間の相対コストが逆転している**のが重要:
- 現行のゲーム内では「EC2を1台足す」のはALBの3.3倍のコスト
- **実際にはEC2 1台はALBの0.56倍**（ALBの方が高い）

つまり「増設は高くつくから慎重に」という現行の手触りは実勢と逆で、**パズルの経済がそもそも違う**。忠実性ポリシー（料金=実額準拠）を満たすには値の差し替えが要るが、**ミッションの予算・parはこの誤った値に合わせて調整済み**なので、**カタログだけ直すと全ミッションがクリア不能または自明になる**。

→ **対応は Dα0 の「★優先-1 / ★優先-2」**（2026-07-29ユーザー指示で Dα1 から前倒し。手順= 開発計画 のDα0ステップ表）。**2段に分ける**のが要点:
1. **★-1** ✅**完了 2026-07-30**: コスト計算を `effective_pricing()` 経由へ接続（**値は据え置き**）→ ゴールデン不変。`TickReport.cost_breakdown` / `SimSummary.cost_breakdown`（メーター別・0は非掲載・`BillingMeter::ALL` 順）を追加。**内訳の合計と総額の厳密一致は保証しない**——総額は旧実装と同じ加算順を保つ必要があり、内訳はメーター別に組み替えた和なので浮動小数の再結合で最下位ビットがずれうる（表示用の分解と割り切る。契約は `sim_core/tests/pricing.rs`）
2. **★-2** ✅**完了 2026-07-30**: 実額へ差し替え + `as_of`/`sources` の実装 + 出典16件の記録 + ミッション予算の再調整 → ゴールデンを1度更新。
   **判明したこと**（詳細= [`assets/catalog-provenance.md`](../assets/catalog-provenance.md) §5）:
   - **S3とCloudFrontに時間額は存在しなかった**（旧カタログの $0.01/h・$0.02/h は実在しない料金）
   - **CloudFrontのリクエスト単価は実額で12倍**（$0.0001/1k→$0.0012/1k）。M3のコストが $15予算に対し **$63.8** になり予算を$75へ
   - **ALBのLCU（処理量課金）が効くようになった**——M1で時間額$0.58 に対し LCU$0.77。旧カタログは固定費だけだった
   - **計算リソースが安すぎて予算が制約として弱い**（M1: 想定解$3.18 vs 過剰投入$3.83＝20%差）。バランス調整はDα1
   - **CloudFrontのtunedがbasicの完全な上位互換になった**（実物にキャッシュ設定のグレード課金は無い）。要対処＝Dα1

コード変更と値変更を同じコミットに混ぜないのは、**ゴールデンが動いたときに原因を断定できるようにする**ため。
※ 計測は `aws pricing get-products`（ユーザー承認の個人プロファイル・読み取り専用）。**URLだけでは同じ値を引き直せない**ので、1メーターごとに「取得日時UTC・service code・全filters・SKU・rate code・価格と単位・effective date・前提（リージョン/OS/課金形態）」を `assets/catalog-provenance.md` に記録する。
※ **`Catalog.as_of` / `Catalog.sources` は実装済み**（2026-07-30・★-2）。`assets/catalog.ron` に入っている。
   - **プロパティの選定はAWS公式ドキュメントを一次資料に（2026-07-29ユーザー指示）**: サービス・インスタンスタイプ・課金ディメンション・制限値などのプロパティは公式ドキュメント/料金ページを参照して「必要なもの」を選定し、`sources`（カタログ全体＝仕様ページのURL）/`source_ref`（メーター＝provenanceエントリの安定ID）に出典を記録する。取捨基準は3つ——①Role挙動に効く ②課金明細に効く ③図鑑の学びになる。憶測や二次情報でプロパティを作らない（開発環境のaws-documentation/aws-pricing MCPで裏取り可能）

## 1. サービスカタログ（assets/catalog.ron）

```
Catalog
└─ services: [ServiceDef]
   ├─ id: String            … 安定識別子（"ec2"等。ミッション/セーブから参照。変更禁止）
   ├─ name: String          … 表示名（AWS実名。差し替え可能）
   ├─ role: Role            … シム挙動の種別（下表）
   ├─ scope: Regional | Global = Regional … リージョン所属（2026-07-29追加・C2導入）。Global=大陸に属さず全リージョンで機能（v1ではcloudfrontのみ。将来Route 53/IAM等）。**注: S3はRegional**——グローバルなのは名前空間だけでバケットはリージョンに属する（誤解ポイント=図鑑の教材）
   └─ variants: [Variant]   … インスタンスタイプ相当
      ├─ id: String                    … "t3.micro" 等
      ├─ capacity_rps: f64             … 処理容量（elastic時は1ユニットあたり）
      ├─ cost_per_hour_usd: f64        … 固定費（elastic時は1ユニットあたり）
      ├─ base_latency_ms: f64          … 無負荷時ホップレイテンシ
      ├─ scale: f64 = 1.0              … 表示倍率（大きいタイプ=大きいビル）
      ├─ cost_per_1k_req_usd: f64 = 0  … リクエスト従量課金（Lambda/S3/CF等）
      ├─ hit_ratio: f64 = 0            … Cache用ヒット率（0..1）
      └─ elastic: Option<Elastic>      … オートスケール設定
         ├─ min_units / max_units: u32
         ├─ target_util: f64           … この使用率を保つよう増減
         └─ scale_per_min: u32 = 1     … 毎分の増減数（ASG=1, Fargate=2。ラグ=遊び）
```

### 課金明細モデル（2026-07-29ユーザー要件「コストを正確に把握」・スキーマの器はC2で導入）

現行の `cost_per_hour_usd` / `cost_per_1k_req_usd` の2固定フィールドを一般化し、**サービスごとに異なる課金メーターの組み合わせ**をデータで表現する:

```
Variant.pricing: [PricingComponent]
├─ component_id: String           … **明細の安定ID**（variant内で一意・kebab-case）。"uptime"/"requests"/"lcu"/"vcpu" 等
│                                    ①内訳(CostLine)の集計キー ②出典IDの語幹。**メーターでは足りない**——
│                                    FargateのvCPU時間とメモリGB時間は**どちらもUptimeHours**で、
│                                    メーターで集計すると画面で区別できず出典IDも衝突する（2026-07-30レビュー指摘）
├─ meter: BillingMeter            … 何で課金するか（下表）
├─ rate_usd: f64                  … 単価
├─ quantity_per_rate: f64 = 1.0   … 単価の基準量（例: $0.20/1000リクエストなら 1000。計算可能性の要）
├─ usage_basis: UsageBasis        … 計測元=何を数えるか（下記。既定はメーター毎に定義）
├─ pt_to_unit: Option<f64>        … 軸消費pt→請求単位の換算係数。**usage_basis=AxisConsumption のとき必須、それ以外は None**（ロード時に検証してエラー）
├─ fidelity: Exact | Approximate  … 実課金との対応精度（Approximate は note に理由必須）
├─ note: String = ""              … 近似の理由・実課金との差（図鑑・内訳表示に使用）
├─ source_ref: Option<String>     … 出典エントリの**安定ID**（URLではない）。`catalog-provenance.md#<provider>-<service>-<variant>-<component_id>`
│                                    例: `catalog-provenance.md#aws-ec2-t3micro-uptime`。**組み立ては `source_ref_for()` 1本**で、
│                                    `validate()` が形式一致を検査する（手書きのズレを防ぐ。実ファイルの見出し確認はゲーム層）
│                                    実URL・取得日時・全filters・SKU・rate code は `assets/catalog-provenance.md` の同ID見出しに置く（04 §Dα0 ★-2）
└─ unit_label: String             … 表示用単位（"時間", "1Kリクエスト"…表示専用・計算には使わない）
// free_tier: TODO——実装時は「量+期間(月次等)+適用範囲(アカウント/サービス/リージョン)」の3点が必要。
//            v1では構造体を予約せず、このTODOコメントのみ残す（2026-07-29レビュー反映）
```

**UsageBasis（計測元）**: `Received`（ノード受信数）/ `Served`（処理成功数）/ `Enqueued`（キュー投入数）/ `CacheHit`（ヒット分）/ `OriginRequest`（キャッシュミスでオリジンへ到達した分）/ `UnitUptime`（unit数×稼働時間）/ `AxisConsumption(cpu|mem|disk_io|net)`（シムv3の軸消費pt）。**同じPerRequestでもサービスで基準が違う**——例: CloudFront=エッジ受信（Received）、S3のGET=オリジン到達分（OriginRequest）——をデータで区別できる。

- **`OriginRequest` の基準（2026-07-30明文化）**: **キャッシュミスがオリジンノードへ到達した量**。オリジンが容量を超えて落とした分も「到達した」に含める（`Served` ではなく到達量で数える）ため、`Served` とは別物。**v1ではStorageはCacheのオリジンとしてしか到達されない**ので `Received` と同量になるが、意味が違うので別の計測元として保つ（将来 LB→Storage のような経路を足すときに分岐が要る）
- **`CacheHit` の基準**: エッジで返した量（`Received` × hit_ratio）。`Received`（ヒット+ミス）との使い分けは実サービスの課金ディメンションに合わせる

#### 計測元 × Role の対応表（**シムが実際に量を供給している組み合わせ**）

**サービスごとに「実額 / 近似 / 延期 / v1除外」をどう決めたかは [`assets/catalog-provenance.md`](../assets/catalog-provenance.md) §3 が正本**（★-2の値入れの前提）。

コストは `usage_basis` の**完全一致**で明細を拾う。つまり計測点の無い計測元を書くと**エラーにならず黙って0円になる**（2026-07-30レビューで発覚。設計はS3=OriginRequest/CF=CacheHitを想定していたのに計測点が無かった）。そのため対応表を正本として持ち、**`Catalog::validate()` がロード時に非対応の組み合わせを拒否**する。実装は `UsageBasis::is_metered_for(role)`。

| Role | UnitUptime | Received | Served | Enqueued | CacheHit | OriginRequest | AxisConsumption |
|---|---|---|---|---|---|---|---|
| LoadBalancer | ✅ | ✅ | — | — | — | — | ✅ |
| Compute | ✅ | — | ✅ | — | — | — | ✅ |
| Serverless | ✅ | — | ✅ | — | — | — | ✅ |
| Database | ✅ | — | — | — | — | — | — |
| Cache | ✅ | ✅ | — | — | ✅ | — | ✅ |
| Queue | ✅ | — | — | ✅ | — | — | ✅ |
| Storage | ✅ | ✅ | ✅ | — | — | ✅ | ✅ |

- **表とシムは対で保守する**。計測点を足したら表を開け、開けたら `sim_core/tests/pricing.rs` の網羅テストが「supportedと言うなら本当に請求が出る」ことを1組ずつ検査する（表だけ開けて計測点を忘れる事故の防止）
- **`Received` の定義**: **そのノードに到達した量**（自ノードの容量では切らない）。実サービスが「届いた時点」で課金するのに合わせた（ALB=接続が届けば課金・CloudFront=エッジ受信・S3=GETが届けば課金）。**既知の例外**: Cacheの計測点は容量で切った量を渡している（レガシー単価の値を1ビットも変えられないため）。差が出るのはCacheが容量超過時のみ。揃えるかは★-2で判断
- **2026-07-30に埋めた穴**: LoadBalancer の `Received`（実ALBのLCU≒処理量課金を近似するため。→ `assets/catalog-provenance.md` §3 alb）
- **軸消費の計測点（Dα0-4で追加）**: 各計測点の作業量 × そのノードの `workload` で供給する（Cache=受け入れた量・Storage/Compute/Serverless=処理できた量・Queue=投入量・LB=到達した量）。**Databaseだけ件数の計測点が無いので閉じたまま**
- **残る穴**: Database にリクエスト量の計測点が無い。ただし**汎用SSD(gp3)ではI/O課金が料金に含まれる**ため、v1の構成（db.t3.small + 汎用SSD）では発生せず計測点は不要（io1/io2 の variant を足すときに再検討）
- **同Roleのサービス間で明細を揃える**（2026-07-30 Dα0-4レビュー指摘）: 同じRoleで同じように振る舞うサービスに片方だけ明細を載せると、**ミッションの選択肢比較が歪む**（EC2だけに転送料を載せてASGに載せず、M5のEC2/ASG/Fargate比較がASG有利になった）。実物で課金されるものは揃えて載せ、除外するなら理由を図鑑に出せる状態にする
- **二重計上の注意**: 同じ量を指す計測元（Storageの `Received` と `OriginRequest` など）に両方の明細を置くと二重に請求される。これはカタログ作成側の責任で、検証では弾かない

| BillingMeter | 既定のusage_basis | fidelity | 実例 | 実装 |
|---|---|---|---|---|
| UptimeHours | UnitUptime | **Exact** | EC2/RDS/ALBの時間額 | **C2**（現行cost_per_hourの移行先） |
| PerRequest | サービス毎に指定（上記例） | **Exact** | Lambda呼出・S3 GET/PUT・CFリクエスト | **C2**（現行cost_per_1k_reqの移行先） |
| ComputeDuration | AxisConsumption(cpu) | **Approximate** | Lambda duration・Fargate | ✅**Dα0-4**（★-2でServed近似→軸ベースへ置換） |
| DataTransferOut | AxisConsumption(net) | **Approximate** | CF/EC2のアウト転送 | ✅**Dα0-4**（初出） |
| StorageGbMonth | —（状態量の導入後） | — | S3/EBS | スキーマ予約のみ |
| ProvisionedUnits | — | — | プロビジョンドIOPS等 | スキーマ予約のみ |

- **計算式**: コンポーネントのコスト = 計測量（usage_basisで数えた量）÷ quantity_per_rate × rate_usd
- **Approximateの換算規則**: 請求量 = 軸消費pt × `pt_to_unit`（スキーマ本体のフィールド・桁感を実勢に合わせた調整値）。**抽象ptはvCPU秒/GBへの厳密変換を保証しない**——内訳・図鑑には「≈近似」を明示表示（→ 07 §9.4）
- **旧フィールドとの優先規則（正本の競合排除・2026-07-29レビュー反映)**: `effective_pricing()` で解決——(a) `pricing` が非空ならそれを使用。**このとき旧2フィールドが非ゼロならロード時エラー**（曖昧なカタログを弾く）(b) `pricing` が空なら旧 `cost_per_hour_usd`/`cost_per_1k_req_usd` から生成する。生成する PerRequest の usage_basis は**Roleごとの旧実装挙動に対応させる**——LoadBalancer/Compute/Serverless/Database/Storage=`Served`、**Cache=`Received`**（ヒット+ミスの受信量。旧実装のCloudFront課金と一致）、**Queue=`Enqueued`**。quantity_per_rate=1000。これにより「既存RON・テスト無修正」「コスト数値一致」が成立（Dα0リグレッションで検証）
- **内訳の粒度（2026-07-30確定）**: `TickReport.cost_breakdown` / `SimSummary.cost_breakdown` は `Vec<CostLine>` で、**`component_id` 単位**に集計する（`CostLine { meter, component_id, amount_usd }`）。並びは**メーター宣言順 → component_id順**で固定（tickごとに順が変わると内訳UIがちらつくため）
  - 同じ `component_id` は**サービスを跨いでまとめる**（ec2/rds/albの "uptime" は1行）。請求の第一階層は「何で課金されたか」であって「どのノードか」ではないため。**ノード別の分解はインスペクタ（Dα0-6）の仕事**
  - 逆に**同じメーターでも `component_id` が違えば別行**（Fargateの vcpu / memory、ALBの uptime / lcu）
- **表示**: インスペクタに明細別の課金内訳、請求カーブは内訳つき（→ 05 §4）。「請求の読み方」自体が学びになる（M6の教材）
- 忠実性ポリシー（原則6）との関係: Exactメーターは実課金ディメンションに1:1対応し実額+出典記録、Approximateはfidelity+noteで正直に区別

### カタログのメタデータ
- `provider: String = "aws"`（→ §5）… **C2で実装済み**
- `as_of: String` … 性能・料金値の基準時点（図鑑で「2026年7月時点」等の表示に使用。値改定の履歴管理にも）… **実装済み**（2026-07-30・★-2）
- `sources: [String]` … 料金・仕様の出典URL（忠実性ポリシー=設計原則6の裏付け）… **未実装。同上**（メーター単位の出典は `PricingComponent.source_ref`。**フィールドは実装済みだが、安定ID形式の規約と `assets/catalog-provenance.md` への参照整合チェックは★-2で実装**）

### Role一覧（シム挙動＝コード側の拡張点）

| Role | 挙動 | 現在のサービス |
|---|---|---|
| LoadBalancer | 入口。配下ワーカーへ**容量加重**で分配 | alb |
| Compute | 処理。requires_db時はDB必須。Queueがあればenqueue | ec2, asg, fargate |
| Serverless | Computeと同挙動＋固定費0/従量課金が基本 | lambda |
| Database | 同期/非同期の書き込み終端 | rds |
| Cache | hit_ratio分を即served、missを下流へ。⚠️ **立つ位置は2つ**（2026-08-14・[docs/46](history/46-next-service.md) §12）——**最前段**（`edge_cache: true`）と**アプリ層**（`Compute → Cache → DB`）。⚠️ **どちらかは Role ではなくカタログの `edge_cache` が宣言する** | cloudfront（最前段）, elasticache（アプリ層） |
| Queue | **落とす代わりに並ばせる**。backlog状態を持ちワーカー容量+DB残容量でドレイン | sqs |
| Storage | 大容量の静的終端（Cacheのオリジン） | s3 |

将来Role候補: 監視（CloudWatch=置くと警報解放）、DNS/Entry（Route53）等 → スペック§11参照。

## 2. ミッション定義（assets/missions/missionNN.ron）

```
Mission
├─ id / title / brief: String   … briefは日本語可（UI表示はフォント同梱後）
├─ duration_min: u32            … 1 tick = 1分
├─ start_min: u32 = 0           … 開始時の壁時計（時計表示・昼夜表現用）
├─ seed: u64                    … 需要ジッタ（±5%）のシード。同シード同結果
├─ requires_db: bool            … trueならDatabase未接続のComputeは全失敗
├─ demand: [DemandPoint{t_min, rps}]  … 需要カーブ（線形補間・範囲外は端値）
├─ initial: InitialGraph        … 初期構成
│  ├─ nodes: [ServiceRef{service, variant}]
│  ├─ edges: [(usize, usize)]   … nodes列のインデックス組
│  └─ closed_gates: [usize] = []… 初期状態で門（SG）が閉じているノード
├─ placeable: [String] = []     … 追加・撤去できるサービスid
├─ editable_variants: [String] = [] … 追加不可だが設定（バリアント）変更可のサービスid
├─ clear: ClearConditions
│  ├─ budget_usd: f64           … ミッション期間中の運用コスト合計上限
│  ├─ p95_ms: f64
│  ├─ availability_pct: f64
│  └─ require_empty_queues: bool = false … 終了時にキュー滞留<100件を要求
└─ par_changes: u32             … ★3の基準となる想定変更回数
```

### C2で追加予定のフィールド（1ファイル自己完結のため）
- `chapter: u32 = 1` / `order: u32 = 0` … ミッション選択画面での章・並び順を**ファイル自身が持つ**（中央レジストリ不要）
- ~~`wiring: Auto | Manual = Auto`~~ ⚠️ **消した**（2026-08-14・[docs/47](history/47-manual-wiring-only.md)）——**配線は人手だけ**になったので**モードが1つも無い**。`assets/sandbox.ron` の行も消してある
- 正式版は `assets/missions/` の**ディレクトリ走査で自動発見**: ファイルを置けば登場、消せば消える（プロトタイプの埋め込みリストはC2で廃止）

### 変更回数の定義（eval共通。**正は 07 §5**）

初期構成からの**構成変更の合計** = ノード追加 + ノード削除 + インスタンスタイプ変更 + SG門の開閉 + **プレイヤーの手動接続・切断**。
数えない: **ミッション定義の initial.edges** / ドラッグ移動（見た目のみ）。
⚠️ **「自動生成された接続は数えない」という但し書きは消えた**（2026-08-14・docs/47）——**自動生成そのものが無い**。
★3: 変更 ≤ par ／ ★2: ≤ par×2 ／ ★1: それ以上（クリア時）。

## 3. 実行時モデル（グラフ）

```
Graph … 配置の有向グラフ。挿入順保持（決定性）
└─ Node { id: NodeId(u32), service: ServiceRef, gate_open: bool }
```
- **edgesが接続の正**（シムは最初から明示edgesで動く）
- ⚠️ **自動配線は無い**（2026-08-14・[docs/47](history/47-manual-wiring-only.md)）——**辺が生まれるのは3つの経路だけ**:
  **作者定義の `initial.edges`** ／ **プレイヤーの手動配線** ／ **取り込み**（`iac_core::flow` が参照を辿る）。
  ⚠️ **「どう繋ぐのが自然か」という規則（`auto_connections_for`）は消した**——**意見であって事実ではなく、
  正しさの基準が無いので番人が書けなかった**（docs/47 §1）
- ⚠️ **接続の可否はサービス単位で決める**（2026-08-14）——**Roleの表では書けない**。`Role::Cache` が**最前段とアプリ層の2つの位置**に立ち、⚠️ **Roleで両方を許すと `Cache → LB → Compute → Cache` の輪ができる**。**正本はコード**（`crates/game_app/src/board/wiring.rs::can_connect` / `service_flow_rank`）で、**経緯と固定した振る舞いは [docs/46](history/46-next-service.md) §12**——⚠️ **表をここに写さない**
- ⚠️ **配線は人手だけ**（2026-08-14・[docs/47](history/47-manual-wiring-only.md)）——**置いても辺は1本も張られない**。
  タイミングは**設計フェーズ＋実行中の一時停止時**、通常実行中は不可（→ 07 §5）。
  **不正な接続は検証して弾く**（`can_connect` ＋ リージョン ＋ VPC ＋ 非巡回の4条件）。
  ⚠️ **作者定義の `initial.edges` は自動補完しない**——**補完すると作者が意図した「未接続」を壊す**
  （例: M4のキュー接続課題）。⚠️ **未接続ノードは稼働しないが固定費は発生する**ので、
  **未接続バッジ**（`play/design/city.rs`）と左パネルの `{n} unconnected building(s)` で報せる
  > ⚠️ **2026-07-29 に入れた `wiring: Auto | Manual` の2モードは 2026-08-14 に消した**——
  > **`Manual` の「提案＋確認」も一緒に落とした**（**提案は `Auto` と同じ規則を呼んでいた**ので、
  > 残すと**維持コストだけが残る**）。経緯は docs/47 §1。

## 4. ミッション追加手順（コード変更ゼロ）

1. `assets/missions/mission06.ron` を上のスキーマで作成（既存ファイルをコピーして編集が早い）
2. 使うサービスが catalog.ron に無ければ variants/サービスを追記（既存Roleなら データのみでOK）
3. プロトタイプでは `mission_load.rs` の埋め込みリストとM1〜M5ボタンに1行ずつ追加（**正式版ではこの手順は不要**=ディレクトリ走査+chapter/order → §2）
4. `sim_core` にクリア可能性テストを1本書く（`mission0X_..._clears` 形式。想定解とpar/★を固定する——これが仕様書代わりになる）

### バランス調整の目安（テストで検証すること）
- 想定解の変更数 = par_changes（★3がちょうど取れる）
- 初期構成のまま放置 → 必ずFAILED
- 予算は想定解コストの1.2〜1.5倍程度に設定

## 5. スキーマ進化の予定: provider名前空間（C2で導入・マルチクラウド前提）

v1のデータはAWSのみだが、**C2（正式版移植）時に以下を導入**して名前空間を確保する（GCP/Azureのデータ自体は作らない）:

- Catalog: `provider: String` を付与（**C2で実装済み**）。**ファイル分割（`assets/catalogs/<provider>.ron`）と全カタログのマージローダは、C2ではなく「2つ目のプロバイダを追加する時」に実施**（2026-07-29修正——単一カタログしか無い段階でマージ機構を作るのはYAGNI。`catalog.ron` の物理移動もその時でよい）
- Variant: `pricing: [PricingComponent]` の器を導入（既存の cost_per_hour_usd / cost_per_1k_req_usd はserde互換の糖衣として維持 → 上記「課金明細モデル」）
- **リージョン（2026-07-29ユーザー決定・v1）**: Catalogに `regions: [Region { id, name, country_code, inter_latency_ms: {region_id: ms}, price_factor: f64 = 1.0 }]` を追加（`country_code`=ISO 3166-1。**国旗アイコン表示用**——同一国複数リージョンがあるため表示は国旗+都市名のセット）（実名使用・レイテンシ値は出典記録）。Mission に `regions: [String] = [既定1個]`、DemandPoint（または需要定義）に発生リージョン、ScenarioNode/配置ノードに所属リージョンを追加。**省略時は単一リージョン=現行挙動と一致**。ルール= [07](07-detailed-spec.md) §10
- ServiceRef: `(provider, service, variant)` に拡張。`#[serde(default)]` で provider="aws" とし**既存RON・セーブは無修正で互換**
- Mission: `provider: String = "aws"` を追加（v1は全ミッションaws。複数プロバイダ混在は将来の「多元世界ミッション」用に予約）
- 図鑑・セーブのサービス参照も (provider, id) をキーにする

### シミュレーター対応で追加予定（構想§11・ゲートDα通過後）
- ノード単位の**能力オーバーライド**（カスタムバリアント）: カタログ値を既定とし、Node側に `override: Option<Variant>` を持たせて上書き。**カタログは変更しない**（ゲームバランスと実験値の分離。保存はシナリオデータ側）

### Dα0で追加予定（シムv3・仕様はB1で確定 → [07](07-detailed-spec.md) §9）
- Variant: `resources: Option<Resources { cpu, mem, disk_io, net }>`（省略時は capacity_rps から均等プロファイルを導出=**現行挙動と同一**）
- Mission: ワークロードプロファイル（1リクエストあたりの軸別消費。例: 画像変換=CPU重、静的配信=ネット重）。省略時は均等
- Catalog: 図鑑用に軸特性の説明（c系=CPU / r系=メモリ / i系=IO 等のファミリー対応）

## 6. 拡張・追従の設計方針（まとめ・2026-07-29ユーザー要件）

| 拡張軸 | 設計 |
|---|---|
| **ミッション追加**（次々増える） | 1ミッション=1 RONファイル自己完結（章・順序もファイル内）+ ディレクトリ走査。**コード変更ゼロ・中央レジストリ無し**。回帰契約=ミッション毎の想定解テスト |
| **プロバイダ追加**（AWS→GCP/Azure） | provider名前空間（§5）+ Role抽象はクラウド共通 + SDK/書き出しはtrait境界（[03](03-architecture.md) §6） |
| **価格・機能の変化**（実勢は動き続ける） | サービス/バリアントは**append-only**（idは変更禁止）・フィールド追加はserde defaultで後方互換・**値の改定は全ミッション想定解テスト（cargo test）で保護**・`as_of`で基準時点を記録 |

## 7. シナリオ定義ファイル（シミュレーター用・フォーマット案 2026-07-29）

> 目的: **ゲーム外で書いたファイル1枚でシミュレーションを実行できる**ようにする（ユーザー要件）。「1分あたりのリクエスト数」「特定オブジェクトでの処理負荷」等をファイルで記述→箱庭モードで読み込み→実行。
> 位置づけ: 機能自体は構想§11（着手はゲートDα後）。ただし**型はミッションと共有**するため、スキーマの方向はB1で確定しておく。

```
Scenario（RON。serdeベースのためJSON受理も技術的には容易）
├─ id / title / description
├─ provider: String = "aws"
├─ start_min / duration_min / seed      … ミッションと同じ時間モデル（1 tick = 1分）
├─ demand: [DemandPoint{t_min, rps}]    … 「何時に毎分何リクエスト来るか」（線形補間）
├─ graph:
│  ├─ nodes: [ScenarioNode]
│  │  ├─ service: ServiceRef            … カタログ参照（provider含む）
│  │  ├─ override: Option<Variant>      … 能力オーバーライド（カタログ既定値の上書き）
│  │  └─ workload: Option<Workload>     … このノードでの1リクエストあたり処理負荷（CPU/メモリ/IO/ネット。シムv3）
│  └─ edges: [(usize, usize)] または auto_wire: true
└─ report: Option<ReportSpec>           … 出力したい指標の指定（省略可）
```

- **Mission = Scenario + クリア条件（clear / par / placeable / editable_variants）**という包含関係に整理する。共通化の時期は分割（2026-07-29レビュー反映）: **C2 = demand・graph（GraphSpec）などシムv2互換の共通部分のみ**（provider名前空間と同時）／**Workloadを含む統合 = Dα0**（シムv3とセット）／**Scenario読込機能の実装 = ゲートDα通過後**
- 読込UX: 箱庭モードの「シナリオを開く」+ **ファイル変更のホットリロード**（外部エディタで編集→即再実行のループ）
- 発展（§11）: sim_core は純Rustなので、**ヘッドレスCLI**（ゲーム起動なしでシナリオ→レポート出力）も安価に作れる
