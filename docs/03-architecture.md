# 03. アーキテクチャ設計

> ステータス: **レビュー通過（2026-07-29）**。エンジンは **Bevy で確定**（Step 6判定 2026-07-29）。**§5の正式版構成案はB3条件付き承認済み**——実施条件は§5末尾。
> 旧Godot前提の設計書は凍結した（公開しない）。

## 1. 分離原則（本プロジェクトの背骨）

**ルール・数値・判定はすべて sim_core とデータ（RON）に置く。ゲーム層は「入力を graph 編集に変換し、TickReport を絵にする」だけ。**

これにより (a) ゲーム層の作り直し・差し替えが可能 (b) `cargo test` で高速検証 (c) プロトタイプ→正式版への資産化、を担保する。プロトタイプで実証済み（エンジン層約2,000行に対しシム+データは無傷で持ち越せる）。

## 2. ~~現在の~~ **プロトタイプ期の**ワークスペース（履歴・2026-08-03注記）

> ⚠️ **これは当時の姿**（`cloud_city` が居た頃）。**いまの構成は §5 が正**——
> `crates/{sim_core, iac_core, game_app, sprite_prep}` の4クレートで、
> `iac_core` は §5 以降に増えた。**現行を知りたいなら §5 と `Cargo.toml` を見る**。

```
game/  (cargo workspace / jj colocated repo)
├─ crates/sim_core     … シムコア（純Rust・エンジン非依存・テスト39本）★正式版へそのまま持ち越し
├─ crates/cloud_city   … ゲーム層（Bevy 0.19 + bevy_egui 0.41）※プロトタイプ。Phase C でアーカイブ
├─ crates/sprite_prep  … アセット変換ツール（AI生成画像→ゲーム用スプライト）★持ち越し
└─ assets/             … catalog.ron / missions/*.ron / sprites/ ★持ち越し
```

- 依存はコミット済み Cargo.lock で固定（bevy 0.20.1 / bevy_egui 0.43.2 / rust-version 1.97.1。開発中は無断 update 禁止）
  - 2026-12-24 に bevy 0.19.0 / bevy_egui 0.41.1 から上げた（利用者決定）。`bevy_egui` 経由の `ruzstd` 0.8.3 に脆弱性 RUSTSEC-2026-0344 があり、0.9 系は Bevy 0.20.1 からしか入らないため。固定の方針は変えない

## 3. sim_core（決定的シミュレーション）

- 1 tick = ゲーム内1分。`Simulation::tick() -> TickReport`
- 経路: `[Cache?] → [LB] → [Compute/Serverless] → [DB | Queue]`、`Queue → [ワーカー] → [DB]`
- 主要な設計判断:
  - **決定性**: シードRNG+挿入順保持。同構成同シード→同結果（リプレイ・テスト・時間スキップの基盤）
  - **容量加重分配**: LBはワーカーの実効容量比で分配(実ALB近似。混成プール対応)
  - **混雑モデル近似**: 明示キューなし、util→レイテンシ倍率 1/(1-u)。過負荷分はdrop
  - **Blocked ≠ drop**: SG起因の失敗は別集計（切り分けUIの根拠）
  - **Queueは状態を持つ**（backlog）。enqueue=202即served、ドレインはワーカー容量+DB残容量
  - **elastic**: ユニット数が毎分±scale_per_minで目標使用率へ追従（ラグが遊び）
  - コスト = 固定費（unit×$/h）+ 従量（req×$/1k）。正式版で**課金明細モデル**（メーター列挙×単価。時間/リクエスト/実行時間/転送量…をサービスごとに組合せ）へ一般化 → [06-data-model.md](06-data-model.md) 課金明細
- 拡張点: Role追加=コード、サービス/インスタンスタイプ追加= catalog.ron のみ（詳細: [06-data-model.md](06-data-model.md)、ルール仕様: [07-detailed-spec.md](07-detailed-spec.md)）
- C2でRole実装を `RoleBehavior` トレイトに整理し、**Role追加=トレイト実装1個の追加**にする（→ §6.1）

## 4. ゲーム層の構造（**履歴**・プロトタイプ実績。いまの構成は §5）

| モジュール | 責務 |
|---|---|
| main.rs | App構築・Phase状態（Design⇄Run）・システム登録・BEVY_ASSET_ROOT解決 |
| mission_load.rs | ミッション/カタログのRON読込（fs→埋め込みフォールバック）・初期都市構築・ミッション切替 |
| city.rs | アイソ投影（2:1）・CityGraph（graph+座標+変更回数）・自動配線・建物/門/タイル描画・昼夜ティント・当たり判定 |
| placement.rs | 入力（ワンショット配置・選択・ドラッグ移動・ゴースト） |
| run.rs | シム駆動（12/60tps）・警報（過負荷/Blocked/滞留で自動一時停止）・リトライ |
| flow.rs | 配線・人ドット（バウンス演出）・滞留バー・負荷ティント |
| hud.rs | egui UI（パネル・メーター・需要グラフ・警報/結果ウィンドウ） |

- 実行中の編集はシムの graph をクローン同期（NodeId整合はクローン由来で保証）
- アセット: `SpriteAssets` が sprites/*.png をステム名で自動登録。`<service>_<variant>.png` 優先→`<service>.png`→色付き矩形の3段フォールバック

## 5. 正式版ディレクトリ構成（**現行**・2026-12-21 に docs/71 S5・S7 の再編を反映）

> ~~B3ドラフト・承認待ち~~ —— **この構成で実装済み**。
>
> ⚠️ **層の向きは上から下の一方向**（docs/42 段4）——**輪は無い**:
> `play` → `iac` → `board` → （`sim_core` / `iac_core`）。
> ⚠️ **`board` は Bevy も egui も読まない**ので**起動しなくても試せる**。
> ⚠️ **番人が守っている**（`the_iac_layer_does_not_reach_into_play` /
> `the_board_layer_reads_neither_iac_nor_play`）。

```
game/                        # cargo workspace / jj colocated（リポジトリルート）
├─ Cargo.toml
├─ crates/
│  ├─ sim_core/              # シム。**エンジンに依存しない決定的シミュレーション**
│  │  └─ src/
│  │     ├─ sim/             # **Simulation は facade**。tick.rs が `tick()`（段を処理の順に呼ぶだけ・docs/71 S5）
│  │     │                   #   段: cache / storage / routing / workers / database / scaling / queue / events / cost
│  │     │                   #   ほか admission（受付）/ nodes（NodeInfo の解決）/ report（TickReport の器）
│  │     │                   #   ⚠️ **下位モジュールは tick を呼び返さない**（時刻進行の入口を1つに保つ）
│  │     └─ catalog / mission / resource / concurrency / graph / eval / load
│  ├─ iac_core/              # IaCの値の器（docs/18）。**JSONを知らない**
│  │                         #   cfn / ledger / ledger_generated / model / relation / plan / flow / deps / rule
│  │                         #   / cdk / network_ops / enclosure / vpc_reach / subnet_move / redact / policy …
│  ├─ game_app/              # 正式ゲームクレート（**中立名**。タイトル正式決定後にリネーム）
│  │  └─ src/
│  │     ├─ main.rs          # App構築・GameState管理（システム登録は各プラグインへ集約）
│  │     │                   #   ⚠️ **試験を書かない**（`[[bin]] test = false`・docs/42 段7）——書いても走らない
│  │     ├─ content/         # アセットパス解決・カタログ/ミッションの読込と発見（screens と play が共有）
│  │     ├─ board/           # **盤面の値**。⚠️ **Bevy も egui も iac も読まない**
│  │     │                   #   model（Board＝Graph＋座標）/ ops（BoardWrite trait）/ wiring / enclosure_layout
│  │     ├─ iac/             # IaCの読み書き。**bevy も egui も play も使わない純モジュール**
│  │     │                   #   import / import_pipeline（取り込みの筋道）/ export / deploy_export / build（盤面化）
│  │     │                   #   / author（配置と正本を1つで確定）/ recover / projection（正本→盤面の射影）/ sim_override
│  │     ├─ persistence/     # 保存と復元。progress（進行・★・設定）/ sandbox（サンドボックスの盤面・docs/17）
│  │     │                   #   / file（一時ファイル経由の書き込み・退避。docs/71 R1）
│  │     ├─ sim_overrides.rs # シムの上書き（docs/30）
│  │     ├─ screens/         # title / mission_select / settings
│  │     ├─ dialogs.rs       # 前面に出ている窓（設定・FILE）。screens と play の**両方**が使う
│  │     └─ play/            # ミッションプレイ（mod.rs=Phase+PlayPlugin・docs/71 S7 で8つに分けた）
│  │        ├─ design/       #   盤面（city）・正本（document）・ジョブ・負荷の設定
│  │        ├─ project/      #   設計への変更を確定する（edit / initial / hud_requests）
│  │        ├─ input/        #   マウスの身振り・カメラのパン・実行の操作・配線
│  │        ├─ placement/    #   配置・名前付け・配置先と移動の窓
│  │        ├─ rendering/    #   建物と地面の絵・配線と流れ（traffic）・囲い
│  │        ├─ simulation/   #   実行・処理能力・料金・観測・警報
│  │        ├─ diagnostics/  #   診断・診断の見た目・報せ
│  │        └─ ui/           #   hud・theme・インスペクタ・panels/（画面の節）・windows/（前面の窓）
│  │                         #   ⚠️ **`hud::ui` は設計を書かない**——頼みごとを積み、
│  │                         #   `project::hud_requests::apply_hud_requests` が当てる（docs/71 S6）
│  └─ sprite_prep/           # 継続
├─ assets/
│  ├─ catalog.ron            # サービスカタログ（継続）
│  ├─ missions/              # ミッション定義（継続・量産先）
│  ├─ sprites/               # スプライト（raw/ はVCS外・台帳= sprites/README.md）
│  └─ fonts/                 # 日本語フォント同梱（ライセンス確認必須）
├─ tools/                    # ⚠️ **入口はどれも入力・出力・副作用・check を宣言する**（docs/42 段8）
│  ├─ check.sh               # ⚠️ **ローカル検証の入口**（`min` / `all`・docs/42 段9）。成功条件はここ1箇所
│  ├─ property_ledger.py     # スキーマ→台帳TSV ／ property_defs.py: TSV→Rust ／ judgement_check.py: 判断→TSV
│  ├─ mutate.py              # 変異テストの実行器。⚠️ **ソースを書き換える**ので検証の入口には入れない
│  └─ cdk_template/          # TypeScript: CDKテンプレート生成（Phase Dβ）
└─ docs/                     # 本ドキュメント群。直下=現行の正本と進行中の SoW、history/=完了記録（docs/23 §3.3）
```

### 5.1 IaC の正本と変換の境界（2026-08-13 決定）

**CloudFormation 構造（`IaCDocument`）を唯一の正本にする。**
盤面・シム・CDK は正本をそれぞれの用途へ写す側であり、未知のプロパティも正本から落とさない。

```
CDK TypeScript
  │  cdk synth（CDK を実行できる開発環境だけで行う）
  ▼
CloudFormation 正本（IaCDocument。未対応値も raw で保持）
  ├── 対応表を通す ──→ 盤面・シム
  └── 決定的に出す ──→ CDK TypeScript（L1 / CfnResource）
```

- **CDK TypeScript を直接取り込まない。** 任意の TypeScript は条件分岐・ループ・独自 Construct・外部値を含みうるため、ゲームが安全に意味を確定できない。入力は `cdk synth` 後の CFn とする。
- **ゲームへ意味を与える対応表は限定する。** 型・プロパティ・ネスト構造は正本のまま保持する。人が決めるのは「建物／囲い／描かない設定」「接続可否」「シム効果」など、ゲーム上の意味が必要な箇所だけである。
- **CDK 出力は決定的な L1 を基本にする。** L2/L3 の読みやすい構成や、人間が書いたような再構成は別段で扱う。未対応の型は `CfnResource`、未対応の値は保持モードの規則で出し、黙って落とさない。
- **LLM は開発時の候補作成だけに使う。** 対応表・テストケース・雛形の提案はしてよいが、レビューしてデータとテストへ固定する。ゲーム実行時の変換、正本の更新、CDK 出力には使わない。これにより決定性、オフライン動作、無料配布の前提を守る。

この境界により、全プロパティをあらかじめゲーム化しなくても、未対応の値を失わずに往復できる。

### 5.2 状態機械（2層・現行）
- **GameState**: `Title → MissionSelect → InGame → (Settings / Codex)` … 正式版で新設
- **InGameフェーズ**: `Design ⇄ Run → Result` … プロトタイプ実装をそのまま移植

### 5.3 セーブデータ（現行）
- 置き場: `directories::ProjectDirs` で解決（Windows = `%APPDATA%` 配下）。開発機Macでも同APIで動作
- 形式: RON + バージョン番号（将来のマイグレーションに備える）。対象: ミッション進行・★・設定

### 5.4 C2構築方式（**履歴**・Phase C の移植方式）
**新設+サルベージ移植**: 外殻（GameState・screens/・save）は新規だが、`play/` 配下はプロトタイプのコードをコピー整形して流用（**再発明禁止**。Bevy 0.19対応の知見はコードごと移る）。理由: 外殻=状態機械から変わるため、リネーム+段階リファクタだと旧構造との綱引きになる。

### 5.5 B3承認と実施条件（**履歴**・2026-07-29・条件付き承認で確定）

本§5の構成案とC2構築方式（新設+サルベージ移植）は**承認済み**。Phase C実施時の条件:

1. **クレート名**: `cloud_universe` はB5（タイトル商標確認）通過後に確定。C2着手時点で未確定なら**中立名（`game_app` 等）で作成し、確定後にリネーム**する
2. **sim_core・assetsは複製しない**: 移動・参照のみで**唯一の正本**を保つ（コピーして2系統にしない）
3. **play/への移植は小刻みに**: 〜~~`city → placement → run → flow → hud` の順に1モジュールずつ~~ → **2026-07-29修正**: 実コードは `city ↔ mission_load ↔ run` が循環参照しており1モジュールずつでは途中がコンパイル不能になるため、**「コピーは一括・リファクタは小刻み」**に読み替える（詳細手順= 開発計画 C2移植計画）。**各コミットで起動+M1プレイ確認を通す**条件は維持（一括サルベージ直後から成立）
4. **cloud_cityのアーカイブは正式版でM1〜M5が通ってから**（=C1b）。`prototype-final` タグに加え、アーカイブ（公開しない）の README に**最終コミット・起動方法・目的**を記す
5. **garden/・export/はDβまで作らない**: 空モジュールも置かない（本図上の予約のみ）

## 6. マルチクラウド対応の設計方針（2026-07-29決定・AWS非特化）

最終的に **Google Cloud / Azure も対象にする**（「別世界」として追加）。v1の実装はAWSのみだが、以下の3点を守って**AWSを構造に焼き込まない**:

1. **Role抽象はクラウド共通** — LoadBalancer/Compute/Serverless/Database/Cache/Queue/Storage は GCP（Cloud Load Balancing / GCE / Cloud Run / Cloud SQL / Cloud CDN / Pub/Sub / GCS）にも Azure にもそのまま対応付く。**シムはRoleしか見ない**（プロトタイプで実証済みの性質。壊さないことが制約）
2. **プロバイダ=データの名前空間** — カタログを `assets/catalogs/<provider>.ron` に分割し、サービス参照を (provider, service, variant) に拡張。**C2移植時に導入**（→ [06-data-model.md](06-data-model.md) §5）。表示名は今もデータ側にあり、商標対策と同じ仕組みがマルチクラウドにもそのまま効く
3. **プロバイダ固有コードはtrait境界の背後** — `garden/`（資源列挙: CloudProvider trait。v1実装=aws-sdk-rustのみ）と `export/`（Exporter trait。v1=CDK。GCP/Azure対応時はTerraform等を別実装）に隔離。見た目は「プロバイダ=ワールドテーマ」（地面タイル・スカイラインをテーマ単位で差し替え）

**やりすぎない（over-engineering防止）**: v1でGCP/Azureのカタログ・SDK・書き出しは作らない。守るのは上の3点（Role抽象・名前空間・trait境界）だけ。
トレードオフ: provider次元の追加でサービス参照が1階層深くなり、ミッション定義がわずかに冗長になる（serdeの `default="aws"` で既存RONは無修正で互換）。

### 6.1 差分吸収のインターフェース設計（2026-07-29ユーザー方針）

**判断基準: 挙動が違うものは trait（インターフェース）で、数値・名称が違うだけのものはデータ（カタログ）で吸収する。** traitはサービスごとに乱立させず（「カタログ編集だけでサービス追加」の性質を壊すため）、以下の境界にだけ置く。各traitは**中立モデル**（provider非依存の型）を返し、ゲーム側は中立モデルしか知らない。

| 層 | インターフェース | 吸収する違い | v1実装 | 将来実装 |
|---|---|---|---|---|
| シム | `RoleBehavior`（受付・処理・ドレイン・課金） | **サービス間の挙動差**（LB/Compute/Serverless/DB/Cache/Queue/Storage） | 7 Role（C2でtraitに整理） | Role追加=トレイト実装1個 |
| シム | ―（データ） | 同Role内の性能・料金・資源プロファイル差 | catalog.ron | provider別カタログ |
| 庭園 | `CloudInventory`（資源列挙→中立ResourceGraph） | プロバイダの資源列挙API差 | aws-sdk-rust | GCP / Azure |
| 庭園 | `LogSource`（ログ取得→中立LogStream） | ログAPI差（CloudWatch Logs / Cloud Logging / Azure Monitor） | ―（§11構想。設計だけ予約） | 各provider |
| 書き出し | `Exporter`（Graph→IaCコード） | IaCツール差（CDK / Terraform等） | CDK(TypeScript) | Terraform等 |
| デプロイ | `Deployer`（v2+・最終目標） | 構築実行の差 | ―（安全ゲート設計とセット） | provider別 |
| 表示 | ―（データ: WorldTheme+リソース対応表） | 見た目・見立ての差（タイル・建物・世界観） | AWS=地上都市テーマ | provider=別世界テーマ |

- 新しい差分が出たときの手順: まず「データで表現できるか」を検討 → できない挙動差だけtraitのメソッドに昇格
- trait追加・変更はsim_core/ゲーム層の**境界モジュールに限定**し、コアには波及させない

**実装時期の明確化（設計予約・2026-07-29外部レビュー反映）**: 上表のtrait（CloudInventory / LogSource / Exporter / Deployer）は**v1では切らない**。v1で実施するのは (a) Role抽象の維持 (b) provider名前空間の導入（C2） (c) AWS固有処理を `garden/`・`export/` モジュールに隔離すること、**まで**。Dβの庭園/CDKも具体実装を境界モジュールに置くだけでよく、trait抽象の導入は**2つ目の実装（GCP対応・Terraform対応等）が現れた時**に行う（1実装しかない段階のtraitはYAGNI）。

## 7. 拡張性の設計方針（ミッション・カタログ・価格）

「ミッションは次々追加される」「プロバイダが増える」「価格・機能は変化し続ける」前提の設計（2026-07-29ユーザー要件。データ側の詳細= [06-data-model.md](06-data-model.md) §6）:

- **ミッションローダ**: 正式版は `assets/missions/` を**ディレクトリ走査**し、各ファイル内のメタデータ（chapter/order）で選択画面を構成。**1ミッション=1ファイル自己完結・中央レジストリ無し**（ファイルを置けば登場）。プロトタイプの埋め込みリストはC2で廃止
- **カタログローダ**: `assets/catalogs/*.ron` を全て読み込み (provider, service) でマージ。サービス・バリアントは**append-only**（id変更禁止）、フィールド追加は serde default で後方互換
- **価格・機能の追従**: ゲーム内数値は「ゲームバランスが正」（実勢のスナップショット+調整、`as_of`で基準時点を記録）。**値を改定しても、ミッション毎の想定解テストがクリア可能性を守る**——これが追従時の安全網（テスト群=バランスの回帰契約）。実勢価格そのものが必要な機能（庭園の実コスト表示等）はバランス用カタログと分離する

## 8. アセットパイプライン

AI生成画像（サイズ不問・マゼンタ背景）→ `assets/sprites/raw/` → `cargo run -p sprite_prep`（キー抜き・トリム・ニアレスト縮小・規定キャンバス配置）→ `assets/sprites/` → 起動時自動読込。raw/ はVCS対象外、出所は sprites/README.md の台帳で管理。

## 9. プラットフォーム / ビルド

- 開発: Mac（`cargo run -p game_app`）。出荷: **Windows(.exe) のみ**（cargo-xwin or GitHub Actions Windowsランナー）
- ⚠️ **Windowsスモーク検証（C4）は未実施**——実機を用意できず2026-07-29に見送り、ゲートCは条件付き通過。**「Macでビルド成功≠Win実機で動く」というリスクは残ったまま**（切り分けと次善策= 開発計画 の Phase C「Windowsリスクの現状」）
- 60fps / 16GB RAM 環境で快適に動く範囲を維持。重ければ計測→局所最適化

## 10. バージョン管理

- **jj (Jujutsu) colocated**。依存は Cargo.lock 固定
- ignore: `assets/sprites/raw/`（>1MiB画像）・ビルド成果物。大容量アセットのLFS要否は未決

## 11. 構造上の負債（2026-08-13記録・2026-12-21 に状態を追記）

> **2026-12-21 の状態**（docs/71）: 1行目（IaC の判断層の逆流）は docs/42 段4 で解消済み——`iac` は `play` を読まない（番人 `the_iac_layer_does_not_reach_into_play`）。2行目（`play/` がフラット）は docs/71 S7 で解消——`play/` は8つの下位ディレクトリになった。4行目（死んだ公開API）は docs/71 S8 で、本番から使われない公開関数6つを消した。公開面を機械的に判定する仕組みは、まだ無い。ほかの行は記録したときのまま。

> **目的**: 現在の機能開発を止めずに、将来の変更が高コストになる構造を忘れないための記録。
> **実装順の正本は [docs/14](14-feature-backlog.md)** であり、本節は新たな優先順位ではない。
> 各項目は、該当する機能を次に広げるときに SoW を起こし、実測と受入条件を決めてから直す。
> 具体的な段階計画は [docs/42](history/42-architecture-refactoring.md) に置く。

| 負債 | いま確認できる事実 | 放置したときの困りごと | 将来の直し方・着手条件 |
|---|---|---|---|
| **IaC の判断層が `play` に逆流している** | `game_app::iac::author` / `sim_override` が `play::design::city::CityGraph` を直接受け、`iac::build` が `play::wiring` と `play::enclosure_layout` を読む。JSON の読み書きを `game_app::iac` に置くこと自体は docs/18 の決定どおり | IaC の取り込み・配置計画・到達性を、盤面や Bevy の都合と切り離して再利用・検証しにくい。`play` 側の変更が IaC の純粋な判断まで巻き込む | **JSON 境界は動かさない**。盤面非依存の配置・リージョン・囲い判定だけを、`play` に依存しない値／問い合わせへ抜き出す。新しい IaC 操作が `play` の内部型をさらに読む前に着手する |
| **`play/` がフラット過ぎ、巨大モジュールも同居する** | `play/` は32モジュールが同じ階層にあり、`hud.rs` は約4,100行、`enclosure_view.rs` は約1,900行、`wiring_input.rs` / `placement.rs` / `flow.rs` も1,300行超。Bevy の system parameter 上限（16）にも2回当たった | ファイル名だけでは機能群の入口が分からず、無関係な変更が同じモジュール・同じ system に集まる。ID・描画順・引数束の事故を再発させやすい | **行数だけでは分割しない**。次に同じ機能群で3つ以上の sibling を同時に触る、または独立パネル／前面ウィンドウを足す前に、`play/{board,interaction,panels,simulation}` のような責務単位の下位ディレクトリと plugin / system へ分ける。`FrontWindow` の単一入口と `UiPanels` の矩形所有者は維持する |
| **ネットワーク部品の分類が複数の述語へ散っている** | `is_network_part` と `is_undrawn` が別の問いを担い、さらに `relation` / `enclosure` / `vpc_reach` が所有・表示・囲いを読む。実際に SecurityGroup や描かない Network 部品で枠が消える不具合を起こした | 型を1件足すたびに「盤面に描くか」「囲いの中身か」「NETWORK に出すか」が別々に更新され、表示と判定がずれる | **VPC・配置系の凍結中は型一覧を増やさない**。凍結解除後、表示・囲い・関連表示・判定を独立した軸として返す一つの分類モデルを設計する。第6分類が必要になった時、または同型の不具合が再発した時に着手する |
| **死んだ公開APIを判定する仕組みがない** | `allow(dead_code)` は見当たらず、非公開の未使用コードはコンパイラが止める。一方、クレート内で広く `pub` にしている項目はコンパイラ警告だけでは未使用か判定できない | 使われない状態・純関数・互換用の枝が残っても、次に触る人には「まだ入口がある」ように見える。逆に文字列検索だけで消すとテスト・将来の公開境界を壊す | いまは「死んでいる」と断定して削らない。大きな分割の前に、公開面を `pub(crate)` / `pub` の理由ごとに棚卸しし、呼び出し元・画面結線・テストを対応表で確認してから削除する。最初の対象は docs/36 で消した `SubnetChoice` 型のように、本番の読者が0件と示せるもの |
| **共通化・汎用化の判断基準が暗黙** | 同じ盤面・IaC 操作でも、入力の意味や原子性が違うため個別関数が増えている。過去には「同じに見える `None`」や判定の書き写しが不具合になった | 早過ぎる共通化は意味の違う操作を1つの抽象へ押し込み、逆に共通の契約を別々に書くと片方だけ古くなる | **同じ不変条件・同じ失敗時の原子性・同じ入力の意味**の3つが揃ったときだけ共通化する。1つでも違えば分け、共通にするのは下位の問い合わせ／値変換までに留める。第3の同型実装が出た時を SoW の着手条件にする |
| **生成済み台帳とテストのビルド形態が開発ループを圧迫する** | `iac_core::ledger_generated.rs` は約19,000行。テスト本体は短い一方、integration test の多数バイナリのリンクと `target/` の I/O が待ち時間の大半を占める（docs/11 §2.3） | 台帳・UI・番人を増やすほど編集確認が遅れ、検証を省く誘因になる。生成物の巨大差分もレビューしにくい | 先に計測する。遅さが継続して支配的なら、生成物の分割／データ化と integration test の束ね方を別 SoW で比較する。`property_defs.py --check` による決定性・台帳との一致は崩さない |

⚠️ **ここに書いたことだけを理由にリファクタしない。** 現在は、VPC・配置系を
[docs/14 §1.1](14-feature-backlog.md) の条件どおり凍結し、
遊びの価値に直結する実装を優先する。

## 意思決定ログ
- 2026-07-28: Bevy縦切り開始にあたり分離原則（sim_core+RON）を採用
- 2026-07-29: エンジンBevy確定。旧Godot設計をarchiveへ、本書を最新版として再作成（旧 docs/design/architecture.md を統合）
- 2026-07-29: §5 正式版ディレクトリ構成のドラフトを起案（B3承認待ち）
- 2026-07-29: §6 マルチクラウド対応（AWS非特化）を設計制約として追加（ユーザー決定。実装はC2以降・v1はAWSのみ）
- 2026-07-29: §7 拡張性の設計方針を追加（ユーザー要件: ミッション=1ファイル自己完結・カタログappend-only・価格改定はテストで保護）
- 2026-07-29: §6.1 差分吸収のインターフェース設計を追加（ユーザー方針: サービス間・クラウド間の違いはインターフェースで吸収。判断基準=挙動差はtrait・数値差はデータ）
- 2026-07-29: 外部レビュー反映——§6.1のtraitは**設計予約**と明確化（v1では切らない。2つ目の実装が現れた時に導入）
- 2026-07-29: **B3条件付き承認で確定**（構成案+C2方式=新設サルベージ移植。実施5条件を§5末尾に記録）
- 2026-07-29: C2移植計画の策定に伴い§5を微修正——クレート名を中立名 `game_app` に、**`content/` を新設**（読込・発見をscreens/playで共有）、条件3を循環参照の実態に合わせて読み替え（詳細= 04 C2移植計画）
