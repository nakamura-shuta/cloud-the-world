# docs/31 egui の赤枠 — 調査記録

**日付**: 2026-08-10
**状態**: ⚠️ **描いている関数は確定**（`warn_if_rect_changes_id`）。どのウィジェットかは調査中

---

## ⚠️ 0. 結論（2026-08-10・実機の見え方で確定）

⚠️ **赤枠を描いているのは `Context::check_for_id_clash` ではない。**
`egui-0.35.0/src/context.rs:4177` の **`warn_if_rect_changes_id`** である。

| 決め手 | |
|---|---|
| ⚠️ **字が1つも出ていない**（実機） | `check_for_id_clash` は**必ず枠と字を一緒に描く**（`rect_stroke` ＋ `debug_text`）。`warn_if_rect_changes_id` は ⚠️ **`rect_stroke` だけ** |
| 枠が**多数**出る | 該当ウィジェットごとに1つ `ClippedShape` を積む |
| ラベルにも枠が付く | 対象は `WidgetRects` 全体（押せない字も含む） |

```rust
log::warn!("Widget rect {rect:?} changed id between passes: prev ids: {…}, new ids: {…}");
out_shapes.push(ClippedShape {
    clip_rect: Rect::EVERYTHING,
    shape: epaint::Shape::rect_stroke(rect, 0, (2.0, Color32::RED), StrokeKind::Outside),
});
```

**警告の条件**（`context.rs:4219-4250`）——次を**すべて**満たしたとき:

1. **同じ矩形**が前 pass にも在った
2. ⚠️ **Id が1つも一致しない**
3. 前 pass の Id のうち**少なくとも1つが、この層から完全に消えた**
   （全部が別の場所に居るだけなら「ずれただけ」として黙る）
4. ⚠️ **前後で `parent_id` が一致するものが在る**
   （親ごと変わったなら「連鎖的なずれ」として黙る）

既定は `warn_if_rect_changes_id: cfg!(debug_assertions)`（`style.rs:1398`）＝ **dev で ON**。

### ⚠️ ログに出る

⚠️ **`log::warn!` を伴う。** `check_for_id_clash` と違い、**ログから Id が読める**。
録画は要らない。

```
RUST_LOG=warn cargo run -p game_app
```

### ⚠️ `hud.rs:185` のコメントは正しかった

> 幅を固定する: 可変だと pass 間で上部バーの座標が動き、
> eguiが「同じ矩形なのにIDが違う」と警告する

⚠️ **これは `warn_if_rect_changes_id` の説明として正確**である。
本文書の初版で「二重に誤り」と書いたのは**こちらの誤り**——
`check_for_id_clash` だと思い込んで読んでいた。

---

## ⚠️ 以下 §1〜§5 は「`check_for_id_clash` だと思っていた頃」の調査

⚠️ **前提が違うので、そのままは使えない。** ただし
**egui の Id の作られ方**（§4.5）は今も有効な事実なので残す。

---

## 0. 症状

ゲーム内で建物をクリックすると、⚠️ **一瞬だけ画面上部に赤い枠と赤い文字**が出る。
赤枠は**上部バーの各領域を囲うように**複数現れる。次のフレームには消える。

---

## 1. 何が描いているか（ソースで確認済み・推測ではない）

egui 0.35.0 の `Context::check_for_id_clash`
（`~/.cargo/registry/src/index.crates.io-*/egui-0.35.0/src/context.rs:1097`）。

```rust
pub fn check_for_id_clash(&self, id: Id, new_rect: Rect, what: &str) {
    let prev_rect = self.pass_state_mut(move |state| state.used_ids.insert(id, new_rect));
    if !self.options(|opt| opt.warn_on_id_clash) { return; }
    let Some(prev_rect) = prev_rect else { return };
    // 同じ場所なら黙る
    let is_same_rect = prev_rect.expand(0.1).contains_rect(new_rect)
        || new_rect.expand(0.1).contains_rect(prev_rect);
    if is_same_rect { return; }
    ...
    if prev_rect.min.distance(new_rect.min) < 4.0 {
        show_error(new_rect, format!("Double use of {what} ID {id_str}"));
    } else {
        show_error(prev_rect, format!("First use of {what} ID {id_str}"));
        show_error(new_rect,  format!("Second use of {what} ID {id_str}"));
    }
}
```

`show_error` は `painter.rect_stroke(widget_rect, …)` で**枠**を、
`painter.debug_text(…)` で**字**を描く。

---

## 2. ⚠️ 確定した事実（それぞれ根拠つき）

| # | 事実 | 根拠 |
|---|---|---|
| ① | ⚠️ **衝突は「同じ pass の中で同じ Id が2度」でしか起きない** | `used_ids` は `PassState::begin_pass` で `used_ids.clear()`（`egui-0.35.0/src/pass_state.rs:274`）。pass をまたぐと必ず空になる |
| ② | ⚠️ **矩形が違うときだけ赤くなる**。同じ矩形なら黙る | 上の `is_same_rect` |
| ③ | ⚠️ **ログには一切出ない**（描くだけ） | `check_for_id_clash` の全文に `log::` / `tracing::` が無い。`RUST_LOG` では捕まえられない |
| ④ | dev ビルドでは既定で ON | `warn_on_id_clash: cfg!(debug_assertions)`（`egui-0.35.0/src/memory/mod.rs:333`） |
| ⑤ | 呼び出し元は4つ | `Grid`(`grid.rs:103`) / widget(`context.rs:1212`) / **`Panel`**(`panel.rs:665`) / `ScrollArea`(`scroll_area.rs:735`)。`what` にどれかの名前が入る |
| ⑥ | ⚠️ **`hud::ui` はスケジュールに1回しか登録されていない** | `crates/game_app/src/play/mod.rs:161`（`EguiPrimaryContextPass`）。二重登録ではない |
| ⑦ | Panel の Id はすべて別 | `hud.rs:184` `left("mission")` / `674` `right("edge_inspector")` / `745` `right("inspector")` / `1039` `top("status")` |
| ⑧ | 幅はすべて固定済み | left `exact_size(320.0)` / 右2つとも `exact_size(360.0)` |
| ⑨ | 上部バーは既に区画を `push_id` で分けてある | `bar_missions` / `bar_primary` / `bar_speed` / `bar_clock` / `bar_abort` ＋ `fixed_width`（2026-08-03 の同種警告への対処） |

### ⚠️ 既存コメントの誤り（直すこと）

`hud.rs:185-186` の左パネルのコメントは

> 幅を固定する: 可変だと **pass 間で**上部バーの座標が動き、egui が「同じ矩形なのにIDが違う」と警告する

と書いているが、⚠️ **①より「pass 間」は誤り**。また警告の条件は「**同じIDで矩形が違う**」であって
「同じ矩形なのにIDが違う」ではない（**逆に書かれている**）。
このコメントを前提に調べると迷うので、直すか消すこと。

---

## 3. ⚠️ 実機での再現条件（ユーザー実測・2026-08-10）

| 操作 | 赤枠 |
|---|---|
| 建物（EC2）をクリックして**選択** | **出る** |
| 何もない地面をクリックして**選択解除** | **出る** |
| 配線（線）をクリックして **LINK インスペクタを開く** | ⚠️ **出ない** |
| 右パネルの **close** を押す | **出る** |

⚠️ **この非対称（線を選んでも出ない）が、いちばんの手がかり**である。

---

## 4. まだ分かっていないこと

- ⚠️ **どの Id が衝突しているのか**（`what` が Panel か widget かも未確認）
- ⚠️ **`hud::ui` の中のどこで2度使われるのか**

---

## 4.5 ⚠️ 反証済みの説（同じ道を2度歩かないこと）

### ⚠️ ①「同じラベルのボタンを繰り返し描くと衝突する」——**誤り**

`small_button("×")` をプロパティ行ごとに何個並べても衝突しない。

| 根拠 | |
|---|---|
| `Button` の Id | `let id = ui.next_auto_id();`（`egui-0.35.0/src/widgets/button.rs:325`） |
| その中身 | `Id::new(self.next_auto_id_salt)`（`ui.rs:889`） |
| 採番 | ⚠️ **ウィジェットごとに `+1`**（`ui.rs:1230-1231`） |

⚠️ **egui のボタンの Id はラベルから作られない。** ラベル由来の Id を持つのは
`CollapsingHeader` / `Window` など**明示 Id を取るもの**だけである。
この説に沿って `push_id` を足しても**赤枠は消えず、ノイズだけ増える**。

### ⚠️ ②「明示 Id の文字列が重複している」——**見つからなかった**

`hud.rs` の `push_id` / `id_salt` / `CollapsingHeader` / `Window` / `Panel` /
`ScrollArea` を全列挙したが、⚠️ **同じ値の重複は無い**。
上部バーの5区画も `bar_missions` / `bar_primary` / `bar_speed` / `bar_clock` /
`bar_abort` とすべて別。

- `ScrollArea::vertical()` の既定 Id は `ui.make_persistent_id("scroll_area")`
  ＝ ⚠️ **自動採番に混ぜる**ので、2箇所に在っても別 Id
- `field_id = ui.make_persistent_id(("iac_inline", …))`（`hud.rs:2337`）も同じく
  **自動採番由来**なので、行ごと・位置ごとに別
- `text_field(ui, field_id, …)` が2ブロックに在る（`2472/2475` と `2504/2509`）が、
  ⚠️ **`match` の別々の腕**で相互排他

### ⚠️ ③ したがって残るのは

明示 Id に重複が無く、自動 Id は**位置ごとに必ず別**である以上、
⚠️ **同じコード経路が1 pass に2度走らない限り、衝突は起こりえない**。
次はそこを疑うのが筋である（§5-2・§5-4）。

---

## 5. 次に調べるとよいこと（未検証の見立て）

⚠️ **以下はすべて推測**。コードで確かめてから直すこと。

1. **左パネルにもインスペクタ相当の節があるか。**
   `hud.rs:183` のコメントは左パネルを「パレット / メーター / **インスペクタ**」と書いている。
   もし選択中ノードの内容を**左と右の両方**で描いていて、かつ**同じ親 Ui の下**なら、
   同じラベル文字列から同じ Id ができて衝突する。
   ⚠️ egui の Id は「親 Ui の Id ＋ ラベル（または `id_salt`）」から作るので、
   **親が違えば衝突しない**。「本当に同じ親か」を見ること。

2. **`hud::ui` の途中で選択が変わる箇所。**
   `close` ボタンは `sel.node.0 = None` を**描画の最中に**書く。
   ⚠️ **上部バーは `hud.rs:1039` で最後に描かれる**ので、その手前で状態が変われば
   同じ pass の中で前半と後半が食い違う。

3. **同じ文字列の `Window` / `CollapsingHeader` / `ScrollArea` / `Grid` / `push_id` が
   2箇所以上に無いか**を全列挙する。

4. **描画順。** ⚠️ 上部バーを**左右のパネルより後**に描いているので、
   上部バーの矩形が「右パネルが在るか」に依存する。
   egui の標準は**上下のパネルを先**に描く並べ方である。
   ⚠️ **見た目が変わる**（上部バーが窓の全幅になる）ので、直すなら見た目の判断も要る。

---

## 6. 調べ方の注意

- ⚠️ **`RUST_LOG` では出ない**（事実③）。画面の赤い文字を読むしかない
- ⚠️ **`Context::pass_state` は非公開**なので、`used_ids` をコードから覗けない
  （このセッションで診断を書こうとして詰まり、そのコードは消した）
- 赤い字は `First use of {what} ID {id}` / `Second use of {what} ID {id}` の形。
  ⚠️ **この字が読めれば `what` と Id が一発で分かる**ので、
  **画面録画で1フレームを止めて読む**のが最短だと思われる
- 一時的に `warn_on_id_clash` を切れば赤枠は消えるが、⚠️ **それは対処ではない**。
  egui は「ウィジェットを取り違えるかもしれない」と言っているので、
  放置すると**入力欄の中身が別の行に出る**類の不具合になりうる

---

## 7. 対象ファイル

- `crates/game_app/src/play/ui/hud.rs`（約1300行。Panel 4つはすべてここ）
- `crates/game_app/src/play/mod.rs:158-168`（`EguiPrimaryContextPass` の登録）
