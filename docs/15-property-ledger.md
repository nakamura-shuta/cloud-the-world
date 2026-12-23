# 15. サービスプロパティ台帳（Dα1-1）

> **この文書の役割**: 実AWSのプロパティをゲームでどう扱うか——その**方針・基準・サービスごとの判断の要点**を置く。
> 在庫としての一行サマリは [14-feature-backlog.md](14-feature-backlog.md) §4.1、
> 実装時期は 開発計画 Dα1-1 が正本。
>
> **情報の置き場所の分担**（粒度を混ぜないための取り決め）:
>
> | 何を | どこに | 粒度 |
> |---|---|---|
> | 在庫・進捗 | `docs/14` §4.1 | 数行＋進捗表 |
> | **方針・基準・サービス別の要点** | **この文書** | 設計文書 |
> | プロパティ1件ごとの判断理由 | `tools/judgements/<service>.py` | コード内コメント（noteに書ききれない背景も） |
> | 機械可読な全件 | `assets/property-ledger.tsv` | データ（**生成物**） |
>
> 分けた理由: docs/14 は「何が実装済みで何が候補か」の**在庫一覧**なのに、
> 3サービス分を書いた時点で§4.1が全体の70%（346行）を占めた。9サービス終える頃には
> 在庫一覧として読めなくなる（2026-07-31に分離）。

## 目次

- [方針と基準](#サービスプロパティの忠実な再現-優先度-高2026-07-30ユーザー指定) — 何を持つか・4状態の意味・列挙の元ネタ・工程
- [容量とワークロードの分離](#容量とワークロードの分離ec2の判断より前に決めた) — **rpsは導出値**（設計の正本は docs/16）
- [サービス別の判断](#サービス別の判断) — **9サービスすべて判断済み**（460行）

## サービスプロパティの忠実な再現（🔨 **優先度: 高**・2026-07-30ユーザー指定）

**この項目の狙い**: **実システムで設定できるプロパティを、ゲームのデータモデルでも同じだけ保持できる状態にする**
（＝全プロパティ対応。UIに一律で並べることとは別。下記「目標」）。
本作は**システム設計を再現するゲーム**なので、プロパティ集合の一致そのものが価値である
——「タグを付ける」「Multi-AZにする」「並行実行を予約する」は、実際の設計で必ず通る判断だから盤面にも在るべき。

**採用基準は「シムに効くか」ではない**（この点は初版・第2版とも間違えてユーザーに2度指摘された。下記「採用の基準」）。
効果の有無は**持ったあとの実装の深さ**にだけ使い、**シム効果は後付けでよい**（2026-07-30ユーザー指示）。

**目標は「全プロパティ対応」**（2026-07-30ユーザー判断で確定）。
本作は**正確なシミュレータとしての側面**を持つので、**データモデルとして全項目を保持できる**ことを目指す。
レビューでは「RDSだけで81項目・9サービスで数百項目をUI・セーブ・依存検証まで作るとCFnフォーム再現ツールになる」
（※この81は当時の旧調査値。**現行台帳では99**）
という反対意見が出た（2026-07-30）。**懸念は妥当だが、対象が違う**ので次のように分けて両立させる:

| | 方針 |
|---|---|
| **データモデル** | **全項目対応**。保持・シリアライズ・IaC往復ができる（＝正確なシミュレータ／CFnインポート・書き出しの土台） |
| **UIの露出** | **段階的**。全項目を一律にフォーム化はしない——よく使う項目を前面、残りは詳細（折りたたみ）で触れる形にする |
| **シム効果** | **段階的**（後付けでよい）。効かせた項目にはテストを付ける |
| **依存検証** | **段階的**。型・列挙・範囲は台帳から機械的に、相互依存は必要になったものだけ |

つまり「全項目を**持つ**」は目標、「全項目を**同じ重みでUIに並べる**」は目標ではない。

いまは**料金だけが実額化されていて（★優先-2）、プロパティは実質2つしか無い**。
台帳を作ると「実物に在ってゲームに無いもの」が一覧になり、そのままTODOになる。
**CLI/CDKの列を入れる理由**は、ゲームで学んだことを実務の操作に接続するため
（図鑑の「4部フォーマット」と直結し、CDK書き出し/CFnインポートの写像先そのものにもなる）。

**現状の実装（2026-07-30に `assets/catalog.ron` を集計した実測）**——variantが持つフィールドはこれだけ:

| サービス | Role | 実装済みフィールド | 課金メーター |
|---|---|---|---|
| alb | LoadBalancer | `capacity_rps` / `base_latency_ms` | UptimeHours, PerRequest(LCU近似) |
| ec2 | Compute | `capacity_rps` / `base_latency_ms` | UptimeHours, DataTransferOut |
| asg | Compute | + `elastic`(`min_units`/`max_units`/`target_util`) | UptimeHours, DataTransferOut |
| fargate | Compute | + `elastic`(+`scale_per_min`) | UptimeHours(vCPU/メモリの2明細), DataTransferOut |
| lambda | Serverless | `capacity_rps` / `base_latency_ms`（メモリは**別variant**として表現） | PerRequest, ComputeDuration |
| sqs | Queue | `capacity_rps` / `base_latency_ms` | PerRequest |
| s3 | Storage | `capacity_rps` / `base_latency_ms` | PerRequest |
| cloudfront | Cache | + `hit_ratio` / `scope: Global` | PerRequest, DataTransferOut |
| rds | Database | `capacity_rps` / `base_latency_ms` | UptimeHours |

> つまり**多軸リソース（`resources`）を明示しているサービスは1つも無く**、全サービスが互換規則（4軸すべて `capacity_rps`）で動いている。
> Dα0-3で機構は入ったが**データが入っていない**状態（07 §9.5の「Roleごとの既定ワークロード値はDα1で決める」がここに対応）。

**作業の単位（サービスごとに1行ずつ埋める）**:

| 列 | 中身 | 備考 |
|---|---|---|
| 実AWSプロパティ | CFn仕様上のプロパティ名 | 列挙元はCFnリソース仕様（下記）。値は**一次資料で裏取り**（06 原則6） |
| CLI | `aws <service> <op> --<flag>` | 図鑑の「実際にどう作るか」に使う |
| CDK | L2コンストラクタのprops名 | CDK書き出し（Dβ2）・CFnインポートの写像先そのもの |
| ゲーム内での保持 | ✅持っている / 🔨器を作れば持てる / ➖v1では持たない（**理由必須**） | 「値は固定で変更不可」も明記する |
| シム効果 | ✅効いている / ➖効かない（実物でも性能に影響しない） / 🔨効くはずだが未実装 | **➖と🔨を必ず区別**する |
| 学び | 図鑑で何を教えるか（誤解しやすい点） | 例「Multi-AZは可用性が上がるが料金は約2倍」 |

**採用の基準は「忠実性」——効果の有無ではない（2026-07-30ユーザー指摘で全面修正）**

初版と第2版はどちらも「そのプロパティがシム/請求/図鑑のどれかに効くか」を採用基準にしていた。**これが誤り**。
本作は**システム設計を再現するゲーム**なので、**実システムでそのリソースに設定できるプロパティが揃っていること自体が目的**である。
効果の有無は「そのプロパティを持つか」の判断には使わず、**持ったあとの実装の深さ**にだけ使う。

- ❌ 「タグはシムの数値に効かないので入れない」 → 実システムでは必ず設定する項目なので**入れる**
- ❌ 「暗号化設定は挙動が変わらないので飾り」 → 設計時に決める項目なので**入れる**
- ⭕️ 「タグは持つ。当面は請求のタグ別内訳にだけ効かせ、ガバナンス検査は後で」 ← 深さの判断はこちら

**台帳の4状態**（全項目を調べたうえで、各項目をこれに割り振る）:

| 状態 | 意味 | 保持 | UI | シム効果 |
|---|---|---|---|---|
| ✅ **モデル化** | 盤面の設計判断として意味がある | する | **前面**に出す | ✅効く / 🔨これから効かせる |
| 📦 **保持のみ** | 実物には在るが、v1では盤面の判断にならない（エンジン内部設定・復元操作・監視の細部など） | **する**（＝IaC往復と図鑑で使える） | 詳細（折りたたみ）に置く。**編集不可**（2026-08-04・docs/18 §5.5.1） | ➖付けない |
| 📥 **取り込みのみ** | **`readOnly`**（設定できない出力値）。実IDや状態など | **する**（実状態のimportで入ってくる） | 詳細に置く | ➖付けない |
| ➖ **持たない** | **安全上の理由に限る**（秘密情報）。**理由必須** | しない | 出さない | — |

> **📥 は往復契約（[docs/17](history/17-roundtrip-contract.md) §2）で追加した**（2026-07-31）。
> それまで `readOnly` は自動で➖にしていたが、**➖は「持たない」なので誤り**だった——
> 実アカウントから取り込むとインスタンスIDも公開IPも状態も**入ってくる**し、
> 捨てると取り込んだ構成を正しく表示できない。一方これらは入力ではないので
> **書き戻すとテンプレートが壊れる**。だから「**取り込む・書き出さない**」を別の状態にした。
> 該当は**61行**（全サービス合計）。
>
> あわせて **`deprecated` の自動➖もやめた**。非推奨でも**設定はできる**ので、
> テンプレートに書いてあれば往復させる必要がある（→📦）。
> 「非推奨だから持たない」は事実ではなく判断で、実際 `TdeCredentialPassword` は
> **非推奨かつ秘密の本文**——理由が違うのに同じ扱いになっていた。

> **2026-07-31 追記（優先順位の変更）**: ユーザー指示により、**実システムのimportとCDKエクスポート**が
> ミッション量産より優先になった（docs/16 §11.6）。**この台帳の判断基準は変えなくてよい**——
> 📦の定義がもともと「保持する＝**IaC往復と図鑑で使える**」で、➖を秘密情報だけに限っているため、
> **最初から往復前提の分類になっている**。変わるのは**順序**（台帳の判断と「器」を先にやる）。
>
> **判断時に足す視点**: 「シムに効くか」だけでなく「**往復で失われてよいか**」を見る。
> シムに効かなくても**実構成を表すのに要る**なら📦（保持する）が正解で、➖にしてはいけない。

> **感度の列**（`sensitivity`）は状態とは**独立の軸**（docs/17 §6.1）。
> `normal` / `may-secret`（自由記述に秘密が混ざりうる）/ `has-sensitive-child`（**子に感度がある**）/
> `secret`（秘密の本文）/ `pending`（未判断）。**サービスごとに全プロパティを明示**し、
> 生成器がキー集合の一致・**1キーが複数行に効いていないこと**・
> `has-sensitive-child` と `SENSITIVE_PATHS` の対応を検査する（抜けも余りも終了コードを落とす）。

> **必須の組**（2026-11-16・docs/69）: 必須は「**各組から少なくとも1つ**」で扱う。
> 無条件の必須（生スキーマの `required` → `flags` の `required`）は**1つだけの組**、
> CFn の「Required: Conditional」（例: EC2 の `ImageId` か `LaunchTemplate`）は**2つ以上の組**で、
> 後者は生スキーマに載らないので `tools/judgements/<service>.py` の `REQUIRED_ANY` に人が書く。
> **行にならない判断**なので TSV を通らず、`SENSITIVE_PATHS` と同じく生成器が Rust の表（`REQUIRED_ANY`）へ出す。
> 生成器は**組の中身が台帳の行に在ること**を検査する。読む入口は `ledger::required_groups` の1つ。

**➖を「安全上の理由」に限定するのが要点**。「量が多いから」「効果が無いから」で➖にすると
正確なシミュレータという性格が崩れるので、それは📦（保持はする・UIは詳細）に落とす。
一方で `MasterUserPassword` のような秘密情報は**セーブファイルに書きたくない**ので、
ここは忠実性より安全原則を優先する（庭園モードと同じ判断。02 §1.3）。

**これは docs/06 原則6（実サービス詳細準拠）の拡張**である。原則6は「料金=実額・挙動=意味論・容量=近似」と
**値**について定めていたが、**プロパティ集合そのものの忠実性**は定めていなかった。ここで足す。

**➖と🔨を分けるのが要点**——「効かない」と「まだ効かせていない」を同じ印にすると、
**実装の抜けが仕様として固定されてしまう**（`pt_to_unit` の取りこぼしと同じ失敗の形）。

**列挙は記憶ではなく網羅できる資料から行う**:
**CloudFormationのリソース仕様**（そのリソースのプロパティ全集）を起点に、CDK L2のprops・CLIの `create-*`/`update-*` を突き合わせる。
アシスタントの記憶から並べると**抜けるし偏る**——実際、初版は性能と料金のつまみに偏って**タグとLambdaの並行実行設定が落ちていた**（ユーザー指摘で発覚）。
CFn仕様が起点なら「全部見た上でこの状態」と言える。

**実装の順序: プロパティを「持つ」が先・「効かせる」は後付け**（2026-07-30ユーザー指示）。
これは工程として都合が良い——前半は**シムに触らないのでゴールデン15本が不変**で、
数値が動くのは後半だけになる。検証の境界がはっきりする。

| 段 | 内容 | ゴールデン |
|---|---|---|
| **a0（台帳）** | CFn仕様から全項目を棚卸しし、4状態へ割り振る。**機械可読な形式**にして器の定義を生成できるようにする。コードは書かない | **不変**（コード未変更） |
| **a（持つ）** | プロパティを**保持できる器**を作り、台帳から定義を流し込む。UIは✅を前面・📦を詳細に。シム効果は付けない（全て🔨または➖） | **不変**（シム未変更） |
| **b（効かせる）** | 🔨のプロパティを順に**効かせる**（容量・レイテンシ・料金構造・挙動）。効かせた項目にテストを付ける | **変わりうる**（1度ずつ更新し理由を残す） |

**規模の見立て**: CFnのプロパティ数はリソースによって数十〜100個規模（RDSのDBInstanceは**台帳で99行**）。
9サービスで数百項目になるので、**a（持つ）の中でもUIに出す順に段階を切る**。
ただし**「効果が無いから捨てる」「量が多いから捨てる」という切り方はしない**——
UIの後回しは📦（保持のみ）で表し、➖にするのは安全上の理由（秘密情報）だけ。

1. **設計時に決めるプロパティ**（構成図を描く時点で決める。インスタンスクラス・Multi-AZ・並行実行・ストレージ種別・タグ・配置）
2. **運用で決めるプロパティ**（バックアップ保持・監視・ログ保持・メンテナンス時間帯）
3. **稀・詳細**（パラメータグループの個別値など）

**プロパティの6分類**（棚卸しの軸。分類ごとに受け皿が違う）:

| 分類 | 例 | 現状のゲーム側 |
|---|---|---|
| A. 性能・容量 | インスタンスタイプ、Lambdaのメモリ量、**予約並行数**、IOPS | `capacity_rps` のみ（多軸は未使用） |
| B. 料金構造 | Multi-AZ、ストレージクラス、Price Class、**プロビジョニング済み並行数**、ログ保持期間 | 料金は実額だが**構造を変える設定は無い** |
| C. 可用性・耐障害 | Multi-AZ、AZ配置、ヘルスチェック、DLQ、タイムアウト、リトライ | 未実装（`require_empty_queues` が近い） |
| D. セキュリティ・権限 | SG、IAMロール、暗号化、パブリックアクセスブロック | **SG=門は実装済み**。IAMは§11 |
| E. 運用・ガバナンス | **タグ**、命名、監視設定、バックアップ保持 | 未実装 |
| F. ネットワーク配置 | VPC/サブネット、public/private、NAT経路 | 未実装（§1の💡「パブリック/プライベートの可視化」が受け皿） |

**⚠️ 最大の設計上の穴（この作業の本体）**: **いまのデータモデルには「シムに効かないプロパティを置く場所が無い」**。
`Variant` が持つのは `capacity_rps` / `base_latency_ms` / `resources` / `pricing` / `elastic` / `hit_ratio` だけで、
タグや暗号化設定を**記録すること自体ができない**。忠実性を方針に据えるなら、
**まずプロパティを保持する器を作る**のが最初の実装になる（下の設計判断1）。

**見本: `AWS::RDS::DBInstance` を仕様から棚卸しした結果**（**全99プロパティ**）

> ※当初は公式ドキュメント（User Guide）を実読して**81個**と数えていたが、
> a0で採った **CFn Registryスキーマでは99個**だった（Registryは出力専用プロパティも含むため）。
> **台帳の正は99**で、以下の数字もそれに合わせてある。

列挙が現実的かを確かめるために1リソースだけ実際にやってみた。**99個**あり、ゲームが相当物を持つのは
`DBInstanceClass`（≒variant）だけで、`MultiAZ` / `StorageType` / `Iops` / `StorageThroughput` /
`BackupRetentionPeriod` / `PubliclyAccessible` / `StorageEncrypted` / `DeletionProtection` / `Tags` は**1つも無い**。

段階の切り分けの見本（この分け方を9サービスに適用する）:

| 段 | RDSでの例 | 扱い |
|---|---|---|
| 1. 設計時に決める | `DBInstanceClass` `MultiAZ` `StorageType` `Iops` `StorageThroughput` `AllocatedStorage` `MaxAllocatedStorage` `EngineVersion` `PubliclyAccessible` `VPCSecurityGroups` `DBSubnetGroupName` `Tags` `StorageEncrypted` `DeletionProtection` | **前半(a)で持つ** |
| 2. 運用で決める | `BackupRetentionPeriod` `PreferredBackupWindow` `PreferredMaintenanceWindow` `MonitoringInterval` `EnablePerformanceInsights` `EnableCloudwatchLogsExports` `AutoMinorVersionUpgrade` | 前半(a)の後段 |
| 3. 📦保持のみ（持つがUIは詳細・シム効果なし） | `SourceDBInstanceIdentifier` `RestoreTime` `UseLatestRestorableTime` `DBSnapshotIdentifier`（復元・移行の操作）／`Domain*` 系（AD参加）／`CharacterSetName` `NcharCharacterSetName` `Timezone` `OptionGroupName` `DBParameterGroupName`（エンジン内部の設定）／`CACertificateIdentifier` `LicenseModel` など | 📦 |
| 4. ➖持たない（**秘密の本文のみ**） | **`MasterUserPassword` だけ**（パスワードの本文。セーブに書かない——庭園モードの安全原則と同じ。02 §1.3）。※`MasterUserSecret`・`DomainAuthSecretArn`・`KmsKeyId`・`PerformanceInsightsKMSKeyId`・`ManageMasterUserPassword` は**識別子・参照・フラグであって秘密の本文ではない**ので📦（2026-07-30に方針を確定） | ➖ |

**この実測から分かったこと**:

1. 9サービス×数十〜80個なので**台帳は数百行規模**になる。機械的だが量があるので、
   **台帳づくり自体を1ステップ(a0)として切り出す**（コードの前に台帳をレビューできる形にする）
2. **全項目対応なら台帳は機械可読にする**。数百項目のプロパティ定義を手書きでRONへ写すのは
   現実的でなく、写し間違いも検出できない。**台帳をTSV/RONで持ち、そこからカタログのプロパティ定義を生成する**
   （または起動時に読む）形を a0 の成果物の形式として検討する。★優先-2で `catalog-provenance.md` を
   人間向けの散文にしたため機械照合できていない反省がここに効く
3. **➖（持たない）は秘密情報だけになった**。復元操作やエンジン内部設定は「対象範囲の外」ではなく
   📦保持のみ——**正確なシミュレータを目指す以上、記録できることに価値がある**（ユーザー判断 2026-07-30）

**候補として洗い出しておくプロパティ**（※**すべて要裏取り**。ここは作業の入口を作るための下書きで、確定事項ではない）:

- **ec2**: インスタンスファミリー（c/m/r/t）→ **4軸プロファイルの差**（cはCPU寄り・rはメモリ寄り）。t系のバースト（CPUクレジット）。EBSのIOPS/スループット → IO軸
- **asg**: スケーリングポリシー種別（ターゲット追跡/ステップ/予測）・クールダウン → `scale_per_min` の一般化
- **fargate**: vCPU/メモリの組み合わせ制約（0.25vCPU=0.5〜2GBのような対応表）→ variantの妥当性検証
- **lambda**: メモリ量 → **CPU性能が比例して上がる**（実物の重要な挙動。現状は別variantで近似）／**予約並行数(Reserved concurrency)** → そのFunctionの同時実行上限を固定し、**アカウントの並行実行プールから確保して他Functionに奪われないようにする**（＝容量上限＋他ノードの容量を食う。`capacity_rps` 1本では表せない）／**プロビジョニング済み並行数(Provisioned concurrency)** → 実行環境を事前に初期化＝**コールドスタート消滅（レイテンシ）＋アイドルでも課金（固定費）**（`elastic` の `min_units` と `base_latency` の両方へ写像できる）／タイムアウト・DLQ → 溢れの表現
- **rds**: インスタンスクラス・**Multi-AZ**（可用性と料金2倍）・ストレージ種別(gp3/io2)→ IO軸・リードレプリカ → 読み取りのファンアウト（Dα1-0②の辺定義と接続する）
- **sqs**: 標準/FIFO（スループット上限が別物）・可視性タイムアウト・DLQ → 溢れの表現
- **s3**: ストレージクラス（Standard/IA/Glacier）→ レイテンシと料金のトレードオフ・リクエスト種別（GET/PUT）
- **cloudfront**: TTL → `hit_ratio` の**導出元**にする（いまは直接指定＝プレイヤーが実務で触る値ではない）・Price Class → 料金係数・オリジンシールド
- **alb**: アイドルタイムアウト・クロスゾーン負荷分散・ヘルスチェック間隔 → 障害時の切り離し表現
- **全サービス共通（分類E）**: **タグ** → **コスト配分タグとして請求内訳をタグ別に切れる**。`cost_breakdown` は既に明細別に持っているので**切り口を足すだけ**で「どのシステム/チームがいくら使ったか」という実務そのものの問いが遊びになる（タグを付け忘れた分が『用途不明』に落ちる、まで表現できる）。命名規則・必須タグの検査はガバナンスの題材

**a0 の進捗（2026-07-30）**

✅ **骨の生成まで完了**（当時454行。**その後 CloudFront の `CachePolicyConfig` を1段展開して460行**）。
`assets/property-ledger.tsv` と生成ツール（`tools/`）を追加した。

- **列挙元は CloudFormation Registry のスキーマ**（旧 Resource Specification は凍結済みなので採らない）。
  取得は公式に文書化された読み取り専用API `aws cloudformation describe-type`
  （エンドポイント= `cloudformation.ap-northeast-1.amazonaws.com`）。
  **取得日時・取得方法・リソース型ごとの SHA-256 を台帳冒頭に記録**してある（ユーザー指定の監査要件）
- **生スキーマはリポジトリに置かない**（サイズ・再配布）。台帳＝判断を含む成果物だけをコミットする。
  再生成には AWS 読み取り権限が必要（手順は台帳のヘッダに書いてある）
- **判断ではない行は自動で振った**: `readOnly`（出力値・設定できない）は**📥（取り込みのみ）**。**61行**。
  **`deprecated` は自動で決めない**（2026-07-31変更）——非推奨でも設定はできるので判断が要る
- **【履歴・a0 完了時点の記録】** 残り **387行が判断待ち**（state / sim_effect / note）。これが a0 の本体だった。
  → **2026-07-31 に9サービス460行すべて判断完了**（上の「A 完了」節が現在地）
- **対象境界を明文化**した: `SERVICE_RESOURCES`（含める19型＋理由）と `EXCLUDED_RESOURCES`（対象外29型＋理由）。
  対象外リストは台帳ヘッダにも書き出す——「調べた上で持たない」と言える状態にするため
- 構造の契約は `crates/game_app/tests/ledger.rs` が固定（➖には理由必須・状態は4値のみ・
  カタログのサービスIDと一致・1サービスが複数リソースに跨ること・展開は1段まで）

> ⚠️ **ポート関連のプロパティは判断が保留になる**（2026-07-30にタスク登録した
> 「任意の場所→任意のポートへの任意アクセス」が先に決まらないと確定できない）。
> ALBの `Listener.Port`/`Protocol`、RDSの `Port` などが該当する。
> **いまは📦にして、その設計が決まったら✅へ昇格する**（noteに保留の理由を書く）——
> 先に✅にしてしまうと「盤面の判断になる」と宣言したのに置き場所が無い状態になる。

## 容量とワークロードの分離（EC2の判断より前に決めた）

> 📄 **設計の正本は [16-resource-model.md](16-resource-model.md)**（SoW）。ここには台帳の判断に効く要点だけ置く。

**`capacity_rps` は AWS の事実ではない**（2026-07-31ユーザー指摘）。rps は
`min over axes(容量 ÷ 1リクエストの消費)` の**導出値**で、2つは出所も持ち主も違う:

| | 出所 | 持ち主 | 台帳での扱い |
|---|---|---|---|
| **容量**（vCPU・GiB・IOPS・帯域） | **AWSの事実** | カタログ | **料金と同じ**——出典付きで裏取りする |
| **1リクエストの消費** | **アプリ次第** | ミッション / サンドボックス | 出典という概念が無い。**`source_ref` を付けない** |

**さらに性能モデルはRoleごとに別物**——ALBに vCPU は無く（そもそも固定の性能上限が無い）、SQS/S3 にメモリは無い
（計測点が `Received`/`Enqueued`/`OriginRequest` と分かれているのがその証拠）。
**4軸のrps式に載せるのは Compute / Database / Serverless だけ**で、
ALB=`ServiceManagedScale`（**固定の性能上限を持たない**。LCUは課金量の正規化単位であって性能天井ではない） /
CloudFront=`CacheModel` / SQS=`QueueQuota` / S3=`StorageRequestModel` に分ける（docs/16 §3.1）。
軸の有無は `Present(CapacityFact)` / `Absent{reason}` でカタログが宣言する（`Option` にしない＝書き忘れと区別する）。

> ⚠️ **EC2・Lambda の判断はこの決定に依存する**。実単位化すれば
> 「インスタンスタイプ / メモリ量 → 4軸の容量」が本物の対応になるので、
> 判断の note は docs/16 を参照して書く。**いまは「✅モデル化 / 🔨未実装」**が正しい状態。

## 台帳を直すのは**シム効果を入れたコミットと同じコミット**（2026-08-04）

**シムに効かせたら、台帳の正本（`tools/judgements/`）も同じコミットで直す。**

> **同じ抜けを2度やった**——
> `ReservedConcurrentExecutions`（2026-08-03発覚）と
> `ProvisionedConcurrencyConfig`（2026-08-04発覚）。
> どちらも**実装は終わっているのに台帳が `🔨` のまま**で、
> しかも**訂正が生成物のTSVにしか入っておらず、再生成すれば黙って戻る**状態だった。

守ること:

| | |
|---|---|
| **正本は `tools/judgements/<service>_.py`** | `assets/property-ledger.tsv` は**生成物**。TSVだけ直しても再生成で消える |
| **同じコミットで直す** | 「後で台帳を直す」は**必ず忘れる**。実装のコミットに含める |
| **`state` も見る** | 効かせたなら `📦 → ✅`（保持だけではなくなったので）。**`state` は編集可否も決める**——`📦` は詳細表示のみで**編集不可**、`✅` にした時点で**編集できるようになる**（docs/18 §5.5.1）。**この追従にリストは要らない** |
| **番人を2つとも通す** | 下の表のとおり。**`--check` だけでは判断ソースとのずれは見つからない** |
| **docs/15 の件数も直す** | サービス別の見出しの内訳（`tests/ledger.rs` が機械照合する） |

### 番人は**2段ある**（2026-08-04）

台帳は **判断ソース → TSV → Rust** と2回生成する。**段ごとに番人が要る**——
片方だけだと、もう片方の再生成し忘れが緑のまま通る。

| 段 | 番人 | 守っている契約 |
|---|---|---|
| 判断 → TSV | `python3 tools/judgement_check.py` | `tools/judgements/` の**全判断**が、TSVの `state` / `sim_effect` / `cdk_prop` / `cli_flag` / `note` **5列と一致**し、**ちょうど1行**に対応する。**照合した件数も固定**（`EXPECTED_JUDGEMENTS`）——判断キーを消しても「0件照合して緑」にならないように。判断を増減したらこの数も同じコミットで直す |
| TSV → Rust | `python3 tools/property_defs.py --check assets/property-ledger.tsv crates/iac_core/src/ledger_generated.rs` | 生成済みの `ledger_generated.rs` がいまのTSVから作れるものと一致する |

**どちらも `cargo test --workspace` で走る**（`crates/game_app/tests/ledger.rs`）ので、
手で思い出す必要は無い——**思い出す形の規約は守れなかった**、というのがこの節の由来。

> **なぜ判断→TSVの段が要るのか**: `--check` は **TSV → Rust しか見ない**ので、
> **`tools/judgements/` を直してTSVを再生成し忘れる**と通ってしまう。実際そうなっていた——
> `Function.Timeout` と `Function.EphemeralStorage` の note が
> **判断ソースより古いまま数コミット生き延びた**。上の「同じコミットで直す」を
> 文章で決めた直後の再発なので、**番人にした**。
>
> `note` の一致は**2通り**（判断そのもの / スキーマ由来の note に ` / ` で継いだ形）。
> 部分一致で緩めると今回のずれがそのまま通るので、**そこは緩めない**
> （`tools/test_judgement_check.py` が、緩めたら落ちることを確かめている）。

---

## サービス別の判断

> 各見出しの `（✅a / 📦b / 📥c / ➖d）` が**内訳の唯一の置き場**。
> 本文に数値を書くと片方が古くなるので書かない（docs分離のときに実際にずれた）。
> `crates/game_app/tests/ledger.rs` が台帳の実数と照合している。

### rds — 104行（✅16 / 📦69 / 📥17 / ➖2）

**ここで線引きの基準を確定した**（他8サービスへ適用する）。

**➖はちょうど2件**（`MasterUserPassword` と `TdeCredentialPassword`＝どちらも秘密の本文）。
出力値16件は📥（取り込みのみ）へ、非推奨は判断して📦へ移した（2026-07-31・docs/17 §2）。

| 判断 | 基準 | RDSでの例 |
|---|---|---|
| ✅ モデル化 | **盤面で選ぶと結果が変わる**（性能・可用性・料金構造・公開範囲） | `DBInstanceClass` `MultiAZ` `StorageType` `Iops` `StorageThroughput` `AllocatedStorage` `MaxAllocatedStorage` `PubliclyAccessible` `VPCSecurityGroups` `DeletionProtection` `Tags` `BackupRetentionPeriod` `EngineVersion`（**13件**＝見出しと一致） |
| 📦 保持のみ | 実物では設定するが、**v1では盤面の判断にならない**（運用の時間帯・監視・エンジン内部設定・復元操作・AD参加・レプリカ） | `Engine`（**v1はPostgreSQL固定で選ばせない**）`PreferredMaintenanceWindow` `MonitoringInterval` `DBParameterGroupName` `RestoreTime` `Domain*` `PromotionTier` … |
| ➖ 持たない | **秘密の「本文」のみ**（セーブに書かない） | `MasterUserPassword` のみ |

**線引きで迷った点と決め方**（同じ判断が他サービスでも出る）:

- **➖は「秘密の本文」だけ**（2026-07-30レビューで確定）。識別子・ARN・参照は📦にして、
  **保持する / UIではマスクする / 値を解決しない・外部へ送らない**で扱いを分ける。
  この分け方にすると「秘密かどうか」で迷わなくなる——**迷うものは全部📦**になる。
  結果、RDSの手動➖は `MasterUserPassword` **1件だけ**になった
  （`KmsKeyId`・`DomainAuthSecretArn`・`MasterUserSecret` は識別子/参照なので📦）
- **ユーザー名は秘密ではない**（`MasterUsername` は📦）。パスワード本文だけ➖
- **フラグ自体は秘密ではない**。`ManageMasterUserPassword` は📦で、図鑑では
  「パスワードを持たない設計」の題材になる
- **運用の時間帯（バックアップ/メンテナンス窓）はジョブ（07 §11.2-2）と役割が重なる**。
  いまは📦にし、bで「自動ジョブとして表現するか」を判断する
- **✅でも `sim_effect` は🔨が普通**。「盤面の判断になる」と「もう効いている」は別。
  RDSは✅=13件すべて🔨——`VPCSecurityGroups` は門としてSGの**概念**は表しているが、
  グループIDも関連付けも保持していないので**厳密には未実装**（近似である旨をnoteに明記）
- **「効かない」と「まだ効かせていない」を混ぜない**。`DeletionProtection` は
  シムの数値には効かないが**『撤去できない建物』として効かせる予定**なので➖ではなく🔨
- **v1で選ばせないものは📦/➖に揃える**。`Engine` は「PostgreSQL固定」なので✅にしない
  （✅/➖の組み合わせは「盤面の判断なのに効かせない」という矛盾した状態になる）

**CLI/CDK列の裏取り方法**（記憶で書かない）:
- CLI: `aws rds create-db-instance help` を**ローカル実行**してフラグ名を突き合わせた（96個中、使う24個を照合）
- CDK: 公式APIリファレンス `aws-cdk-lib.aws_rds.DatabaseInstanceProps` を実読
- **一対一でない箇所は空欄にして理由をnoteへ**: `Tags` はCDKに専用propsが無く `Tags.of(...)`、
  `DBSnapshotIdentifier`/`RestoreTime` はCLIでは別コマンド（`restore-db-instance-*`）

### alb — 62行（✅11 / 📦39 / 📥12 / ➖0）

**➖は0件**。出力値12件は📥（取り込みのみ）。

**手動➖が0件**——秘密情報を持たないサービスなので、基準どおりなら当然こうなる（RDSは`MasterUserPassword`の1件だけだった）。

✅にしたもの: `LoadBalancer.Scheme`（internet-facing/internal＝**§11のパブリック可視化の中核**）/
`SecurityGroups`（RDSと同じ近似）/ `Tags` /
**ヘルスチェック5件**（`HealthCheckEnabled` `HealthCheckIntervalSeconds` `HealthCheckTimeoutSeconds`
`HealthyThresholdCount` `UnhealthyThresholdCount`）/ `Targets`（**部分対応**・唯一の✅効果）/
`TargetGroupAttributes`（**分配アルゴリズムが中に在る**）

**✅の書き方でレビュー指摘を受けた2点**（他サービスでも同じ判断が出る）:
- **`LoadBalancer.Type` は📦**（✅から変更）。v1はALBのみで選ばせず、NLB/GWLBの実装予定も未確定なので、
  RDSの `Engine` と同じ構図。**Role・挙動を追加すると決めた時点で✅へ昇格**する
- **`Targets` は「部分対応」と明記**。`TargetDescription` は `Id`/`Port`/`AvailabilityZone`/`QuicServerId`
  の4項目を持つが、ゲームの辺が対応しているのは**`Id` 相当だけ**。
  **✅/✅を維持するなら、どこまで対応しているかをnoteに書く**（「そのもの＝辺」と断定しない）

**ALBで分かったこと**:
- **ポート/プロトコルは全部📦で保留**した（`Listener.Port`/`Protocol`、`TargetGroup.Port`/`Protocol`、
  ヘルスチェックのポート）。docs/14 §2「任意の場所→任意のポート」の3層分離が決まったら✅へ昇格する。
  特に `Listener.Port` は**3層の①（ノード=listeners）そのもの**で昇格の筆頭
- **ヘルスチェックは「切り離しまでの時間 = 間隔 × 閾値」**として一体で効く。
  個別に✅にしたが、実装は5つセットで意味を持つ
- **`Listener.DefaultActions` と `ListenerRule` は v1の辺の限界に当たる**。
  辺は「転送」しか表せず、固定応答・リダイレクトは*リクエストが下流へ行かない*終端の概念が要る。
  条件（パス/ホスト）も `DemandPoint` にパスが無いので表せない
- **CDKはCFnと一対一でない箇所が多い**: ヘルスチェックは `healthCheck` オブジェクトに畳まれ
  （`healthCheck.path` 形式で記録）、`LoadBalancerAttributes` は個別props（`idleTimeout` 等）に展開される。
  `TargetGroupAttributes` も同様

### fargate — 56行（✅11 / 📦41 / 📥4 / ➖0）

**➖は0件**（出力値4件は📥）。焦点だった **`TaskDefinition` の Cpu/Memory と 4軸・料金明細の対応**はこうなった。

| 実装の状態 | 中身 |
|---|---|
| **料金の構造は対応済み** | `component_id: vcpu` / `memory` の**2明細に分かれている**（★優先-2で分けた理由がこれ。vCPU時間とメモリGB時間は別ディメンション） |
| **値としては未保持** | 0.5 vCPU / 1 GB は **variant名（`task-0.5vcpu`）・単価・`unit_label` に埋まっている**だけで、シムが読む変数ではない |
| **4軸には未反映** | `resources` 未指定＝全軸 `capacity_rps`=90。**Cpuを増やしてもCPU軸の容量は増えない** |

したがって `Cpu`/`Memory` は **✅/🔨**。この **✅/🔨 は「aで明示プロパティとして保持し前面に出す」目標**を表しており、
**現状はプロパティとして未保持**である旨を note に明記した。

**Cpu と Memory は独立のつまみではない**——Fargateは**有効な組合せ表**が決まっている
（0.25vCPU=0.5〜2GB、0.5vCPU=1〜4GB …）ので、**1組の設定**として扱う。
aでは値域だけでなく**無効な組合せを拒否する検証**まで実装対象にする。

**タスク全体の `Cpu`/`Memory` と、各コンテナの `Cpu`/`MemoryReservation` は別物**。
後者は `ContainerDefinitions` の中にあり、**v1にコンテナ構成が無い**（1ノード=1タスクを暗黙に仮定・
サイドカーも表せない）ので**📦に分けた**——タスク全体側と一緒に「対応済み」とは書かない。

その他の✅: `EphemeralStorage`（20GiB超で課金＝料金構造に効く）/ `Service.DesiredCount`（ASGの
`DesiredCapacity` と同じくシムは持っていない）/ `Service.LoadBalancers`（=辺。**部分対応**で
コンテナ名・ポートは未表現）/ 各層の `Tags`。

**Fargateで分かったこと**:
- **「Fargateでは使えない」プロパティが多い**（`PlacementConstraints` `IpcMode` `PidMode` `NetworkMode`）。
  CFn仕様には在るが起動タイプで無効になるもので、**選ばせない理由が「v1の都合」ではなく実物側にある**
- **`CapacityProviderStrategy`（FARGATE_SPOT）は料金構造の題材**。スポットは大幅に安い代わりに中断がある。
  v1にスポットの概念が無いので📦だが、bの候補
- **CDKは L2 が Fargate 専用に絞られている**ので、`LaunchType`・`RequiresCompatibilities` は
  **コンストラクタが吸収してpropsが無い**（`FargateService` / `FargateTaskDefinition` というクラス自体が固定する）

### s3 — 30行（✅2 / 📦23 / 📥5 / ➖0）

**➖は0件**。**✅が2件しかない**のが実態——シムに効いているのは容量だけで、
`capacity_rps` に対応するCFnプロパティが**存在しない**（S3のリクエストレートは
「少なくとも達成可能な、プレフィックス単位の目安」であって設定値ではない。docs/16 §11.2）。

| ✅ | 効果 | 理由 |
|---|---|---|
| `PublicAccessBlockConfiguration` | 🔨 | **「意図せず public に晒されている」は §11 の中核**で、S3では**これが事故の代表例**。RDSの `PubliclyAccessible`・ALBの `Scheme` と同じ扱い。門は2値なので**4スイッチの粒度は未表現** |
| `Tags` | 🔨 | コスト配分タグ |

#### `NotificationConfiguration` を📦にした理由（A-4の焦点）

**S3はイベント駆動でSQS/Lambda/SNSを起動できる**（2026-07-31ユーザーメモ）。
これは docs/14「イベント駆動の接続」——07 §11 が分けた
「需要駆動＝辺 / 時刻駆動＝ジョブ」の**どちらでもない第3の種類**。

**辺の器そのものが無い**ので📦にした（発火の単位・非同期であること・失敗とリトライ・
`EdgeSpec` と同じ器にするかが全部未決）。決まった時点で✅へ昇格する。

> **CloudFrontの `Origins` を✅にしたのとは扱いが違う**——あちらは**既存の辺に対応する**が、
> こちらは**まだ存在しない辺**。同じ「接続」でも、器があるかどうかで判断が分かれる。

**📦だが実物では効く（`sim_effect` = 🔨）が6件**——いずれも**保存量の課金が無い**ことに
帰着する: `LifecycleConfiguration`（ストレージクラス移行で保存料が桁で変わる）/
`IntelligentTieringConfigurations` / `VersioningConfiguration`（旧バージョンにも保存料）/
`ReplicationConfiguration`（リージョン間転送料＋複製先の保存料）/
`AccelerateConfiguration`（追加料金＋転送速度）/ `BucketEncryption`（SSE-KMSはKMS呼び出し料）。

**S3で分かったこと**:
- **保存量の課金が無いのが効いている**。`get-requests` しか課金メーターが無いので、
  ライフサイクル・バージョニング・レプリケーションという**S3で一番学びのある設定**が
  どれも数字に出ない。docs/14 の「DBの従量課金が無い」と同じ穴が S3 にもある
- **`BucketNamespace`（global / account-regional）は docs/02 の誤解ポイントと直結**——
  「S3はグローバル」は誤解で、**世界共通なのは名前空間だけ**。実体は特定リージョンに属する
- **`AccessControl`（ACL）より `PublicAccessBlockConfiguration` が主**。ACLは無効化するのが
  既定の運用なので、✅にしたのは後者だけ

**照合**: `cli_flag` は `aws s3api {create-bucket,put-bucket-acl,put-bucket-tagging} help` で
機械照合した（埋めた3件すべて実在）。**設定の大半は `put-bucket-*` の個別コマンド**で、
CFnの1プロパティ＝CLIの1コマンドになるため多くの行は空欄。

### sqs — 18行（✅1 / 📦15 / 📥2 / ➖0）

**➖は0件。✅は `Tags` の1件だけ**——これも実態どおりで、
`capacity_rps` に対応するCFnプロパティが**存在しない**（標準キューのスループットは
「非常に高く、ほぼ無制限」でAWSが管理する。docs/16 §11.2）。

#### `FifoQueue` を📦にした理由（A-4の焦点）

**標準キューとFIFOキューは別物**（順序保証・重複排除・スループット上限）。
2026-07-31にユーザーが「**選択肢として重要**」と挙げた項目。

v1のQueue Roleは**標準キュー相当のみ**で、FIFOを選ばせるには
①順序 ②重複排除 ③300 TPS（バッチ込み3000）の上限、という**別の挙動**が要る。
ALBの `Type`・RDSの `Engine` と同じ構図で、**効かせると決めた時点で✅へ昇格**する。

> **📦の正確な意味は「Bで保持・詳細UIに出せるようにする対象」**であって、
> **現時点でゲーム内設定が実装済みという意味ではない**（2026-07-31レビュー指摘）。
> ✅との差は「盤面の設計判断として前面に出すか」で、どちらもBで器を作る対象。
> **依存制約**（`FifoQueue=true` のときだけ有効・`.fifo` 接尾辞）は
> 上の「Bが満たすべき制約」§2 に書いた。

**📦だが実物では効く（`sim_effect` = 🔨）が10件**——FIFO系4件
（`FifoQueue` / `ContentBasedDeduplication` / `DeduplicationScope` / `FifoThroughputLimit`）と、
`MessageRetentionPeriod`（期限切れ）/ `VisibilityTimeout`（二重処理と再処理の遅れ）/
`DelaySeconds` / `ReceiveMessageWaitTimeSeconds`（**ロングポーリングを切ると空受信で料金が上がる**）/
`MaximumMessageSize`（64KB単位でリクエスト数が増える）/ `RedrivePolicy`（DLQ）。

**SQSで分かったこと**:
- **`backlog` は溜まるだけで消えない**。実物は `MessageRetentionPeriod` で古いものが消えるので、
  シムは**溢れ方が実物と違う**
- **`VisibilityTimeout` を効かせるにはメッセージ単位の状態が要る**（v1の `backlog` は数だけ）。
  これは docs/14「in-flight 状態の導入」と同じ論点
- **受信をリクエストとして数えていない**ので、ロングポーリングの料金効果が出ない

**照合**: `cli_flag` は `aws sqs create-queue help` で機械照合（埋めた2件すべて実在）。
**CLIは属性を `--attributes` にマップで渡す形**なのでプロパティ単位のフラグが無く、
ほとんどの行は空欄（CloudFrontの `--distribution-config` と同じ事情）。

### cloudfront — 40行（✅7 / 📦29 / 📥4 / ➖0）

**➖は0件**。この判断の核心は **`hit_ratio` が結果であって設定ではない**こと。

シムの variant は `basic`（`hit_ratio: 0.6`）/ `tuned`（`hit_ratio: 0.85`）で
**hit率を直接置いている**が、実物では:

```
TTL（DefaultTTL / MaxTTL / MinTTL）＋ キャッシュキー ＋ コンテンツの性質
    → その結果として hit率が決まる
```

**hit率は原因ではなく結果**。docs/16 が `CacheModel.hit_ratio` を `CapacityFact` に
しなかったのも同じ理由（AWSが決める事実ではない）。だから**TTLとキャッシュポリシーが✅**で、
`hit_ratio` はそこから導かれるべき値になる。

**これがCloudFrontで一番大きな学び**——「TTLを伸ばすとhit率が上がり、
オリジンへの負荷とコストが下がる」を盤面で見せられる。

**`CachePolicyConfig` を1段展開した**（2026-07-31レビュー指摘）——
6項目の親1行に「✅モデル化」と付けると**実態より強く見える**ので、
TTLとキャッシュキーを**行として立てた**（34行→40行）。
`DefaultCacheBehavior`（20項目）は**親行のまま**にしてあり、
**子の保持・UI・検証はS3以降**——展開するなら `CachePolicyId` 経由の参照解決とセットで決める
（旧形式のTTLと新形式のポリシー参照が両方在るため）。

| ✅ | 効果 | 理由 |
|---|---|---|
| `CachePolicyConfig.MinTTL` / `.DefaultTTL` / `.MaxTTL` | 🔨 | **hit率を決める原因側**。`min ≤ default ≤ max` の順序制約は型側（`resource::TtlPolicy`）で検証する |
| `CachePolicyConfig.ParametersInCacheKeyAndForwardedToOrigin` | 🔨 | **キャッシュキー**。細かくするほどhit率は下がる |
| `DistributionConfig.DefaultCacheBehavior` | 🔨 | 既定の振る舞い。**部分対応**——対応しているのは実質 `hit_ratio` 相当だけで、メソッド制限・圧縮・HTTPS強制は未表現 |
| `DistributionConfig.Origins` | 🔨 | **オリジン＝ゲームの辺そのもの**（CloudFront→S3）。ALBの `TargetGroup.Targets` と同じ構図で**部分対応**。`OriginShield` は実物ではオリジン負荷を下げるが未表現 |
| `Distribution.Tags` | 🔨 | コスト配分タグ |

**📦だが実物では効く（`sim_effect` = 🔨）が6件**（`Enabled`＝無効化で配信可否が変わる、`Restrictions`＝地理制限は許可/拒否でリクエスト結果が変わる、を2026-07-31指摘で ➖ から 🔨 へ）:

- **`CacheBehaviors`**（パス別のキャッシュ設定）——**実物では最も効く使い方の一つ**だが、
  **v1にパス・URLの概念が無い**。パスを持つなら辺の定義（07 §11）と一緒に決める
- **`PriceClass`**——実物では単価が変わるが、CloudFrontは `scope: Global` で
  **料金係数の適用外**にしてあるので噛み合わない
- **`CustomErrorResponses`**——エラー応答の**キャッシュ時間**はオリジン負荷に効く
- **`OriginGroups`**——フェイルオーバーは可用性に効くが、v1に障害・切替の概念が無い

**CloudFrontで分かったこと**:
- **`Restrictions`（地理制限）は、リージョン・距離のモデル（07 §10）と同じ「地理」を扱う**。
  v1は需要の発生元1つと配置先しか持たないので📦だが、地理を広げるならここも一緒に見る
- **`hit_ratio` の移行ガードを型で入れた**（2026-07-31レビュー指摘）。`CacheHitSource` を
  **列挙**にし、`Legacy(LegacyCacheHitRatio)` と `DerivedFromTtl(TtlPolicy)` が
  **同時に持てない**形にした——`LegacyRps` と同じ轍（TTLから導いた率と直接書いた率が
  併存すると、どちらが正か分からなくなる）。`Variant.hit_ratio` との併存もロード時エラー
- **`CacheTagConfig` は無効化（invalidation）の仕組み**——v1に「キャッシュを捨てる」概念が無い
- 非推奨2件（`CustomOrigin` / `S3Origin`）も📦。設定はできるので往復させる

**照合**: `cli_flag` は `aws cloudfront {create-distribution,create-cache-policy} help` で照合した。
**CLIはJSON1個を渡す形**（`--distribution-config`）でプロパティ単位のフラグが無いため、
ほとんどの行は空欄になる——これは「照合できていない」のではなく「**CLIにその粒度が無い**」。

### lambda — 48行（✅10 / 📦33 / 📥5 / ➖0）

> **`ReservedConcurrentExecutions` を ✅ へ昇格した**（2026-08-03・docs/19 手順3）。
> シムが同時実行数を持ち、リージョンごとのアカウント枠を需要比で配るようになったので、
> **予約は「その関数の上限」かつ「未予約プールからの取り置き」として効く**。
> `0` は「未設定」ではなく**関数を止める操作**、参照式や範囲外の値は
> **シムへ射影できない**ものとして理由つきで画面に出す（既定値へ黙って倒さない）。
>
> **`Architectures` を ✅✅ へ昇格した**（2026-08-04・docs/22 §4.2 手順2'-b）。
> **variant を `MemorySize` × `Architectures` から導出する**形にし、
> カタログへ `mem-128-arm64` / `mem-1024-arm64` を足した（単価は実取得）。
> **x86_64 は無印**で、未指定でも正本へ書き足さない——導出のときだけ当てる。
>
> **`sim_effect` を ➖ から 🔨 へ直した行がある**（2026-07-31指摘）——
> `Architectures`（arm64は単価が安い。上のとおり後に✅へ）・`SnapStart`（コールドスタート短縮）・
> `ProvisionedConcurrencyConfig`（レイテンシ＋追加料金）。
> **`ReservedConcurrentExecutions` も同じ理由で一度 🔨 にした**（2026-08-02）——
> note に「別SoW（in-flight状態）へ送った」と書きながら `➖` を付けていた。
> **送り先が別なのと「実物でも効かない」のは違う**。
> **`➖` の定義は「実物でも性能・料金に影響しない」**なので、実物で効くものに付けると嘘になる。
> `state` と `sim_effect` は別の軸で、**📦のまま🔨はありうる**（✅昇格は「効かせると決めた」とき）。
>
> ⚠️ **そのとき直したのはTSV（生成物）だけで、正本の `tools/judgements/lambda_.py` は
> `➖` のまま残っていた**（2026-08-03に発見）——再生成すれば黙って戻る状態だった。
> **判断を直すときは必ず `tools/judgements/` 側**（TSVは生成物）。

**➖は0件**。3リソース型（`Function` / `Alias` / `Version`）に跨るので、
**キーは全て `<型>.<プロパティ>` で修飾**した——`Description` / `FunctionName` /
`FunctionScalingConfig` / `ProvisionedConcurrencyConfig` が複数型に在り、
修飾しないと**1つの判断が複数行へ黙って適用される**（生成器がエラーにする）。

#### `MemorySize` が実際に何に効いているか（実装から確認した）

| | mem-128 | mem-1024 |
|---|---|---|
| `capacity_rps` | 400 | **400（同じ）** |
| `base_latency_ms` | 45 | **15** |
| duration課金の `pt_to_unit` | 0.005625 | **0.015** |

**レイテンシと料金には効いているが、容量には効いていない**。
docs/16 §3.3 が決めた「LambdaのCPUはメモリ設定から導出する」は**まだ入っていない**（S3が保留中）。
「✅効いている」とだけ書くと容量にも効くと誤解されるので、noteに明記した。

| ✅ | 効果 | 理由 |
|---|---|---|
| `Function.MemorySize` | ✅**効いている** | variant そのもの。**ただし効くのはレイテンシと料金だけ** |
| `Function.VpcConfig` | 🔨 | **VPC Lambda か通常か**（2026-07-31ユーザー指摘の選択肢）。門の開閉2値による近似。§11のパブリック/プライベート可視化にも直結 |
| `Function.EphemeralStorage` | ✅**効いている** | 512MB超で課金＝**同一サービス内の課金**。Fargateの `EphemeralStorage` と同じ基準（2026-08-04・docs/22 手順2で昇格。この行の `効果` 列だけ 🔨 のまま残っていたので直した） |
| `Function.Architectures` | ✅**効いている** | **variant を `MemorySize` × `Architectures` から導出**する（`mem-128` / `mem-128-arm64`）。**arm64 は実行時間ベースの単価が20%安い**（duration / provisioned）。リクエスト単価と `/tmp` は同額。**性能差は付けていない**——一次資料に数値が無いため（docs/22 §4.2 決定5） |
| `Function.Timeout` | ✅**効いている** | **実行時間の上限**（2026-08-04昇格・docs/22 §4.1 手順1）。**`duration` の上限ではなく「失敗」**——実物はタイムアウトした呼び出しを短縮して成功させない。`occupied = min(実行時間, Timeout)` が枠を握る時間、超えたぶんは `timed_out_rps`（`throttled`・`dropped` と別の箱）。**未指定は正本へ書き足さず、導出のときだけ既定3秒**を当てる |
| `Function.Tags` | 🔨 | コスト配分タグ |
| `Function.ReservedConcurrentExecutions` | ✅**効いている** | **予約並行実行数**（2026-08-03昇格・docs/19 手順3）。`到着rps × 実行時間` をスロットに直し、予約済みは `min(要求, 予約数)`、未予約は残りのプールを需要比で分ける。**上限は `枠 ÷ 実行時間`**（45msなら約22,000rps）。`0` は関数を止める操作 |
| `Alias/Version.ProvisionedConcurrencyConfig` | ✅**効いている** | **プロビジョニング済み同時実行数**（2026-08-04昇格・[docs/21](history/21-provisioned-concurrency.md)）。常時ウォームな環境の**下限**。Reserved と混ぜず、コールドスタートは `duration` に足さず別観測、確保しているだけの課金も別建て。`Some(0)` は構成エラー（実物の最小は1）。**2行ある**（`Alias` と `Version` の両方に付く） |

#### 並行実行（A-2の焦点だった）

`ReservedConcurrentExecutions` / `ProvisionedConcurrencyConfig` / `FunctionScalingConfig` は
docs/16 §3.2 で **in-flight 状態の別SoW**（docs/19）へ送った項目だった。

- **`ReservedConcurrentExecutions` は ✅ へ昇格済み**（2026-08-03・docs/19 手順3）。
  シムが同時実行数を持ち、リージョンごとのアカウント枠を需要比で配るようになった
- **`ProvisionedConcurrencyConfig` も ✅ へ昇格済み**（2026-08-04・[docs/21](history/21-provisioned-concurrency.md)）。
  常時ウォームな環境の下限として実装した——Reserved と混ぜず、コールドスタートは
  `duration` に足さず別観測、確保しているだけの課金も別建て。
  **算入は二重にしない**（`Σreserved` ＋ 予約を持たない関数の `Σprovisioned`）。
  `Some(0)` は**構成エラー**（実物の最小は1）
- **`Function` / `Version.FunctionScalingConfig` は 📦/🔨**——最小／最大の実行環境数は**スケーリング・容量に効く**が、
  方式を選べる器が要る（ASGの予測/ステップスケーリングと同じ扱い。docs/14 順位6）

**Lambdaで分かったこと**:
- **`ReservedConcurrentExecutions` は「アカウントの並行実行枠（既定1000）の予約」**——
  その関数の上限であると同時に**他の関数から枠を取り置く**。
  ※**実行中の環境数やウォーム環境の下限ではない**（環境はオンデマンド生成。
  事前初期化は `ProvisionedConcurrencyConfig` の方）
- **`Timeout` と `base_latency_ms` は別物**。シムが持つのは**実際の実行時間の代理**で、
  上限ではない。タイムアウトを効かせるには「timeoutで失敗する」表現が要る
- **並行実行系はCLIが別コマンド**（`put-function-concurrency` /
  `put-function-recursion-config` / `put-provisioned-concurrency-config`）。
  `create-function` だけ見て「CLIに無い」と判断すると誤る
- **`Alias.RoutingConfig`（重み付きルーティング＝カナリア）** は、
  v1の辺が重みを持たないので📦。LBの容量加重分配とは別概念

#### 感度

`Function.Environment`（環境変数）と `Function.Code`（**`ZipFile` でインラインコード**）を
**`may-secret`** にした——どちらも自由記述に資格情報が入りうる。
`KmsKeyArn` は**参照**なので `normal`（docs/15 の線引き）。
`Code` は**親ごとではなく `ZipFile` の子だけ** `may-secret`——`S3Bucket`/`S3Key`/`ImageUri` は
**ただの参照**で、親ごとマスクすると**秘密を含まない参照まで往復が壊れる**（2026-07-31指摘）。

**照合**: `cli_flag` は `aws lambda {create-function,create-alias,publish-version,
put-function-concurrency,put-function-recursion-config,put-provisioned-concurrency-config} help`
をローカル実行し、**埋めた34件すべてが help 内に実在することを機械照合した**。

### ec2 — 48行（✅5 / 📦36 / 📥7 / ➖0）

**➖は0件**（出力値7件は📥）。**✅が4件しかないのが実態**——EC2でシムに効いているのは
`InstanceType`（＝variant）だけで、他は何も効いていない。

| ✅ | 効果 | 理由 |
|---|---|---|
| `InstanceType` | ✅**効いている** | **variant そのもの**。容量と料金の両方がここで決まる。EC2で実際に効いている唯一のプロパティ |
| `SecurityGroupIds` | 🔨 | 門（開閉2値）による近似。RDSの `VPCSecurityGroups`・ALBの `SecurityGroups` と同じ扱い |
| `DisableApiTermination` | 🔨 | 『撤去できない建物』。RDSの `DeletionProtection` と**同じ概念なので同じ扱いに揃えた** |
| `Tags` | 🔨 | コスト配分タグ（全サービス共通） |

**docs/16 の決定に縛られた2件**——どちらも「**v1では効かせない**」と決めたので📦にした。
効かせると決めた時点で✅へ昇格する（ALBの `Type` と同じ扱い）:

| プロパティ | 依存する決定 |
|---|---|
| `CreditSpecification` | §11.3——T3の既定 unlimited は追加料金で超過を継続できるが、**本作は追加CPUクレジット料金が未実装**なので容量は「基本料金内で持続できる分」＝ベースライン。効かせるには**クレジット残高という状態量**が要る（§10） |
| `BlockDeviceMappings` | §11.3a——`disk_io` は**インスタンス側の持続ベースライン**を使い、**ボリューム構成は未モデル化**。実効は `min(インスタンス, ボリューム)` なので、効かせれば「細いボリュームで詰まる」盤面が作れる |

**EC2で分かったこと**:
- **公開/非公開を決める単一プロパティがEC2には無い**。ALBは `Scheme`、RDSは `PubliclyAccessible`
  という1つの✅で表せたが、EC2は **サブネットの属性 × `NetworkInterfaces[].AssociatePublicIpAddress`**
  の組で決まる。§11のパブリック/プライベート可視化を作るときの宿題
- **`CpuOptions` は容量に効きうるが📦**——v1は**variantが容量を決める**モデルなので、
  ここを効かせると2つの正が並ぶ。docs/14の「能力オーバーライド」（💡）と同じ論点
- **旧世代・新規利用不可が4件**（`KernelId` / `RamdiskId`＝準仮想化時代 /
  `ElasticGpuSpecifications` / `ElasticInferenceAccelerators`＝新規利用不可）。
  **使えなくても📦**——古いテンプレートに書かれていれば往復させる必要がある（docs/17 §4）。
  ※ **`EnclaveOptions`（Nitro Enclaves）は現役**なのでここには含めない（2026-07-31指摘で訂正）——
  📦の理由は「隔離実行環境がv1の対象外」であって、廃止だからではない
- **`UserData` は `sensitivity=may-secret`**（docs/17 §6.1）。起動スクリプトは自由記述なので
  **資格情報やトークンが入りうる**。保持はするが、UI・ログ・スクリーンショットではマスクし、
  通常セーブには入れない。※**`LaunchTemplate` は参照なので付けない**（2026-07-31指摘で訂正）——
  秘密が入りうるのは参照先の `LaunchTemplateData`（ASG側）で、
  参照までマスクすると**無害な参照が往復で壊れる**
- **`DisableApiTermination` は近似**。RDSの `DeletionProtection` と同じ扱いに揃えたが、
  EC2のこれは **API経由の終了しか防がない**（OS内シャットダウン・Auto Scalingによる終了・
  AWS側の予定イベントは防げない）。盤面で「絶対に消えない」と見せると実物より強い保証になる
- **`Monitoring` を📦にした理由**: 詳細モニタリングの追加料金は**CloudWatchの料金**で、
  provenance §3 が **⬜v1除外**（本作に監視サービスが無い）と決めている。
  Fargateの `EphemeralStorage` を✅にしたのは**同一サービス内の課金**だからで、基準は食い違っていない
- **`LaunchTemplate` は参照**なので、この行だけでは中身が分からない。ASGの
  `LaunchTemplateData`（30項目のネスト）と合わせて、展開するかを再評価する宿題が残る

**照合**: `cli_flag` は `aws ec2 run-instances help` をローカル実行し、**埋めた30件すべてが
help内に実在することを機械照合した**。`cdk_prop` は**今回機械照合できなかった**
（CDKドキュメント検索ツールがエラー）ので、確実なものだけ書き **22件は空欄**にしてある——
推測で埋めると「照合済み」に見えるため。

**CDK L2 は一対一ではない**（2026-07-31指摘）。`cdk_prop` を書いた4件は
**変換が要る部分対応**なので、その旨をnoteに明記した:

| CFn | CDK | ずれ |
|---|---|---|
| `SecurityGroupIds`（**配列**） | `securityGroup`（**単数**） | 追加は `addSecurityGroup()` |
| `IamInstanceProfile`（既存プロファイル**名**） | `role`（`IRole`） | **別物**。プロファイルはCDKが作る |
| `KeyName`（文字列） | `keyPair`（`IKeyPair`） | `keyName` は非推奨 |
| `ImageId`（AMI ID文字列） | `machineImage`（`IMachineImage`） | 文字列を直接渡す口ではない |

### apigateway — 64行（✅3 / 📦56 / 📥5 / ➖0）

> ⚠️ **2026-08-20 に 63 → 64 行へ増えた**——⚠️ **こちらが足したのではない**。
> **AWS 側で `Api.ExecuteApiArn` が増えた**（**Bedrock の作業でスキーマを
> 取り直したときに気付いた**）。⚠️ **`readOnly` なので判断は自動で 📥**、
> **感度は `normal`**（**ARN は参照であって秘密ではない**）。

⚠️ **ALB と対になる入口**（[docs/54](history/54-api-gateway.md)・2026-08-17）。
⚠️ **`Role::LoadBalancer` に ALB しか無かった**ので、**`API → Lambda` が盤面で作れなかった。**

⚠️ **HTTP API（v2）の4型**（`Api` / `Route` / `Integration` / `Stage`）。
⚠️ **REST（v1）は別の型**なので入れていない（**1サービス＝1型の縛り**）。

| ✅ にしたもの | 対応 |
|---|---|
| `Api.ProtocolType` | ⚠️ **variant の出どころ**（`HTTP` → `http` ／ `WEBSOCKET` → `websocket`）。⚠️ **🔨**——**シムに「繋ぎっぱなし」の概念が無い** |
| `Integration.IntegrationUri` | ⚠️ **Lambda への結び付き**。⚠️ **🔨**——**辺の復元は別の段**（§3.1 の2経路をまとめて実装する回に ✅ へ） |
| `Stage.DefaultRouteSettings` | ⚠️ **スロットリングの値**（「弾く」量の出どころ）。⚠️ **🔨**——**`429` で弾く仕組みがシムに無い** |

⚠️ **3件とも 🔨 である**——**選べるが、予測は変わらない**と言い切ってある。

**API Gateway で分かったこと**:

- ⚠️ **`API → Lambda` の結び付きは2通りある**——`Route → Integration → IntegrationUri` と、
  ⚠️ **`Api.Target` の直指し**（クイック作成）。**2を見落とすと「繋がっているのに線が出ない」**
- ⚠️ **HTTP API で使える統合は `AWS_PROXY` と `HTTP_PROXY` の2つだけ**（CLI 実測）——
  ⚠️ **`MOCK` は WebSocket 専用**で、見立てと違った
- ⚠️ **`Role::LoadBalancer` が1つである前提はどこも持っていなかった**——
  **シムは `filter(role == LoadBalancer)` で回し、`複数の LB にぶら下がっていても1件` と明記されていた**
- ⚠️ **WebSocket の接続時間の課金を入れられなかった**（0.000000315 USD/分）——
  **シムに「開いている接続の数」が無い**。⚠️ **メッセージ数だけで近似**（`fidelity: Approximate`）

### dynamodb — 22行（✅4 / 📦16 / 📥2 / ➖0）

⚠️ **同じ Role に2つ目のサービスが立つ**（[docs/51](history/51-dynamodb.md)・2026-08-17）。
⚠️ **`Role::Database` が RDS だけだった**ので、**「位置は同じで性質だけが違う」形**を試せていなかった。

| ✅ にしたもの | 対応 |
|---|---|
| `BillingMode` | ⚠️ **variant の出どころ**（`PAY_PER_REQUEST` → `on-demand` ／ `PROVISIONED` → `provisioned`）。**課金の仕方と詰まり方の両方が変わる** |
| `ProvisionedThroughput` | **確保した読み書きの容量**（RCU/WCU）。⚠️ **🔨**——variant は `BillingMode` だけで決まる |
| `OnDemandThroughput` | **従量の上限**。⚠️ **🔨**——**「詰まらない」前提の唯一の例外**だが、シムは variant の容量しか見ない |
| `TableClass` | `STANDARD` / IA。⚠️ **🔨**——**単価が約1.25倍**になるが、カタログは STANDARD のもの |

⚠️ **`KeySchema` は ✅ にしていない**——**実物では最重要の設計判断**（偏るとホットパーティション）だが、
⚠️ **このゲームの負荷モデルはノード単位**で、**キーの偏りを表せない**。**📦 で往復だけ守る。**

**DynamoDB で分かったこと**:

- ⚠️ **`Role::Database` にリクエスト単位の計測点が無かった**——**`Received` も `Served` も許されていなかった**。
  ⚠️ **従量課金は「DB に届いた量」で決まる**ので、**計測点を足した**（docs/51 §7.4）。
  ⚠️ **`edge_flows`（盤面に描いている辺）から取る**ので、**絵と課金が同じ数から出る**
- ⚠️ **`KeySchema` は `oneOf`**（配列形／オブジェクト形）——**32型で唯一**。
  ⚠️ **型欄は和集合を表せない**ので**最初の枝を採る**ことにした（`tools/property_ledger.py`）
- ⚠️ **variant を正本から双方向に引ける形が要る**——**`BillingMode` は大文字の列挙**なので、
  **`VariantShape::Lookup`（対応表）を足した**。⚠️ **RCU の数で切る案は落とした**——
  **実テンプレートの RCU は任意の数**で、**宣言した字面以外が来ると variant が決まらない**

### elasticache — 72行（✅8 / 📦56 / 📥7 / ➖1）

⚠️ **アプリ層のキャッシュ**（[docs/46](history/46-next-service.md)・2026-08-14）。
⚠️ **`Role::Cache` は在ったが、置ける場所が「入口」しか無かった**——
`CacheModel`（hit率・TTL）は既に在るので、**足すのは2つ目の置き場所**である。

| ✅ にしたもの | 対応 |
|---|---|
| `CacheNodeType`（両型） | **variant の出どころ**。容量と時間単価。⚠️ **`capacity_rps` は非公開**なのでモデリング判断（docs/16 §2） |
| `Engine`（両型） | Redis / Memcached。**variant の名前に出る** |
| `NumCacheNodes` / `NumCacheClusters` / `NumNodeGroups` / `ReplicasPerNodeGroup` | **台数**。掛けて容量になる |

⚠️ **hit率に対応する CFn プロパティは無い**——**TTL とアクセスパターンで決まる結果**であり、
設定値ではない（S3 の `capacity_rps` と同じ構図）。

**ElastiCache で分かったこと**:

- ⚠️ **`Port` は出力値ではない**（`createOnly`）——⚠️ **`/properties/RedisEndpoint/Port` という
  同名の子に釣られて📥にしていた**のを番人（`the_schema_flag_and_our_judgement_agree_on_read_only`）が捕まえた。
  ⚠️ **📥 のままなら「書き出せない」と嘘をつくところだった**
- ⚠️ **`Endpoint` は RDS と中身が違う**（ElastiCache `{Address, Port}` / RDS `{Address, HostedZoneId, Port}`）——
  ⚠️ **docs/38 §3.3 の「名前だけで引くと嘘の必須が出る」が、足したその回に1件増えた**
- ⚠️ **`AuthToken` は秘密の本文**（`secret`・➖）。⚠️ **`KmsKeyId` は鍵の参照なので📦**——**本文と参照を分ける**
- ⚠️ **`CacheSubnetGroupName` は囲いに効かない**——RDS の `DBSubnetGroupName` と同じく
  **単一の `SubnetId` では表せない**ので `enclosure::subnet_of` が見ない。⚠️ **囲いの規則は1行も変えていない**

⚠️ **カタログにはまだ無い**（段3）——**判断が終わる前に variant を決めると、
`CacheNodeType` の一覧を見ずに容量と単価を書くことになる**。

### asg — 59行（✅**7** / 📦**46** / 📥6 / ➖0）

**➖は0件**（出力値6件は📥）。

**「同名だから✅」にせず、`Elastic` の各値が実際にどのCFnプロパティへ対応するかで判定した**
（ユーザー指示）。実装は `desired = ceil(需要share / (実効容量 × target_util))` →
`clamp(min_units, max_units)` → `step = clamp(差, ±scale_per_min)`。

| `Elastic` | 対応するCFn | 一致度 |
|---|---|---|
| `min_units` | `AutoScalingGroup.MinSize` | **一致** → ✅/✅。⚠️ **正本の値が効く**（[docs/43](history/43-autoscaling-policy.md) 段2・2026-08-13）——⚠️ **`MaxSize` と一組**で、片方でも読めなければ**範囲ぜんぶがカタログ既定へ戻る** |
| `max_units` | `AutoScalingGroup.MaxSize` | **一致** → ✅/✅（同上）。⚠️ **`0..0` は表せない**（シムの `Elastic` は `max_units > 0`） |
| 開始台数 | `AutoScalingGroup.DesiredCapacity` | ⚠️ **✅/✅ へ昇格**（docs/43 段2）——⚠️ **読めて範囲内のときだけ**その台数から始まる。**未指定・参照式・範囲外は下限＋理由** |
| `target_util` | **`ScalingPolicy.TargetTrackingConfiguration.TargetValue`** | **部分**——`AutoScalingGroup` 側ではない。**単位が違うので変換が要る**: ゲームは **0.0..=1.0 の比率**、AWSは**選んだメトリクスの単位**（CPU利用率なら%）。つまり `target_util: 0.70` → `TargetValue: 70.0`。さらに指標（`PredefinedMetricSpecification`）は利用率固定で選べず、`CustomizedMetricSpecification`・`DisableScaleIn` は未表現 |
| `scale_per_min` | **対応するCFnプロパティが無い** | **近似**——実物は `Cooldown` / `DefaultInstanceWarmup` / `EstimatedInstanceWarmup` の組み合わせで速度が決まる。ゲームは「毎分±N台」に畳んでいる |

⚠️ **台数だけは正本から導出する**（docs/43・2026-08-13）——`MinSize` / `MaxSize` /
`DesiredCapacity` は**取り込んだテンプレートの値がそのままシムに効く**。
⚠️ **`target_util` と `scale_per_min` は引き続きカタログ由来のモデル値**で、
⚠️ **`TargetValue` は読んでいない**——⚠️ **「AWS のポリシーを再現した」とは言わない。**

**未実装の方式は📦**（ユーザー指示）: `PolicyType`（v1はターゲット追跡の一種のみ＝選ばせない）/
`StepAdjustments`・`AdjustmentType`・`ScalingAdjustment`（ステップ/シンプル）/
`PredictiveScalingConfiguration`（予測）。

**ASGで分かったこと**:
- ~~**`DesiredCapacity` は持っていない**~~ → ⚠️ **2026-08-13に✅へ昇格した**（docs/43 段2）。
  ⚠️ **開始台数は `Simulation::new` が蒔く**（`units_for` の `unwrap_or(min)` は**未指定のときの道**として残る）
- **予測スケーリングは需要カーブが既知のゲームと相性が良い**（先読みして先に増やす）。
  未実装なので📦だが、bの候補としてnoteに残した
- **`HealthCheckType` は ALB のヘルスチェック（✅）と組で意味を持つ**——ELBを選ばないとALB側の判定が効かない
- **`LaunchTemplateData` は30項目のネスト型でEC2の `Instance` と内容が重なる**。
  1行として保持し、**EC2側の判断を固めてから**展開するか再評価する

**確定した対応リソース**（1サービス=1リソースでないものがある）:

> **判断はコードが正本**（`tools/judgements/<service>.py`）で、台帳TSVは**生成物**。
> 当初は台帳へ書き込んで再生成で引き継ぐ形にしていたが、引き継ぎが自動状態まで拾って
> **生成側のバグが台帳に固着した**ため、生成のたびに適用し直す形へ変えた（2026-07-30）。
> 判断をコードに置くと、noteに書ききれない背景をコメントで残せる利点もある。

| service | CFnリソース型 | 行数 |
|---|---|---|
| rds | `RDS::DBInstance` ＋ `RDS::DBSubnetGroup` | 104 |
| alb | `ELBv2::LoadBalancer` + `TargetGroup` + `Listener` + `ListenerRule` | 62 |
| asg | `AutoScaling::AutoScalingGroup` + `ScalingPolicy` + `EC2::LaunchTemplate` | 59 |
| fargate | `ECS::TaskDefinition` + `Service` + `Cluster` | 56 |
| ec2 | `EC2::Instance` | 48 |
| lambda | `Lambda::Function` + `Alias` + `Version` | 48 |
| cloudfront | `CloudFront::Distribution`（`DistributionConfig` を1段展開）+ `CachePolicy`（`CachePolicyConfig` を1段展開） | 40 |
| s3 | `S3::Bucket` | 30 |
| sqs | `SQS::Queue` | 18 |

**対象境界を書き出したら漏れが3つ見つかった**（レビュー指摘で境界の明文化を求められた成果）:

| 追加した型 | 漏れていたら失われていたもの |
|---|---|
| `Lambda::Alias` / `Version` | **プロビジョニング済み並行数**（`Function` には無い。§4.1 で「持つ」と決めた項目そのもの） |
| `CloudFront::CachePolicy` | **TTL**（`hit_ratio` の導出元にしたい値） |
| `AutoScaling::ScalingPolicy` | スケーリング方針（ターゲット追跡/ステップ） |
| `ELBv2::ListenerRule` | パス/ホストによる振り分け |

**判明した注意点**:
- `writeOnly` は「読み取りで返らない」だけで**秘密情報の指標にはならない**
  （`ApplyImmediately` や `BlockDeviceMappings` も含まれる）。秘密情報の判定はプロパティごとの判断で行う
- **ネスト行のフラグを親から継いではいけない**。初版は
  ①ポインタを先頭セグメントに畳む ②子のフラグを親のパスで判定 の合わせ技で、
  `DistributionConfig` 配下27件が親の `required|deprecated` を継いで自動除外され、
  **CloudFrontの実質的な設定が丸ごと落ちていた**（子の`deprecated`が親を汚し、それを全子が継ぐ形）。
  フラグは自分のパスで判定し、親の事実は `note` へ回す
- **自動で決まる行は再生成のたびに導出し、引き継がない**。自動状態まで引き継ぐと
  生成側のバグで付いた誤りが再生成しても直らない（上のCloudFrontの件が引き継ぎで生き残った）

**a0（台帳）で先に固定すること**——ここを決めないと台帳の列が揺れる:

- **対象リソース種別**: 9サービスがどのCFnリソースに対応するか（例: ec2 → `AWS::EC2::Instance`、
  asg → `AWS::AutoScaling::AutoScalingGroup` + `LaunchTemplate`、fargate → `AWS::ECS::TaskDefinition` + `Service`）。
  **1サービス=1リソースにならない**ものがあるので先に決める
- **CFn仕様の基準日**: プロパティは増える。カタログの `as_of` と同じ流儀で**台帳にも基準日を持たせる**
- **ネストした型を含めるか**: `ProcessorFeatures` や `MasterUserSecret` のような複合型を展開して列挙するか、
  1項目として扱うか（RDSの99項目はトップレベルのみの数）
- **CDK/CLIは「照合列」**: **一対一対応しない箇所がある**（CDK L2は複数CFnプロパティを1つのpropsに畳む・
  CLIは操作単位でパラメータが分かれる）。**正本はCFn仕様**とし、CDK/CLIは参考として並べる

**先に決めること（実装の設計判断）**:

1. **プロパティを保持する器の形**（**台帳の後に決める**——CFnの値には列挙・数値・参照・ネスト構造・
   リスト・相互依存があり、先に汎用の袋を作ると台帳で必要になった型や依存を後追いで作り直すことになる）。候補:
   - (a) 型付きのサービス別プロパティ（`RdsProps { multi_az: bool, ... }`）——検証が効くが、サービス追加ごとにコードが増える
   - (b) 値は `BTreeMap<String, PropValue>` で持ち、**型・既定値・選択肢はカタログ側のプロパティ定義**に置く
     ——**データ駆動の既存方針と一貫**（Role=コード × カタログ=データ）で、**台帳から定義を生成できる**
   - (c) variantを増やす——**採らない**。直交する設定（Multi-AZ × インスタンスクラス）で掛け算になって破綻する
   → **(b)が有力**。ただし決め手は台帳側にある: `PropValue` に**どの型が必要か**（bool/整数/実数/文字列/列挙/
     他リソース参照/リスト/ネスト構造）は、台帳を作らないと分からない。だから**器は台帳の後**
2. **➖（効かない）と🔨（未実装）の表示**。プレイヤーから見て「設定したのに何も起きない」ものが出るので、
   **UIで区別を見せる**（例: 🔨は「この設定はまだシムに影響しません」と明示）。黙って無効だと不具合に見える
3. **CFn仕様のどこまでを台帳に入れるか**。全プロパティを列挙してから落とすのか、
   段階1（設計時に決めるもの）だけ列挙するのか。**網羅の宣言をどこで区切るか**を決めておく
4. **hit_ratio のような「結果」を直接持たせている値の扱い**。TTLのような**原因側**をプレイヤーに触らせて `hit_ratio` を導出する形にすると学びが正しくなるが、シムの入力が増える

---

### vpc — 88行（✅19 / 📦48 / 📥21 / ➖0）

⚠️ **2026-08-12 に書いた**——2026-08-07 にネットワークの境界8型を足したときに
**この節だけ書き忘れていた**。⚠️ **番人は「文書に在る見出し」しか照合しない**ので、
**サービスが丸ごと欠けていると緑で通る**（同じコミットで番人を強めた）。

**9型で1サービス**である。他のサービスが「本体＋部品」なのに対し、ここは
⚠️ **囲い（VPC/Subnet）・関係（RouteTable/Association/Route）・建物（NAT）・
建物に付く設定（SG）が混在**している——docs/28 §2.3 の表がその分類の正本。

| 型 | 行数 | 盤面での姿 |
|---|---|---|
| `VPC` / `Subnet` | 13 / 21 | ⚠️ **囲い**（建物ではない・docs/28 §2.1） |
| `RouteTable` / `SubnetRouteTableAssociation` / `Route` | 3 / 3 / 17 | ⚠️ **どこにも描かれない**（`NETWORK_PARTS`・docs/35 §6.3） |
| `InternetGateway` / `VPCGatewayAttachment` | 2 / 4 | 同上 |
| `NatGateway` | 17 | ⚠️ **建物**——**課金される実体**だから（docs/28 §2.3.1） |
| `SecurityGroup` | 8 | **建物に付く設定**（囲いではない） |

#### ✅19件は「どこに属するか」と「public か private か」に集中している

| ✅ | 効果 | 理由 |
|---|---|---|
| `Subnet.VpcId` / `RouteTable.VpcId` / `SecurityGroup.VpcId` | 🔨 | **囲いの親子と所属**。⚠️ **参照からしか導かない**（`Ref` でないと親子が切れる） |
| `SubnetRouteTableAssociation.{SubnetId,RouteTableId}` | 🔨 | ⚠️ **RouteTable ↔ Subnet の関係そのもの**。1つの RouteTable が複数 Subnet に関連しうる |
| `Route.{RouteTableId,GatewayId,NatGatewayId}` | 🔨 | ⚠️ **公開判定の要**（docs/35 §6.2）——`0.0.0.0/0` の行き先が IGW なら public、NAT なら private の外向き |
| `VPCGatewayAttachment.{VpcId,InternetGatewayId}` | 🔨 | ⚠️ **IGW は `VpcId` を持たない**。「どの VPC の IGW か」はこの2行だけが持つ（docs/35 §1） |
| `Subnet.MapPublicIpOnLaunch` | 🔨 | ⚠️ **これだけでは public と断定できない**——ルートと併せて読む |
| `NatGateway.{SubnetId,ConnectivityType}` | 🔨 | **どの Subnet に描くか**と、**public/private で課金も挙動も変わる** |
| `*.Tags`（5型） | 🔨 | コスト配分タグ |

⚠️ **CIDR は1件も✅にしていない**——`VPC.CidrBlock` も `Subnet.CidrBlock` も📦である。
**v1 のシムに IP アドレスの概念が無い**ので、値は保持するが何にも効かない。
⚠️ **`0.0.0.0/0` かどうかだけは公開判定で見る**が、それは
「アドレス範囲として解釈している」のではなく**決まった字面との一致**である。

#### 📦48件の内訳——**v1 に概念が無いもの**が大半

| 群 | 例 | 無い概念 |
|---|---|---|
| **IPv6** | `Ipv6CidrBlock` / `EnableDns64` / `Route.DestinationIpv6CidrBlock` | IP アドレス |
| **後段の接続** | `Route.{TransitGatewayId,VpcPeeringConnectionId,VpcEndpointId}` | ⚠️ **VPC間・オンプレはv1で実装しないと決めた**（docs/28 §5） |
| **SGのルール** | `SecurityGroupIngress` / `SecurityGroupEgress` | ⚠️ **ポート**——盤面に無い概念の上に判定を作ると、画面に出せない理由で線が引けなくなる（docs/28 §3.3） |
| **IPAM・Outpost・Wavelength** | `Ipv4IpamPoolId` / `OutpostArn` / `CarrierGatewayId` | 対象外 |

#### 📥21件は**出力値**（`readOnly`）

`VpcId` / `SubnetId` / `RouteTableId` / `InternetGatewayId` / `NatGatewayId` …
**実状態の import では保持し、export には出さない**。

⚠️ **`InternetGateway` は実質これだけ**——設定できるプロパティが `Tags` しか無い。
「どの VPC に付くか」を持たないことが、docs/35 §1 で `VPCGatewayAttachment` を
**台帳へ足す**きっかけになった。

#### ⚠️ 種まきが書く8リソース（docs/35 §6.1）

サンドボックスの初期ネットワークは**この節の型だけ**で組んである——
VPC・Subnet×2・IGW・Attachment・RouteTable・Route・Association。
⚠️ **`Public` を名乗る根拠は名前ではなく `0.0.0.0/0` → IGW の `Route`** である。

### iam — 36行（✅0 / 📦24 / 📥12 / ➖0）

⚠️ **建物にならない4型**（[docs/55](history/55-iam.md)・2026-08-18）——`Role` / `InstanceProfile` /
`ManagedPolicy` / `Policy`。⚠️ **`vpc` と同じく「関係・設定」の側**である。

⚠️ **足した理由は、既に8つのプロパティが IAM を指していたのに、指した先の型が無かったこと**
——**取り込むと Role の全プロパティが「未対応」と出ていた。**

⚠️ **`✅` は1件も無い**（**この台帳で初めて**）。⚠️ **当初は「関連欄の辿り先を決めている
5件」を ✅ にしようとして、2つ間違えた**:

| ⚠️ 誤り1 | **関連の辿りは台帳を読まない**——`related_with_reason` は `derive_references(props)`＝**正本の参照だけ**を見る。**📦 のままでも Role は関連欄に出る** |
|---|---|
| ⚠️ 誤り2 | ⚠️ **`✅➖` は契約で禁じられている**——`a_row_that_does_not_affect_anything_is_not_the_same_as_one_we_have_not_built`（**➖なら写像先が無いということ**）。⚠️ **`✅🔨` へ逃げると「実物では効くが未実装」の意味になり、権限を予測に入れる気が無い以上、嘘になる** |

> ⚠️ **`state` の ✅ が実際に変えるのは「編集できるか」だけ**であり、**ゲームは IAM を書かない**。

⚠️ **IAM を「指す側」の8件は 2026-08-18 に `✅➖` へ上げた**（docs/55 §8.2 段2）——
`Lambda.Role` / `EC2.IamInstanceProfile` / ECS の3件 / RDS の2件 / `ASG.ServiceLinkedRoleARN`。
⚠️ **📦 では編集できず、取り込んだ Role を手で指せなかった**ためで、
**上の5サービスの ✅ の数がそのぶん増えている**。
⚠️ **`✅➖` はこの台帳で初めての組み合わせ**で、**番人のほうを直した**（docs/55 §8.3）——
⚠️ **`✅` は「シムに効く」ではなく「シムか*ゲームの操作*に写像済み」**である。

⚠️ **辿り先を決めているプロパティ自体は在る**（`Role.ManagedPolicyArns` /
`Role.PermissionsBoundary` / `InstanceProfile.Roles` / `Policy.Roles` /
`ManagedPolicy.Roles`）——**📦 でも参照は辿れる**ので、**表示は何も損なわれない**。

**IAM で分かったこと**:

- ⚠️ **参照の向きが型によって逆になる**——`Role.ManagedPolicyArns` は Role から出るが、
  ⚠️ **`Policy.Roles` は Policy から出る**。**「IAM へ辿り着いたら順方向だけ」に絞ると、
  Role に付いたインラインポリシーが見えなくなる**（docs/55 §5.1.1）
- ⚠️ **`Ref` と `GetAtt` の返すものが型ごとに違う**——`Role` の `Ref` は**ロール名**、
  `ManagedPolicy` の `Ref` は**ポリシー ARN**、`InstanceProfile` の `Ref` は**プロファイル名**。
  ⚠️ **`Lambda.Role: {"Ref": …}` は ARN が要る所に名前が入る間違い**である
- ⚠️ **`Groups` / `Users` は 📦 のまま**——**`User`/`Group` を台帳に入れていないので辿る先が無い**。
  ⚠️ **✅ にすると「関係を決めている」と読めるが、実際には何も繋がらない**
- ⚠️ **`ManagedPolicy` は 15件中8件が readOnly**——**実状態を映す出力値が多い型**である
- ⚠️ **秘密は1件も無い**（実測）。**`PolicyDocument` の ARN・アカウントIDは `normal`**——
  **ARN は正本の一部で、伏せると往復が壊れる**

### eventbridge — 19行（✅6 / 📦11 / 📥2 / ➖0）

⚠️ **2型**（[docs/56](history/56-eventbridge.md)・2026-08-18）——`Rule` / `EventBus`。
⚠️ **`Rule` は建物になる**（**IAM とは逆**）——**1 Rule = 1 リソースで共有されない**ので、
**「1ノード1リソース」の縛りに掛からない**（docs/55 §3 で IAM を建物にできなかった理由が効かない）。

⚠️ **足した理由は、7つの `Role` に「配るもの」が1つも無かったこと**——
**`LoadBalancer` は分ける**（1つの要求は1つの配下へ）、**こちらは配る**（1つの出来事が全員に届く）。

⚠️ **✅ の6件は全部 `Rule` に在る**——**`EventBus` からは1件も出ない**。
**バスは入れ物で、配る判断は全部 `Rule` が持っている。**

| ✅ | なぜ | 🔨 を外す段 |
|---|---|---|
| `Targets` | ⚠️ **イベント辺の出どころ**。**1規則あたり5つまで**（公式のクォータ）＝**fan-out の実体** | **段4** |
| `EventPattern` | ⚠️ **有無が入口の種類を決める**（これだけ在る規則は「量を人が入れる」入口） | **段5・6** |
| `ScheduleExpression` | ⚠️ **`rate()` は rps へ換算・`cron()` は「読めません」** | **段5** |
| `State` | ⚠️ **`DISABLED` は線を残して流量だけ 0** | **段6** |
| `EventBusName` | ⚠️ **スケジュール規則と併用できない**（公式）のに**CFn では書ける** | **段6** |
| `RoleArn` | ⚠️ **IAM 参照**——**編集させるため ✅、権限は予測に入れないので ➖** | ⚠️ **無し**（`✅➖`） |

⚠️ **ここでの `🔨` は「この回の後の段でやる」**——**IAM で「やる気の無い将来を8件登録した」と
指摘された形**（docs/55 §8.2）を繰り返さないため、**行き先を段の番号で書いてある**。

**EventBridge で分かったこと**:

- ⚠️ **`Rule` に必須プロパティが1つも無い**（**実測**）——**空の規則が正当な形で書ける**。
  ⚠️ **必須が無いから何も言わない、にはしない**——**「何も起きない規則」は診断で言う**（docs/56 §6）
- ⚠️ **CFn の1つの型が、API では2本のコマンドに分かれている**（**CLI 実測**）——
  **`Targets` は `put-targets`、`EventBus.Policy` は `put-permission`**。
  ⚠️ **`cli_flag` 欄にはその別コマンドの側を書いた**（**「同じ名前の引数がある」と読めるほうが害が大きい**）
- ⚠️ **`Targets` が配り先ごとの設定を丸ごと抱えている**——**要素スキーマが1回で 76行・24組増えた**。
  ⚠️ **`Rule` 1型でほぼ全部**（`EventBus` は `Tag` の2行だけ）
- ⚠️ **同名で中身が違う要素型が1回で6件増えた**（`AwsVpcConfiguration` /
  `CapacityProviderStrategyItem` / `DeadLetterConfig` / `NetworkConfiguration` /
  `PlacementConstraint` / `PlacementStrategy`）——**ECS のタスク起動設定を抱えているため**で、
  ⚠️ **`PlacementConstraint.Type` は `ECS::Service` では必須・`Events::Rule` では任意**。
  ⚠️ **docs/38 §3.3 の「名前だけで引くと嘘の形が出る」が、いちばん強く出た回**である
- ⚠️ **スキーマが型の並びを揃えてくれない**——**`EventBus.Policy` は `["object","string"]`、
  `Rule.EventPattern` は `["string","object"]`**。⚠️ **順に意味は無いのに読む側は綴りで照合する**ので、
  **生成側で並べ替えて1つの綴りに寄せた**（`property_ledger.py`）
- ⚠️ **秘密は1件も無い**（実測）。**`Policy` はポリシー本文で `normal`**（IAM と同じ）、
  **`KmsKeyIdentifier` は鍵の識別子であって鍵そのものではない**

### sns — 29行（✅6 / 📦20 / 📥3 / ➖0）

⚠️ **3型**（[docs/57](history/57-sns.md)・2026-08-19）——`Topic` / `Subscription` / `TopicPolicy`。
⚠️ **`Role::EventRouter` の2つ目**（EventBridge に続く）——**同じ Role に2つ目が立つのは4度目**。

⚠️ **EventBridge とは配り先の決まり方が逆**——**あちらは規則が `Targets` に書き、
こちらは購読側が申し込む**。⚠️ **だから `Subscription.TopicArn` は
「参照の向き ≠ 流れの向き」**になる。

| ✅ | なぜ |
|---|---|
| `Topic.FifoTopic` | ⚠️ **variant の出どころ**＋**接続の制約**（**FIFO は SQS へしか配れない**） |
| `Topic.Subscription` | ⚠️ **入れ子の配り先**——**読まないと「繋がっているのに線が出ない」** |
| `Topic.TopicName` | ⚠️ **FIFO は `.fifo` で終わる必要が在る**（診断で見る） |
| `Subscription.TopicArn` | ⚠️ **結合型の片割れ**——**どのトピックか** |
| `Subscription.Endpoint` | ⚠️ **結合型のもう片方**——**どこへ配るか** |
| `Subscription.Protocol` | ⚠️ **宛先の型と照合する**——**`lambda` 以外で Lambda を指したら辺にしない** |

**SNS で分かったこと**:

- ⚠️ **配り先の書き方が2通りある**（**別リソースと入れ子**）——**両方読まないと線が出ない**
  （`Api.Target` で踏んだ形・docs/54 §3.1）
- ⚠️ **`Subscription` は同一リソースの2つの参照を結合して初めて辺になる**——
  ⚠️ **`EventHop`（1参照＝1辺）では届かない**（**レビューで指摘されて設計を直した**・docs/57 §4.1）
- ⚠️ **同じ Role でも入口になるものとならないものが在る**——
  **EventBridge は時刻で湧く**が、⚠️ **SNS の publish はアプリコードで CFn に現れない**
- ⚠️ **`Topic` にも必須が1つも無い**（`Events::Rule` と同じ）——**空のトピックが正当に書ける**
- ⚠️ **秘密は1件も無い**（実測）。**`PolicyDocument` は `normal`**、
  **`KmsMasterKeyId` は鍵の識別子であって鍵ではない**

### cloudwatch — 27行（✅1 / 📦25 / 📥1 / ➖0）

⚠️ **1型**（[docs/68](68-cloudwatch.md)・2026-09-08）——`Alarm` だけ。
⚠️ **`AWS::CloudWatch::*` は9型ある**が、**残る8つは「v1 では扱わない管理用リソース」**に
分類した（docs/68 §1.5.5）。⛔ **`Dashboard` は画面の定義**なので入れていない。

⚠️ **足した理由は、9つの `Role` に「見張るもの」が1つも無かったこと**——
**10 個目の `Role::Observability`**（docs/68 §2 ②）。

#### ⚠️ この型は 🔨 が 20 件ある（**理由を先に書く**）

⚠️ **実物の Alarm は「しきい値をどう評価するか」の設定でできている**
（`Threshold` / `Period` / `EvaluationPeriods` / `Statistic` …）。
⛔ **このシムに「しきい値」という概念が無い**——**原因は出ているか出ていないかの2値**で、
**`alarm::CauseKind` がそう作られている**。

⛔ **だから `➖` にはできない**——**`➖` は「実物でも性能・料金に影響しない」**の意味であり、
**`Threshold` は実物では確実に効く**（いつ鳴るかが変わる）。**`➖` と書くのは嘘である。**
✅ **`🔨` にして「実物では効くが、このシムはまだ見ていない」と言い切る**——
**API Gateway の3件を「選べるが、予測は変わらない」と言い切ったのと同じ形**である。

| ✅ | なぜ | 🔨 を外す段 |
|---|---|---|
| `MetricName` | ⚠️ **何を見張るか**——**①の中核**（docs/68 §2 ① 論点1）。**盤面が `CauseKind` ごと・リージョンごとに出す固定カスタムメトリクス**を指す | **段4** |

⚠️ **✅ はこの1件だけ**——⛔ **`📦` では編集できない**（`Editability::HeldOnly`）ので、
**どの原因を見張るか選べなくなる**（**Bedrock の `InferenceProfileName` で1度間違えた形**）。

#### ⚠️ `AlarmActions` は「有効だが、このシミュレーションの対象外の経路」

⚠️ **実物の Alarm は2つの出口を持つ**（docs/68 §1.5.6）——
**直接経路（`AlarmActions` → Lambda / SNS）**と、**EventBridge 経路**である。
✅ **案えが採ったのは EventBridge 経路**なので、**このシムは `AlarmActions` を読まない**。
⛔ **それを「受け手なし」とは言わない**——**有効な CFn であり、実物では届く**。
✅ **無損失で保持し、診断は `Info` で「保持するがシムには反映しない」と言う**（docs/68 §2 ⑦）。

#### ⚠️ 同名で中身が違う要素型が3つ増えた（**実測**）

⚠️ **`Metric` / `MetricDataQuery` / `MetricStat` が `AWS::AutoScaling::ScalingPolicy` と衝突する**
——**`MetricDataQuery` は Alarm 側にだけ `AccountId` と `Period` が在り**、
**`MetricStat` は Alarm 側にだけ `Period` が在る**。
⚠️ **`Metric` は欄の名前が同じで、必須の付き方だけが違う**。
⛔ **名前だけで引くと嘘の形が出る**（docs/38 §3.3）——**`(型, 要素名)` の組で引くこと。**

### bedrock — 66行（✅20 / 📦18 / 📥28 / ➖0）

⚠️ **4型**——**建物になるのは `ApplicationInferenceProfile` だけ**（13行）。
**残る3型は関連リソース**（`KnowledgeBase` 12 / `DataSource` 12 / `Agent` 29）で、
**盤面に建物を持たない**。

⚠️ **1型だけ**（[docs/60](history/60-bedrock.md)・2026-08-20）——`ApplicationInferenceProfile`。
⚠️ **`Role::Inference` の1つ目**（**9つ目の Role**）。

⚠️ **建物は「モデル」ではない**——**`AWS::Bedrock::*` は19型あるが、
「基盤モデル」の CFn 型は存在しない**（実測）。**オンデマンドのモデルは
CloudFormation で作る物ではなく、`InvokeModel` をモデルID で呼ぶ**。
✅ **建物になるのは「アプリ用の推論プロファイル」**である。

| ✅ | なぜ | sim_effect |
|---|---|---|
| `ModelSource.CopyFrom` | ⚠️ **どのモデルを呼ぶか**（ARN）——**価格帯 variant の出どころ**（**36のモデルIDが4つへ落ちる**） | 🔨 |
| `InferenceProfileName` | ⚠️ **必須**——**画面から打てないと、作った正本が必ず不正なまま直せない** | ➖ |

⚠️ **`InferenceProfileName` を最初 📦 にしたのは間違いだった**（2026-08-20 レビュー指摘）——
⚠️ **📦 は編集できない**（`Editability::HeldOnly`）ので、
⚠️ **配置が何も書かない以上、必須の欄を埋める手段が無かった**。
⚠️ **`✅➖` の先例は `Topic.TopicName` と IAM 参照8件**である。

**Bedrock で分かったこと**:

- ⚠️ **12プロパティのうち書けるのは4つだけ**——**`readOnly` が8件**で、
  ⚠️ **`Models` まで readOnly** である（**モデルARN を書ける口は `ModelSource.CopyFrom` ただ1つ**）
- ⚠️ **`ModelSource` は `oneOf` で、枝が1つしかない**——⚠️ **生成器が展開しておらず、
  そのままだと Bedrock の中身が台帳から丸ごと落ちていた**。
  ✅ **枝が1つだけの `oneOf` は展開する**ようにした（**枝が2つ以上は展開しない**——
  **どの枝かは値を見ないと決まらない**）
- ⚠️ **必須と「効く」は別の軸だが、「効かないから 📦」は間違いだった**
  （2026-08-20 レビュー指摘）——**`InferenceProfileName` は最初 📦 にした**が、
  ⚠️ **📦 は画面で編集できない**（`Editability::HeldOnly`）。
  ⚠️ **配置は何も書かない**ので、**必須の欄を埋める手段が無く、
  作った正本が必ず不正なまま直せなかった**。
  ✅ **`✅➖` へ上げた**（**編集させる／予測は変えない**）。
  ⚠️ **`Topic.TopicName` とは ✅ にした理由が違う**——
  **あちらは `.fifo` で終わるという規則を診断が読む**が、**こちらは何も読まない**。
  ⚠️ **「必須の欄は打てなければならない」が `✅➖` の3つ目の理由**になった
- ⚠️ **親の `createOnly` を子へ伝えるようにした**——**`ModelSource` が `createOnly` なら
  `CopyFrom` を変えても作り直しになる**。⚠️ **note に出さないと「後から変えられる」に見える**
- ⚠️ **秘密は1件も無い**（実測）。**`ModelSource.CopyFrom` は ARN（参照）**であり、
  ⚠️ **プロンプトの中身を持つ欄はそもそも無い**
- ✅ **`KnowledgeBase` / `DataSource` / `Agent` は段5 で入れた**（2026-08-21）——
  ⚠️ **要素スキーマが 1,499 → 1,771 行へ**（**+272行**）。
  ⚠️ **段1 の1型（+4行）とは桁が違う**ので、**分けたのは正しかった**

**関連リソース3型で分かったこと**（段5・2026-08-21）:

- ⚠️ **`Agent` を入れないと、Knowledge Base はどの建物からも辿り着けない**——
  ⚠️ **推論プロファイルは Knowledge Base を指さない**（実測）。
  ✅ **`Agent.FoundationModel` が `application-inference-profile/` の ARN を受け**、
  **`Agent.KnowledgeBases[*].KnowledgeBaseId` が Knowledge Base を指す**ので、
  **ここでしか鎖が繋がらない**（docs/60 §5.7）。
  ⚠️ **`Agent` は建物にしない**——**鎖のためだけに台帳へ入れた**
- ⚠️ **「編集させたい」と「モデル化した」が同じ列で表される**——
  ⚠️ **📦 は画面で触れない**（`Editability::HeldOnly`）ので、
  **設定させたい欄は ✅ にするしかない**。⚠️ **`sim_effect` は全部 `➖`**
  （**シムに知識の概念が無い**）——**`InferenceProfileName` と同じ形が18件並ぶ**
- ⚠️ **入れ子の深い設定も ✅ にした**（`KnowledgeBaseConfiguration` /
  `DataSourceConfiguration` / `StorageConfiguration` …）——**専用の欄は無く
  生 JSON のまま**（docs/27 区分E）だが、⚠️ **📦 にすると一切触れない**
- ⚠️ **「名前は付いているが構造ではない」型が9件**——**列挙6 ＋ パターン付き文字列1 ＋
  `TagsMap` 2**。⚠️ **`TagsMap` は `patternProperties` だけのオブジェクト**で、
  **決まった欄が1つも無い**（**既存の「実物が文字列」とは別の理由**）
- ⚠️ **秘密は1件も無い**（実測）——**`Instruction` はテンプレートに平文で書く指示文**、
  **`CustomerEncryptionKeyArn` は鍵の識別子であって鍵ではない**

## A 完了（2026-07-31）——9サービス460行すべて判断済み

| | |
|---|---|
| **state 判断待ち** | **0** |
| **sensitivity pending** | **0** |
| 内訳 | ✅55 / 📦342 / 📥61 / **➖2**（`MasterUserPassword` と `TdeCredentialPassword`＝どちらも秘密の本文） |

**➖がちょうど2行**になったのが、この台帳の設計が効いている証拠——
「量が多いから」「効果が無いから」で落とした行が1つも無い。

### 判断を通して見えたこと

- **✅は55行（12%）しかない**。実装が対応しているプロパティは実際にこれだけで、
  「シムに効くか」を採用基準にしていたら**台帳の意味が無くなっていた**
- **`sim_effect` が 🔨 の📦が34行**——「実物では効くが未実装」。
  ここが**次に効かせる候補の一覧**になっている
- **同じ穴が複数サービスに出た**:
  - **保存量・IOの課金が無い**（S3のライフサイクル・バージョニング／DBの従量課金）
  - **メトリクスの概念が無い**（EC2 `Monitoring`・ASG `MetricsCollection`・S3 `MetricsConfigurations`）
  - **失敗・リトライの概念が無い**（SQS `RedrivePolicy`・Lambda `DeadLetterConfig`）
  - **メッセージ／オブジェクト単位の状態が無い**（SQS `VisibilityTimeout`・S3 `ObjectLock`）
- **公開/非公開の表し方がサービスごとに違う**——ALBは `Scheme`、RDSは `PubliclyAccessible`、
  S3は `PublicAccessBlockConfiguration` の1つで表せるが、**EC2は単一プロパティで決まらない**
  （サブネットの属性 × `NetworkInterfaces[].AssociatePublicIpAddress`）

---

## B（保持する器）が満たすべき制約——A の判断から出た宿題

**判断のときに「ここは潰してはいけない」と分かった点**を、Bへ着手する前に契約として残す。
判断が✅か📦かとは別に、**器の形を縛る**もの。

### 1. `PublicAccessBlockConfiguration` の**4値を潰さない**（2026-07-31レビュー指摘）

✅にしたが、**実装時に `gate_open: bool` へ直接変換すると4つの差が失われる**:

| スイッチ | 意味 |
|---|---|
| `BlockPublicAcls` | 新しく**公開ACLを付ける操作**を拒否 |
| `IgnorePublicAcls` | 既に付いている**公開ACLを無視** |
| `BlockPublicPolicy` | 公開する**バケットポリシーを付ける操作**を拒否 |
| `RestrictPublicBuckets` | 公開ポリシーがあっても**アクセスを制限** |

**「ブロックする」と「無視する」は別物**で、片方だけ有効にした構成は実在する。

**Bでは4スイッチを保持し、`gate_open` は「そこから導出する表示・シム用の近似値」にする**
——`effective_resources()` が `capacity_rps` から導出しているのと同じ形。
**逆向き（`gate_open` から4値を復元）はできない**ので、正本は4スイッチ側。

#### 導出規則（2026-07-31レビュー指摘で先に固定）

```
gate_open = !(BlockPublicAcls && BlockPublicPolicy && IgnorePublicAcls && RestrictPublicBuckets)
```

**「4つ全部が有効なときだけ閉じている」**とする。理由——**安全側に倒す**ため。
1つでも外れていれば「公開されうる」ので、盤面では**開いている（＝危険）**と見せる。
逆（1つでも有効なら閉じている）にすると、**実際には公開されうる構成を安全に見せて**しまう。

**導出には必ず情報損失がある**ので、次を守る:

| | |
|---|---|
| **UIに出す** | 4スイッチが**混在している**ときは、`gate_open` の隣に「**一部のみブロック**」と出す。「開/閉」の2値だけ見せない |
| **exportでは4値を書く** | `gate_open` から書き戻さない。**正本は4スイッチ**（docs/17 §3の「未指定の既定値を書き足さない」と同じ規律） |
| **importで4値が無いとき** | CFnテンプレートに `PublicAccessBlockConfiguration` が無ければ**未指定**であって「全部false」ではない。`Absent` として保持し、`gate_open` は**既定（開）**とする。⚠️**これはAWSの実効公開状態ではなく、ゲーム上の安全側近似**——下記 |

> **`Absent` → 既定（開）は「安全側の近似」であって、実効状態の判定ではない**
> （2026-07-31レビュー指摘）。実際のAWSでは、バケットの公開状態は
> **アカウントレベルのPublic Access Block・バケットポリシー・ACL・
> Organizations のSCP** の組み合わせで決まり、`PublicAccessBlockConfiguration`
> が未指定でも実際には公開されていないことは普通にある。
>
> ゲームが「開」と見せるのは**「このテンプレートだけからは、閉じていると言えない」**
> という意味。**UIにもそう書く**——「公開されています」ではなく
> **「このテンプレートでは公開を止めていません」**。断定すると、
> 実環境を取り込んだ人に**誤った安心／誤った警告**を与える。
>
> **他サービスの `gate_open` とは意味が違う**ことにも注意。ALB/RDS/EC2 の門は
> 「SGで通すか」の近似だが、S3のこれは「**公開されうるか**」。
> 同じ `gate_open` に見えて**由来が違う**ので、UIの説明文はサービスごとに変える。

### 2. FIFOの**依存制約**を保持・検証できること

`FifoQueue` を📦にした判断は変えないが、**Bでは次を検証できる必要がある**:

- **FIFO専用プロパティは `FifoQueue=true` のときだけ有効**
  （`ContentBasedDeduplication` / `DeduplicationScope` / `FifoThroughputLimit`）
- **FIFOキュー名は `.fifo` 接尾辞が必須**
- **関連設定を単独で有効にしない**——`FifoQueue` を書かずに
  `ContentBasedDeduplication: true` だけ書いた構成は**実物では作れない**

> **プロパティ単位の型だけでは足りない**ということ。**プロパティ間の依存**を持つ器が要る。
> これは往復にも効く——依存を検証しないと、**import はできるが export すると
> デプロイできないテンプレート**ができる。

### 3. `NotificationConfiguration` を**通常の需要辺へ潰さない**

📦にした判断は変えないが、**Bでは「イベント辺」として次を保持する**:

- **送信先**（SQS / Lambda / SNS / EventBridge の参照）
- **イベント種別**（`s3:ObjectCreated:*` 等）
- **filter**（プレフィックス・サフィックス）
- **非同期であること**——呼び出し元は待たない（レイテンシに乗らない）が**下流の負荷にはなる**

**需要駆動の辺（`EdgeSpec`）へ畳むと、この4つが全部消える**。
辺の設計そのものは docs/14「イベント駆動の接続」で決めるが、
**器の段階で「別物として保持する」ことだけは先に決めておく**。

### 4. 「📦＝ゲーム内で設定できる」という言い方をしない

📦の正確な意味は「**Bで保持・詳細UIに出せるようにする対象**」であって、
**現時点でゲーム内設定が実装済みという意味ではない**（2026-07-31レビュー指摘）。
`FifoQueue` を📦にした説明で「📦でも設定できる」と書いたのは**先走り**だった。

---

## 対応サービスの優先順位

**→ [docs/14 §4「AWSサービス追加の順序」](14-feature-backlog.md) が正本**（2026-08-03に一本化）。

ここに同じ表を置いていたが、**14と二重になって片方が古くなる**ので畳んだ。
本書が持つのは**プロパティの判断**（サービス別・台帳の運用）だけにする。

> 現行9サービス = `alb` `asg` `cloudfront` `ec2` `fargate` `lambda` `rds` `s3` `sqs`。
> 追加候補と着手順は docs/14 §4 を見る。

