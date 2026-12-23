# docs/47 配線は人手だけにする（自動配線と提案を消す）

**日付**: 2026-08-14 ／ **状態**: ✅ **完了（段1〜6・§8〜§10）** ／ **順位11**（[docs/14 §1](../14-feature-backlog.md)）

> ⚠️ **「実機確認済み」は「定量評価済み」ではない**——**手作業量の数値は一度も測っていない**（§8.5）。

> ✅ **A1 / B1 / C2 で確定**（2026-08-14）——**`Wiring` 列挙・提案線・`PendingLinks` を1単位で消し、
> `sandbox.ron` の `wiring: Auto` も同じ単位で消す**。`place_in` は **`NodeId` を返す**。
> **「置いても何も起きない」は既存の未接続バッジで受ける**（新しい通知機構を作らない）。

> ⚠️ **やること**: `auto_connections_for` / `proposed_connections_for` を**削除**し、
> **配線は利用者の手動操作だけ**にする。**`can_connect` は残す**。
> ⚠️ **ミッション作者が定義した初期配線は維持する。**
>
> ⚠️ **[docs/46 §13.3](46-next-service.md)（Lambda → ElastiCache）は混ぜない**——**§6 で別段にした。**

---

## 1. なぜ消すか——**実測した根拠**

⚠️ **2026-08-14 の ElastiCache 追加（順位10）で踏んだ穴は、3つとも自動配線由来だった。**

| | 何が起きたか | どこ |
|---|---|---|
| **1** | ⚠️ **3箇所が全 `Role::Cache` を CloudFront 扱い**していた——ElastiCache を LB／S3 の前に繋ごうとした | [docs/46 §12.4](46-next-service.md) |
| **2** | ⚠️ **キャッシュを先に置くと永久に未接続**（`Compute` / `Database` の腕が拾わない） | docs/46 §12.5 |
| **3** | ⚠️ **`generated_edges_are_all_valid_connections` が鳴らない番人だった**——土台に Cache が1台も居らず、変異が素通りした | docs/46 §12.8 |

⚠️ **どれも「引けるか」の話ではなく「何を繋ぐのが自然か」の話**である。

| | 性質 | 維持のコスト |
|---|---|---|
| **`can_connect`** | ⚠️ **事実**（この向きに流れるか） | ⚠️ **番人が機械的に守れる**——**実際に引ける辺の集合が非巡回**であることを、**カタログの全サービスを頂点にして**確かめている |
| **`auto_connections_for`** | ⚠️ **意見**（どう繋ぐのが自然か） | ⚠️ **サービスを足すたびに決め直し**。**正しさの基準が無いので番人が書けない**——**書けるのは「`can_connect` と矛盾しない」だけ** |

⚠️ **消すのは意見のほうである。**

### 1.1 ⚠️ **遊びとしての理由**

⚠️ **繋ぐ判断そのものがパズル**である（[docs/41 §7.1](41-event-driven-links.md) が発火の辺について
**同じ理由で「自動で張らない」を選んでいる**——**前例は既にある**）。

⚠️ **北極星は「設定の網羅×可視化」「負荷の所在が分かるシム」**（docs/03）——
⚠️ **どこに何を繋ぐかを自動で埋めると、その学びが消える。**

### 1.2 ⚠️ **手作業になる範囲は小さい**

⚠️ **ミッションの初期配線は作者定義**（`initial.edges`）で、
⚠️ **`Wiring::Auto` はそこを補完していない**（`mission.rs` の doc コメントに明記されている）。

⚠️ **手で繋ぐことになるのは「プレイヤーが後から置いた建物」だけ**である。

---

## 2. 実測（2026-08-14）——**消す対象と波及**

### 2.1 消す本体

| | 場所 | 量 |
|---|---|---|
| `auto_connections_for` | `crates/game_app/src/board/wiring.rs` | **131行** |
| `proposed_connections_for` | 同 | **7行** |
| ⚠️ **その番人** | 同（`mod tests`） | ⚠️ **`auto_connections_for` を呼ぶ箇所が25** |

⚠️ **`board/wiring.rs` は 727行**なので、**番人まで含めると半分近くが消える**見込み。

### 2.2 呼び出し元は**2箇所だけ**

```
crates/game_app/src/play/design/city.rs:219   Wiring::Auto   → auto_connections_for
crates/game_app/src/play/design/city.rs:231   Wiring::Manual → proposed_connections_for
```

⚠️ **どちらも `CityGraph::place` の中**である。**`place` は候補の `Vec` を返す**ので、
⚠️ **戻り値の型も変わる**（→ §3-B）。

### 2.3 ⚠️ **提案（Manual の「提案＋確認」）の道具一式**

⚠️ **`proposed_connections_for` を消すと、これらは常に空になる**——**残すと死んだ配管になる。**

| | 場所 |
|---|---|
| `PendingLinks`（リソース） | `play/input/wiring.rs:53`・`play/mod.rs:143` で登録 |
| `PointerTarget::Proposal` | `wiring_input.rs:82`・当たり判定 `pending_at`（`:200`） |
| `prune_pending`（消えたノードの候補を落とす） | `wiring_input.rs:612`・`play/mod.rs:287` で毎フレーム走る |
| 候補の描画 | `wiring_input.rs:703` |
| `PendingLinks` を触る他の場所 | `play/placement/mod.rs` 3箇所・`play/ui/hud.rs` 2箇所・`play/mod.rs:412` |

### 2.4 ⚠️ **`Wiring` 列挙の波及**

| | 場所 | 影響 |
|---|---|---|
| 列挙の定義 | `crates/sim_core/src/mission.rs:15` | |
| `Mission.wiring` | 同 `:350`（⚠️ **`#[serde(default)]` 付き**） | |
| ⚠️ **RON で宣言しているのは1ファイルだけ** | `assets/sandbox.ron:21`（`wiring: Auto`） | ⚠️ **`assets/missions/*.ron` 5本は1つも書いていない**（既定に任せている） |
| `CityGraph.wiring` | `play/design/city.rs:50` ほか、フィールドを埋める箇所が **6**（`play/mod.rs:565` / `city.rs:1018` / `flow.rs:915` / `wiring_input.rs:791` / `persistence/sandbox.rs:578` ほか） |
| 画面の文言 | `play/ui/panels/left_readonly.rs:106-107`（`LINKS: auto` / `LINKS: manual`） | ⚠️ **モードが1つになるなら行ごと消える** |
| テストで `Wiring::Auto` を書いている箇所 | `tests/event_edge_view.rs` 2 / `tests/concurrency_projection.rs` 1 / `sim_core/tests/schema.rs` 1 / `sim_core/src/sim/mod.rs:1628` | |

⚠️ **セーブ形式は無傷**——`persistence/sandbox.rs:578` は**保存せず復元時に既定を入れている**
（「ミッション由来の情報で、サンドボックスでは常に同じ」とコメントに書いてある）。

⚠️ **`deny_unknown_fields` は付いていない**ので、**構造体からフィールドを消しても
`sandbox.ron` の `wiring: Auto` は無視されて読める**見込み——⚠️ **未確認**（§7）。

---

## 3. 決めること（**決定待ち3件**）

### A. ✅ **`Wiring` 列挙ごと消す**（A1）

| 案 | 内容 | ⚠️ 後で何が難しくなるか |
|---|---|---|
| **A1** | ⚠️ **列挙ごと消す**（`Mission.wiring` フィールド・`CityGraph.wiring` フィールド・`sandbox.ron` の行・画面の文言も） | ⚠️ **将来「教習モードで自動配線に戻す」が高くつく**——**規則ごと消えているので書き直しになる** |
| **A2** | 列挙は残し、`Auto` の腕を「何もしない」にする | ⚠️ **死んだ分岐が残る**——**画面には2つのモードが出るのに違いが無い**（**画面が嘘を言う**） |

> ✅ **A1 で確定**（2026-08-14）。⚠️ **A2 は「選べるのに同じ」**で、
> **この repo がいちばん嫌っている状態**である（docs/46 §12.8 の「鳴らない番人」と同型——
> **在るのに効かないもの**）。⚠️ **戻したくなったら git から拾える**。
>
> ⚠️ **`Wiring` 列挙・提案線・`PendingLinks`・`sandbox.ron:21` の `wiring: Auto` は1単位で消す**——
> **段を分けると、途中に「モードは在るが空振り」の状態ができる。**

### B. ✅ **`place_in` は `NodeId` を返す**（B1・**採る根拠は実測済み**）

いまは `Vec<(NodeId, NodeId)>`（**Manual のときの候補**）を返す。⚠️ **候補が無くなると常に空。**

#### ⚠️ **推測で埋めているコードが実在する**（2026-08-14レビュー指摘・実測で確認）

`crates/game_app/src/iac/author.rs:141`:

```rust
let node = city.place_in(service, cell, catalog, region);
// `place_in` は**最後に置いたノード**を返さないので、直前の追加を引く
let node_id = city.graph().nodes().last().expect("いま置いたノードが在る").id;
```

⚠️ **`nodes()` の並びに依存している**——**「最後の要素が、いま置いたもの」は保証ではない**。
⚠️ **コメント自身が「返さないので引く」と書いており、回避策だと分かって書かれている。**
**B1 はこの推測を消す**——**これが B1 の価値であって、「戻り値が空になるから」ではない。**

#### ⚠️ **trait も変わる**

`crates/game_app/src/board/ops.rs:32` の **`BoardWrite::place_in`** が同じ型を返している
（doc は「戻りは自動配線で張られた辺（Manual では提案）」）。⚠️ **trait・実装・呼び側の3箇所**である。

#### ⚠️ **`Placed::proposed_links` も消える**

`iac/author.rs:101` のフィールドと、**唯一の消費先** `play/placement/mod.rs:894`。

#### ⚠️ **`catalog` 引数も連鎖ごと外した**（2026-08-14レビュー指摘）

⚠️ **自動配線を消した結果、置く操作はカタログを1度も読まなくなった。**
⚠️ **当初は `let _ = catalog;` で引数だけ残していた**（「trait の形を『置く』から離さないため」と
doc コメントに書いた）が、⚠️ **それは「存在しない依存」を API に残すこと**である。

**外した連鎖**: `BoardWrite::place_in`（`board/ops.rs`）／`CityGraph::place` / `place_in`／
`iac::author::place`／`play::placement::author_place`／**その全呼び出し側**。

### C. ✅ **既存の未接続バッジで受ける**（C2・**新しい通知機構は作らない**）

⚠️ **今日の実機で「実装の穴」と「操作の間違い」の切り分けに手間取った**（docs/46 §13）。
⚠️ **自動配線が消えると、置いた直後の盤面は必ず線ゼロ**になる。

⚠️ **前提は実装と一致している**（2026-08-14レビュー指摘・実測で確認）:

| | 場所 |
|---|---|
| `UnconnectedBadge`（**入力も出力も無い建物に付く小さなバッジ**） | `play/design/city.rs:805`・`:825` |
| ⚠️ **未接続かどうかの判定は1箇所**（「画面ごとに書くと食い違う」と doc に明記） | `play/design/city.rs:840` |
| 左パネルの説明（**未接続の建物は動かないのに固定費だけかかる**） | `play/ui/panels/left_readonly.rs:125` |

⚠️ **作るものは無い**——**この印が、いままで自動配線のせいでほとんど出ていなかっただけ**である。
**採らなかった案**: 初回だけ案内を出す（⚠️ **「初回だけ」の状態を持つことになり**、
docs/24 の報せの層に載せる話＝**範囲が増える**）。

---

## 4. 段の割り方

| 段 | 中身 | ⚠️ 要点 |
|---|---|---|
| **1** | ✅ **決定3件**（§3・**A1 / B1 / C2**） | 2026-08-14 に済み |
| **2** | ✅ `auto_connections_for` / `proposed_connections_for` と**その番人**を消す（§9） | ⚠️ **`can_connect` / `is_event_edge` / `role_flow_rank` / `service_flow_rank` / `regions_allow_link` / `effective_region` / `is_global` は残す**——**消すのは「意見」の2本だけ** |
| **3** | ✅ 提案の道具一式を消す（§2.3・§9） | ⚠️ **`PendingLinks` を消すと `placement.rs` / `hud.rs` / `mod.rs` の引数が変わる**——**波及は機械的だが箇所が多い** |
| **4** | ✅ `Wiring` の後始末（§9.4 で未確認を閉じた） | ⚠️ **`sandbox.ron` の行と画面の文言も**。⚠️ **`sim_core` に触る**ので `-p sim_core` と `-p game_app` の両方を通す |
| **5** | ✅ 番人の張り替え（§5・実測は §10） | ⚠️ **消えた番人のぶんを「置いても繋がらない」で受け直す** |
| **6** | ✅ **実機確認**（§8.4） | ⚠️ **「置いても線が出ない盤面が壊れて見えないか」を実機で見た**——**見えなかった**。⚠️ **ミッションは `missions_available()` を一時的に倒して確認し、戻してある** |

---

## 5. 番人——**消したぶんをどう受け直すか**

⚠️ **番人を25本消して0本にしない。** ⚠️ **消えるのは「どう繋ぐか」の番人で、
「繋がらないこと」の番人は新しく要る。**

### 5.1 ⚠️ **起点はカタログの項目**（Role の総当たりではない・2026-08-14レビュー指摘）

⚠️ **守るべきは「全サービスの既定 variant を `place` / `place_in` しても辺が増えない」**である。
⚠️ **`Role` の総当たりは対象がずれている**——**Role は置けない**（置けるのは `ServiceRef`）。

| | |
|---|---|
| ⚠️ **サービス一覧はカタログから導く** | **名前を直書きしない**——**docs/46 §12.8 で `generated_edges_are_all_valid_connections` が「鳴らない番人」だった原因がこれ**（直書き配列に `elasticache` が入っていなかった） |
| ⚠️ **土台も全サービスが1つずつ居る盤面にする** | **同じ回に踏んだもう半分**——**土台に Cache が1台も居らず、変異が素通りした**。⚠️ **「繋がらない」を見る番人こそ、繋がりうる相手が盤面に居ないと鳴らない** |
| **既定 variant で足りる** | ⚠️ **全 variant を回す必要は無い**——**配線規則は `variant` を見ない**（`can_connect` はサービス単位）。**回すなら安いので回してよいが、根拠は「既定で足りる」** |

| 固定すること | ⚠️ わざと壊して落ちることを見る |
|---|---|
| ⚠️ **置いても辺が1本も増えない** | `place` / `place_in` が辺を張る実装へ戻す |
| ⚠️ **作者定義の初期配線は残る**（`initial.edges`） | 置いたときに初期構成の辺を消す |
| ⚠️ **手動配線は従来どおり通る**（`can_connect` の許す辺・リージョン・VPC・非巡回の4条件） | 各条件を1つずつ外す |
| ⚠️ **未接続の印が出る**（C2 を採った場合） | 印の条件を反転させる |
| ⚠️ **取り込みの配線は影響を受けない**（`iac_core::flow` 由来で、自動配線を通らない） | ——**性質の確認**。⚠️ **通っていたら設計が違う** |

⚠️ **`the_edges_that_can_actually_be_drawn_are_still_acyclic` は残す**——
**`can_connect` を残す以上、輪ができない保証も残る。**

---

## 6. ⚠️ Lambda → ElastiCache は**この SoW に混ぜない**

⚠️ **[docs/46 §13.3](46-next-service.md) の積み残し**（`(Role::Serverless, Role::Cache)` が
`can_connect` に無く、実物では繋がる）は**別段**とする。

### ⚠️ **順位11 の「後」に置く**

| 理由 | |
|---|---|
| **1** | ⚠️ **作業が1つ減る**——docs/46 §13.3 の4項目のうち **2（`auto_connections_for` の `Role::Serverless` の腕に `caches(false)` を足す）が丸ごと不要**になる |
| **2** | ⚠️ **消す予定のコードに手を入れずに済む** |
| **3** | ⚠️ **本体はシム側**（`can_connect` に1組足すことではなく、**キャッシュの容量を Compute と Serverless で共有する二相化**）で、**自動配線の有無と独立**している |

⚠️ **前に倒す理由があるとすれば「遊びとして先に欲しい」**——**そのときは順位を入れ替えてよい**が、
⚠️ **入れ替えるなら 2 の作業は捨てる前提で書くこと**（**消す予定のコードを直したと分かるように**）。

---

## 7. ⚠️ 未確認

- ⚠️ **`Mission` の構造体から `wiring` フィールドを消したとき、`assets/sandbox.ron` の
  `wiring: Auto` が無視されて読めるか**——**`deny_unknown_fields` は付いていない**ので
  読めるはずだが、⚠️ **RON の serde 実装で実際に確かめていない**。
  ⚠️ **段4 の最初に確かめ、駄目なら `sandbox.ron` の行を先に消す。**
- ⚠️ **実機でしか分からないもの**（docs/46 §13 で3件踏んだ）——
  **置いた直後に線が無い盤面が「壊れている」ように見えないか**は、**目で見るまで分からない。**
  ⚠️ **下の試行で①は見たが、②の「クリアまで」は通していない。**

---

## 8. ✅ 手作業量の試行（2026-08-14）——**§7 の「測っていない」を閉じる**

⚠️ **既存の `Wiring::Manual` を使い、コードを消す前に測った**——
**150行消してから「手間が重い」と気付くのがいちばん高くつく**ため。

### 8.1 やったこと（**一時的な変更3つ・すべて戻した**）

| 変えた場所 | 何のため | ⚠️ 落ちる番人 |
|---|---|---|
| `assets/sandbox.ron` の `wiring: Auto` → `Manual` | ①の確認 | — |
| `assets/missions/mission01.ron` に `wiring: Manual` を追加 | ②の計測 | `sim_core/tests/schema.rs::shipped_missions_validate_against_catalog`（**出荷ミッションは wiring 省略＝Auto**） |
| `content/mod.rs::missions_available()` を `true` へ | ⚠️ **ミッションが選べない**（2026-08-05 に無効化してある） | `game_app/tests/architecture.rs::the_gate_sends_you_to_the_title_while_missions_are_off` |

> ⚠️ **番人2本が「戻すときは同じコミットで直せ」と言っている**——
> **実験の痕跡が残らないようになっていた**（実際に機能した）。

### 8.2 ✅ 結果（**削除前**）

| | |
|---|---|
| **①サンドボックス** | ✅ **期待どおり**。⚠️ **未接続バッジ・左パネルの文言（`{n} unconnected building(s) — idle, but still billed`・`left_readonly.rs:141`）・手動配線がすべて成立** |
| **②ミッション01** | ✅ **問題なし**（利用者判断） |

### 8.3 ⚠️ **削除前の測り直しはしなかった**——その判断の根拠

**削除後**（段6）に測ることにした。理由:

| | |
|---|---|
| ⚠️ **本数はモードに依らない** | **ミッションを成立させるのに要る線の数は、ミッションの構造で決まる**——**`Manual` でも削除後でも同じ**。⚠️ **`Manual` で測れるのは「提案が出ている状態での判断の詰まり」だけ** |
| ⚠️ **提案は答えを見せてしまう** | **提案ありの値は、削除後より軽く出る**——**代理値としても質が悪い** |
| ⚠️ **窓は閉じない** | ⚠️ **`Wiring` は `b97e9f1f` に残っている**ので、**コミット後でも別ワークツリーから測り直せる**（`jj workspace add --revision b97e9f1f`）。**保険は git が持っている** |

> ⚠️ **「削除前に測らないと二度と測れない」は正しくなかった**（2026-08-14に訂正）——
> **測れなくなるのは作業ツリーだけで、履歴には残る。**

### 8.4 ✅ 段6 の結果（**削除後の実物**・2026-08-14）

**`missions_available()` を一時的に `true` へ倒して測った**（⚠️ **`Wiring` はもう無いので触ったのは1箇所だけ**・**戻し済み**）。

| | |
|---|---|
| **①サンドボックス** | ✅ **問題なし**——⚠️ **置いても線が1本も出ない**盤面が**「壊れている」ようには見えなかった**（**段6 の本題**）。未接続バッジ・手動配線・不正な向きの拒否も期待どおり |
| **②ミッション01** | ✅ **問題なし**（利用者判断） |

### 8.5 ⚠️ **この記録の限界**（後で読む人へ・**重要**）

⚠️ **削除前・削除後とも、数値は一度も取っていない**——
**引いた本数・判断で止まった回数・誤操作の回数を、どちらの試行でも記録していない。**
⚠️ **「問題なし」という利用者判断だけが根拠**である。

⚠️ **後で手作業が重いと分かったら、この判断に数値の裏付けが無いことを思い出すこと。**
**そのときは「まとめて繋ぐ」等を別 SoW に切る**——⚠️ **順位11 を巻き戻す必要は無い**。
**`can_connect` は残っているので、足すのは「操作」であって「規則」ではない。**

⚠️ **ミッションは通常 `missions_available() == false` で遊べない**（2026-08-05決定）ので、
**②を再現するには毎回フラグを倒す必要がある**——**気軽に測り直せる状態ではない**ことも、
**数値が残らなかった一因**である。

### 8.6 ✅ 判断

⚠️ **順位11 を進める**（段2〜5 実施済み・§9・§10）。⚠️ **A1 / B1 / C2 の3決定は据え置き。**

---

## 9. ✅ 変えた場所（2026-08-14・**段2〜5 を1単位で入れた**）

⚠️ **段は分けていない**——**分けると「モードは在るが空振り」の状態ができる**（§3-A）。

### 9.1 消したもの

| 場所 | 前 → 後 |
|---|---|
| `board/wiring.rs:181-311` | `auto_connections_for`（131行）→ **無し** |
| `board/wiring.rs:315-321` | `proposed_connections_for`（7行）→ **無し** |
| 同 `mod tests` | ⚠️ **`auto_connections_for` を呼ぶ番人12本と `m1_like()` → 無し**。**残したのは `can_connect` / `service_flow_rank` を見る5本** |
| `play/input/wiring.rs` | `PendingLinks` / `PointerTarget::Proposal` / `pending_at` / `prune_pending` / 候補の描画 / `dashed_line` → **無し**。⚠️ **`DASH` は残す**（囲いの枠が読む） |
| `play/mod.rs` | `init_resource::<PendingLinks>` / `prune_pending` の登録 / `BoardSelection.pending` → **無し** |
| `play/placement/mod.rs` | `PendingLinks` の引数3箇所・`pending.0 = author_place(…)` → **`author_place(…)`**（戻り値なし） |
| `play/ui/hud.rs` | `Selection.pending` と `wiring_summary` の引数 → **無し** |
| `play/ui/panels/left_readonly.rs:105-108` | `LINKS: auto` / `LINKS: manual` の行 → **無し**（⚠️ **代わりは作っていない**——手引きが既に在る） |
| `sim_core/src/mission.rs:15,350` | `Wiring` 列挙・`Mission.wiring` → **無し**（`lib.rs` の再輸出も） |
| `play/design/city.rs:50` ほか6箇所 | `CityGraph.wiring` → **無し** |
| `assets/sandbox.ron:20-21` | `wiring: Auto,` と直上のコメント → **無し** |

### 9.2 形が変わったもの

| 場所 | 前 → 後 |
|---|---|
| `board/ops.rs:32` | `BoardWrite::place_in(…) -> Vec<(NodeId, NodeId)>` → **`-> NodeId`** |
| `play/design/city.rs:193,204` | `CityGraph::place` / `place_in` も同じ。⚠️ **本体は「置くだけ」**（辺を張る分岐ごと消えた） |
| `iac/author.rs:141` | ⚠️ **`graph().nodes().last()` の推測を消した**（B1 の目的）——`place_in` の戻りをそのまま使う |
| `iac/author.rs:101` | `Placed::proposed_links` → **無し**（唯一の消費先 `placement.rs:894` も） |

⚠️ **`place_in` の `catalog` 引数は残した**——**もう読んでいない**（`let _ = catalog;`）が、
⚠️ **trait の形を「置く」から離さないため**である。**後で難しくすること**: **読んでいない引数が1つ在る**ので、
**次に触る人は「なぜ要るのか」を doc コメントから読むしかない**（書いてある）。

### 9.3 ⚠️ 消えた行数

⚠️ **`crates/` + `assets/sandbox.ron` で 826行削除・337行追加＝差引 489行減**。
⚠️ **`board/wiring.rs` は 727行 → 296行**（**番人まで含めて 431行減**——§2.1 の見込み「半分近く」どおり。
**足したモジュール doc の 17行を差し引くと、消えたのは約 448行**）。

### 9.4 ✅ **§7 の未確認は閉じた**（実測）

⚠️ **`Mission` から `wiring` フィールドを消した状態で、`wiring: Auto` を残したままの
`assets/sandbox.ron` を `Mission::from_ron` に通したところ、`Ok` で読めた**
（`id=sandbox`）。⚠️ **`deny_unknown_fields` が無いので serde が黙って捨てる**、の見込みどおり。
⚠️ **したがって順序の制約は無かった**——確かめた後で `sandbox.ron` の行を消した。

---

## 10. ✅ 振る舞いで固定した点（**わざと壊して落ちることを実測**）

⚠️ **番人を25本消して0本にしていない。** ⚠️ **消えたのは「どう繋ぐか」の番人で、
足したのは「繋がらないこと」の番人**である。

| 固定すること | 番人 | わざと壊したもの | 結果 |
|---|---|---|---|
| **置いても辺が1本も増えない** | `play::design::city::placing_any_service_in_the_catalog_adds_no_edge` | `place_in` が繋げる相手すべてへ張る | ✅ **落ちた**（`alb を置いたら辺が生えた`） |
| **作者定義の初期配線は残る** | `play::design::city::placing_never_removes_an_author_defined_edge` | 置いたときに既存の辺を全部切る | ✅ **落ちた** |
| **手で繋ぐ条件（向き）** | `play::design::city::a_hand_drawn_link_still_needs_every_condition` ほか | `connect` から `can_connect` を外す | ✅ **落ちた**（2本） |
| **手で繋ぐ条件（リージョン）** | 同上・`wiring_input::a_link_across_regions_…` | `connect` から `regions_allow_link` を外す | ✅ **落ちた**（3本） |
| **手で繋ぐ条件（VPC）** | `tests/subnet_move.rs::wiring::two_hosts_in_different_vpcs_…` | `link_action` から `vpc_allows_link` を外す | ✅ **落ちた** |
| **引ける辺に輪ができない** | `wiring_input::the_edges_that_can_actually_be_drawn_are_still_acyclic` | `can_connect` が `Cache → LB` を CDN 以外にも許す | ✅ **落ちた**（2本） |
| **未接続の印が出る** | `play::design::city::a_freshly_placed_building_is_marked_unconnected` | `is_unconnected` の判定を反転 | ✅ **落ちた** |
| **取り込みの配線は影響を受けない** | `tests/build.rs::importing_still_wires_the_board_even_though_placing_never_does` | `build_board` が `graph.connect` を呼ばない | ✅ **落ちた**（10本） |

### 10.1 ⚠️ **番人の起点をカタログから導かないと鳴らない**（docs/46 §12.8 を再現した）

⚠️ **同じ変異を、番人の起点だけ変えて2回測った**——**「鳴らない番人」が
どういう形で生まれるかを、推測ではなく実測で残す**ため。

| 変異 | 番人の起点 | 土台 | 結果 |
|---|---|---|---|
| **アプリ層キャッシュを置いたときだけ繋ぐ** | ⚠️ **カタログ**（`catalog.services`） | 全サービス1つずつ | ✅ **落ちた** |
| **同じ変異** | ⚠️ **直書きの配列**（`elasticache` 抜き） | 全サービス1つずつ | ❌ **素通りした** |
| **Compute を置いたとき既存のキャッシュを拾う** | カタログ | ⚠️ **全サービス1つずつ** | ✅ **落ちた** |
| **同じ変異** | カタログ | ⚠️ **m1 相当**（alb/ec2/rds・**Cache が居ない**） | ❌ **素通りした** |

⚠️ **半分ずつしか効かない**——**起点がカタログでも、土台に相手が居なければ鳴らない**。
⚠️ **「繋がらない」を見る番人は、繋がりうる相手が盤面に居て初めて番人になる。**

### 10.2 ⚠️ **非巡回だけは「わざと壊して落ちる」形にできなかった**（実測）

⚠️ **`CityGraph::connect` から `link_keeps_graph_acyclic` の呼び出しを消しても、
`-p game_app` の 887本が1本も落ちない。**

⚠️ **これは番人の不足ではなく、規則の性質**である:

- ⚠️ **`can_connect` が許す辺の集合はサービス単位で非巡回**
  （`the_edges_that_can_actually_be_drawn_are_still_acyclic` が固定している）
- ⚠️ **ノードの輪はサービスの閉路へ射影される**ので、**サービス側に閉路が無い限りノード側にも作れない**
- → ⚠️ **`connect` の非巡回検査は、いま到達しない安全網**

⚠️ **だから消してよい、ではない**——⚠️ **`can_connect` に辺を1組足した瞬間に到達しうる**
（**[docs/46 §13.3](46-next-service.md) の `Serverless → Cache` が実際の候補**）。
⚠️ **落ちる番人は上の acyclic の番人のほうで、そちらが本筋**である
（`board/wiring.rs` の doc にも同じことが書いてある）。

⚠️ **この経緯を残すのは、後で「呼ばれていないから消せる」と読まれないため**である。
