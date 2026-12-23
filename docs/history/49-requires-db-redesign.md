# docs/49 `requires_db` を作り直す——**繋いだものが動く**

**日付**: 2026-08-14 ／ **状態**: ✅ **完了（2026-08-14・実機確認済み）** ／ 由来: [docs/48 §7](48-lambda-app-cache.md)

> ⚠️ **サンドボックスで RDS も ElastiCache も置けるのに一度も動かない。**
> ⚠️ **単なる読みにくさではなく、配置とシムの因果が切れて見える問題**である（2026-08-14レビュー）。

---

## 1. 実測（2026-08-14）

### 1.1 分岐は3箇所（`crates/sim_core/src/sim/mod.rs`）

| 行 | 中身 |
|---|---|
| `:1095` | `if !requires_db { served += out; samples.push(…) }` ⚠️ **DB を見ずに完結する** |
| `:1180` | `if requires_db { db_consumption / db_flows を積む }` |
| `:1205` | `if requires_db { DB の利用率・詰まり・`edge_flows`・`blocked_flows`・`sync_served` }` |

⚠️ **`requires_db: false` だと、DB へ向かう処理が丸ごと走らない**——
**辺を引いても、DB もキャッシュも一度も呼ばれない。**

### 1.2 どちらを使っているか

| | |
|---|---|
| `true` | `mission01` / `mission02` / `mission05` |
| `false` | `mission03` / `mission04` / ⚠️ **`sandbox.ron`** |

⚠️ **サンドボックスは唯一遊べる場**（ミッションは `missions_available() == false`）——
⚠️ **そこが `false` なので、実質どこでも DB が動いていない。**

### 1.3 ⚠️ 実機で2回とも一時変更が必要だった

docs/46 §13 と docs/48 §7 の実機確認は、**どちらも `sandbox.ron` を一時的に
`requires_db: true` にしないと確かめられなかった**。⚠️ **確かめられない場所が既定になっている。**

---

## 2. ⚠️ 何が混ざっているか

⚠️ **`requires_db` は「2つの別のこと」を1つのフラグで表している。**

| | いま | 本来 |
|---|---|---|
| **物理** | `false` なら **DB へ一切流れない** | ⚠️ **DB が繋がっていれば通り、無ければ DB なしで完結する**（**盤面が決める**） |
| **クリア条件** | `true` なら **DB 未接続の worker は全失敗**——**これが M1/M2/M5 のパズル** | ⚠️ **ミッションの決め**（**盤面ではなく作者が決める**） |

⚠️ **物理を盤面から決めるようにすると、クリア条件のほうが宙に浮く**——
**「DB を繋がないと失格」を別の場所で表さないと、M1/M2/M5 のパズルが消える。**
⚠️ **ここが本 SoW の設計の核心である。**

---

## 3. 受入条件（2026-08-14レビュー指定）

1. ⚠️ **DB 未接続なら、従来どおり DB なし経路で完結する**
2. ⚠️ **`worker → cache → db` の「連続した実在経路」があるときだけ、Cache の利用率・流量・課金を出す**
   （2026-08-14レビューで厳密化）——⚠️ **「DB がどこかにある」では弱い**。
   ⚠️ **いまは下流に DB が無いキャッシュでも利用率と課金が出る**（実測——
   `calls = out × max(calls_per_request).max(1.0)` で、**`db_targets` が空でも 1.0 が入る**）。
   ⚠️ **Cache だけ置いて DB を繋がない構成で「動いているように見える」を防ぐ。**
3. ⚠️ **盤面に存在しない辺を `edge_flows` と `blocked_flows` のどちらにも出さない**
4. ⚠️ **「置いただけ」「接続した」「流れている」を画面上で区別できる**

---

## 4. ✅ 決めたこと——**A で確定**（2026-08-14レビュー）

### ⚠️ **「DB を繋がないと失格」は `clear`（達成条件）へ移す**

| 案 | 内容 | 判定 |
|---|---|---|
| **A** | ⚠️ **`clear` に「DB へ到達する経路が必要」という構造的な達成条件を持たせる**。**未達なら診断も出す** | ✅ **採用** |
| **B** | 失格をやめ、**結果（数値）に任せる** | ⚠️ **M1/M2/M5 が DB なしでクリアできるようになる**——**難度変更** |
| **C** | ⚠️ ~~診断・報せで伝える（止めない）~~ | ❌ **却下**（下記） |

#### ⚠️ **C を却下した理由**（2026-08-14レビュー指摘・**当初 C を推していた**）

⚠️ **「止めない」なら、DB 未接続でも物理的には成功する**——
⚠️ **`clear` が数値だけなら、M1/M2/M5 は DB なしでクリアできてしまう**。
**それは実質 B（難度変更）である。**

⚠️ **診断は題材を伝えられるが、達成条件にはならない。**
⚠️ **「C を選ぶなら『M1/M2/M5 は DB なしでもクリア可能になる』と明記して B として扱うべき」**
——**そのとおりなので、A を採る。**

#### ⚠️ **A が引き受けるもの**

| | |
|---|---|
| **物理** | ⚠️ **盤面が決める**（受入1・2） |
| **達成条件** | ⚠️ **`clear` が「DB へ到達する経路が必要」という構造的な条件を持つ**——**数値3つ（予算・p95・可用性）に構造の条件が加わる** |
| **未達のとき** | ⚠️ **診断も出す**（docs/24 の層）——**クリアできない理由が読める** |

⚠️ **型が増えることは承知のうえ**である——
⚠️ **作者の教材意図を「数値の偶然」へ預けないため**（**DB を無視しても可用性が出てしまう状態を作らない**）。

---

## 5. 番人

⚠️ **`blocked_flows` を既存の汎用番人へ寄せる**（2026-08-14レビュー指定）——
**`edge_flows` と同じ「絵と実在する辺の不一致」**なので、**別の番人を作らない**。

### 5.1 ⚠️ **判定の中身**（2026-08-14レビューで具体化）

⚠️ **`edge_flows` と `blocked_flows` の全要素について、`(from, to)` が
**その時点の `Graph` に実在する有向辺**であることを確かめる。**

⚠️ **判定を `can_connect` や Role の表へ戻さない**——
**「引いてよい辺か」ではなく「いま張ってある辺か」を見る**。
⚠️ **前者に戻すと、規則上は引ける辺なら実在しなくても通ってしまう**
（**今日の defect はまさにその形**——`Compute → Database` は `can_connect` が許すが、
**盤面には張っていなかった**）。

⚠️ **カタログ起点・全サービス配置は「試験入力の網羅性」のために使う**——
**判定そのものの根拠ではない**（docs/47 §5.1 の規律は入力側の話である）。

### 5.2 固定すること

| 固定すること | ⚠️ わざと壊して落ちることを見る |
|---|---|
| ⚠️ **`edge_flows` と `blocked_flows` の両方**に、盤面へ無い辺が出ない | キャッシュ経由の `blocked` を `worker → db` で積む形へ戻す（**いまそうなっている**・docs/48 §9.5） |
| **DB 未接続なら DB なしで完結する** | 未接続でも DB 経路へ入れる |
| ⚠️ **DB を繋いだ瞬間に流量が出る** | 繋いでも `requires_db` を見て止める（**いまの姿**） |
| ⚠️ **`worker → cache → db` が繋がっていないキャッシュは、利用率も課金も出さない** | **下流の DB を外しても利用率が出る**形へ戻す（**いまの姿**） |
| ⚠️ **`clear` の構造条件が効く** | DB 未接続でも達成にする |
| **DB を繋がないミッションの結果が変わらない** | ——**ゴールデンで受ける**（§6） |

---

## 6. ⚠️ ゴールデンへの影響（**先に測る**）

⚠️ **`requires_db: true` の3本（M1/M2/M5）は、いま「DB 未接続の worker は全失敗」で数値が出ている。**
⚠️ **物理を盤面から決めるようにすると、この3本の数値が動きうる。**

| シナリオ | 予想 | ⚠️ 確かめること |
|---|---|---|
| `Initial` | ⚠️ **動かない見込み**（初期構成は DB に繋がっている） | **本当に繋がっているか** |
| `Scaled` | 同上 | **複製したワーカーも DB へ繋いでいるか** |
| `Placeable` | ⚠️ **動きうる**——**`placeable` に DB を含まないミッションで、足したワーカーが DB 未接続になる** | **M1/M2/M5 の `placeable` を確認** |

⚠️ **差分が出たら、中身を見てから `UPDATE_GOLDEN=1`**（開発計画 の方針）。
⚠️ **「合格条件ではない」が「黙って更新してよい」ではない。**

---

## 7. ⚠️ やらないこと

| | なぜ |
|---|---|
| ⚠️ **キャッシュの `capacity_rps` を下げて「詰まるように」する** | ⚠️ **モデルの根拠を壊す**（2026-08-14レビュー）——**RDS 500rps に対して桁で速い**という docs/46 §12.5 の設計そのものである |
| ⚠️ **キャッシュ専用の表示桁** | ⚠️ **Cache だけ別規則にしない**——**UI/UX 段で全利用率に適用できる規則**（例: **1%未満は小数1桁・それ以上は整数**）として扱う（docs/14 の UI/UX 再点検） |
| **キュー消費経路のキャッシュ参加** | docs/48 §3 の案 B/C のまま——**この SoW とは別の問い** |
| **ミッションの難度調整** | ⚠️ **A では触らない**——**達成条件を `clear` の構造条件で保つので、難度は変わらない**。⚠️ **数値（予算・p95・可用性）の調整は別 SoW** |

---

## 8. ⚠️ 未確認

- ⚠️ **`sandbox.ron` を `requires_db: true` にしたときの副作用を測っていない**——
  **DB 未接続の盤面が全失敗になる**ことは分かっているが、**サンドボックスの番人
  （`the_sandbox_never_fails_the_clear_conditions`）が落ちるか**は見ていない。
- ⚠️ **`blocked` の量が可用性にどう効くか**を読んでいない——
  **辺の付け替えだけで済むか**（docs/48 §9.5 で範囲外にした理由）。
- ⚠️ **M1/M2/M5 の `placeable` に Database が入っているか**（§6 の `Placeable` の予想の前提）。
- ⚠️ **受入4（「置いただけ」「接続した」「流れている」の区別）をどう出すか**——
  **未接続バッジは在る**（docs/47 §3-C）が、**「接続したが流れていない」を表す印は無い**。

---

## 9. ✅ やったこと（**A の実装**・2026-08-14）

### 9.1 ⚠️ **`requires_db` の置き換え先**——**2つに割った**

| いままで | これから |
|---|---|
| `Mission::requires_db: bool`（**物理と達成条件の両方**） | ⚠️ **削除** |
| — | ⚠️ **物理**: **`db_targets` が空でないか**（`sim/mod.rs` の `goes_to_db`）——**盤面が決める** |
| — | ⚠️ **達成条件**: `ClearConditions::require_db_path: bool`（`#[serde(default)]`） |
| — | ⚠️ **未達の証拠**: `SimSummary::served_without_db_path`（**DB を1度も経由せずに捌いた累計**） |

⚠️ **1つのフラグへ戻さないための形**は「**物理は `Graph` を見る／達成条件は `Mission` を見る**」
という**参照先の分離**である——**物理の分岐から `self.mission` が消えている**ことが条件で、
`tests/edge_flows.rs` は **`require_db_path` を両値で総当たり**して
**流量が1本も変わらないこと**を見ている。

### 9.2 変えた場所

| ファイル:行 | 前 → 後 |
|---|---|
| `sim_core/src/mission.rs` | `Mission::requires_db` を**削除**／`ClearConditions::require_db_path` を**追加** |
| `sim_core/src/sim/mod.rs` `:1095` | `if !self.mission.requires_db` → ⚠️ **`if !goes_to_db`**（＝`db_targets.is_empty()`） |
| 同 `:1180` | `if self.mission.requires_db` → ⚠️ **`if !w.db_targets.is_empty()`** |
| 同 `:1205` | `if self.mission.requires_db` → ⚠️ **`if !db_flows.is_empty()`** |
| 同 `app_caches` | ⚠️ **`filter`を1本追加**——**下流に `Role::Database` が在るキャッシュだけ**（受入2） |
| 同 `blocked_flows.push((*c_id, *db_id, flow))` | ⚠️ **`add_flow(…, t.via_cache.unwrap_or(*c_id), *db_id, flow)`**（§9.5 の既知の違反） |
| 同（新設） | `served_without_db` を tick で積み、`served_without_db_requests` へ通算 |
| `sim_core/src/sim/nodes.rs`（新設） | ⚠️ **`workers_without_db_path(graph, catalog)`**——**画面が走らせる前に読む用** |
| `sim_core/src/eval.rs` | `Evaluation::db_path_ok` を追加し、`cleared` の `&&` に入れた |
| `game_app/src/play/diagnostics/mod.rs` | `DiagnosticCode::DbPathMissing`（`Affects`・`NotConnected` の1つ下）／`BoardFacts`／`collect` に第2引数 |
| `game_app/src/play/ui/hud.rs` | `collect(&iac.state, Some(BoardFacts{ graph, catalog, clear }))` |
| `game_app/src/play/ui/panels/result.rs` | FAILED の行に **`db path: ok/NG`** を追加 |
| `assets/missions/0{1,2,5}.ron` | `requires_db: true` → ⚠️ **`clear.require_db_path: true`** |
| `assets/missions/0{3,4}.ron`・`assets/sandbox.ron` | `requires_db: false` → ⚠️ **行を削除**（既定 false） |

### 9.3 ⚠️ **RON の移行を落とすと難度が静かに下がる**（**踏んだ**）

⚠️ **`Mission` からフィールドを消しても、RON の `requires_db:` はエラーにならない**——
**serde は既定で未知フィールドを黙って捨てる**（`deny_unknown_fields` を付けていない）。
⚠️ **コンパイルもパースもテストも通り、M1/M2/M5 の DB 要求だけが消える**。

番人を2本置いた（`sim_core/tests/schema.rs`）:

| 番人 | 何を見るか |
|---|---|
| `no_shipped_mission_keeps_a_field_the_type_no_longer_has` | ⚠️ **消した綴りが出荷 RON に1つも無い**（ミッション全部＋サンドボックス・**ディレクトリ走査**） |
| `a_mission_whose_initial_board_wires_a_database_asks_for_that_path` | ⚠️ **移し先へ書いたか**——**初期構成で DB へ繋いでいるミッションは `require_db_path` を宣言している** |

⚠️ **前者だけでは足りない**——**「消すだけ消して足し忘れた」**は前者を通ってしまう。

### 9.4 実測（受入条件）

`ALB → EC2(t3.small)` ＋ 100rps・`require_db_path: true`。

⚠️ **列の単位が違う**（2026-08-14レビュー指摘・**当初は同じ列に混ぜて書いていた**）——
**`served_rps` と `cache util` / `db util` は「1 tick 時点の値」**、
**`served_without_db_path` は「10 tick 通算のリクエスト数」**である。
⚠️ **同じ表に並べるなら単位を列名に書く**（**数字だけ見て比べられると誤読になる**）。

| 盤面 | `served_rps`<br>（1 tick） | `served_without_db_path`<br>（⚠️ **10 tick 累計 requests**） | `cache util`<br>（1 tick） | `db util`<br>（1 tick） | `edge_flows` | `cleared` |
|---|---|---|---|---|---|---|
| **DB 未接続** | 100.266 | ⚠️ **59569.3** | 0 | 0 | `alb→ec2` のみ | ⚠️ **false**（`db_path_ok=false`） |
| `worker → db` | 100.266 | **0** | 0 | 0.2005 | ＋`ec2→rds` | **true** |
| `worker → cache → db` | 100.266 | **0** | ⚠️ **0.0251** | 0.0401 | ＋`ec2→cache` `cache→rds:20.05` | **true** |

⚠️ **受入1**: **DB 未接続でも可用性 100%**（DB なし経路で完結）／**繋いだ瞬間に DB へ流量が出る**。
⚠️ **受入2**: `worker → cache`（**向こう空**）は **`cache util = 0` ／ 従量課金 0 ／ 流入 0**
——それでも **`served_rps` は 100.266**（**キャッシュを無視するだけで処理は止めない**）。
⚠️ **受入3**: **数値が満点でも `cleared = false`**（構造の条件）。
⚠️ **受入4**（番人）: 下記 §9.5。

⚠️ **`blocked` の量は1ビットも動いていない**（§9.5 の盤面で **20.053115 → 20.053115**）——
**変わったのは辺だけ**（⚠️ **`ec2 → rds`（盤面に無い）→ `elasticache → rds`（在る）**）。

### 9.5 足した／寄せた番人と、**わざと壊して落ちることを見た結果**

| 番人 | 変異 → 結果 |
|---|---|
| `edge_flows::every_edge_flow_lands_on_an_edge_that_exists_on_the_board`（⚠️ **`blocked_flows` も見る形へ寄せた**・**門を閉じる軸を追加**して 96→**352盤面**） | `blocked` の積み先を `*c_id` 固定へ戻す → **落ちる**（`ec2 → rds` に 20.0 rps・`closed=DB`） |
| `traffic::the_amount_stopped_at_a_closed_database_lands_on_the_cache_edge`（新設） | 同上 → **落ちる**（`キャッシュ → DB` が `-0`） |
| `traffic::a_cache_with_no_database_behind_it_costs_nothing_and_shows_no_load`（新設） | `app_caches` の「下流に DB」`filter` を外す → **落ちる**（利用率 0.0251） |
| `traffic::the_structural_reading_and_the_measured_amount_agree`（新設） | `workers_without_db_path` の Cache の腕を `true` へ → **落ちる**（`DanglingCache` を見落とす） |
| `sim::tests::a_worker_with_no_database_finishes_without_one_and_says_so`（新設） | `if !goes_to_db` を宣言へ戻す → **落ちる**（可用性 0） |
| `sim::tests::a_worker_wired_to_a_database_goes_through_it`（新設） | DB 段の入口を宣言へ戻す → **落ちる**（`require_db_path=false` で DB へ流れない） |
| `eval::a_run_that_never_touched_a_database_does_not_clear`（新設） | `db_path_ok` を `cleared` から外す → **落ちる** |
| `schema::no_shipped_mission_keeps_a_field_the_type_no_longer_has`（新設） | `mission01.ron` に `requires_db: true,` を戻す → **落ちる** |
| `schema::a_mission_whose_initial_board_wires_a_database_asks_for_that_path`（新設） | `mission01.ron` の `require_db_path: true` を消す → **落ちる** |
| `diagnostics::a_worker_that_cannot_reach_a_database_is_named_on_the_board`（新設） | ——**建物を名指しすることと要約枠に出ることを固定** |
| ~~`architecture::the_hud_hands_the_board_to_the_diagnostics`~~（新設・ソース）（2026-12-21 に振る舞いの試験 `hud_navigation::the_board_facts_reach_the_diagnostics_in_a_mission_that_asks_for_the_db` へ置き換え・docs/71 R3-2 まとまり F4） | `hud.rs` の第2引数を `None` へ戻す → **落ちる** |

⚠️ **`blocked_flows` は別の番人を作らず既存の汎用番人へ寄せた**（§5 の指定）——
**器の名前で規則を分けない**。**同じ `assert` を2つの列に当てている。**

### 9.6 ⚠️ ゴールデンは**1ビットも動いていない**

⚠️ **`crates/sim_core/tests/golden/` に差分なし**（`git status` が空・`UPDATE_GOLDEN` は使っていない）。

**先に測った根拠**（§6 の「確かめること」に対する答え）:

| シナリオ | 実測 |
|---|---|
| `Initial` | ⚠️ **M1/M2/M5 の LB 配下ワーカーは全台が RDS へ直結**（`ec2#1,#2` / `ec2#1,#2` / `ec2#1`） |
| `Scaled` | ⚠️ **複製は流入元と流出先をそのまま写す**ので、複製も DB へ繋がる |
| `Placeable` | ⚠️ **`coverage_graph_of` の `Role::Compute` の腕が「全 DB へ繋ぐ」**ので、`placeable` に Database が無くても**足したワーカーは DB へ繋がる**（M5 は `asg`/`fargate`/`ec2` の3台とも） |

⚠️ **したがって M1/M2/M5 では「DB 未接続のワーカー」が1台も現れない**——
**物理を盤面から決めても通る経路が変わらない**。
`requires_db: false` だった M3/M4 も、**LB 配下のワーカーに DB ターゲットが無い**
（M3 はワーカーが居ない／M4 は `EC2 → SQS` だけで RDS はキュー消費側）ので **DB 段へ入らない**。

### 9.7 ⚠️ **テスト内の `requires_db` の判断**（33箇所・**1件ずつ**）

| 区分 | 対象 | 判断 |
|---|---|---|
| **パース・検証だけ**（シムを回さない） | `access.rs`×8 ／ `schema.rs`×3 ／ `access_sim.rs:389,417` | ⚠️ **行を消すだけ**——**シムに1度も届いていない** |
| **回すが、ワーカーが DB へ繋がっている** | `jobs.rs`（`ALB→EC2→RDS`）／`access_sim.rs:25`（`ALB→EC2→RDS×n`）／`traffic.rs:693` | ⚠️ **物理は同じ**（旧実装でも DB 段を通っていた）→ 行を消す |
| **回すが、盤面に DB が無い** | `timeout.rs` ／ `sim_layers.rs` ／ `regions.rs`×5 ／ `provisioned.rs` ／ `traffic.rs:337,663` ／ `sim/mod.rs` の RON | ⚠️ **DB 段へ入る条件が無い**→ 行を消す |
| **発火の段しか通らない** | `event_fire.rs`（`fn mission` / `fn tick` の引数） | ⚠️ **段2b・5b は元から宣言を見ていない**→ **引数ごと削除**（全呼び出しが `false` だった） |
| **キャッシュ・流量の物理** | `traffic.rs` の `fn mission(rps, requires_db)` | ⚠️ **引数ごと削除**（19箇所）——**残すと「DB を要求すると DB が動く」という誤読を招く** |
| **達成条件の軸として残す** | `edge_flows.rs` の `BoardSpec` | ⚠️ **`require_db_path` へ改名して残した**——**達成条件が流量に効かないことを 352盤面で見る** |
| **game_app** | `sim_inputs.rs`×4 ／ `concurrency_projection.rs` ／ `wiring_input.rs`（配線判定）／ `run.rs`（`ALB→Lambda`）／ `region_view.rs` | ⚠️ **いずれも盤面に DB が無い or シムを回さない**→ 行を消す |

### 9.8 ✅ §8 の未確認のうち閉じたもの

| §8 の項目 | 結果 |
|---|---|
| サンドボックスを `true` にした副作用 | ⚠️ **問い自体が消えた**（フラグが無い）。**`ALB→EC2→ElastiCache→RDS` を建てると `cache util` 最大 0.0550 ／ `rds util` 最大 0.0880**——⚠️ **サンドボックスで DB もキャッシュも動く**。`the_sandbox_never_fails_the_clear_conditions` は緑 |
| `blocked` の量が可用性にどう効くか | ⚠️ **辺の付け替えだけで済んだ**（§9.4 の A/B。**20.053115 が両方で同値**） |
| M1/M2/M5 の `placeable` に Database が入っているか | ⚠️ **入っていない**（M1/M2 は `["ec2"]`・M5 は `["asg","fargate","ec2"]`）。**それでも `coverage_graph_of` が DB へ繋ぐ**ので golden は動かない（§9.6） |

### 9.9 ⚠️ 残した未確認・やらなかったこと

- ⚠️ **受入4 の「置いただけ／接続した／流れている」の3区別は半分**——**`DbPathMissing`（接続したが DB へ届かない）を足した**が、**「接続したが流れていない」一般の印は無い**（未接続バッジは既存）。
- ⚠️ **`Mission` に `#[serde(deny_unknown_fields)]` を付けていない**——**付ければ §9.3 の番人が構造で不要になる**が、**セーブ・外部 RON の互換への影響を測っていない**（別 SoW）。
- ⚠️ **キュー消費側（`drain_plans`）は達成条件の対象外**——**`served` に入るのは投入の成功（202）**なので、**M4 に `require_db_path` を付けると「受付 EC2 に RDS を繋げ」という別の話になる**。付けていない。
- ⚠️ **`served_without_db_path` に閾値を置いていない**（1件でも未達）——**旧実装ではそのぶんが丸ごと失敗していた**ので緩めなかったが、**「ごく一部だけ未接続」の遊びは旧より厳しくなる**。
- ⚠️ **実機（`cargo run`）では確かめていない**——**シムとテストだけ**である。


---

## 10. ✅ 実機確認と完了（2026-08-14）

⚠️ **サンドボックスで RDS と ElastiCache が動くようになったことを実機で確認した**——
**今日まで一度も動いていなかった**（`load:` が何を繋いでも `0%` のままだった）。

⚠️ **数値の利用率が画面に出る場所は1箇所だけ**である——
**建物を選んだときの右パネルの `load: NN%`**（`play/ui/panels/inspector/node.rs:147`）。
**停止中は `load: - (not running)`**、**超過は `load: NN% OVERLOADED`**（赤）。

⚠️ **「1箇所だけ」は数値の話である**（2026-08-14 訂正・docs/50 §3.4 D-6）——
⚠️ **建物のティント（`play/rendering/traffic.rs` の `tint_nodes_by_load`）も利用率を出している**。
⚠️ **ただし 70% 未満は `Color::WHITE`（無着色）**で、**絵を持つサービスは現行10種全部**なので、
⚠️ **実運用では `0%`（止まっている）と `69%`（よく働いている）が完全に同じ見た目になる**
——**困り方は「1箇所しかない」ではなく「在るが 70% 未満で効かない」だった。**

### 10.1 ⚠️ 残す申し送り（**別 SoW**）

| | |
|---|---|
| ⚠️ **受入4 は半分** | **「接続したが DB へ届かない」は診断に出る**が、⚠️ **「接続したが流れていない」一般の印は無い**。⚠️ **利用率を出す画面が `load:` の1箇所だけ**なのが根にある——**順位13（UI/UX 再点検）で扱う** |
| ⚠️ **キャッシュの利用率は読めない** | **サンドボックスの需要 ~31rps に対し 4000rps** なので **0〜1%**（docs/48 §7.2）。⚠️ **表示桁の規則は順位13 で全利用率に適用する**（**Cache 専用にしない**） |
| ⚠️ **`served_without_db_path` に閾値なし** | **1件でも未達**。**旧は丸ごと失敗だったので緩めなかった**が、⚠️ **「ごく一部だけ未接続」は旧より厳しい** |
| ⚠️ **`Mission` に `deny_unknown_fields` が無い** | **付ければ「消した綴りが残っていない」の番人が構造で不要になる**が、⚠️ **セーブ・外部 RON 互換への影響が未測** |
