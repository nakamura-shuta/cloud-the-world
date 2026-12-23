# docs/42 構造リファクタリングとテスト構成の整理

**日付**: 2026-08-13 ／ **状態**: ✅ **段0〜段9 完了**

## 0. 目的と非目的

目的は、機能を増やすほど変更範囲・公開API・テスト待ち時間が増える状態を、
**挙動を変えずに**解くことである。対象は Rust の3クレートだけでなく、
生成ツール・データ・テスト・文書・検証経路を含む**リポジトリ全体**である。

| 目的 | 非目的 |
|---|---|
| 依存方向を一方向へ戻す | モジュール数を任意の数まで減らすこと |
| 大きい責務を読める単位へ分ける | 行数だけを根拠にファイルを分割すること |
| テストの意味を保ったままリンク回数を減らす | テストケースや番人を減らすこと |
| `pub` の理由を明確にする | 文字列検索だけで「死んだ」と決めて削除すること |
| 本当に同じ契約だけを共通化する | 万能な `utils` / `common` モジュールを作ること |

**実装順の正本は [docs/14](../14-feature-backlog.md)** である。本書は構造改善の
設計と着手条件を置く。VPC・配置系の意味や見た目は [docs/14 §1.1](../14-feature-backlog.md)
の凍結を守り、この作業で変えない。

⚠️ **実施方式（2026-08-13決定）**——現在の主作業を**区切りのよいところで止めてから**、
本書の段0〜8を集中して実施する。機能追加の合間に少しずつ混ぜない。
⚠️ **CI導入は本書の対象外**——ローカルの検証入口を整えるが、GitHub Actions 等の
外部実行環境は別の判断・別の SoW とする。

## 1. 現状の測定（2026-08-13）

| 観点 | 事実 | 読み方 |
|---|---|---|
| `play/` | 32モジュールが同じ階層 | 多いこと自体ではなく、役割の近い入口を辿りにくい |
| 大きいモジュール | `hud.rs` 約4,149行、`enclosure_view.rs` 約1,893行、`wiring_input.rs` / `flow.rs` / `placement.rs` は約1,300行超 | 分け過ぎと分け足りなさが同居している |
| 境界 | `game_app::iac::author` / `sim_override` → `play::design::city`、`iac::build` → `play::wiring` / `play::enclosure_layout` | IaC の判断がプレイ表示・操作側へ逆流している |
| 公開面 | integration test が `game_app::play` / `iac` の38種類のモジュールパスを直接参照 | `pub` がアプリ境界ではなくテスト都合にも使われ、死んだ公開面をコンパイラだけで判断できない |
| テスト | `game_app/tests` に**42個**、`iac_core/tests` に10個、`sim_core/tests` に14個の integration test ルート（**計66**・実測 2026-08-13） | テスト本体より、個別バイナリのリンクと `target/` I/O が待ち時間を支配する（docs/11 §2.3） |

### 1.1 リポジトリ外縁の測定

| 領域 | 事実 | 読み方 |
|---|---|---|
| `assets/` | カタログ・ミッション・fixture・スプライトに加え、`property-ledger.tsv` / `element-schema.tsv` が在る | 手書きの正本、生成物、テスト入力をディレクトリ名だけでは区別できない |
| `tools/` | `judgements/` → 台帳 → Rust生成物の2段パイプライン。Python の単発スクリプト・そのテスト・変異実行器が同居 | 依存関係は在るが、実行順・入力・出力・ローカルキャッシュを一枚で辿れない |
| `.schemas/` | gitignoreされたローカルの生スキーマ。台帳の再生成時だけ要る | 正本ではない。存在前提の文書と、実際のローカルディレクトリの扱いを一致させる必要がある |
| 文書 | 番号付き文書は**41本**、**16,780行**（実測 2026-08-13） | 方針・実行順・SoW・引き継ぎの役割を混ぜると、完了状態や数字が古くなる |
| 自動化 | リポジトリ内にCI workflow / task runner設定は見当たらない | 現在の品質ゲートは開発者・エージェントが手で選ぶコマンドに依存する |
| hygiene | `.DS_Store` / `__pycache__` / `.schemas/` は未追跡で ignore 済み | 現在は混入していない。掃除そのものをリファクタ目的にしない |

### 1.2 全ワークスペースの対象範囲

| 領域 | 現状 | この計画で扱うこと | 着手条件 |
|---|---|---|---|
| `game_app::play` | 32のフラットなモジュールと、UI・入力・盤面・シム表示の混在 | ディレクトリ、system 順序、盤面モデルとの境界 | 段2〜4 |
| `game_app` の外殻 | `content` / `screens` / `dialogs` / `save` / `sandbox_save` / `sim_overrides` がルート直下 | 画面状態・永続化・共有ダイアログの所有を明確化する。目的のない `app/` は作らない | 2つ以上の外殻モジュールを同時に変える機能の前 |
| `iac_core` | 16のドメインモジュール、`plan.rs` 約999行、生成台帳 約19,000行 | 公開面の整理、生成物の方式、`game_app` との依存境界 | 次の IaC 操作／出力形式を増やす前。VPC の意味変更は凍結後 |
| `sim_core` | `sim.rs` 約4,065行。時刻進行・受付・キュー・料金が同じ実装単位 | tick の段階を値の流れに沿って分け、`Simulation` を facade に保つ | オートスケールや次のシム状態を足す前 |
| テスト全体 | **66個**の integration test ルート | テストの種類を明確化し、必要な target 数へ畳む | 段1。まず最もリンク負担が確認済みの `game_app` から |
| `assets/` / `tools/` | 正本・生成物・ローカル入力が連鎖する | データ来歴と生成経路を一方向にする | 台帳・カタログ・fixture の次の追加前 |
| `docs/` / 検証 | 現在地・設計・履歴の文書が多数 | 文書の役割と更新地点を固定し、機械検査できる所は検査する | 次の大きな SoW を閉じる前 |
| 開発入口 | 手動コマンドのみ | ローカルで再現可能な最小検証入口を作る | 段8の完了前 |

## 2. 目標の依存方向

矢印は「左が右に依存する」。新しいクレートは作らず、まず `game_app` 内の
**盤面モデル**を名前付きの境界にする。

```text
game_app::play (Bevy / egui / 入力 / 描画)
        ├── game_app::board_model (純粋な盤面状態・配置/地域の問い合わせ)
        └── game_app::iac         (JSON の入出力・ファイル境界)
                  └── iac_core ──→ sim_core

game_app::iac / game_app::board_model は crate::play を読まない
```

`iac_core` が JSON を読まない、`game_app::iac` が JSON 境界を持つ、という docs/18 の
決定は維持する。移す候補は JSON ではなく、現在 `CityGraph` に混ざる
`graph` / 保存座標 / `wiring` / 既定リージョンなどの**盤面の値**である。
`shown` / `display` のような一時的な表示射影は `play` に残す。

`game_app` の外殻は、すぐに一つの大きな `app/` へ集めない。`dialogs` のように
screens と play の両方が使うものは中立なまま残し、保存・復元のライフサイクルを共有する
複数モジュールが現れた時だけ `persistence/` のような**意味のある**境界を作る。

リポジトリの外縁は、次の4分類を名前と文書で明確にする。実ファイルを大規模に動かすのは、
参照の機械検査を加えてからとする。

| 分類 | 例 | ルール |
|---|---|---|
| 人が編集する正本 | `assets/catalog.ron`、`assets/missions/`、`tools/judgements/` | 生成器は上書きしない |
| コミットする生成物 | `assets/property-ledger.tsv`、`assets/element-schema.tsv`、`ledger_generated.rs` | 生成元・再生成・`--check` をヘッダと検証に持つ |
| ローカル入力／キャッシュ | `.schemas/`、`target/`、`__pycache__/` | ignoreし、存在しない環境でも検査可能な経路を残す |
| fixture／記録 | `assets/fixtures/`、`assets/screenshots/`、凍結した記録（公開しない） | 用途と更新責任を明示し、正本と読み替えない |

## 3. 段階計画

### 段0 — リポジトリの所有関係を固定する ✅ **完了（2026-08-13）**

コードを動かす前に、次を一枚の対応表にする。

1. 各トップレベル領域の所有者・入力・出力・検証コマンド
2. `assets` の各ファイルが「正本／生成物／fixture／キャッシュ」のどれか
3. 文書の役割——`docs/03` は構造、`docs/14` は実行順、個別番号文書は SoW、
   引き継ぎメモ は再開地点、`docs/README` は索引
4. 生成パイプライン——`.schemas/` → `property_ledger.py` + `judgements/` →
   `property-ledger.tsv` / `element-schema.tsv` → `property_defs.py` → `ledger_generated.rs`

この段では実装を移動しない。文書に残る `.schemas` のシンボリックリンク前提など、
実態と違う説明だけを正してから次へ進む。

#### 0.1 トップレベルの所有・入出力・検証（実測 2026-08-13）

| 領域 | 中身 | 入力 | 出力 | 検証 |
|---|---|---|---|---|
| `crates/sim_core` | シムの器（tick・カタログ・ミッション） | `assets/catalog.ron`・`assets/missions/*.ron`（`include_str!`） | 無し（ライブラリ） | `cargo test -p sim_core` |
| `crates/iac_core` | CFn の値・台帳・正本からの導出 | `ledger_generated.rs`（生成物） | 無し（ライブラリ） | `cargo test -p iac_core` |
| `crates/game_app` | Bevy アプリ・画面・IaC の入出力 | `assets/` 全般 | 実行ファイル | `cargo test -p game_app` |
| `crates/sprite_prep` | 画像の前処理（開発用） | `assets/sprites/raw/`（**ignore**） | `assets/sprites/*.png` | 手動 |
| `assets/` | 正本・生成物・fixture の混在（§0.2） | — | — | §0.2 の各行 |
| `tools/` | 台帳パイプライン・変異実行・検査 | §0.4 | 同 | `python3 -m pytest tools/`（`test_*.py` が3本） |
| `docs/` | 方針・SoW・引き継ぎ（**41本・16,780行**） | — | — | §0.3 の役割表 |
| `.schemas/` | ⚠️ **ignore**。CFn の生スキーマ（30件・約2.1MB） | `tools/fetch_schemas.sh`（AWS API） | `assets/property-ledger.tsv` の入力 | 無し（**手元に無くても他は回る**） |
| `target/` | ⚠️ **ignore**。実測 **27GB** | — | — | — |

⚠️ **`crates/` 以外に `[[bin]]` は無い**。ワークスペースは4クレート。

#### 0.2 `assets` の分類（⚠️ **ディレクトリ名では区別できない**）

| ファイル | 分類 | 誰が作る | 誰が読む |
|---|---|---|---|
| `catalog.ron` | ⚠️ **人が編集する正本** | 人 | `sim_core::catalog`（`include_str!`） |
| `missions/*.ron`（5本） | ⚠️ **人が編集する正本** | 人 | `sim_core`・テスト |
| `sandbox.ron` | ⚠️ **人が編集する正本** | 人 | `game_app::content` / `screens` |
| `property-ledger.tsv`（151KB） | ⚠️ **生成物**（`tools/judgements/` が正本） | `property_ledger.py` | `property_defs.py`・`tests/ledger.rs` |
| `element-schema.tsv`（95KB） | ⚠️ **生成物**（同じ実行で出る） | `property_ledger.py` | `property_defs.py`・`tests/element_schema.rs` |
| `catalog-provenance.md`（59KB） | ⚠️ **人が書いた出典の記録** | 人 | ⚠️ **テストが照合する**（`sim_core/tests/{schema,pricing,resource}.rs`） |
| `fixtures/`（13件） | **fixture** | 人 | `game_app` / `iac_core` のテスト |
| `sprites/`（30件） | **生成物**（`sprite_prep` の出力） | `sprite_prep` | `game_app::play` |
| `sprites/raw/` | ⚠️ **ignore**（大容量の元画像） | 人（外部生成） | `sprite_prep` |
| `fonts/`（3件） | **外部素材** | 外部 | `game_app::screens` / `hud` |
| `screenshots/ctu.png`（375KB） | ⚠️ **記録。コードも文書も参照していない** | 人 | ⚠️ **誰も**（§0.5-3） |

⚠️ **`catalog-provenance.md` は「文書」に見えて実際はテストの入力**である
——`docs/` ではなく `assets/` に在るのはそのためで、⚠️ **移すとテストが落ちる**。

#### 0.3 文書の役割（更新地点を固定する）

| 文書 | 役割 | ⚠️ 更新するとき |
|---|---|---|
| `docs/03` | **構造**（アーキテクチャの決定） | 依存方向・層の境界を変えたとき |
| `docs/14` | ⚠️ **実行順の正本** | 段が完了・順位が動いたとき |
| `docs/README` | **索引**（41本の一覧と状態） | 文書を足した／状態が変わったとき |
| 引き継ぎメモ | ⚠️ **再開地点だけ**（現在地・次の一手・検証コマンド） | 作業の区切りごと。⚠️ **経緯を書かない** |
| 番号付き個別文書 | **SoW**（1件の設計と実測） | その件の中でだけ |
| 開発規約 | 手戻りの大きい方針 | 方針が変わったとき |

⚠️ **数字を文書間で手で写さない**——写した瞬間に片方が古くなる（実際 docs/14 の
「544行・27型」が古くなり、docs/27 の「残り3件」が docs/38 の実測と矛盾した）。

#### 0.4 生成パイプライン（⚠️ **段が2つある**）

```text
      AWS CFn Registry
            │  tools/fetch_schemas.sh（要 AWS 認証・⚠️ ignore される .schemas/ へ）
            ▼
        .schemas/*.json  ──┐
                           │  tools/property_ledger.py
   tools/judgements/*.py ──┤  （⚠️ **人が埋めた判断列を引き継ぐ**）
        （⚠️ 判断の正本）   ▼
            assets/property-ledger.tsv ＋ assets/element-schema.tsv
                           │  tools/property_defs.py
                           ▼
            crates/iac_core/src/ledger_generated.rs
```

| 段 | 番人 | ⚠️ 何を捕まえるか |
|---|---|---|
| **判断 → TSV** | `tools/judgement_check.py` | ⚠️ **判断を直して TSV を再生成し忘れた**（実際に数コミット生き延びた） |
| **TSV → Rust** | `python3 tools/property_defs.py --check …` | TSV を直して Rust を再生成し忘れた |

⚠️ **`.schemas/` は最初の段にしか要らない**——⚠️ **手元に無くても番人は両方走る**。
これは意図した設計である（`judgement_check.py` の冒頭が明記）。

#### 0.5 ⚠️ 実態と違っていた説明（この段で正す）

| | 文書 | ⚠️ 食い違い | 対応 |
|---|---|---|---|
| 1 | `docs/11 §2.1.1` | ⚠️ **`.schemas` をシンボリックリンクで渡す契約が未実装**——`tools/mutate.py` に `schemas` の文字列も `workspace` の実装も無い。さらに `regenerate_ledger` は `property_defs.py` を呼ぶだけなので**いまの変異に `.schemas` は要らない** | ⚠️ **docs/38 §6 が既に指摘済み**。docs/11 側に**未実装である注記**を入れる |
| 2 | `docs/42 §1` | test target 数が **41 / 10 / 14** とあるが、実測は **42 / 10 / 14（計66）** | 本書の数を実測へ更新（docs/41 の作業で `event_edge_view.rs` が増えた） |
| 3 | `docs/42 §2` の分類表 | `assets/screenshots/` を「fixture／記録」に置いているが、⚠️ **コードも文書も1件も参照していない** | **記録**として残す。⚠️ **用途を書いた者が居ないので、消すか残すかは持ち主の判断**（§0.6） |

#### 0.6 ⚠️ 段0 で決めなかったこと（持ち主の判断が要る）

- ⚠️ **`assets/screenshots/ctu.png` の用途**——参照0件。⚠️ **消すか、用途を書いて残すか**
- ⚠️ **`assets/catalog-provenance.md` の置き場所**——実質テスト入力だが名前は文書。
  ⚠️ **動かすとテストが落ちる**ので、動かすなら参照の更新とセット

#### 0.7 基準測定（2026-08-13・M3・`--workspace` スコープ固定）

⚠️ **段1 の前後を比べるための基準**。⚠️ **docs/11 §2.3 の「スコープを途中で変えない」に従い、
この作業の間はずっと `--workspace` で測る**（切り替えると1回 271秒を払う）。

| 測ったもの | 実測 |
|---|---|
| test target 数 | **66**（game_app **42** / sim_core **14** / iac_core **10**） |
| 何も触らず `cargo test --workspace --no-run` | **3.9秒** |
| ⚠️ **`game_app` のソースを1つ触った後** | ⚠️ **41.4秒** |
| ⚠️ **`iac_core` のソースを1つ触った後**（下位クレート＝全部が再リンク） | ⚠️ **48.9秒** |
| `target/` | **27GB** |
| テスト本体の実行時間（docs/11 §2.3 実測） | **1.23秒** |

⚠️ **1ファイル直すたびに41秒待つ**のが実態で、⚠️ **その中身はほぼ全部リンク**である。

### 段1 — テストのトポロジーを先に畳む ✅ **完了（2026-08-13・`game_app` のみ）**

**コードの意味は変えない。** `tests/*.rs` を直接の Cargo target にしない配置へ移し、
用途別のルートだけを残す。

#### 1.0 ⚠️ **ファイルを動かさずに畳んだ**（当初案からの変更）

当初案は `tests/iac_document/*.rs` のように**物理的に移す**ことだった。
⚠️ **移さずに済む**ので、そうした:

| | |
|---|---|
| `Cargo.toml` | `autotests = false` ＋ `[[test]]` を5本宣言 |
| `tests/<用途>.rs` | ⚠️ **束ねるだけの薄いルート**——`#[path = "import.rs"] mod import;` を並べる |
| 既存の42ファイル | ⚠️ **1バイトも動かしていない**（`structure.rs` → `architecture.rs` の改名1件だけ） |

⚠️ **なぜそのほうがよいか**:

- ⚠️ **差分が「新規5ファイル＋改名1件」で済む**——42ファイルの移動は
  **blame と履歴を切る**うえに、レビューで中身の変更と区別が付かない
- ⚠️ **絞り込みがモジュール名で効く**——`--test play_ui inline_edit::` で
  **元のファイル単位に戻れる**。テスト名も `inline_edit::the_...` になり**出所が読める**
- ⚠️ **どちらの案でも同じ穴が開く**——「新しいテストファイルを足したのに
  どこからも取り込まれず、1件も走らない」。これは**番人で塞いだ**（下記）

#### 1.1 ⚠️ 自動検出を切った代償と、その番人

⚠️ **`autotests = false` にすると、新しい `tests/*.rs` は放っておくと1件も走らない**
——⚠️ **コンパイルも通り、失敗もしない**ので黙って起きる。

`tests/test_topology.rs` が `Cargo.toml` の `[[test]]` とルートの `#[path]` を
**実際に読んで突き合わせる**。⚠️ **7つの壊し方すべてで噛むことを実測した**:

| ⚠️ 壊し方 | 噛む番人 |
|---|---|
| テストファイルを足してルートへ入れ忘れる | `the_test_roots_cover_every_test_file` |
| ⚠️ **サブディレクトリ**（`tests/foo/bar.rs`）で同じことをする | 同上（**再帰で走査する**） |
| 2つのルートが同じファイルを取り込む（二重リンク） | 同上 |
| ⚠️ **`[[test]].path` を別の既存ファイルへ差し替える** | `every_declared_root_points_at_its_own_file_and_only_binds` |
| ルートに直接テストを書く（分類が崩れる） | 同上 |
| ⚠️ **ルートが1つも取り込んでいない**（空の target） | 同上 |
| ⚠️ **`autotests = false` を消す**（42本の target が復活する） | `the_integration_tests_are_not_auto_discovered` |
| 用途別の入口を潰す | `the_roots_stay_split_by_purpose` |

> ⚠️ **最初の番人は3つ穴が開いていた**（2026-08-13レビュー指摘）:
> **`name` だけ読んで `path` を無視していた**（差し替えても素通り）／
> **`autotests = false` そのものを見ていなかった**（性能改善の中核なのに）／
> **`tests/` 直下しか見ていなかった**（サブディレクトリは黙って走らない）。
>
> ⚠️ **「設定を変えて畳んだ」ときは、畳んだ設定そのものを番人にする**——
> 中身の番人だけ置くと、**器を外しても全部緑になる**。

#### 1.2 実測（2026-08-13・M3・`--workspace` スコープ固定・各3回）

| | 旧（42 target） | 新（5 target） |
|---|---|---|
| ワークスペース全体の target 数 | **71** | ⚠️ **34** |
| `game_app` のソースを1つ触った後の `--no-run`（wall） | 44.6 / 59.3 / 38.7 秒 | 33.8 / 33.2 / **21.7** 秒 |
| 同（**CPU**: user / sys） | ⚠️ **85.1 / 43.9 秒** | ⚠️ **20.8 / 19.3 秒** |
| 走ったテスト件数（`game_app` 結合） | **844** | ⚠️ **844**（＋番人3） |

⚠️ **wall time の揺れが大きい**（同じ構成で 21.7〜39.8 秒）ので、
⚠️ **速くなった根拠は CPU のほう**である——**user が 4分の1、sys が半分**になった。
⚠️ **「何秒速くなった」と一言で言える状態ではない**（背景の負荷に左右される）。

⚠️ **残る支配要因は `game_app` 本体のコンパイル**——リンクを 42→5 にしても
wall がそこまで落ちないのは、**テストより前に走る lib のコンパイル**が残っているため。
⚠️ **これ以上テストを畳んでも効かない**（段7 の再測定で扱う）。

#### 1.3 用途別ルートの割り当て（42ファイル）

| ルート | 中身 | 件数 |
|---|---|---|
| `iac_document` | 正本の入出力と導出（import / build / export / roundtrip / author / cdk / network_ops / subnet_move / recover / 射影） | 13 |
| `play_interaction` | 盤面の操作と描画（drop_target / gesture / camera / link_feedback / event_edge_view / alarm / controls / palette） | 8 |
| `play_ui` | 右パネル・窓・一覧（inspector / edit / inline_edit / detail_* / dialogs / network_panel / diagnostics / sim_inputs） | 11 |
| `persistence` | 保存・復元・サンドボックス・上書き | 4 |
| `structure` | 構造・生成物・データの適合（architecture / system_params / content / ledger / element_schema / provenance ＋ **test_topology**） | 7 |

⚠️ **`iac_core` / `sim_core` は畳んでいない**（10 / 14 target のまま）——
⚠️ **支配要因が `game_app` だと実測で分かっている**ので、
**同じ方式を機械的に当てない**（§1.2 の「これ以上畳んでも効かない」）。

#### 1.4 ⚠️ 変わったコマンド

| 前 | 後 |
|---|---|
| `cargo test -p game_app --test ledger` | `cargo test -p game_app --test structure ledger::` |
| `cargo test -p game_app --test <ファイル名>` | `cargo test -p game_app --test <用途> <ファイル名>::` |

⚠️ **`tools/mutate.py` の suite に `filter` を足した**——
⚠️ **絞り込めないと、変異1つあたり218件を毎回走らせる**ことになり、
**変異テストそのものをやらなくなる**。

```json
{"package": "game_app", "test": "play_ui", "filter": "inline_edit::"}
```

| 守ること | 受入条件 |
|---|---|
| テストの意味を減らさない | 既存のテスト関数名・番人・変異確認を保つ。削除は別レビュー |
| 速い確認の入口を残す | 作業中は `cargo test -p game_app --test <用途別root>` を固定して使える |
| 遅さを数字で確認する | 変更前後で「1ファイル変更後のリンク時間」「全体時間」「test target 数」を docs/11 に記録 |
| fixture を壊さない | `CARGO_MANIFEST_DIR` 基準のパスと、テスト間で独立な状態を保つ |

最初は**移動だけ**にする。純関数を unit test へ寄せ、`pub` を狭めるのは段5で行う。
これにより、テストの組み替えと API 削減の失敗を同じ変更に混ぜない。

`iac_core` / `sim_core` の10・14 targetは、先にそれぞれの変更後時間を測る。
個数だけで同じ統合を強制しない——支配要因なら同じ方式で畳み、そうでなければ
黒箱の境界試験として残す。

### 段2 — `game_app` のディレクトリを責務ごとの入口へ整理する ✅ **完了（2026-08-13・`panels/` まで）**

まず新しい機能を足さず、`play/mod.rs` を**登録・順序だけ**に近づける。
物理配置は次の4群を目標にするが、既存の名前は facade / re-export で段階的に保つ。

| 群 | 置くもの | 置かないもの |
|---|---|---|
| `play/board/` | グリッド、投影、囲い、描画、ラベル | 配置・配線の入力 |
| `play/interaction/` | 配置、配線、カメラ、ジェスチャ | 描画レイヤの決定 |
| `play/panels/` | HUD、インスペクタ、保存・入出力・ネットワークのパネル | 正本を直接変える処理 |
| `play/simulation/` | 実行、流れ、警報、請求、観測値 | egui の部品描画 |

`hud.rs` は最初に**薄い組み立て役**へし、各パネルを順に切り出す。`FrontWindow` は
前面ウィンドウの唯一の入口、`UiPanels` はパネル矩形の唯一の所有者として残す。
入力の実行順はファイル順に頼らず、既存順序を `SystemSet` で明示してから移す。

外殻は、保存・復元とサンドボックス保存の**共有するライフサイクル**を確認してから
`persistence/` へ寄せる。`content`・`screens`・`dialogs` は利用者が異なるため、
「ルートがすっきりする」だけを理由に併合しない。


#### 2.0 実測——⚠️ **`hud::ui` は引数がちょうど16（上限）だった**

| | |
|---|---|
| `hud.rs` | **4,149行**。うち `ui()` 1つが **1,728行** |
| ⚠️ **Bevy のシステム引数** | ⚠️ **ちょうど16＝上限**。⚠️ **これ以上あそこへ足せない** |
| `ui()` の中身 | **13の節**（上部バー・左パネル・右パネル×2・窓5つ・適用3つ ほか） |

#### 2.1 ⚠️ **システムに割らず、まず関数へ切り出す**

⚠️ **egui のパネルは登録順に領域を取る**——`region_badge` の位置は
「**上部バーを確保した後に呼ぶ**」という**順序そのもの**で決まっている（`hud.rs` の既存コメント）。
⚠️ **システムへ割ると、その順序が Bevy 側の宣言へ移り、暗黙の前提のまま壊れる。**

→ ⚠️ **`play/panels/` を作り、`hud::ui` から同じ順序で呼ぶ普通の関数として切り出す**。
**描く順番は1本のまま**で、変わったのは「どこに書いてあるか」だけ。

| 切り出したもの | 行数 | 何を返すか |
|---|---|---|
| `panels/alert.rs` | 137 | ⚠️ **寄せ先を返り値で返す**——**窓を描いている最中にカメラを触らない** |
| `panels/result.rs` | 89 | ⚠️ **「設計へ戻る」が押されたかを返す**——描いている最中にフェーズを進めない |
| `panels/bill_view.rs` | 99 | 請求の内訳（**左パネルと結果の窓が同じ関数を通る**） |
| `panels/link_hint.rs` | 36 | 配線の可否の札（**取り出して消すのは読む側**） |
| `panels/region_view.rs` | 164 | 地域の表示（**上部バーの切替と盤面のバッジが同じ名前の作り方を通る**） |
| `panels/top_bar.rs` | 279 | 上部バー（**押されたことは `TopBar` で返す**——`command` / `go_missions` / `go_overview` / `open_settings`） |
| `panels/left_readonly.rs` | 132 | 左パネルの**読むだけ**の2節（地域の一覧・配線の案内）。⚠️ **`&` しか受け取らない** |
| `panels/left_input.rs` | 562 | 左パネルの**入力を持つ**3節（ミッション見出し・サンドボックスの地域・サービス一覧）＋`demand_curve` / `billing_curve` / `meter` |

`hud.rs` **4,149 → 3,565行**（**14%減**）。⚠️ **中身は1行も変えていない**（`&city` → `city` の1件を除く）。

##### ⚠️ 公開面を増やさずに移す

`region_badge_lines` は **`pub` で結合テストが直接呼んでいる**が、
`panels` は `pub(crate)` なので**そのままでは辿れなくなる**。

→ ⚠️ **`hud` から再輸出1本**（`pub use crate::play::ui::panels::region_view::region_badge_lines;`）。
⚠️ **純関数の試験のためだけにモジュールを公開しない**——**外からの入口は元のまま**で、
**公開面は1つも増えていない**（docs/42 §0 の「`pub` の理由を明確にする」）。

#### 2.2 ⚠️ 番人が「ファイル名」で見ていた（切り出した瞬間に落ちた）

`tests/architecture.rs` の **41本が `play/ui/hud.rs` を名指しで読んでいる**。
⚠️ **コードを別モジュールへ移しただけで落ちる**——実際 `the_hud_lists_the_alarm_causes` が落ちた。

→ **`play_src()`**（`play/` 配下すべてを繋げたもの）を足し、
⚠️ **「画面がこれを呼んでいるか」を見る番人はそちらへ移す**。
⚠️ **`hud.rs` を名指しするのは、そのファイルの中の順序を見るときだけ**にする
（`find(a) < find(b)` の形。⚠️ **繋げたものの中の順序には意味が無い**）。

##### ⚠️ **`play_src()` だけでは番人が緩む**（2026-08-13レビュー指摘）

⚠️ **繋げたものの中に文字列が在るかを見るだけだと、
`hud::ui` から呼び出しを消しても `panels/alert.rs` は残るので緑のまま**になる
——⚠️ **画面に出ないのに通る**、という元の穴に戻る。

→ ⚠️ **契約を2つに分ける**:

| | 見るもの | どこを読むか |
|---|---|---|
| 1 | **列挙の中身が在る** | `play_src()`（どのファイルでもよい） |
| 2 | ⚠️ **組み立て役がそれを呼んでいる** | ⚠️ **`hud.rs` を名指しで** |

~~`the_hud_calls_every_panel_it_delegated`~~（2026-12-21 に振る舞いの試験へ置き換え・docs/71 R3-2 まとまり F2）が、⚠️ **切り出した全部について 2 を見る**
——`panels/` へ移したものは、**`hud::ui` から呼ばれて初めて画面に出る**。

⚠️ **4つの呼び出し**（`alert` / `result` / `bill_view` / `link_hint`）**をそれぞれ消す変異で
噛むことを実測した**（いずれもコンパイルは通る形）。

#### 2.3 ✅ 段2 の結果（2026-08-13）

⚠️ **`hud.rs` 4,149 → 1,405行（66%減）**。切り出した先:

| | ファイル |
|---|---|
| 窓・札 | `alert` / `result` / `link_hint` |
| 上部バー・地域 | `top_bar` / `region_view` |
| 左パネル | `left_readonly` / `left_input` |
| 右パネル | `inspector_edge` ／ `inspector/{node,performance,network,security,billing,iac}` ／ `property_edit` |
| 表示 | `overview` / `capacity_view` / `bill_view` |

⚠️ **切り出す順は「絡んでいる状態の少ないもの」から**だった——
窓（0〜2）→ 上部バー（11）→ 左パネル（節ごと）→ 右パネル（意図4つ）。
⚠️ **途中で止めると `hud::ui` が半端に割れた状態で残る**ので、
**1つの節を1つの作業単位にした**。

##### ⚠️ 残る約1,000行は「組み立て役の本体」である

⚠️ **行数だけを理由にこれ以上割らない**（2026-08-13決定）。中身は2つ:

| | |
|---|---|
| **パネルを呼ぶ順序** | ⚠️ **egui は登録順に領域を取る**（上部バー → 左 → 右 → 窓） |
| **描き終えてから意図を当てる順序** | `command` / `go_overview` / `open_settings` / 編集 / シムの上書き / 撤去 / ネットワーク操作 |

⚠️ **機械的に細分化すると、順序契約が散って逆に追いにくくなる。**
次に判断するなら、⚠️ **「意図の適用順序として必要な部分」と
「独立した操作群として切り出せる部分」に分けてから**である。

⚠️ **ディレクトリの整理（`play/board/` 等）はまだ**——
⚠️ **`play/panels/` だけが先にできた**形で、残る3群は段3・段4 の結果を見てから。

#### 2.4 ⚠️ **切り出したパネルは「画面の切替」を自分で書かない**

⚠️ **最初の切り出しは、宣言と実装が食い違っていた**（2026-08-13レビュー指摘）——
「副作用は返り値へ逃がす」と書きながら、⚠️ **上部バーが概要への切替と設定の窓を
自分で書いていた**。

| 押されたこと | 返り値 | 当てる場所 |
|---|---|---|
| 実行操作（▶ / ⏸ / 速度 / 中断） | `command` | `hud::ui`（`apply_command`） |
| ミッション選択へ出る | `go_missions` | 同上 |
| ⚠️ **概要へ出る** | ⚠️ **`go_overview`** | ⚠️ **同上（左パネルより前＝切り出す前と同じ位置）** |
| ⚠️ **設定の窓を開く** | ⚠️ **`open_settings`** | 同上 |
| ⚠️ **「見る地域」と「次に置く地域」** | ⚠️ **例外——バーの中で書く** | ⚠️ **`synced` の1箇所で対にする契約**（docs/28 §1.7a）。**返り値で分けると片方だけ当てる道ができる** |

⚠️ **⚙ は `settings::gear_clicked` を新設**して押されたことだけ返す形にした
——⚠️ **見た目とツールチップは `gear_button` と同じ1本**（写すと画面ごとに⚙が変わる）。

~~`a_panel_never_switches_the_screen_by_itself`~~（同上）が、⚠️ **バーの側（書かない）と
組み立て役の側（当てる）の両方**を見る。⚠️ **3つの壊し方で噛むことを実測した**
（バーが自分で切り替える／`hud` が概要を当てない／`hud` が窓を開かない）。

##### ⚠️ 番人が自分の説明を拾って空振りした（2026-08-13・実測）

⚠️ **`// --- いまの地域 ---` というコメントが在るせいで、
ラベルを消しても `play_src()` には文字列が残り、緑のままだった。**

→ **`play_code()`**（`//` で始まる行を落としたもの）を足し、
⚠️ **「画面にこの文言が出る」を見る番人は必ずそちらを使う**ようにした。

⚠️ **これは3度目である**（docs/39 §5.2・docs/38・今回）——
**文字列を見る番人は、文字列を残したまま壊す変異を捕まえない。**

##### 上部バーを移して落ちた番人（5本）

| 番人 | ⚠️ 直し方 |
|---|---|
| ~~`every_panel_records_the_area_it_covers`~~（2026-12-21 に振る舞いの試験へ置き換え・docs/71 R3-2 まとまり E） | ⚠️ **`play/` 全体で数える**——**描く場所と記録する場所が別ファイルになった** |
| ~~`the_current_region_is_visible_and_switchable`~~（同上） | 文言は `play_code()`、左パネルの検査は `hud.rs` のまま |
| ~~`the_region_badge_is_placed_after_the_top_bar_is_taken`~~（同上） | ⚠️ **順序の契約が「組み立て役が呼ぶ順」になった**——`hud.rs` の呼び出し位置で見る |
| ~~`the_top_bar_is_drawn_before_every_side_panel`~~（同上） | 同上 |
| `the_run_stops_on_a_configuration_problem` | 文言は `play_code()` |

⚠️ **3と4は、むしろ契約が読みやすくなった**——
「`Panel::top` が先に在る」ではなく「**組み立て役が上部バーを最初に呼ぶ**」になった。

##### 公開面は広げない

⚠️ **`panels` とその関数はすべて `pub(crate)`**（2026-08-13レビュー提案）——
段2 の目的は**責務の入口を作ること**であって、**公開面を増やすことではない**。

⚠️ **41本を一度に書き換えない**——**切り出すたびに、落ちた番人だけを移す**。
一度に変えると、**番人が緩んだのか移っただけなのかが差分から読めない**。

#### 2.5 左パネルの節ごとの実測（2026-08-13）

⚠️ **一番大事な結果**——⚠️ **左パネルは正本（`IaCDocument`）を1行も書いていない**。
`iac` は `notices.on_the_board()` を**読むだけ**で、IaC の取り込み・書き出しは
**FILE ダイアログへ移してある**（docs/26。左パネル末尾のコメントが明記）。

| 節 | 行数 | 何をするか | 書くもの | 判定 |
|---|---|---|---|---|
| 診断の要約枠 | 21 | `diagnostics::frame` へ委譲 | ⚠️ **`open_override`（開いてくれという要求だけ）** | 委譲 |
| FILE ボタン | 5 | `file_dialog::file_button` へ委譲 | `screen.dialog` | 委譲 |
| ミッション・時刻・スキップ | 57 | 表示＋時間スキップ | `s.skip_to`（シムの状態） | 入力 |
| ⚠️ **REGION** | 71 | 需要元と配置地域の距離・料金係数 | ⚠️ **何も書かない** | ✅ **読むだけ → 移した** |
| SANDBOX（USERS/SERVERS） | 120 | リクエスト元・置き先の地域 | `sandbox.demand_region` / `mission.0.demand_region` | 入力（設定） |
| SERVICES パレット | 182 | サービス一覧・観測値・請求 | `sel.service.0`（選択） | 入力（選択） |
| ⚠️ **配線の案内** | 43 | 方針・提案中の線・孤立した建物 | ⚠️ **何も書かない** | ✅ **読むだけ → 移した** |

⚠️ **移したのは「読むだけ」の2節だけ**（`panels/left_readonly.rs`・132行）。
⚠️ **残りは設定・選択・シムの状態を書く**ので、**引数の束ね方を決めてから**移す。
⚠️ **`panels` が正本を直接操作する依存は作っていない**（§2 の群分け）。

`the_read_only_sections_take_nothing_mutable` が、⚠️ **`&mut` は `ui` だけ**であることと
⚠️ **正本・保存に触れないこと**を固定する。
⚠️ **行で数えない**（1行に複数の引数が並ぶ）——**`&mut ` の総数と `ui: &mut egui::Ui` の数が一致する**ことで見る。
⚠️ **本体の中で `&mut` を作る変異（コンパイルは通る）でも噛むことを実測した。**

`hud.rs` **3,565 → 3,467行**。

#### 2.6 ⚠️ `demand_region` は「対」ではなく「**3か所へ届く**」だった（2026-08-13）

⚠️ **上部バーの `synced` と同じ扱いにはできなかった**（レビュー指摘のとおり）。
測ったら**代入は2つではなく3つ**で、⚠️ **3つ目は走行中のシム**だった:

| 届け先 | ⚠️ 欠けると |
|---|---|
| `SandboxSetup::demand_region` | 次に開いたとき選び直しになる（画面の状態） |
| `Mission::demand_region` | 次に始めるシムが古い地域で走る |
| ⚠️ **走行中の `Simulation`** | ⚠️ **いま走っているシムに反映されない**——`Simulation` は生成時に `Mission` を clone して持つ（**2026-07-30 に実際に漏れていた**） |

⚠️ **純関数で対を返す形にはならない**（走行中のシムへ届けるのは副作用そのもの）。
→ **`play::apply_demand_region` という入口を1本**作り、
⚠️ **「同じ値を3か所へ代入する」を書き写す道を消した**。

~~`the_demand_region_is_applied_through_one_entry`~~（2026-12-21 に、3つへ届くことは振る舞いの試験 `hud_apply::the_demand_region_reaches_all_three_places`、入口の外で書かないことは番人 `only_the_project_writes_the_demand_region` へ分けて置き換え・docs/71 R3-2 まとまり D3）が、
⚠️ **入口の外（`play/mod.rs` 以外）で1つも書かないこと**と
⚠️ **入口が3つ全部へ届けること**を固定する。
⚠️ **3つの壊し方で噛むことを実測した**（呼び側が直接書く／入口が走行中のシムを落とす／入口が次のシムを落とす）。

⚠️ **これで左パネルの残り3節を安全に切り出せる**——
書くものが `skip_to`（返り値）・`armed`（返り値）・**入口1本**の3つに絞れた。

#### 2.7 ~~次セッションの再開点~~ ✅ **消化済み**（§2.8）

⚠️ **左パネルの残り3節を「一単位」で進める**——⚠️ **途中で止めると
`hud::ui` が半端に割れた状態で残る**。起点は §2.5 の表と §2.6 の入口。

| 節 | 行数 | ⚠️ 書くもの | 移し方 |
|---|---|---|---|
| ミッション・時刻・スキップ | 57 | `s.skip_to` | ⚠️ **返り値 `skip_to: Option<u32>`** |
| SANDBOX（USERS/SERVERS） | 120 | 地域 | ⚠️ **`play::apply_demand_region` の唯一の入口を使う**（§2.6・**既に在る**） |
| SERVICES パレット | 182 | `sel.service.0` | ⚠️ **返り値 `armed: Option<ServiceRef>`** |

⚠️ **契約はここまでと同じ**:

1. ⚠️ **`hud::ui` が意図を当てる**——パネル側は**正本・保存・シムへ直接書かない**
2. ⚠️ **切り出すたびに、落ちた番人だけを移す**（一度に41本を書き換えない）
3. ⚠️ **「画面がこれを呼んでいる」は2段で見る**——中身（`play_code()`）＋
   組み立て役の呼び出し（`hud.rs` を名指し）
4. ⚠️ **文言を見る番人は `play_code()`**（`play_src()` だとコメントを拾う）
5. **番人はわざと壊して噛むことを実測する**

⚠️ **残りの節（右パネル 約340行・ネットワーク操作ほか 約320行）は そのあと**。

#### 2.8 ✅ 左パネルの残り3節（2026-08-13・§2.7 の予定どおり）

| 節 | ⚠️ 返すもの | 当てる場所 |
|---|---|---|
| ミッション見出し・時計・需要カーブ | ⚠️ **`Option<u32>`（スキップ先）** | `hud::ui` が `s.skip_to` へ |
| サンドボックスの地域 | ⚠️ **`Option<String>`** | ⚠️ **`play::apply_demand_region` の1本**（§2.6） |
| サービス一覧 | ⚠️ **`Picked`** | `hud::ui` が `sel.service.0` へ |

⚠️ **`Picked` は3状態**——`Option<ServiceRef>` を返すと
⚠️ **「何も押していない」と「選択を外した」が同じ**になる。

`hud.rs` **3,468 → 3,000行**。⚠️ **4,149 から 28%減**。
⚠️ **`&mut` で受けるのは `ui` と絞り込みの文字列だけ**（後者は節自身の見た目の状態）。

##### ⚠️ 番人が4度目の空振り——今度は**コメントで潰す変異**

⚠️ **委譲の番人が `hud.rs` を生のまま読んでいた**ので、
⚠️ **呼び出しを `//` で潰しても文字列が残り、緑のまま**だった。
→ `code_only()` を通す。⚠️ **別名にして字面を消す変異（コンパイルは通る）でも噛むことを実測した。**

##### ⚠️ 「繋げてから切る」で1ファイルが丸ごと見られていなかった

`hud.rs` + `left_input.rs` を繋げてから `#[cfg(test)]` で切っていたので、
⚠️ **`hud.rs` のテストモジュール以降＝`left_input.rs` 全体が対象外**になっていた。
→ **`sources_without_tests()`**（⚠️ **それぞれ切ってから繋ぐ**）を足した。

##### 移して落ちた番人（5本）

~~`every_operation_result_goes_through_the_notice_channel`~~（同上）/
~~`the_demand_curve_adds_the_entrances_from_the_same_definition`~~（2026-12-21 に振る舞いの試験 `hud_load::the_demand_curve_draws_what_the_simulation_counts` へ置き換え・docs/71 R3-2 まとまり F5） /
`the_observed_lines_come_from_the_pure_functions` /
`the_observed_panel_asks_the_sim_state_not_just_the_option` /
~~`the_hud_calls_every_panel_it_delegated`~~（同上）。
⚠️ **いずれも「節の中の構造」を見る番人**なので、`play_code()` ではなく
**移った先のファイルを名指し**に変えた（⚠️ **繋げたものの中では節の範囲が取れない**）。

`the_left_input_sections_do_not_write_the_state_they_report` が、
⚠️ **正本・保存・走行中のシム・選択へ書かないこと**と
⚠️ **`&mut` は `ui` と絞り込みだけ**であることを固定する。

#### 2.9 右パネルの実測（2026-08-13）——⚠️ **次の1単位**

⚠️ **測っただけで、まだ切っていない**——⚠️ **残り予算で安全に終えられないと判断した**
（途中で止めると `hud::ui` が半端に割れる・§2.3 の原則）。

| 節 | 行数 | 委譲済み | ⚠️ 直接書いているもの |
|---|---|---|---|
| **接続線のインスペクタ** | 73 | — | ⚠️ **`cut_selected` ＋ `sync_sim_graph`**（盤面を切る）／`sel.edge.0` |
| **建物のインスペクタ** | 264 | `diagnostics::{for_node,frame}` / `network_panel::network_of` / `sim_ui::{capacity_view,sections}` | ⚠️ **`city.toggle_gate`**（門の開閉）／`sel.node.0` |

##### ⚠️ 既に「意図を後で当てる」形になっているもの

⚠️ **ここは重複させない**（レビュー指示）——**すでに遅延している3つ**:

| | 形 | 当てる場所 |
|---|---|---|
| `edit_actions: Vec<EditAction>` | 正本の編集 | 描き終えてから `edit::respond` 経由 |
| `sim_edits: Vec<SimEdit>` | シムの上書き・入口 | 同上 |
| ⚠️ **`demolish_at: Option<NodeId>`** | 撤去 | ⚠️ **既に `hud::ui` の後段で当てている**（`hud.rs` にその理由のコメントが在る） |

##### 切り出すときの形（案）

```text
panels/inspector_edge.rs  → EdgePanel { cut: bool, deselect: bool, rect }
panels/inspector_node.rs  → NodePanel { deselect: bool, toggle_gate: Option<NodeId>, rect }
```

⚠️ **`&mut Vec<EditAction>` / `&mut Vec<SimEdit>` は受け取ってよい**——
⚠️ **あれは「状態」ではなく「意図を溜める箱」**で、当てるのは `hud::ui` のままである。
⚠️ **`&mut CityGraph` は受け取らない**（盤面を切る・門を開けるのは組み立て役）。

##### ⚠️ 一緒に動かす必要があるもの

`detail_performance` / `detail_billing` / `detail_network` / `detail_security` /
`detail_iac` / `variant_summary` は⚠️ **建物のインスペクタからしか呼ばれていない**——
⚠️ **合わせて 約700行**あり、**これが「右パネル1単位」の実際の大きさ**である。

##### 番人（移すときに落ちるもの）

⚠️ **`hud.rs` を名指しする番人が41本中まだ多数残っている**——
インスペクタ関連（~~`the_hud_reads_iac_values_through_the_shared_view`~~（2026-12-21 に振る舞いの試験 `hud_inspector::the_imported_value_reaches_the_field_and_the_row_alike` へ置き換え・docs/71 R3-2 まとまり F3） /
~~`the_property_rows_only_emit_edit_actions`~~ / ~~`the_variant_row_is_display_only`~~（2026-12-21 に振る舞いの試験 `hud_apply` と番人 `only_the_projection_writes_the_board_variant` へ置き換え・docs/71 R3-2 まとまり D1） ほか）は
⚠️ **「節の中の構造」を見る**ので、**移した先のファイルを名指し**に変える（§2.8 と同じ）。

#### 2.10 ⚠️ **右パネルは約700行ではなく約1,240行だった**（2026-08-13・見積もりの訂正）

⚠️ **§2.9 の「約700行」は誤りである。** `detail_*` 群を数え直した:

| 一緒に動くもの | 行数 |
|---|---|
| `detail_network` | 147 |
| `detail_iac` | 141 |
| `detail_performance` | 104 |
| `security_model_ui` | 47 |
| `detail_billing` / `detail_security` / `variant_summary` / `iac_heading` | 114 |
| ⚠️ **`inline_field`** | ⚠️ **269** |
| `iac_property_row` / `text_field` / `field_input` / `show_value` ＋定数 | 155 |
| **助けの合計** | ⚠️ **977** |
| 建物のインスペクタ本体 | 264 |
| **合計** | ⚠️ **約1,240** |

⚠️ **1つの `panels/inspector_node.rs` に 1,240行を移すのは「大きいファイルを別の場所へ動かした」だけ**である（docs/42 §0 の非目的）。

##### ⚠️ 2つに割る（次の単位）

| 置き場所 | 中身 | 行数 |
|---|---|---|
| `panels/inspector_node.rs` | 本体＋`variant_summary`／`detail_performance`／`detail_billing`／`detail_network`／`detail_security`／`security_model_ui`／`detail_iac`／`iac_heading` | 約 **820** |
| ⚠️ **`panels/property_edit.rs`** | ⚠️ **プロパティ編集の部品**——`iac_property_row`／`show_value`／`inline_field`／`text_field`／`field_input`＋`FIELD_WIDTH`／`TAG_CELL_WIDTH` | 約 **420** |

⚠️ **後者は「編集の見た目と入力の受け取り」で1つの責務**である
——`detail_iac` から呼ばれるだけで、⚠️ **表示側（`detail_*`）とは変える理由が違う**。

##### ✅ 接続線のインスペクタは切り出した（73行）

`panels/inspector_edge.rs`。⚠️ **`&mut CityGraph` を受け取らない**——
`EdgePanel { cut, deselect, rect }` を返し、⚠️ **`cut_selected` ＋ `sync_sim_graph` の対**は
`hud::ui` が当てる。

~~`the_edge_inspector_does_not_cut_the_board`~~（2026-12-21 に振る舞いの試験 `hud_apply::the_cut_button_removes_the_line_from_the_board_and_the_running_simulation` へ置き換え・docs/71 R3-2 まとまり D1。パネル側が盤面に触れないことは引数の型 `&CityGraph` が守る）が、⚠️ **パネル側が盤面に触れないこと**と
⚠️ **切った後にシムのグラフへ届けること**（対で当てる）を固定する。
⚠️ **2つの壊し方で噛むことを実測した。**

`hud.rs` **3,000 → 2,969行**。

#### 2.11 ✅ プロパティ編集の部品を切り出した（2026-08-13・**424行**）

`panels/property_edit.rs`——`iac_property_row` / `show_value` / `inline_field` /
`text_field` / `field_input` ＋ `FIELD_WIDTH` / `TAG_CELL_WIDTH`。

⚠️ **呼び出し元は `detail_iac` の1本だけ**だが、⚠️ **変える理由が違う**——
あちらは「**何を出すか**」（台帳・診断・ネットワーク）、こちらは
「**どう打たせて、どう受け取るか**」。
⚠️ **同じファイルに置くと、欄の見た目を直すたびに表示側の差分が混ざる。**

`the_property_edit_widgets_touch_only_the_editing_session_and_the_intent_box` が
固定するのは、⚠️ **触ってよいのが2つだけ**であること
——**編集セッション**（`edit::Editing`。打ちかけの字はここにしか無い）と
**意図の箱**（`edit::EditAction`）——と、⚠️ **それ以外のアプリの状態
（正本・盤面・選択・シム）に手を伸ばさない**ことである。

> ⚠️ **最初の説明は「`EditAction` だけを触る」と書いていて不正確だった**
> （2026-08-13レビュー指摘）——**打ちかけの状態も触っている**。実装は正しく、
> **番人の言葉が実装より狭かった**。

⚠️ **落ちた番人4本は、いずれも移した先を名指しに変えた**——
`rows_are_stacked_vertically_even_inside_a_horizontal_parent` は
**節の中の構造**（`TagList` の腕が `ui.vertical` で包まれているか）を見るので、
⚠️ **繋げたものでは範囲が取れない**。

`hud.rs` **2,969 → 2,541行**。⚠️ **4,149 から 39%減**。

##### ⚠️ この番人は「在ること」しか見ていない

この番人の後半
（`hud.contains("iac_property_row(")`）は⚠️ **呼び出しが3箇所ある**ので、
⚠️ **1つ潰しても緑のまま**である。⚠️ **消し切れば型が合わずビルドが落ちる**ので
**落ちること自体が守りにはなっている**が、⚠️ **振る舞いでは固定できていない**
（docs/39 §6 と同じ状況）。

#### 2.12 ⚠️ 建物のインスペクタは「約820行の新しい塊」にしない（2026-08-13決定）

⚠️ **1つの `inspector_node.rs` に全部入れると、`hud.rs` の問題を移しただけ**になる。
**目標の形**:

```text
panels/inspector/
  node.rs          # ⚠️ 選択・返り値・描画順の組み立て（薄く保つ）
  performance.rs
  billing.rs
  network.rs
  security.rs
  iac.rs
panels/property_edit.rs   ✅ 済（§2.11）
```

⚠️ **順序**——**まず `node.rs` を薄い組み立て役として作り**、
**`detail_*` を1つずつ移す**。⚠️ **一度に全部移すと、落ちた番人が
「移っただけ」か「緩んだ」かを差分から読めない**（§2.2 と同じ理由）。

#### 2.13 ✅ `panels/inspector/` を作り、`node` を組み立て役にした（2026-08-13）

| 置き場所 | 行数 | 中身 |
|---|---|---|
| `panels/inspector/node.rs` | **321** | ⚠️ **組み立て役**——節を順に呼び、押されたことを `NodePanel` で返す |
| `panels/inspector/performance.rs` | **117** | PERFORMANCE 節（最初に移した1つ） |

⚠️ **`node.rs` は返り値だけで意図を返す**（`deselect` / `demolish` / `toggle_gate` /
`open_override` / `rect`）——⚠️ **選択も盤面も動かさない**。
⚠️ **`&mut` で受けるのは、`ui` と「意図を溜める箱」**（`edit_actions` / `sim_edits` /
`network_op` / 打ちかけの入力）**だけ**である。

~~`the_node_inspector_returns_its_intents`~~（2026-12-21 に振る舞いの試験 `hud_apply` の門・閉じる・取り外すへ置き換え・docs/71 R3-2 まとまり D1。パネル側が盤面・選択に触れないことは引数の型が守る）が、⚠️ **パネル側が盤面・選択・撤去に
手を伸ばさないこと**と、⚠️ **組み立て役が4つとも当てること**、そして
⚠️ **門の反転が `sync_sim_graph` と対であること**を固定する。
⚠️ **3つの壊し方で噛むことを実測した。**

`hud.rs` **2,541 → 2,205行**。⚠️ **4,149 から 47%減**。

##### ⚠️ 順序を見る番人は「呼ぶ位置」を基準にし直した

~~`the_hud_applies_the_edit_to_the_document`~~（2026-12-21 に `hud_apply` へ置き換え・docs/71 R3-2 まとまり D2。「描き終えてから当てる」はインスペクタの引数の型が守る） /
~~`the_hud_demolishes_through_the_same_entry_as_the_board`~~（2026-12-21 に `hud_apply::the_remove_button_asks_then_removes_the_building_and_its_resource` へ置き換え・docs/71 R3-2 まとまり D1） /
~~`the_simulation_edits_are_applied_after_the_panels_are_drawn`~~（2026-12-21 に `hud_apply::two_simulation_edits_decided_in_one_frame_both_apply` へ置き換え・docs/71 R3-2 まとまり D4。「描き終えてから当てる」はインスペクタと `override_window` の引数の型が守る）の3本は
**「描いてから当てる」を位置で見る**。⚠️ **中身が別ファイルへ移ると、
繋げたものの中の位置は意味を持たない**。

→ ⚠️ **基準を「`hud::ui` がインスペクタを呼ぶ位置」に変えた**
——**契約そのものが読みやすくなった**（§2.2 の上部バーと同じ）。

##### ⚠️ まだ `hud.rs` に在る節（1つずつ移す）

`variant_summary` / `detail_billing` / `detail_network` / `detail_security` /
`detail_iac`。⚠️ **一度に移すと、落ちた番人が「移っただけ」か「緩んだ」かを
差分から読めない。**

#### 2.14 ✅ インスペクタの節をすべて移した（2026-08-13）

| ファイル | 行数 |
|---|---|
| `inspector/node.rs`（組み立て役） | **322** |
| `inspector/iac.rs` | 196 |
| `inspector/network.rs` | 159 |
| `inspector/performance.rs` | 117 |
| `inspector/security.rs` | 88 |
| `inspector/billing.rs` | 72 |
| `inspector/mod.rs` | 25 |

⚠️ **`hud.rs` 2,205 → 1,739行**。⚠️ **4,149 から 58%減**。

##### ⚠️ 番人の読む先が節ごとに増えるのを止めた

⚠️ **節を1つ切り出すたびに、`hud.rs` を名指しする番人を1本ずつ書き換えていた**
——⚠️ **次の切り出しでまた全部書き換えることになる**。

→ **`inspector_src()`**（組み立て役＋全節＋編集の部品を繋げたもの）を足し、
⚠️ **「インスペクタの中身が在るか」を見る番人はそこを読む**ようにした。
⚠️ **節の中の構造を見る番人はこれを使わない**（範囲が取れない）——**移した先を名指しする**。

##### 番人

> 2026-12-18: この番人は外した（[docs/71 §5.4](../71-refactoring-review.md)）。行数の上限は機械では見張らず、規律として残す。

`the_node_inspector_stays_an_assembler` が、⚠️ **節が全部別ファイルから来ていること**と
⚠️ **`node.rs` が育っていないこと**（いま 229 コード行・上限 280）を固定する。
⚠️ **60行足す変異で噛むことを実測した。**

> ⚠️ **前半（節の取り込み）は「別ファイルから来ている」しか見ていない**——
> **完全修飾で呼んでも通る**。⚠️ **それは違反ではない**（節の中身は別ファイルのまま）ので、
> **本当の違反＝節を `node.rs` へ書き戻すこと**は**後半の行数**が捕まえる。

#### 2.15 ✅ 概要の層と、容量・単価の見せ方を移した（2026-08-13）

| ファイル | 行数 | 中身 |
|---|---|---|
| `panels/overview.rs` | 152 | 概要の層（リージョンを島として並べる）。⚠️ **押せるのは「入る」だけ** |
| `panels/capacity_view.rs` | 187 | 性能モデルの行・容量の表示・単価の要約 |

⚠️ **`hud.rs` 1,739 → 1,405行**。⚠️ **4,149 から 66%減**。

⚠️ **`capacity_view` は「先に純関数で行を組んでから描く」形**（`capacity_lines`）——
⚠️ **egui の中で組むと、ゲームを起動しないと確かめられない**。

##### ⚠️ 移した関数の単体試験は、まだ `hud.rs` に在る

`capacity_lines` / `trim_num` / `region_badge_lines` の `#[cfg(test)]` は
**`hud.rs` に残っている**（`use` で引いている）。
⚠️ **段5（公開面と試験の整理）で、試験も移した先へ寄せる**——
⚠️ **いま動かすと、この単位の差分に「試験の移動」が混ざる**。

### 段3 — 入力の競合を「共通化」ではなく規則として固定する ✅ **完了（2026-08-13）**

#### 3.0 実測——⚠️ **優先順位は1箇所に在るが、読んでいるのは1人だけ**

| 観点 | 実態 |
|---|---|
| **優先順位** | ✅ **`wiring_input::pointer_target` の1本に集約済み**——`Handle` → `Proposal` → `Building` → `Edge` → `Ground`。⚠️ **「建物を線より先に見る」理由もコメントに在る**（線は建物の下を通る） |
| ⚠️ **読んでいるのは誰か** | ⚠️ **`link_input` だけ**。⚠️ **`placement` も `camera_pan` も `node_at_world` を直に呼ぶ**（`placement.rs:293` / `camera_pan.rs:182`）——**同じ判断が3箇所に散っている** |
| **消費規則** | ✅ **`LinkDrag::consumed_click` の1つ**。⚠️ **毎フレーム先頭で落とす**（`link_input`）。読む側は `blocks_pointer()` で問い合わせる（`placement` 3箇所・`camera_pan` 1箇所） |
| **system の順序** | ✅ **`play/mod.rs` に `.before()` / `.after()` で明示済み**——⚠️ **ファイル順に頼っていない**（理由コメントも在る） |
| ⚠️ **番人** | ⚠️ **`pointer_target` を見る番人が1つも無い**（テストからの参照0件） |

#### 3.1 ✅ 段3 の結論——⚠️ **作るものは無かった。固定するものが在った**

⚠️ **当初の案「`placement` と `camera_pan` も `pointer_target` を読む」は採らない**
（2026-08-13・実測して撤回）。

理由: ⚠️ **優先順位は既に守られている**。守っているのは `pointer_target` 単独ではなく、
⚠️ **「順序」と「消費の1状態」の組**である:

| | |
|---|---|
| **順序** | ⚠️ **配線を先に見る**（`link_input` → 配置・パン）。`play/mod.rs` に `before` / `after` で明示 |
| **消費** | ⚠️ **`LinkDrag::blocks_pointer()` の1つ**。先に見た側が立て、後続は問い合わせて手を出さない |

⚠️ **ハンドルを押したクリックは、配線が消費するので配置まで届かない**
——**優先順位が2箇所に在るのではなく、片方は「順序」という形で在る**。

⚠️ **3者が `node_at_world` を呼ぶのは「重複した優先順位」ではない**——
**訊いている問いが違う**:

| 呼ぶ人 | 問い |
|---|---|
| `wiring_input` | ⚠️ **「何に当たったか」**（優先順位つき） |
| `placement` | 「掴める建物が在るか」 |
| `camera_pan` | 「押した先が建物か」（ジェスチャの文脈） |

⚠️ **後の2つに `PointerTarget` を返すと、要らない `Handle` / `Proposal` / `Edge` を
扱わせることになる**——⚠️ **それが docs/42 §段3 の言う「巨大な万能入力器」**である。
**共有しているのは既に「座標変換・当たり判定・消費規則」だけ**で、§段3 の③は満たされている。

#### 3.2 ✅ 足したもの——⚠️ **番人が1つも無かった**

| 番人 | 固定するもの |
|---|---|
| `wiring_input::tests::the_pointer_priority_is_handle_then_building_then_edge` | ⚠️ **`Handle` → `Building` → `Edge` → `Ground`**。⚠️ **配線できない場面ではハンドルを返さない** |
| `architecture::the_wiring_sees_the_click_first_and_the_others_ask_before_acting` | ⚠️ **配線が先だと宣言されていること**（`before` / `after`）と、⚠️ **後続の4関数が、盤面を触る前に `blocks_pointer()` を問い合わせること** |

##### ⚠️ ファイル単位で見ていて緩かった（2026-08-13レビュー指摘）

⚠️ **最初は「`placement.rs` のどこかに `blocks_pointer()` が在るか」しか見ていなかった**
——⚠️ **`place_or_remove` から消しても `drag_and_select` に残っていれば緑**だった。

→ ⚠️ **関数の本体ごとに、しかも「盤面を触る前に問い合わせているか」まで見る**:

| 関数 | 触る点 |
|---|---|
| `placement::drag_and_select` | `drag.0 = Some(` |
| `placement::place_or_remove` | `selected_node.0 = Some(` |
| `placement::place_during_run` | 同上 |
| `camera_pan::pan_input` | `apply_pan_with_ui(` |

⚠️ **8つの壊し方で噛むことを実測した**——線を建物より先に見る／ハンドルを返さない／
配線できない場面でもハンドルを返す／配線が先だと宣言しない／パンが後だと宣言しない／
⚠️ **`place_or_remove` からだけ消す**／`place_during_run` からだけ消す／`pan_input` から消す／
⚠️ **掴んでから問い合わせる（順序違反）**。

⚠️ **これで「入力の優先順位」は初めて番人に守られた**（それまで参照0件）。


1. ハンドル・建物・辺・地面の優先順位を問い合わせとして固定する。
2. 「誰がこのフレームのクリックを消費したか」と system の順序を `interaction` の
   1箇所で宣言する。
3. 各操作は自分の状態と確定処理を持つ。共有するのは座標変換・当たり判定・消費規則だけ。

受入条件は、既存の配線・配置・カメラの同時操作テストが同じ意味で通り、
新しい入力を足すときに優先順位の登録場所が1箇所で分かること。

### 段4 — 盤面モデルを `play` の外へ出す ✅ **完了（2026-08-13）**

#### 4.0 実測——⚠️ **一気にはできない。ただし7/12 は「ただの移動」で消える**

完了条件は ⚠️ **`game_app::iac` から `crate::play` への依存を0にする**。**いま12件**:

| 依存元 | 何を使っているか | 件数 | 種別 |
|---|---|---|---|
| `iac/build.rs` | `play::wiring::{role_flow_rank, regions_allow_link, effective_region}` | 4 | ⚠️ **移すだけ** |
| `iac/build.rs` | `play::enclosure_layout::{CellRect, SUBNET_GAP …}` | 3 | ⚠️ **移すだけ** |
| `iac/author.rs` | `play::design::city::CityGraph` | 1 | 重い |
| `iac/sim_override.rs` | `play::design::city::CityGraph` | 1 | 重い |
| `iac/projection.rs` ほか | ⚠️ **doc コメントの中だけ** | 3 | 文言 |

##### ⚠️ `wiring` と `enclosure_layout` は、そもそも `play` に依存していない

```text
play/wiring.rs           (418行)  use sim_core::{Catalog, Graph, NodeId, Role}  だけ
play/enclosure_layout.rs (431行)  use iac_core::{...} と std だけ
```

⚠️ **Bevy も egui も使っていない**——⚠️ **`play/` に置いてあるだけ**で、実体はドメインの規則である。
⚠️ **移動は純粋なファイル移動**で、型は1つも変わらない。

##### ⚠️ 重いのは `CityGraph` の分割

| | |
|---|---|
| `CityGraph` を触るファイル | ⚠️ **30** |
| `Res`/`ResMut<CityGraph>` を取るシステム | ⚠️ **31** |
| Bevy 依存 | ⚠️ **`#[derive(Resource)]` が付いている**——外へ出すなら**剥がして `play` 側に薄い持ち手が要る** |

⚠️ **§5 の止める条件「`board_model` が Bevy / egui を必要とし始める」に直に触れる**ので、
**途中に設計判断が挟まる**。

#### 4.4 ✅ 輪を解いた——⚠️ **`iac → play` が0でも、輪が在れば一方向ではない**（2026-08-13レビュー指摘）

⚠️ **`BoardWrite::apply_board` が `iac::build::Board` を受けていた**ので、
⚠️ **`iac → board` と `board → iac` の輪**ができていた。

→ ⚠️ **`Board` を `board::model` へ移した**。⚠️ **`Graph`・座標・対応表だけの純データ**で、
**取り込みの都合ではなく盤面の形**である。

| | |
|---|---|
| `iac::build` | ⚠️ **`board::Board` を組み立てる**（正本 → 盤面） |
| `board::ops::BoardWrite::apply_board` | ⚠️ **`board::Board` を受ける** |
| `play::design::city::CityGraph` | ⚠️ **それを当てる** |

```text
play  ──→ iac ──→ board ──→ (sim_core / iac_core)
  └────────────────┘
⚠️ 上から下だけ。輪は無い
```

##### 番人

`architecture::the_board_layer_reads_neither_iac_nor_play` が、
⚠️ **`board` が `crate::iac` / `crate::play` / Bevy / egui のどれも読まないこと**を守る。
⚠️ **`iac_core` は別**（ドメインのクレート）。

⚠️ **2つの壊し方で噛むことを実測した**（`board` が `iac` を読む／`board` が Bevy を読む）。

⚠️ **`board` は起動しなくても試せる**——これが「盤面の決まりを `play/` から出した」ことの実利である。

#### 4.3 ✅ 4b 完了——⚠️ **`iac` → `play` の実コード依存が 0 になった**（2026-08-13）

##### ⚠️ 「意図を返す」形にはできなかった

`iac::author::place` は ⚠️ **盤面へ置くことと正本へ書くことを1つの関数で確定する**
（docs/20 §1.7）。⚠️ **分けると「片方だけ成功した」状態が作れる**ので、
⚠️ **このセッションで何度も使った「意図を返して呼び側が当てる」は、ここでは使えない。**

##### → 型ではなく**問い合わせ**で受ける

**`board::ops::BoardWrite`**（trait）を作り、`iac` はそれを受ける:

```text
graph() / graph_mut() / positions() / default_region()
place_in() / remove_node() / apply_board()
```

⚠️ **実装は `play::design::city::CityGraph` の1つだけ**。
⚠️ **万能インターフェースにしない**——**`iac` が実際に呼んでいる操作だけ**を並べた。

| | 前 | 後 |
|---|---|---|
| ⚠️ **`iac` → `play`（実コード）** | **2件** | ⚠️ **0件** |
| doc コメントの中の参照 | 1件 | 1件（⚠️ **依存ではない**） |

##### 番人

`the_iac_layer_does_not_reach_into_play` の**上限を 0 に下げた**。
⚠️ **依存を戻す変異で噛むことを実測した。**

⚠️ **4c（`CityGraph` の分割）はもう「完了条件のため」には要らない**——
⚠️ **やるなら別の理由で**（盤面の値を Bevy 無しで試験したい、など）。

#### 4.2 ✅ 4a 完了——`crate::board` を作った（2026-08-13）

```text
crate::board/
  wiring.rs            418行  どの役割どうしが繋がるか（Role の規則）
  enclosure_layout.rs  431行  囲いをどこに置くか（矩形の計算）
```

⚠️ **移したのは置き場所だけ**——**型も中身も1つも変えていない**。
どちらも元から `sim_core` / `iac_core` / `std` しか使っていなかった。

| | 前 | 後 |
|---|---|---|
| ⚠️ **`iac` → `play` の依存** | **12件** | ⚠️ **3件**（実コード**2件**＝`CityGraph`・残り1件は doc コメント） |

##### ⚠️ `board` に置かないもの（名前で迷わないように）

| | |
|---|---|
| ⚠️ **入力**（`play::input::wiring`） | ポインタ・ドラッグ・消費は**セッションの出来事**である |
| ⚠️ **見え方**（`play::rendering::enclosures`） | 何を映すか・どう描くかは盤面の決まりではない |

⚠️ **`board::wiring`（規則）と `play::input::wiring`（入力）が名前で分かれた**
——**同じ「配線」でも変える理由が違う**。

##### 番人

`architecture::the_iac_layer_does_not_reach_into_play` が
⚠️ **`iac` から `play` への依存が「増えないこと」**を守る:

- ⚠️ **コード行だけ見る**（doc コメントの参照は依存ではない）
- ⚠️ **上限2件**——⚠️ **0 にできるのは段4c の後**。**減らすのは段の仕事、増やさないのが番人の仕事**
- ⚠️ **残ってよいのは `CityGraph` だけ**——別の種類が混ざったら落ちる

⚠️ **2つの壊し方で噛むことを実測した**（別の種類の依存を足す／`CityGraph` 依存を3件に増やす）。

#### 4.1 ⚠️ 3つに割る（~~次セッションは **4a** から~~ ✅ **4a 済**）

| 段 | 中身 | 規模 |
|---|---|---|
| ~~4a~~ | ✅ **済**（§4.2）——`crate::board` へ | 12件 → **3件**（実コード2件） |
| ~~4b~~ | ✅ **済**（§4.3）——`board::ops::BoardWrite` 越しに受ける | ⚠️ **実コードの依存 0** |
| **4c** | `CityGraph` を盤面の値と見え方に分ける | ⚠️ **大**——30ファイル・31システム＋`Resource` の判断。⚠️ **完了条件のためには不要になった**（§4.3） |

##### ⚠️ 4a で決めること（着手時に最初に）

⚠️ **置き場所の名前**——`crate::board`（具体名）か `crate::board_model`（§2 の呼び方）か。
⚠️ **「汎用 domain モジュール」を作らない**（§段4 の戒め）ので、**盤面という具体名にする**。

⚠️ **番人**: `iac` から `play` への `use` が**0件であること**を固定する
（⚠️ **いまは番人が無く、増えても気付けない**）。



段2・3で見通しを確保してから、`CityGraph` を意味で分ける。

| 分ける先 | 持つもの | 性質 |
|---|---|---|
| `board_model` | `Graph`、保存座標、`Wiring`、既定リージョン、変更回数 | Bevy / egui 非依存。IaC の build / author が読める |
| `play` | `shown`、`display`、カメラ、スプライト、ECS entity | セッション内の見え方と入力だけ |

移行は **`iac::build` の入力を `board_model` に替える → `author` / `sim_override` を替える
→ `crate::iac` から `crate::play` への import を0件にする** 順とする。
この段が終わるまでは「汎用 domain モジュール」を作らない。盤面という具体名の境界で足りるかを確認する。

⚠️ **`board/` の層番人は再帰走査へ直した**（2026-08-13レビュー指摘）——
**直下しか見ないと `board/foo/bar.rs` から `play` を読んでも素通りする**。
`iac/` 側にも同じ穴があったので、両方 `layer_code()` の1本へ寄せた。
変異3つ（`board/nested` が `play` を読む・`board/nested` が Bevy を読む・
`iac/nested` が `play` を読む）で噛むことを確認。

### 段5 — 公開面と死んだコードを安全に減らす ✅ **完了（2026-08-13）**

#### 5.1 ✅ 積み残しの回収——⚠️ **試験を移した先へ寄せた**

⚠️ **段2 で関数を `panels/` へ移したとき、単体試験は `hud.rs` に置いたままだった**
（§2.15 の積み残し）。⚠️ **`hud.rs` が薄くなったのに試験だけ残ると、
どこを直せば落ちるのかが読めなくなる。**

| 移した先 | 件数 |
|---|---|
| `panels/capacity_view.rs` | **12**（＋フィクスチャ3） |
| `panels/region_view.rs` | **5**（＋フィクスチャ2） |

⚠️ **`hud.rs` の `#[cfg(test)]` は空になったので落とした**。

| | |
|---|---|
| `hud.rs` | ⚠️ **1,405 → 916行**（⚠️ **4,149 から 78%減**） |
| 走ったテスト件数 | ⚠️ **変わらず**（**1つも減っていない**） |

⚠️ **中身は1行も変えていない**——**置き場所だけ**。



#### 5.2 ✅ 公開面を狭め、⚠️ **見えるようになった死んだコードだけ**を消す

##### なぜ狭めるのが先か

⚠️ **`pub` のままだと `dead_code` は何も言わない**——⚠️ **「読者が0件」を目で数える限り、
段5の削除条件1は永久に確かめられない。** 先に狭めると、⚠️ **コンパイラが読者0件を
指摘するようになる**。実測: `unreachable_pub` は**1件**しか出なかった
（ほぼ全部が `pub mod` 経由で外から到達可能）ので、lint では測れない。

##### 手順——⚠️ **grep で決めず、コンパイラに判定させた**

1. 「外（`tests/` + `main.rs`）に名前が出てこない」**183件**を機械的に `pub(crate)` へ
2. コンパイル → 落ちたものを戻す、を**収束するまで**繰り返す

| 戻した理由 | 件数 |
|---|---|
| `pub use` で再輸出（`NoticeStyle`） | 1 |
| ⚠️ **テストが型名を書かずに使っている**（`pub fn` の戻り値） | 37 |
| `private_interfaces`（公開シグネチャに出る型） | 24 |
| **残った＝狭められた** | **118** |

⚠️ **名前で grep した「未使用」は 183 件、実際に狭められたのは 118 件**——
⚠️ **3件に1件は grep が外していた。** テストは型名を書かずに値を使う。

| | 前 | 後 |
|---|---:|---:|
| 外に開いた `pub` | 746 (100%) | **625 (76%)** |
| `pub(crate)` | 0 | **191** |

##### 狭めて初めて見えた死んだコード——**7件**

⚠️ **`pub` のときは1件も見えなかった。**

| | 判断 | 根拠 |
|---|---|---|
| `iac::recover::empty_board` | ⚠️ **消す** | `Board::default()` の別名。本番・試験とも直に `Board::default()` を呼んでいる |
| `NetworkView::in_vpc` | ⚠️ **消す** | `panels/inspector/network.rs` が `&net.vpc` を直に読む。契約はそちらで守られている |
| `diagnostics::Notice` | ⚠️ **消す** | docs/24 §11.4 の「型だけ」の置き石。⚠️ **`notice::Notice`（`topic` 付き）に置き換わっており、一度も構築されていない** |
| `DetailScopeUi::scope` | ⚠️ **消す** | §2 で `panels/inspector/iac.rs` へ移したとき、同じ if/else がそちらに出た。⚠️ **消すと表現が1箇所に戻る** |
| `enclosure_view::clash_count` | **残す**（`#[cfg(test)]`） | ⚠️ **`placement.rs` の試験が使っている**——死んでいない |
| `observed::PANEL_WIDTH` | **残す**（`#[cfg(test)]`） | 同上（`observed.rs` 自身の試験） |
| `CityGraph::node_at_in` | **残す**（`#[cfg(test)]`） | 同上（`board_view.rs` の試験）。⚠️ **本番の占有判定は `Board::occupied_in`** を通るので、`node_at` の doc の指し先を実態へ直した |

⚠️ **「検索0件」で消したのは0件**——7件のうち**3件は試験が使っていた**。

##### ⚠️ **この作業で6本の番人が一斉に空振りした**

`enclosure_view.rs` に `#[cfg(test)]` を**1つ**足した瞬間、次の6本が落ちた:
`a_refused_cell_never_looks_placeable` / `a_vpc_is_dashed_and_a_subnet_is_solid` /
`the_enclosure_sprites_are_cleared_before_they_are_drawn` /
`the_highlighted_rect_is_the_one_you_drop_into` /
`the_label_positions_come_from_one_place` /
`the_labels_over_the_board_are_clipped_away_from_the_panels`

原因は⚠️ **番人が「最初の `#[cfg(test)]` から下」を捨てていた**こと。
⚠️ **試験専用の印を1つ付けるだけで、そこから下の本番コードが丸ごと「無いこと」になる。**
⚠️ **今回は落ちたから気づいたが、逆向き——「本番に無いのに緑」——も同じ仕組みで起きる。**

`test_mod_at()` を1本作り、⚠️ **`#[cfg(test)]` の直後に `mod` が続くときだけ切る**形へ
**29箇所すべて**を寄せた。切る位置そのものも
`the_cut_falls_at_the_test_module_not_at_the_first_marker` で固定した。

⚠️ **文字を読む番人の落とし穴は、これで5回目**（§2.7・§2.11・§2.13・§3.2 に続く）——
⚠️ **§9.2 で6回目を踏む**。
共通する形は⚠️ **「読む範囲の決め方」を各番人が自前で持っていること**。

##### 検証

- `cargo test --workspace` **1,627件**（前 1,626 ＋ 今回の番人1）——⚠️ **削除で減った試験は0件**
- `clippy --all-targets` / `fmt --check` とも警告0・終了コード0
- 変異: `enclosure_label::place(` を**別名経由へ差し替える**（⚠️ **コンパイルは通したまま**字だけ消す）と
  `the_label_positions_come_from_one_place` が落ちる——⚠️ **直した後も噛む**ことを確認

#### 5.3 ✅ `pub(crate)` から private へ

同じ手順（**全部外して、コンパイラの指摘だけ戻す**）を `pub(crate)` 191件に当てた。

| | 件数 |
|---|---:|
| 外してみた | 191 |
| 戻した（他モジュールが読んでいる） | 129 |
| **private のまま残った** | **62** |

| | 段5 前 | §5.2 後 | **§5.3 後** |
|---|---:|---:|---:|
| `pub` | 746 | 625 | **625** |
| `pub(crate)` | 0 | 191 | **130** |
| private（元 `pub`） | 0 | 0 | **62** |

⚠️ **`pub` は §5.3 では動いていない**——ここで動いたのは
**クレート内で開いていたものを、モジュールの中へ閉じた**分だけである。

##### どこが閉じたか

| | 件数 | 意味 |
|---|---:|---|
| `play/input/wiring.rs` | 9 | 配線ジェスチャの内部手続き |
| `persistence/progress.rs` | 7 | 保存の内部表現 |
| `play/panels/**` | 15 | ⚠️ **段2で切り出した各節の道具が、その節の中だけのものになった** |
| その他 20ファイル | 31 | |

⚠️ **`panels/` の15件は段2の答え合わせになっている**——
**切り出しが本物なら、道具はその節の外から見えなくなるはず**であり、実際そうなった。

##### 副産物——⚠️ **`PANEL_WIDTH` は private まで落ちた**

`#[cfg(test)]` かつ private。⚠️ **子モジュール（自分の試験）からは親の private が見える**ので、
**試験専用の道具は「その file の外から一切見えない」ところまで閉じられる**。
`clash_count` / `node_at_in` は**他ファイルの試験**が読むので `pub(crate)` 止まり——
⚠️ **どこまで閉じられるかが、その道具を誰が使っているかを言い当てている。**

##### 検証

`cargo test --workspace` **1,627件**・`clippy --all-targets`・`fmt --check` すべて終了コード0。
⚠️ **警告は0**（`dead_code` の新規指摘なし＝閉じた62件はすべて読者が居る）。

##### やらなかったこと

⚠️ **`pub` 625件は「テストが読んでいる」ので狭められない**。これを減らすには
**テストの読み方を変える**必要があり、docs/42 の「テストの意味を変えない」に反する。
⚠️ **公開面をこれ以上狭めるのは、段5ではなく別の判断**である。

---

段1で test target を畳んだ後、純関数の試験だけを実装モジュールの `#[cfg(test)]` へ
寄せる。外から触る必要がなくなった項目は `pub(crate)`、次に private へ狭める。

削除の条件は次の3つを**すべて**満たすこと:

1. 通常コードの読者が0件
2. 画面結線・保存・書き出しの入口が0件
3. テストが「不要」と示すのではなく、同じ契約を別の入口で守っている

`pub` であるだけ、TODO が無いだけ、検索結果が0件だけでは削除しない。

### 段6 — `sim_core` と `iac_core` を次の機能追加の前に分ける ✅ **完了（2026-08-13）**

#### 6.1 ✅ `sim.rs` を段階と一致する単位へ割る

##### 測ってから決めた——⚠️ **`tick` の中は割らない**

| | |
|---|---:|
| `sim.rs` | 4,130行（本番 2,297 ／ 試験 1,834） |
| `impl Simulation` | 1,763行 |
| ⚠️ **`tick` 1本** | ⚠️ **1,119行** |
| ⚠️ **`tick` の関数直下の局所変数** | ⚠️ **54個** |

段階の区切り（0〜7）はコメントで既に明示されている。**にもかかわらず段階を関数へ
切り出さなかった**のは、⚠️ **54個の局所変数が段をまたいで流れている**からである。

⚠️ **機械的に切り出すと、54フィールドの文脈構造体になる。**
⚠️ **いまは `let` で段ごとに閉じている状態が、全段から触れるようになる**——
**行数は減るが、読めなさは増える**。これは docs/42 の非目的
（「行数だけを根拠にファイルを分割すること」）そのものである。

⚠️ **代わりに、`self` を要らない関連関数を段の名前で外へ出した**——
21個のうち ⚠️ **19個が `self` 不要**（実測）だったので、**呼び出し側に段の名前が出る**:

```rust
Self::charge(...)      →  cost::charge(...)
Self::admit_serverless →  admission::admit_serverless(...)
Self::units_for(...)   →  nodes::units_for(...)
```

⚠️ **`tick` は1,119行のまま**だが、**その中を読むと、どの段の道具を呼んでいるかが字で分かる**。

##### 分けた結果

| | 本番 | 中身 |
|---|---:|---|
| `sim/mod.rs` | ⚠️ **1,425**（2,297 から **38%減**） | `Simulation`・`tick`（段の順序）・facade |
| `sim/admission.rs` | 305 | 受付（`admit_serverless` ほか）・`LambdaTimes` |
| `sim/report.rs` | 243 | `TickReport` とその部品（**判断を置かない**） |
| `sim/cost.rs` | 208 | 料金の計上・`CostAccum` |
| `sim/nodes.rs` | 157 | `NodeInfo` の解決・状態の出し入れ |

⚠️ **中身は1行も変えていない**——**移動と、呼び出し名の付け替えだけ**。

##### 番人（`sim_core/tests/sim_layers.rs`）

| | 変異で確認 |
|---|---|
| `the_stages_never_call_the_tick_back` | `nodes` に `s.tick()` を足す（⚠️ **コンパイルは通したまま**）→ 落ちる |
| `the_report_carries_values_and_decides_nothing` | `report.rs` に `Graph` を import → 落ちる |

⚠️ **下位モジュールの一覧は書き写さず、`sim/` を走査する**——
**足したモジュールが黙って検査から漏れる**のを防ぐ（§5.2 で踏んだ形）。

⚠️ **除外の条件は「名前が `mod.rs`」ではなく「`sim/` 直下」**（2026-08-13レビュー指摘）——
⚠️ **名前で除くと、`sim/admission/mod.rs` のような入れ子を作った瞬間に本体が検査から消える。**
`sim/nested/mod.rs` から `s.tick()` を呼ぶ変異（**コンパイルは通したまま**）で確認。

##### ⚠️ **番人を1本、作ってから消した**

`the_paths_the_callers_use_did_not_move`（`sim_core::sim::X` で辿れること）を書いたが、
⚠️ **変異させたらコンパイラの方が先に落ちた**。調べると
⚠️ **`sim_core::sim::X` を使っている呼び側は0件**（外は全部 `sim_core::X`＝`lib.rs` の再輸出）。
⚠️ **存在しない契約を守る番人だった**ので落とした。
⚠️ **「守っているつもり」が一番たちが悪い**——docs/42 §5.2 と同じ教訓である。

##### 検証

`cargo test --workspace` **1,629件**（前 1,627 ＋ 番人2）・`clippy --all-targets`・
`fmt --check` すべて終了コード0。⚠️ **決定性のテスト（`same_seed_is_deterministic`）と
ミッション通しの試験が全部通っている**——`TickReport` の契約は動いていない。

#### 6.2 ✅ `iac_core` / `sim_core` の公開面

`iac_core` は**型ごとの小分けを増やすために割らない**。`cfn`（値）／`ledger`（判断）／
`plan`（正本からの導出）／`network_ops`（意図）という既存の意味の境界を保ち、
段5と同じ手順（**全部狭めて、コンパイラの指摘だけ戻す**）で公開面だけを狭めた。
`enclosure` / `vpc_reach` の意味は触っていない（凍結解除まで変えない）。

| | `pub` 候補 | 狭まった |
|---|---:|---:|
| `sim_core` | 175 中 **9**（5%） | **5** |
| `iac_core` | 198 中 **23**（11%） | **11** |

⚠️ **`game_app` の 24% に対して 5% / 11%**——⚠️ **この2つの公開面は、ほぼ実際に使われている**。
⚠️ **「クレートを分けたから公開面が広い」ではなかった**（測る前は逆を予想していた）。

| 落ちた先 | 件数 | 例 |
|---|---:|---|
| **private** | **10** | `cdk::{prop_name, var_name, ts_string, ts_value, l1_class}`・`mission::spec_applies`・`sim_core::eval`（モジュール） |
| `pub(crate)` | 5 | `enclosure::{attached_vpc, subnet_membership}`・`cfn::with_property` |

⚠️ **`pub mod eval` は private モジュールになった**——`pub use eval::{Evaluation, evaluate}` は
そのままなので、⚠️ **`sim_core::evaluate` で辿る道は変わらない**（`sim_core::eval::` を
使っている呼び側は0件だった）。

##### 死んだコード——1件

`cfn::PropertyPath::segments()`。読者0件・⚠️ **描画は `with_property`、保存は serde が
同じ内容を担っている**ので削除した（3条件を満たす）。

##### 検証

`cargo test --workspace` **1,629件**・`clippy --all-targets`・`fmt --check`
すべて終了コード0・警告0。

### 段7 — 生成台帳とテストのビルド方式を再評価する ✅ **完了（2026-08-13）**

#### 7.1 再測定——⚠️ **リンクが支配的なのは確かだが、原因は予想と違った**

##### 冷えた状態（自クレートだけ消して組み直す）

**166秒**（CPU 678秒・並列度 4.1）。

| 種類 | 個 | CPU秒 | 割合 |
|---|---:|---:|---:|
| `game_app` の結合テスト | 5 | 185.5 | **27%** |
| `game_app` lib 本体 | 1 | 104.2 | 15% |
| `game_app` lib の単体テスト | 1 | 96.5 | 14% |
| `sim_core` の結合テスト | 15 | 88.7 | 13% |
| `iac_core` の結合テスト | 10 | 88.2 | 13% |
| `game_app` bin | 2 | 41.3 | 6% |
| ⚠️ **`iac_core` lib 本体** | 1 | ⚠️ **9.5** | ⚠️ **1.4%** |

##### 温かい状態（1行触ったときの内側ループ）

⚠️ **ここに答えが在った。**`hud.rs` を1行触ると **24.4秒**かかるが、

| | CPU秒 |
|---|---:|
| ⚠️ **`game_app` lib のコンパイル** | ⚠️ **6.9** |
| 5つの結合テスト target のリンク | 67.9 |
| `bin` ＋ `bin` の単体テスト | 26.2 |
| lib の単体テスト | 9.9 |

⚠️ **94%が「同じコードを含む8個のバイナリを組み直す」時間**である。

⚠️ **ここでリンカを疑わない**——[docs/11](../11-testing-qa.md) §2.3 で 2026-08-12 に測って
**却下済み**である（`rust-lld` は **8.4秒** で、既定の `ld-1266` の **7.0〜7.3秒** より遅い）。
⚠️ **macOS の既定リンカは元から速い**ので、⚠️ **「リンクが支配的＝リンカを替えれば速い」は成り立たない。**

##### 判定1: ⚠️ **`ledger_generated.rs` の分割・データ化は却下**

| 基準 | 判定 |
|---|---|
| ビルド時間 | ⚠️ **19,577行を含む `iac_core` lib は 9.5秒＝全体の 1.4%**。内側ループにも乗らない |
| 決定性 | データ化すると**実行時パース**になる——いまはコンパイル時に型で落ちる |
| レビュー可能性 | 生成物の差分が**型の付いた Rust** から**表の行**になる |

⚠️ **3基準すべてが「やらない」を指した。** 台帳の大きさは問題ではなかった。

##### 判定2: ⚠️ **test target のさらなる統合も却下**——**実験して測った**

`sim_core`（15）と `iac_core`（10）の target を⚠️ **全部消して**測った:

| | 内側ループ（`sim_core` を1行） |
|---|---|
| 25 target 有り | 23.6 / 24.8 / 28.7 秒 |
| ⚠️ **0 target** | ⚠️ **24.3 / 34.7 / 27.0 秒** |

⚠️ **測定誤差の範囲で変わらない**——**critical path 上に無い**（小さく・並列に走る）。
バイナリも `game_app` の7個で **542MB**、`sim_core`＋`iac_core` の27個は**合計42MB**。
⚠️ **「数が多い＝遅い」ではなかった。**
`game_app` は既に5本で、⚠️ **用途別の入口は段1の受入条件**なのでこれ以上畳まない。

##### 実効のあった1点——⚠️ **0件のために 70MB を組んでいた**

⚠️ **`main.rs` に `#[test]` は1件も無い**のに、`cargo test` は
⚠️ **70MB の実行ファイルを組んで 0件走らせていた**（1ビルド 12.1秒）。

`[[bin]] test = false` を `game_app` と `sprite_prep` に入れた。

| 内側ループ（`hud.rs` を1行・3回の中央値） | |
|---|---:|
| 前 | 24.4秒 |
| ⚠️ **後** | ⚠️ **16.7秒（-30%）** |

⚠️ **`sim_core` を触ったときは変わらない**（そちらの critical path は
`sim_core` lib → `game_app` lib → `game_app` の target という鎖で、bin は乗っていない）。

##### 番人

`the_binaries_never_hide_a_test`——⚠️ **`test = false` にした以上、`main.rs` に
試験を書くと黙って走らない**（書いた本人には緑に見える）。

⚠️ **`[[bin]]` は `name`・`path`・`test` の組で読む**（2026-08-13レビュー指摘）——
⚠️ **manifest 全体に字が在るかで見ると、2本目の bin を足した瞬間に
「`main.rs` の側から `test = false` が消えても、もう1本の設定で緑」になる。**
⚠️ **`test =` を書いていないブロックは既定の `true`** として読む。

| 変異 | 結果 |
|---|---|
| ⚠️ **`main.rs` の bin から `test = false` を消し、別 bin に残す** | 落ちる（⚠️ **旧版はここを素通りした**） |
| `[[bin]]` ブロックごと消す（Cargo の既定に戻る） | 落ちる |
| `test = true` に書き換える | 落ちる |
| `main.rs` に `#[test]` を足す | 落ちる |

##### 検証

`cargo test --workspace` **1,630件**（前 1,629 ＋ 番人1）・`clippy --all-targets`・
`fmt --check` すべて終了コード0。

### 段8 — ツール・データ・文書の入口を整理する ✅ **完了（2026-08-13）**

#### 8.1 ✅ 文書の参照を機械で見る

##### まず測った——⚠️ **ほぼ健全だった**

| | |
|---|---:|
| 文書 | 43本・18,026行 |
| 文書同士のリンク | 壊れ **0件** |
| 見出しへの錨（`#…`） | 壊れ **1件** |
| ⚠️ **`docs/NN §X` の節参照** | **450件中 0件** |

⚠️ **直す作業はほとんど無かった**——だから⚠️ **「増えないことを守る」方を作った**。

##### 番人（`crates/game_app/tests/docs_refs.rs`）

| | 変異で確認 |
|---|---|
| `every_link_between_documents_resolves` | 行き先を `99-nope.md` にする／見出しを変えて錨を壊す |
| `every_section_reference_resolves` | `§99.7` にする／`docs/97` にする |

⚠️ **外部URL（http/https）は見ない**——ネットワークに依存する番人は、
**落ちた理由が「文書の誤り」か「回線」か区別できない**。

##### ⚠️ **対象は「現行文書」——`docs/` 直下ではない**（2026-08-13レビュー指摘）

⚠️ **直下だけ走査していたので、入れ子のフォルダ（詳細スペック） の詳細スペックが漏れていた**
——⚠️ **`docs/README.md` が「詳細スペック」として現行の入口に載せており**、
中で docs/01・02 を参照している文書である。

⚠️ **かといって無差別な再帰も不可**——凍結した記録（公開しない） は**凍結した記録**で、
⚠️ **指し先がとっくに消えているのが正しい**。
⚠️ **ここを検査対象にすると、番人を黙らせるために記録を書き換えることになる。**

| 対象 | |
|---|---|
| `docs/` の下すべて（再帰） | ✅ |
| ⚠️ **凍結した記録（公開しない）** | ⚠️ **明示的に外す**（`FROZEN`） |
| 引き継ぎメモ / 開発規約 / `README.md` | ✅ |

変異3つで確認: **詳細スペックのリンクを壊す→落ちる**／
**archive のリンクを壊す→落ちない**／**直下だけの走査へ戻す→落ちる**
（`documents()` 自身が「入れ子を1本も見ていない」を検査する）。

⚠️ **文の切れ目を挟む参照は数えない**——⚠️ **文書番号が2つ並ぶ文**
（「◯◯ 段4 と △△ の §8 が同じ判断を待っている」）では、`§` は**後ろの文書のもの**である。
⚠️ **最初これで5件の誤検出を出した**（間に `docs/`・`。`・`）`・`——` が入るものを落として解決）。

##### ⚠️ **入れた初日に1件見つかった**

引き継ぎメモ が §8 という節を docs/36 に求めていたが、⚠️ **docs/36 自身が
「そんな節は無かった」と 2026-08-12 に記録し、作業は docs/39 へ送っていた**。
⚠️ **片方だけ直して、もう片方が古いまま残る**——これが機械で見たかった形そのものである。

⚠️ **番人はこの節の草稿も捕まえた**——「実在しない節の例」として実在しない節を書いたため。
⚠️ **例を書くときは、番号を `§` の後ろに置かない**（`§8 という節を docs/36 に求めていた`）。

#### 8.2 ✅ `tools/` の入口に約束を書く

`tools/` 直下の**走らせる入口は5つ**（`property_ledger.py` / `property_defs.py` /
`judgement_check.py` / `mutate.py` / `fetch_schemas.sh`）。
⚠️ **どれも「副作用」を書いていなかった。**

| 入口 | ⚠️ **副作用** |
|---|---|
| `property_ledger.py` | `assets/property-ledger.tsv` と `assets/element-schema.tsv` を上書き |
| `property_defs.py` | `crates/iac_core/src/ledger_generated.rs` を上書き（`--check` は書かない） |
| `judgement_check.py` | 無い（読むだけ） |
| ⚠️ **`mutate.py`** | ⚠️ **作業ツリーのソースを書き換える**。戻せないと終了コード3で止まる |
| ⚠️ **`fetch_schemas.sh`** | ⚠️ **AWS API を叩く**（資格情報とネットワークが要る） |

⚠️ **これを走らせる前に知っておく必要がある**。4項目（入力・出力・副作用・check）を
⚠️ **要約の直後**に置いた（本文の奥に埋めない）。

##### 番人（`crates/game_app/tests/tool_entries.rs`）

| | 変異で確認 |
|---|---|
| `every_tool_entry_states_what_it_touches` | 「副作用:」の欄を落とす → 落ちる |
| `an_entry_that_writes_does_not_claim_to_be_read_only` | ⚠️ **書き換えるのに「副作用: 無い」と書く** → 落ちる |

⚠️ **欄が在るだけでは足りない**——**無いと書いてあるのに書き換える**のが一番たちが悪い。
入口の一覧は書き写さず、⚠️ **shebang が在るファイル**として走査する。

#### 8.3 ✅ 判断の記録

| 論点 | 判断 |
|---|---|
| `tools/` の責務分け | ⚠️ **分けない**——台帳生成・突き合わせ・変異実行は**既に別ファイル**で、`judgements/` も独立している。**入口が5つで役割も重なっていない** |
| Python のパッケージ化 | ⚠️ **しない**——docs/42 の条件（**同じ依存・同じ起動規則を共有する3本目**）を満たしていない。5つは依存も起動規則もばらばら（AWS CLI・cargo・純Python） |
| 新しい task runner | ⚠️ **入れない**——同上。⚠️ **検証の入口は `cargo test --workspace` 1本**のままにする（段9の論点） |
| 数字の手複写 | ⚠️ **PROGRESS から段ごとの経緯を落とし、docs/42 側へ寄せた**（同じ数字を2箇所に書かない） |

##### 検証

`cargo test --workspace` **1,634件**（前 1,630 ＋ 番人4）・`clippy --all-targets`・
`fmt --check` すべて終了コード0。

### 段9 — ローカル検証を再現可能な入口へ集める ✅ **完了（2026-08-13）**

#### 9.1 ✅ 入口は `tools/check.sh` の1本

```bash
bash tools/check.sh        # 作業中（書式＋テスト）
bash tools/check.sh all    # コミット／外部共有の前
```

| | `min` | `all` |
|---|:-:|:-:|
| `cargo fmt --all -- --check` | ✅ | ✅ |
| `cargo test --workspace` | ✅ | ✅ |
| `cargo clippy --workspace --all-targets -- -D warnings` | | ✅ |
| 台帳 TSV→Rust（`property_defs.py --check`） | | ✅ |
| 台帳 判断→TSV（`judgement_check.py`） | | ✅ |
| ⚠️ **`tools/test_*.py` 3本** | | ✅ |

⚠️ **`tools/test_*.py` は `cargo test` から走らない**——⚠️ **`all` が唯一の入口である。**

##### 決めたこと

| 論点 | 判断 |
|---|---|
| 落ちたら止めるか | ⚠️ **止めない**——**全部走らせてから一覧で出す**。1件で止めると、直して走らせ直すたびに次の1件が出る（何周もする） |
| スコープ | ⚠️ **`--workspace` だけ**（docs/11 §2.3——`-p` と行き来すると**切替1回 271秒**） |
| 変異テスト | ⚠️ **入れない**——**確かめる道具であって検査ではない**し、⚠️ **ソースを書き換える** |
| ゴールデン | ⚠️ **合格条件にしない**（2026-07-31決定）。`cargo test` の中で走るが通行止めにしない |
| 新しい task runner | ⚠️ **入れない**（§8.3 の判断どおり）——⚠️ **シェルスクリプト1本で足りる** |

##### 数字を書き写すのをやめた

引き継ぎメモ の「検証コマンド」は⚠️ **11行の手書き一覧**だった。
⚠️ **入口2行に置き換え、成功条件は `check.sh` の中だけに置いた**。

#### 9.2 ✅ 番人（`crates/game_app/tests/check_entry.rs`）

⚠️ **この番人にコマンド一覧を書き写さない**——書き写した時点で正本が2つになる。
見るのは**網羅と禁止**だけである。

| | 変異で確認 |
|---|---|
| `the_full_check_runs_every_python_test` | ⚠️ **ループをコメント化して字だけ残す**／⚠️ **ループを `all` の外へ移す**／1本だけ名指しにする／`all` の枠ごと消す → **4つとも落ちる** |
| `the_entry_never_mixes_cargo_scopes` | `cargo test -p game_app` に変える → 落ちる |
| `the_entry_does_not_run_anything_that_rewrites_the_tree` | `mutate.py` を混ぜる → 落ちる |

⚠️ **「字が在るか」で見ない**（2026-08-13レビュー指摘）——
⚠️ **実行する行を消してコメントに残すと、走らないのに通る。**
⚠️ **これで6回目**（§2.7・§2.11・§2.13・§3.2・§5.2 に続く）。
⚠️ **`all` の枠（`if [ "$MODE" = all ]` から `fi` まで）の中に在ることまで見る**——
⚠️ **`min` 側へ移すと、作業中の確認のたびに Python テストまで走り、速い入口の意味が消える。**

⚠️ **`check.sh` 自身も §8.2 の入口**なので、入力・出力・副作用・check を書いている
（`tool_entries.rs` が自動で見る）。

##### 検証

⚠️ **この段からは `bash tools/check.sh all` で確かめている**——**8段すべて ✓・終了コード0**。
`cargo test --workspace` は **1,637件**（前 1,634 ＋ 番人3）。

⚠️ **CI は導入しない**（2026-08-13決定）。外部実行環境を足すかは、この計画の完了後に
別の SoW として判断する。ここではローカルの検証経路だけを正本にする。

## 4. 共通化の判定規則

共通化するのは、次の3つが一致するときだけである。

1. 守る不変条件
2. 失敗時に変更を残さない範囲（原子性）
3. 入力値の意味

どれかが違えば、似た構文でも別モジュールにする。共通化は下位の問い合わせ・値変換までに留め、
第3の同型実装が出たときに初めて検討する。`utils` / `common` を受け皿にしない。

## 5. 実施順と止める条件

**開始時期**: 現在の主作業を区切りのよいところで止めた直後。
段0から段9までを順番に集中して進める。各段の受入条件を満たすまで次の段へ進まない。

1. **段0（リポジトリ所有関係）**
2. **段1（テスト target の統合）**
3. **段2（`game_app` のパネル・ディレクトリ）**
4. **段3（入力順序）**
5. **段4（盤面モデル境界）**
6. **段5（公開面・死んだコード）**
7. **段6（`sim_core` / `iac_core`）**
8. **段7（生成物・テスト方式の再測定）**
9. **段8（ツール・データ・文書）**
10. **段9（ローカル検証入口）**

次の兆候が出たら、その段を止めて SoW を見直す。

- 挙動を変えないはずなのに、既存の番人・往復・保存のどれかが変わる
- 互換 facade が2回以上の機能追加をまたいで残る
- `board_model` が Bevy / egui を必要とし始める
- 共通化のために `Option` や enum の意味を潰す必要が出る

## 6. 完了の定義

この計画は「すべてのファイルが小さい」では完了しない。

- `game_app::iac` から `crate::play` への依存が無い
- `play/mod.rs` は登録・順序の責務に留まる
- テストは少数の用途別 target で走り、純関数の試験のためだけに広い `pub` を要求しない
- `sim_core::sim` は tick の段階が読める facade になり、`iac_core` は意味の異なる責務を混ぜない
- 削除・共通化の各変更に、守る契約と変異確認がある
- テスト時間と生成台帳の影響を、推測でなく再測定している
- `assets` / `tools` / 文書の各ファイルに、正本・生成物・入力・記録の役割がある
- ローカル検証が、名前付きの品質ゲートを通る（CIは対象外）

までを満たした時点で、docs/03 §11 の該当項目を完了へ更新する。
