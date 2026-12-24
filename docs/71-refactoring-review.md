# 71. 全体レビューを受けたリファクタリング計画（SoW）

> 作成: 2026-12-18。状態: **全40行 完了**（S0〜S2: 2026-12-18、S3〜S8: 2026-12-21、S9・R3-3・R3-2: 2026-12-22。R3-2 は §5.6 の例外を含めて閉じた）。docs/70 段B は 2026-12-24 に完了した（docs/70 §6.4）。
>
> 出典: 2026-12-18 の外部レビュー（Codex による全体調査）。レビュー時点のテストは **2,339件成功・Clippy警告なし・fmt成功**。
> ⚠️ **以下の問題は、既存テストでは見つかっていない**。
>
> 関連: [14 §1](14-feature-backlog.md)（実行順の正本）／[23](23-repository-maintenance.md)（保守方針。本書で一部を改訂）／
> [62](62-known-issues.md)（未解決の不具合）／[70](70-deployment-export.md)（中断して再開する作業）／[07 §5](07-detailed-spec.md)（変更回数の仕様）

## 1. 決定（2026-12-18 利用者決定）

| 論点 | 決定 |
|---|---|
| 実施順 | **進行中の差分を区切る → P1・P2 を直す（S1・S2）→ docs/70 段B を完了 → 構造の改善（S3〜S9）** |
| 文字列で検査する番人 | **置き換えてから外す**。同じ契約を見る振る舞いテストを先に足し、**わざと壊して鳴ることを確かめてから**、文字列の番人を外す（§5）。開発規約 の「番人の規律」に、この例外を追記する |
| `tick()` 分割・HUD 分離・`play/` 再編 | **今回やる**。[docs/23 §4.2](23-repository-maintenance.md) の「着手条件」と「`sim` は全面分割しない」を本書で改訂する。⚠️ **計算順序と浮動小数点の演算順は変えない** |
| docs の整理 | **[docs/23 §3.3](23-repository-maintenance.md) を実行する**（`docs/history/`・凍結した記録（公開しない））。レビューが提案したフォルダ構成（`architecture/` など）は採らない。番号とリンクを保つため |

📝 docs/23 を改訂する理由: 以前は「行数や一般論だけを理由に分割しない」としていた。しかし巨大関数とテストのソース依存が、
**レビューで見つかった不具合（未保存判定の漏れ・採点の漏れ）を検出しにくくしている**。これは docs/23 §1 の着手基準1（実際の不具合）にあたる。

## 2. 指摘の照合結果

レビューの各指摘を、2026-12-18 にコードと突き合わせた。**「確認済み」はコード上で事実を確かめたもの**、「未確認」は照合していないもの。

| ID | 優先 | 指摘 | 照合 | 根拠 |
|---|---|---|---|---|
| F1 | P1 | セーブ読み込みで、`NotFound` 以外のエラーも初回起動として扱う | ✅ 確認済み | `save.rs` の `read_to_string` が `Err(_) => SaveData::default()` |
| F2 | P1 | 保存先へ直接書き込む（書き込みが途中で止まると原本が壊れる） | ✅ 確認済み | `save.rs` `save_when_changed`・`sandbox_save.rs` `write_to_disk`・`play/export_ui.rs` `export_to_path` がいずれも `std::fs::write` |
| F3 | P1 | 退避先が固定の `.ron.bak` で、前回の退避を上書きする | ✅ 確認済み | `save.rs` が `with_extension("ron.bak")` へ `rename` する |
| F4 | P1 | 書き出しを止める判定が、実際の書き出し処理に無い | ✅ 確認済み | `blocks_export` は `export_ui.rs` の画面側判定（252行付近）にだけある。`export_to_path` は見ていない |
| F5 | P1 | 初回保存前の未保存判定から、倍率と需要が漏れる | ✅ 確認済み | `save_ui.rs` `is_entry_state` に `scale`・`demand` の条件が無い（保存済みとの比較 `track_unsaved` では見ている） |
| F6 | P2 | ドラッグ中、同じ `Transform` を2つの系統が書く | ✅ 確認済み → **R2-1 で解決**（試験で再現: 見た目の系統が先に走ると、建物がカーソルの位置に描かれた） | `placement.rs` `drag_and_select` と `city.rs` `refresh_node_appearance`（`grab_lift`・未コミット差分）。順序の指定は未確認 |
| F7 | P2 | カメラのパンにズーム倍率が掛かっていない | ✅ 確認済み → **R2-2 で解決**（試験で再現: 1.4倍で 100px 動かすとカメラが 100 動いた。正しくは約71） | `main.rs` は `scale: 1.0 / BOARD_ZOOM`。`camera_pan.rs` は画面上の移動量をそのままワールド座標へ足す |
| F8 | P2 | インスタンスタイプを変えても変更回数が増えない | ✅ 確認済み → **R2-3 で解決** | `change_count += 1` があるのは `city.rs` の追加・削除などだけ。`apply_edits`・`apply_sim_override` には無い。docs/07 §5 は含めると定める |
| F9 | P2 | M3 のテストが変更回数を直接 `1` として渡し、操作から採点までを通していない | ✅ 確認済み → **R2-3 で解決**（経路を通す試験を `game_app` に足し、`sim_core` 側は閾値の試験として理由を書いた） | `sim/mod.rs` のテストが `evaluate(..., 1)`・`change_count = 2/3` を直接渡す |
| F10 | P2 | `Mission::can_tune` が本番から呼ばれていない | ✅ 確認済み → **R2-4 で解決**（使う側に決定。2026-12-18） | 呼び出しは `sim/mod.rs` のテストだけ |
| F11 | P2 | `hud::ui` が `ResMut` を取るので、描画だけのフレームでも変更扱いになる | **事実**（2026-12-21・R4-0 で実測。§6.1）→ **R4-1 で解決**（`hud::ui` のほかに5系統も同じだった） | R4-1 |
| F12 | P2 | `rebuild_edges` が盤面の変更のたびに配線をすべて作り直す | ✅ 確認済み | `flow.rs` は `city.is_changed()` のとき全数を despawn する |
| F13 | P2 | `track_unsaved` が毎フレーム `capture_now` を呼ぶ | ✅ 確認済み | `save_ui.rs` `track_unsaved` |
| F14 | — | `Simulation::tick()` が約1,740行 | ✅ 確認済み | 532行目から 1,743 行（R0-2） |
| F15 | — | `hud::ui` が約1,200行 | ✅ 確認済み | 139行目から 1,203 行（R0-2） |
| F16 | P3 | テスト専用になった公開関数（`Speed::multiplier`・`apply_pan`・`SimRes::new_for_test`・`iam_ref_of`・`permission_badge`） | ✅ 確認済み（2026-12-21） | 5つとも本番から呼ばれていなかった。`permission_badge` を消すと `worst_level` も本番から呼ばれなくなった。**R8-1 で6つとも消した**（S8 の計画（公開しない）） |
| F17 | P3 | 重複（ショートカット判定3つ・文字幅の推定2つ・`SimEdit` の二重 match） | ✅ 確認済み（2026-12-21） | ショートカットは判定の関数（`opens_the_*`）まで3つ同じだった。文字幅の2つは係数だけ違い、どちらも試験だけが使う。`SimEdit` の二重 match は S6 で解消済み。**R8-2 で1本ずつにした** |
| F18 | P3 | 設定画面の BGM・SE・英語は未実装のまま保存される | ✅ 確認済み（2026-12-21） | 3つとも画面に注記つきで出て、保存される（`screens/settings.rs`）。**R8-3 で利用者が「このまま出す」と決めた** |
| F19 | — | `tests/architecture/` が 9,069 行あり、ソースを文字列で検査するものが多い | ✅ 行数を確認 | **R3-1 で分類した**（§5.3。194本: 残す31・置き換える159・外す4） |
| F20 | P3 | コメントが `src/` の約31%。経緯・日付・過去の不具合が混ざる | 割合は確認済み（中身は未確認） | `//` で始まる行が 21,514 / 69,190 行＝31.1%（R0-2） |
| F21 | P3 | docs/22 に「ミッションは無効」という前提が残る（現在の `missions_available()` は `true`） | 未確認 | — |

## 3. 実施順とタスク

各段の**詳細な実装計画**（テストコード・手順・コマンド）は、**その段に着手するときに**
段ごとの実装計画として別に作る（公開しない）。後の段のコードは前の段で変わるので、ここでは先に書かない。

### S0. 準備（コードの挙動は変えない）

| ID | タスク | 完了条件 |
|---|---|---|
| ✅ R0-1 | **進行中の差分を区切る**——docs/70 段B（`deploy_export.rs` ほか）と `city.rs` の `grab_lift` を、それぞれ区切りのよいところでコミットする | `jj st` に今回の作業以外の差分が無い。⚠️ `grab_lift` を含める場合は、F6 が未解決だとコミットメッセージに書く |
| ✅ R0-2 | **基準値を測って本書 §6 に記録する** | テスト件数・`tests/architecture` の行数と本数・各巨大関数の行数・コメント率 |

### S1. データと書き出しの安全性（P1）

| ID | タスク | 完了条件 |
|---|---|---|
| ✅ R1-1 | **読み込みエラーを区別する**——`NotFound` だけを初回起動とし、それ以外のエラーは警告を出して**自動保存を止める**（`save.rs`。`sandbox_save.rs` の読み込みも同じ観点で確認） | 権限エラーを起こすテストで、既存ファイルが書き換わらない |
| ✅ R1-2 | **原子的な書き込みを共通化する**——同じディレクトリの一時ファイルへ書き、同期してから `rename` で置き換える関数を1つ作り、F2 の3か所から使う | 書き込み中の失敗を模したテストで原本が残る。3か所が同じ関数を通る |
| ✅ R1-2b | **置き換えで権限を緩めない**（2026-12-18 追加・Codex 指摘）——一時ファイルを作る時点から元の権限以下にし、書く前に元の権限へそろえる（macOS・Linux）。元のファイルが無ければ既定の権限 | `0600` のファイルを置き換えると、書いている最中の一時ファイルも置き換えた後も `0600` |
| ✅ R1-3 | **退避で上書きしない**——退避先の名前に時刻を入れるか、世代を回す（どちらにするかは詳細計画で決める） | 2回続けて退避しても、1回目の退避ファイルが残る |
| ✅ R1-4 | **書き出しを止める判定を1つにまとめる**——画面のボタンと `export_to_path` が同じ判定関数を通る | 省略値を含む状態で `export_to_path` を **CFn・CDK の両方**で直接呼び、拒否される |
| ✅ R1-5 | **未保存判定を「入場時の状態との比較」に変える**——`is_entry_state` の手書き条件をやめる | 空のサンドボックスで倍率だけ・需要だけを変えると、それぞれ未保存になる |

### S2. 操作と採点の不具合（P2）

| ID | タスク | 完了条件 |
|---|---|---|
| ✅ R2-1 | **ドラッグ中の `Transform` を書く系統を1つにする**——`placement` はドラッグ状態だけを更新し、表示位置は `city` が決める | 本物の `World`・`Schedule` を回す試験で、ドラッグ中の位置がフレームをまたいで揺れない。実機で確認する |
| ✅ R2-2 | **パンの移動量をズームに合わせる**——表示範囲とウィンドウの比で、画面上の移動量をワールド座標へ変換する | 倍率 1.4 で 100px 動かすと、掴んだ点が指に付いてくる（テストと実機の両方で確認） |
| ✅ R2-3 | **インスタンスタイプの変更を変更回数に数える**——docs/07 §5 の4種（追加・削除・タイプ変更・SG の門の開閉）にそろえる | **操作から `evaluate` までを通す**試験で、タイプを変えると数が増える。F9 のテストもこの経路へ書き換える |
| ✅ R2-4 | **`Mission::can_tune` を使うか廃止するか決める** | ⚠️ **利用者の判断が要る**。決めた側を実装し、docs/07 に反映する |

**→ ここで docs/70 段B に戻って完了させる**（[docs/14 §1](14-feature-backlog.md)）。

### S3. 文字列で検査する番人の棚卸し（S4〜S7 の前提）

| ID | タスク | 完了条件 |
|---|---|---|
| ✅ R3-1 | **`tests/architecture/*.rs` の全番人を分類する**——「残す」「振る舞いテストへ置き換える」「外す」の3つ（§5 の基準で） | 分類表を本書 §5.2 に置く。各番人がどの契約を守っているかを1行で書く |
| R3-2 | **置き換えは、その領域を触る段の直前に行う**（S4〜S7 の各段の最初の手順） | 各段で、触るファイルを文字列で見ている番人がすべて置き換え済み（✅ 2026-12-22 閉じた。S4〜S6 は置き換えた（66本）。S7 は利用者の決定で、番人の読むパスだけ直した——§5.6 の例外。S7 で残った番人は、その処理に手を入れるときに置き換える） |
| R3-3 | **「残す」番人の見逃しを直す**（2026-12-20 利用者決定・S4 の進行は止めない）。見つかっているもの: `no_production_system_takes_the_raw_design_state` が `ResMut<crate::play::city::CityGraph>` のような完全なパスの書き方を見逃す（R3-2 まとまり B で発見）。`only_apply_command_sets_the_phase`（R3-2 まとまり G で新設）が、値を変数に入れてから書く `next.set(x)` と、`use … Phase as P` の別名を見逃す（2026-12-21 利用者指示で記録。直し方の候補: `ResMut<NextState<Phase>>` を受ける系統を `phase_keys`・`hud::ui` に限る境界を足す）（✅ 2026-12-22・9件を直した。計画は R3-3 の計画（公開しない）。完全なパス・別名・変数経由・表に無い系統を見る番人を3本積み、切り出しの誤り6件を番人の中で直した。新しい番人が `input::wiring::cut_selected_edge` の門の抜けを捕まえ、登録に `not(egui_wants_any_keyboard_input)` を足した——欄に字を打っている間の BackSpace で選んだ線が切れていたはず（実機は未確認）。`element_schema` の試験は CloudFront の行を引き違えて、一度も確かめずに通っていた） | 完全なパスで書いても鳴る。**`ProjectWrite` を受けていない系統（引数の衝突が起きない系統）に足しても鳴る**ことを、わざと壊して確かめる。整備中に別の見逃しが見つかれば、ここへ足す |

📝 一括で置き換えず、段ごとに行う理由: 置き換え先の振る舞いテストは、リファクタリング後の形で書くほうが無駄が少ない。

### S4. Bevy の変更検知と毎フレームの処理

| ID | タスク | 完了条件 |
|---|---|---|
| R4-0 | **先に測る**——ノードが N 個あるときのフレーム時間と、描画だけのフレームで `CityGraph` などが変更扱いになるかを調べる | 測った値を §6 に記録する。F11 の照合も行う |
| R4-1 | **`hud::ui` を読み取り専用にする**——可変参照は、操作を確定するときだけ取る | 描画だけのフレームでは `is_changed()` が偽になる試験 |
| R4-2 | **配線の作り直しの条件を分ける**——配線の変更と外観の変更を別にし、リージョンや表示位置の変更も条件に含める | 外観だけを変えても配線を作り直さない。位置を変えたときは作り直す |
| R4-3 | **`track_unsaved` を変更があったときだけ動かす** | R4-1 の後で、変更の無いフレームでは `capture_now` を呼ばない |

### S5. `Simulation::tick()` の分割

| ID | タスク | 完了条件 |
|---|---|---|
| R5-0 | **先に挙動を固定する試験を置く**——全ミッションと代表的なサンドボックスについて、N tick 分の `TickReport` をビット単位で比べる（浮動小数点はビット列で比べる） | 分割前に緑になる。⚠️ ゴールデン不変を合格条件にはしない。分割中の安全網として使う |
| R5-1 | **段をまたぐ変数を2つにまとめる**——読むだけの入力（`TickInputs`）と、積み上げる値（`TickAcc`）。関数はまだ切り出さない | R5-0 が緑 |
| R5-2 | 0) ジョブのコストを切り出す | 1段＝1コミット。各コミットで R5-0 が緑 |
| R5-3 | 1) Cache 層・1b) 残る段への注入を切り出す | 同上 |
| R5-4 | 2) Storage 直配信・2c) 配る・2d) 配り先へ渡すを切り出す | 同上 |
| R5-5 | ① 収集・②合算・③受付・④配り戻しを切り出す | 同上 |
| R5-6 | 3) LB 層 → ワーカー → DB/Queue を切り出す（670行。中で分ける） | 同上 |
| R5-7 | 4) Elastic 更新・5) Queue ドレイン・5b) 発火した Serverless を切り出す | 同上 |
| R5-8 | 6) コスト・7) 集計を切り出す | 同上。`tick()` を読めば処理順が分かる |
| R5-9 | **段ごとのファイルへ分ける**（`sim/tick.rs` ほか） | R5-0 が緑 |
| R5-n | **docs/23 §4.2 の `sim_core::sim` の行と結論を改訂する** | 改訂した理由として本書へのリンクを残す |

### S6. HUD から操作の確定処理を外す

| ID | タスク | 完了条件 |
|---|---|---|
| R6-1 | **HUD は操作要求を出すだけにする**——確定処理は既存の `ProjectCommand`・`ProjectWrite` の経路へ移す | `hud::ui` が設計状態を直接変更しない。⚠️ 開発規約 の「状態は持ち主を1つ」を守る |
| R6-2 | **`SimEdit` の二重 match をやめる** | 1回の match で処理が完結する |

### S7. `play/` のディレクトリ再編

| ID | タスク | 完了条件 |
|---|---|---|
| R7-1 | **新旧の対応表を作る**——レビュー §5 の構成案を出発点にし、1ファイルずつ移動先を決める（✅ 2026-12-21・対応表は S7 の計画 §1（公開しない） に置いた。手順と同じ所に置き、2か所に写さないため） | 対応表を本書に置く。名前から責務が分かりにくいもの（`iac/project.rs`・`play/project.rs`・`iac/flow.rs`・`play/flow.rs`・`play/city.rs`）の新しい名前を含む |
| R7-2〜 | **領域ごとに移動する**（1領域＝1コミット。移動と挙動の変更を同じコミットに混ぜない）（✅ 2026-12-21・R7-2〜R7-10 の9コミット。`play/` 直下は `mod.rs` と8つのディレクトリ（`design`・`diagnostics`・`input`・`placement`・`project`・`rendering`・`simulation`・`ui`）になった。中身は S7 の計画（公開しない） の R7-2〜R7-10） | 各コミットで検査を通す。docs とコメント中のパスを同じコミットで更新する |

### S8. デッドコードと重複

| ID | タスク | 完了条件 |
|---|---|---|
| R8-1 | F16 の各関数について、削除・テストへの移動・`#[cfg(test)]` 化を決めて実施する（✅ 2026-12-21・6つとも消し、試験は本物の経路か試験の補助で同じことを見る形にした） | 本番から参照されない `pub` 関数が残らない（開発中の `export_deployment` は除く） |
| R8-2 | ショートカット判定と文字幅の推定を共通化する（✅ 2026-12-21・`input::controls::command_shortcut` と `ui::theme::wide_guess` の1本ずつ） | 重複が1つになる |
| R8-3 | 設定画面の未実装項目を一時的に隠すかを決める（✅ 2026-12-21・利用者決定:「このまま出す」。注記つきの表示を続け、コードは変えない） | ⚠️ **利用者の判断が要る**。隠す場合も保存形式の互換性は保つ |

### S9. コメントとドキュメント

| ID | タスク | 完了条件 |
|---|---|---|
| R9-1 | **[docs/23 §2.3](23-repository-maintenance.md) のコメント棚卸しを実行する**（承認済み・未着手のもの）（✅ 2026-12-22・`src/`・試験・`tools` のコメントを 34,397 → 24,162 行。挙動は変えない。コメント以外が変わっていないことを道具で照合した。度合いは R9-1a で利用者が承認） | docs/23 §2.3 の条件どおり。経緯は SoW へ、制約と理由はコードに残す |
| R9-2 | **[docs/23 §3.3](23-repository-maintenance.md) の文書整理を実行する**（✅ 2026-12-21・完了した SoW と調査記録38本を `docs/history/` へ。直下は32本。文書の番人を2本積んだ） | docs/23 §3.4 の完了条件 |
| R9-3 | F21 など、現在の実装と食い違う記述を直す（✅ 2026-12-22・F21 と docs/03・59・62 を直した。コメントの食い違いは R9-1 の中で約300か所直した。挙動を変える疑いは直さず S9 の計画 §5（公開しない） に記録） | 見つけた食い違いをすべて直す |

## 4. 共通の作法

- 検証は Skill `rust-build-test` に従う。**範囲を絞り、1本ずつ直接実行する**。
- **1タスク＝1コミット**。コミットの手順は 開発規約 に従う（`jj st` → describe → `jj new`）。
- 不具合を直すタスク（S1・S2）は、**先に失敗するテストを書いてから**直す。
- 構造を変えるタスク（S4〜S7）では、**挙動を変えるコミットと形を変えるコミットを分ける**。
- 各タスクの報告に、**契約・未保証・実機手順**の3点を書く。
- 進捗は、§3 の表の行数（**40行**。2026-12-18 に R1-2b、2026-12-20 に R3-3 を追加、2026-12-21 に R5-1〜 を R5-1〜R5-9 の9行に分けた）を分母にした％で報告する。R7-2〜 は9コミットに分けて行ったが、表では1行のまま数える（分け方は S7 の計画に置いた。分母は40のまま）。

## 5. 番人を置き換える手順

### 5.1 基準

| 分類 | 対象 | 扱い |
|---|---|---|
| **残す** | クレート間の依存方向・秘密情報の保護・保存と復元・CFn の往復・シムの決定性・登録漏れ・Bevy の引数衝突 | そのまま残す |
| **置き換える** | 特定の変数名や文字列の有無・特定のファイルに処理があること・UI の内部実装 | 下の手順で振る舞いテストへ |
| **外す** | 守っている契約を1行で書けないもの | 外す理由を分類表に書く |

### 5.2 手順（1本ずつ）

1. その番人が守っている**契約を1行で書く**
2. 同じ契約を見る**振る舞いテスト**を書く（本物の `World`・`Schedule` を回す結合テストを優先する）
3. 実装を**わざと壊し、新しいテストが鳴ることを確かめる**。鳴らなければ 2 に戻る
4. 古い文字列の番人を外す。3 の結果をコミットメッセージに書く

⛔ 新しいテストが鳴ることを確かめずに、古い番人を外さない。

分類表: §5.3（R3-1）。

### 5.3 分類表（R3-1・2026-12-18）

`crates/game_app/tests/architecture/` の `#[test]` 全数を、§5.1 の基準で分けた。各ファイルの `#[test]` の数と行数を照合済み。
「触る段」は、その番人が読むファイルを各段が触るかで付けた（その段の最初に置き換える対象）。「迷い」は判断の根拠や、検査の弱さ（**空振り**＝契約が破れても通る）の記録。

| ファイル | 本数 | 残す | 置き換える | 外す |
|---|---:|---:|---:|---:|
| `content.rs` | 4 | 0 | 4 | 0 |
| `helpers.rs` | 13 | 13 | 0 | 0 |
| `layers.rs` | 9 | 6 | 1 | 2 |
| `simulation.rs` | 16 | 1 | 15 | 0 |
| `project.rs` | 45 | 4 | 41 | 0 |
| `ui.rs` | 107 | 8 | 97 | 2 |
| **合計** | **194** | **32** | **158** | **4** |

迷いの記録があるもの: 131本。

**確かめた空振り**（前からある。置き換えの際に振る舞いの試験で塞ぐ）:

- `ui.rs:740` `a_button_is_never_pushed_out_of_the_panel_by_a_greedy_text_field`——`read_dir` が再帰せず、`play/panels/` 配下を見ていない——✅ **実際に見逃していた**: 左パネルの絞り込みの解除ボタン（`play/panels/left_input.rs`）がパネルの外へ押し出されていた。まとまり E の置き換えで見つけて直した（2026-12-21）
- `ui.rs:1934` `every_system_that_reads_keys_yields_to_the_text_field`——「キーを読むシステムを数える」が、番人自身の表の2つの名前を数えているだけ
- `ui.rs:153` `the_diagnostics_go_through_the_same_path_as_the_search`——`ncode.contains("false,")` で、`node.rs` のどこかに `false,` があれば通る——✅ まとまり F4 で置き換え済み（2026-12-21）。インスペクタの診断に「この建物へ行く」を出すと落ちる試験にした（`can_go` を `true` にする変異で確かめた）
- `project.rs:323` `the_restore_and_the_hud_go_through_the_same_projection`——HUD 側の検査が `play/project.rs` を読んでいる。`play/save_ui.rs` と表示している対象も実際は `play/project.rs`

**分類に対する決定**（2026-12-18 利用者）:

1. **登録と実行順**を見る番人（`play/mod.rs` を文字列で読むもの）は、依存グラフで見る試験（R2-1 の `is_ordered_before`）へ置き換える
2. **状態の書き込み境界**を守る5本は**残す**——`project.rs` の `only_the_project_module_authors_the_document`・`no_production_system_takes_the_raw_design_state`・`the_design_changing_calls_stay_inside_the_project_module`・`every_mutation_api_is_reached_from_a_real_caller` と、`simulation.rs` の `production_code_builds_a_simulation_only_through_the_plan`（表では「置き換える」から「残す」へ改めた）。全ソースを走査するので、ファイルを移しても空振りしにくい
3. **画面の中身**を見る番人は、egui を画面なしで回す共通の試験の土台を1つ作り、描かれた字・ボタンが押せるか・押した結果を見る試験へ置き換える
4. **フォントの字の欠落**を見る番人（`ui.rs:2758`・`ui.rs:2853`）は、同等の検査があると確かめられるまで残す
5. 置き換えは小さな単位で進め、そのたびに既存の契約が失われていないことを確かめる（§5.2 の手順）

<details><summary>全194本の表</summary>

| ファイル:行 | 番人 | 守っている契約 | 方法 | 分類 | 置き換え先の案 | 触る段 | 迷い |
|---|---|---|---|---|---|---|---|
| `content.rs:22` | `missions_are_entered_through_one_gate` | MissionSelect への遷移は可否判定（content::enter_missions）を必ず通る | 文字列 | 置き換える | タイトルの MISSIONS とプレイ中の < MISSIONS の両方を本物の World で押し、遷移先が enter_missions の判定どおりになることを確かめる | - | missions_available は const fn で実行時に閉じた状態を作れないため、閉じた側の振る舞いは試験から観測できない。置き換えには判定を注入できる形が要る |
| `content.rs:58` | `the_gate_matches_what_the_docs_say_about_missions` | ミッションの可否（いまは開いている）が docs/14 項目13 の記述と一致し、無効時はタイトルへ返す | 混合 | 置き換える | missions_available()==true の値検査はそのまま残し、文字列部分（GameState::Title の有無）は enter_missions を実行して遷移先（開=MissionSelect／閉=Title）を確かめる単体テストへ | - | 主目的は docs との同期を強制する仕掛け（運用上のトリップワイヤ）で振る舞いの契約ではない。GameState::Title の検査はファイルのどこかに在れば通る弱い字面 |
| `content.rs:77` | `the_mission_head_reads_the_ron_not_the_source` | ミッションの見出しと説明は RON の title/brief から出し、id で文言を分岐しない（足したミッションが空にならない） | 文字列 | 置き換える | 全ミッションの RON を読み、mission_head が描く（または文言を返す純関数が返す）見出し・説明が各ミッションの title/brief と一致することを確かめる | S6,S7 | 固定1200文字で本体を切っている（helpers.rs 冒頭で禁じた形）。egui 描画関数なので文言を返す純関数へ切り出す必要がある |
| `content.rs:117` | `the_work_is_named_in_one_place` | 作品名の綴りは game_app::TITLE の1か所だけで、旧題が残っていない | 文字列 | 置き換える | 窓の題を組む箇所とタイトル画面の文言が crate::TITLE と一致することを単体テストで確かめる。旧題の不在検査は改称が定着したので外す | - | 旧題の不在は字面でしか見られず振る舞い化できない。経路非依存で安価なので残す判断もありうる |
| `helpers.rs:446` | `the_function_body_stops_at_the_closing_brace` | （道具）function_body は対象の関数の閉じ括弧で止まり、次の関数まで読まない | 実行時 | 残す | - | - | - |
| `helpers.rs:454` | `the_function_body_handles_nested_braces` | （道具）function_body は入れ子の括弧で打ち切らず、本体全体を取る | 実行時 | 残す | - | - | - |
| `helpers.rs:468` | `a_comment_that_mentions_the_function_is_not_taken` | （道具）function_body はコメント中の fn 記述（偽の本体）を拾わず本物を取る | 実行時 | 残す | - | - | - |
| `helpers.rs:483` | `a_commented_out_impl_is_not_taken` | （道具）impl_body はコメントアウトされた impl を拾わず本物を取る | 実行時 | 残す | - | - | - |
| `helpers.rs:493` | `a_function_with_a_lifetime_is_found` | （道具）function_body はライフタイム付きの関数（fn foo<'a>）を見つける | 実行時 | 残す | - | - | - |
| `helpers.rs:501` | `a_generic_function_is_found` | （道具）function_body はジェネリック関数（fn foo<T>）を見つける | 実行時 | 残す | - | - | - |
| `helpers.rs:508` | `a_longer_name_is_not_taken_for_a_shorter_one` | （道具）function_body は前方一致する長い名前（foobar）を短い名前（foo）として拾わない | 実行時 | 残す | - | - | - |
| `helpers.rs:519` | `a_generic_impl_is_found` | （道具）impl_body は impl<T> Trait for Foo<T> を見つける | 実行時 | 残す | - | - | - |
| `helpers.rs:526` | `an_inherent_generic_impl_is_found` | （道具）impl_body は trait 無しのジェネリック実装 impl<T> Foo<T> を見つける | 実行時 | 残す | - | - | - |
| `helpers.rs:535` | `a_missing_function_is_none_not_empty` | （道具）function_body は対象が無ければ空文字ではなく None を返す（呼び手が見失いを検知できる） | 実行時 | 残す | - | - | - |
| `helpers.rs:541` | `the_impl_body_takes_both_forms` | （道具）impl_body は impl Foo と impl Trait for Foo の両方を取る | 実行時 | 残す | - | - | - |
| `helpers.rs:554` | `the_code_only_drops_comment_lines` | （道具）code_only は // で始まるコメント行を落としコードは残す | 実行時 | 残す | - | - | - |
| `helpers.rs:572` | `the_cut_falls_at_the_test_module_not_at_the_first_marker` | （道具）test_mod_at は関数に付いた #[cfg(test)] では切らず試験モジュールの開始で切り、無ければ末尾を返す | 実行時 | 残す | - | - | - |
| `layers.rs:20` | `required_modules_exist` | docs/03 §5 で定めたモジュール（main/lib/content/play/save・プレイ層・画面）のファイルが在る | 文字列 | 外す | ファイルの存在そのものが対象で守る振る舞いが無い（モジュールが消えればコンパイルや他テストが落ちる）。S7 の再編で確実に壊れる | S4,S6,S7,S8 | 実際に壊れるのは S7（移動・改名）。docs/03 §5 の構成を固定する意図を残すなら S7 後の構成で docs と同時に書き直す選択肢もある |
| `layers.rs:58` | `deferred_modules_are_not_created_yet` | Phase Dβ まではトップレベルに garden/ export/ モジュールを作らない | 文字列 | 外す | 計画上の約束で振る舞いの契約ではない。書き出しは既に iac/export.rs に在り、約束の実質（使われない器を先に作らない）は失われている | - | Phase Dβ の現状は未確認。安価で経路非依存なので残す判断もありうる |
| `layers.rs:68` | `no_duplicated_sources_of_truth` | assets と sim_core の正本はリポジトリに1つだけで、game_app のクレート内に複製しない | 文字列 | 残す | - | - | ソース本文は読まずファイル配置を見る静的検査（method は文字列としたが厳密にはファイルシステム） |
| `layers.rs:109` | `iac_core_does_not_leak_into_sim_core` | sim_core は iac_core に依存しない（逆向きは許す）。iac_core は serde_json を本体の依存に持たない | 文字列 | 残す | - | - | Cargo.toml の [dependencies] を読む。クレート間の依存方向そのもの |
| `layers.rs:143` | `the_board_layer_reads_neither_iac_nor_play` | board 層は iac・play・Bevy/egui を読まない（一方向の境界） | 文字列 | 残す | - | - | モジュール間の依存方向。S7 で play モジュールが改名されると crate::play の字面が空振りしうる |
| `layers.rs:183` | `the_board_design_state_carries_no_way_of_showing_it` | 盤面の設計状態（CityGraph）は保存される4つだけを持ち、見せ方（shown/display）を持たない（Reset が UI 状態を巻き込まない） | 文字列 | 置き換える | 試験内で CityGraph を全フィールド列挙の分解束縛で受けて（フィールド追加でコンパイルエラー）、保存→復元の往復で CityGraph が一致し Reset 後も BoardProjection の表示状態が保たれることを結合テストで確かめる | S7 | 契約は残す類（保存と復元）だが字面依存（play/city.rs のパスと pub struct CityGraph { の字面を固定） |
| `layers.rs:218` | `the_iac_layer_does_not_read_what_the_screen_is_showing` | iac 層は画面の射影（いま何を映しているか）を読まない | 文字列 | 残す | - | S7 | 層の依存方向として残す類。ただし型名・メソッド名（BoardProjection/display_pos/is_shown）の字面で見るので改名で空振りしうる。S7 で iac/project.rs・iac/flow.rs が iac/ の外へ出ると対象から外れる |
| `layers.rs:237` | `the_iac_layer_does_not_reach_into_play` | iac 層は play 層を読まない | 文字列 | 残す | - | S7 | 層の依存方向。crate::play:: の字面のみで見るので use crate::play; や S7 での play 改名は捕まえない |
| `layers.rs:264` | `every_guard_resolves_its_own_path` | 番人はファイルパスを helper（crate_src/repo_root）で解き、作業ディレクトリに依存して誤った赤を出さない | 文字列 | 残す | - | - | 番人自身の作法を守るメタ番人。番人がすべて置き換わった時点で一緒に外す |
| `simulation.rs:27` | `game_layer_does_not_reimplement_sim_rules` | ゲーム層は容量・料金・ヒット率をsim_coreの外で再計算しない（数値ルールの正はsim_core） | 文字列 | 置き換える | 代表的な盤面（ALB+EC2+ElastiCache等）でHUD/インスペクタが表示に使う容量・料金・ヒット率の値を取り出し、sim_coreの同じAPIの出力と一致することを単体テストで確かめる | - | doc自身が「完全な検出は不可能」と認める演算子の字面ヒューリスティック（capacity_rps * 等4パターン）。振る舞い化しても網羅にならないので外す案もある |
| `simulation.rs:58` | `the_pause_sync_is_one_system_over_one_front_window` | 窓（設定・ファイル）を開いている間はシムを一時停止し、窓を切り替えて閉じても開く前のポーズ状態へ正しく戻る。窓表示中は盤面入力が遮断される | 文字列 | 置き換える | 本物のApp/Scheduleで、シム走行中に設定窓→ファイル窓へ切り替えて閉じ、pausedが開く前の値へ戻ること・窓表示中に配置入力を送っても盤面が変わらないことを確かめる | S7,S8 | 登録漏れ・二重登録（同期システムが1本）の部分は残す類だが字面依存（関数名・登録パス・引数の字面を固定） |
| `simulation.rs:111` | `the_simulation_override_goes_through_one_reprojection` | シム上書きの設定と解除は同じ1つの入口を通り、必ず正本→盤面の射影と取り込みと同じ配置経路を経る。描画関数は正本・盤面・上書きを直接書き換えない | 文字列 | 置き換える | World上で上書きの設定→解除を操作し、盤面のvariantと対応表が正本から射影し直した結果と一致し、その後の保存と併合取り込みが通ることを確かめる（tests/sim_inputs.rs の撤去後保存テストを設定・解除の両方へ広げる）。描画側は関数シグネチャが&mutを受けない形で型に守らせる | S4,S6,S7 | 7項目を1本に詰めており字面依存が強い（apply_change(の個数・関数名・forbidden語の列挙）。描画側の「受け取らない」は型で守る方が確実；✅ 置き換え済み（2026-12-21・まとまり D2）→ `hud_apply::an_override_retypes_the_building_but_not_the_document_and_clears_back`（インスペクタの「想定の型」で選ぶと盤面の型だけが変わり正本は変わらない・「導出に戻す」で戻る）と `an_override_brings_a_building_and_withdraws_it_and_the_board_still_saves`（建物にならない型に上書きで建物が出て、解除で盤面・対応表から降り、離したフレームで選択も外れ、その後も保存できる）。診断の行の窓は F3 の試験が見る。**書き込みの境界**（宣言を書く・消すのは `apply_change` の中だけ、その中の `.set_variant(` は宣言の1回だけ）は番人 `only_the_override_entry_writes_the_declarations` に切り出した。入口を呼ぶのが Mutation API だけであることは既存の `only_the_project_module_authors_the_document` が見る（重ねない）。描く側が書かないことは引数の型（`&CapacityView`・`&mut Vec<SimEdit>` だけ）が守る。`build_board` の再利用は振る舞いでは見分けられない実装の選び方なので、条項として外した |
| `simulation.rs:230` | `the_simulation_edits_are_applied_after_the_panels_are_drawn` | SIMULATIONの設定はパネル・窓を描き終えてから適用し、同じフレームに決まった操作は1件も捨てずに全部適用する | 文字列 | 置き換える | 同じフレームに2件のSimEdit（候補選択とrps欄の確定）を積んだ状態でHUDのシステムを1回回し、両方が盤面・上書きへ反映されることを確かめる | S4,S6,S7 | 「描き終えてから」は文字列の位置比較で、振る舞いでは観測しにくい（描画中の&mut借用はコンパイラが拒む面もある）。全件適用の部分は振る舞いで確かめられる；✅ 置き換え済み（2026-12-21・まとまり D4）→ 同じフレームの全件は `hud_apply::two_simulation_edits_decided_in_one_frame_both_apply`（トークン量を打ってから「想定の型」の候補を押すと、候補とトークン量の2件が同じフレームに決まり、両方が当たる）。「描き終えてから当てる」は型が守る——インスペクタも `override_window` も上書き・盤面を書ける引数を受けず、`&mut Vec<SimEdit>` に積むだけ |
| `simulation.rs:274` | `the_entrance_reaches_the_running_simulation` | 入口のトラフィック・トークン量の確定は盤面と走行中のシムの両方へ届く | 文字列 | 置き換える | World上でシム走行中にSetTraffic/SetTokensを適用し、次のtickでシム内部の注入量とBedrockの料金が変わることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり D3）→ `hud_apply::the_entrance_set_while_paused_reaches_the_running_simulation`（一時停止中に「想定の入口」で 77 rps を「入口にする」と、盤面と走行中のシムの両方に入る）と `the_tokens_set_while_paused_reach_the_running_simulation`（Bedrock の「1回あたりのトークン量」を「決定」すると両方に入る）。HUD の当て方の字面（`sync_sim_graph(` を本体に持つ）は見ない |
| `simulation.rs:313` | `the_demand_curve_adds_the_entrances_from_the_same_definition` | 需要カーブの合計はシムと同じ定義（sim_core::injected_total）で作り、画面独自の数え方を持たない | 文字列 | 置き換える | 入口を複数持つ盤面で、需要カーブに渡す系列のピークと合計がsim_core::injected_totalと一致することを純関数（curve_rps/curve_peak）経由の単体テストで確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F5）→ `hud_load::the_demand_curve_draws_what_the_simulation_counts`（入口を持てる建物と持てない建物に量を置き、「+ 入口」の字が `sim_core::injected_total` と一致し、左パネルの棒48本の高さが `curve_rps`/`curve_peak` の答えと一致する。ミッションでは倍率を掛けない）。土台に塗りの矩形を読む `filled_rects` を足した |
| `simulation.rs:347` | `the_export_never_reads_the_simulation_inputs` | CFn書き出しはシム上書き・トラフィック等のシム入力を読まず、ユーザーが書いていない値をテンプレートに生やさない（上書きは正本の器の外にある） | 文字列 | 置き換える | tests/sim_overrides.rs の値側テストを広げ、上書き・トラフィック・トークン量を全種類設定した状態と未設定状態で書き出し結果がバイト一致することを確かめる | S7 | 契約は残す類（CFnの往復）だが字面依存（"traffic" "overrides" 等の語の不在と IaCState の定義位置を固定）。値側テストは既に在る |
| `simulation.rs:383` | `the_restore_projects_the_reserved_concurrency_onto_the_board` | 読み込み（復元）でも正本→盤面の射影を通し、予約並行実行数とその報告（reservations）を作り直す | 文字列 | 置き換える | ReservedConcurrentExecutions: 0 を取り込んだ状態で保存→読み込みし、盤面の予約とiac.reservationsが保存前と一致することを結合テストで確かめる | S6,S7 | 契約は残す類（保存と復元）だが字面依存（apply_load の位置と次の pub fn までで本体を切る） |
| `simulation.rs:400` | `the_run_stops_on_a_configuration_problem` | 予約合計がアカウント枠を超えるなどの構成エラーではtickを進めず、止まった理由を画面に出す | 文字列 | 置き換える | 予約合計が枠を超える盤面で走行のシステムを回し、シム時刻が進まずconfig_problemsが空でないことを確かめる（画面側は config_problems を描く節の単体テスト） | S7,S8 | - |
| `simulation.rs:426` | `the_unit_projection_runs_on_every_path_from_the_source_to_the_board` | 正本→盤面のすべての経路（編集・復元・取り込み）で台数（MinSize/MaxSize）の射影を通す | 文字列 | 置き換える | MinSize/MaxSizeを持つテンプレートを取り込んだ直後・編集後・保存→復元後のそれぞれで盤面の台数が正本と一致することを確かめる | S7 | 取り込み経路はCFnの往復に近く残す類とも読めるが字面依存（関数末尾を "\n}\n" で切る・ファイルパス固定） |
| `simulation.rs:454` | `the_entrance_is_decided_by_the_service_before_the_role` | 入口になれるかはRoleではなくサービスの宣言（accepts_traffic）で決まる | 文字列 | 置き換える | traffic_support を直接呼ぶ単体テストで、Role::Cacheだが入口でないサービス（アプリ層キャッシュ）は入口にならず、入口のキャッシュ（CloudFront）は入口になることを確かめる | S6,S7 | - |
| `simulation.rs:488` | `the_demand_stage_never_selects_by_the_cache_role` | シムの段1は需要の入口をRole::Cacheではなくサービスの宣言（edge_cache）で選び、アプリ層キャッシュが需要を横取りしない | 文字列 | 置き換える | sim_core のテストで CloudFront のみの盤面と CloudFront+アプリ層ElastiCache の盤面を同条件でtickし、CloudFrontが受ける需要が同じであることを確かめる | S5 | 変数名 let caches: Vec<&NodeInfo> を固定しており S5 の tick() 分割でほぼ確実に壊れる。S5 の前に置き換えるのが望ましい；✅ 外した（2026-12-21・S5 のファイル分割の前）——既存の振る舞いの試験で足りた: 段1を `Role::Cache` で選ぶと `traffic::a_cache_with_no_database_behind_it_costs_nothing_and_shows_no_load` ほかが、入口を1つも選ばないと `traffic::only_a_cdn_replaces_the_flow_into_the_load_balancer` ほかが落ちる（2通り壊して確かめた）。新しい試験は足していない |
| `simulation.rs:526` | `production_code_builds_a_simulation_only_through_the_plan` | 本番コードはSimulationをSimulationPlan経由でしか生成しない（Session生成はsim_core内の1か所・添字でジョブを解くSimulation::newは本番で使わない） | 文字列 | 残す（決定2） | 振る舞いテストではなく可視性で強制する案: Simulation::with_inputs を pub(crate) にし、Simulation::new を試験用 feature の背後へ置いてコンパイラに守らせる | - | 残す候補でもある（全クレートを歩き経路非依存・字面は呼び出し名のみで堅い）。置き換え先が振る舞いテストではなく型（可視性）になる点が基準と合わない。Simulation::new の呼び出しが試験側に109箇所あり feature 化のコストは要確認 |
| `simulation.rs:646` | `the_watcher_does_not_join_the_capacity` | 見張るもの（Role::Observability）はシムの処理能力・要求の流れに乗らない | 文字列 | 置き換える | sim_core/tests/watcher.rs の an_unconnected_watcher_changes_nothing を広げ、見張るものを接続した盤面でも各ノードの処理能力・流量・料金（見張るもの自体を除く）が置かない場合と一致することを確かめる | S5 | doc は「網羅matchが無いので語の不在で守る」と意図的に字面を選んでいる。振る舞いテストは既に1本在るが接続済みの場合を見ているか未確認 |
| `simulation.rs:676` | `the_watcher_events_are_pushed_in_one_place` | 監視の出来事は遷移1回につき1つで、積む持ち主はtickの入口（advance_one_tick→update_watchers）の1か所だけ | 文字列 | 置き換える | World上で見張るもの付きの盤面を通常再生と時間スキップの両方で閾値を跨がせ、遷移1回につき pending_events がちょうど1件増えることを確かめる | S7,S8 | 「持ち主が1つ」は構造の契約で、振る舞いテストは増殖しない結果しか見られない（開発規約 の状態の持ち主1つの規律）。enum等で表せない形にできるなら型の方が良い |
| `simulation.rs:729` | `the_watcher_never_writes_the_board` | 監視（遷移の検出・見張るものの解決・右パネル）は盤面の設計状態を書き換えない | 文字列 | 置き換える | 見張るもの付き盤面で監視の遷移を起こし右パネルの節も描画して、前後で CityGraph（保存される4つ）が一致し change_count が増えないことを確かめる | S6,S7,S8 | - |
| `project.rs:42` | `the_play_state_reset_is_registered_on_entering_the_game` | InGame 入場時に掃除の入口 enter_sandbox が1本だけ登録され、その中の3処理や旧処理をスケジュールから直接呼ばない | 文字列 | 置き換える | 本物の PlayPlugin を載せた App（system_params.rs の play_update_schedule と同じ組み方）で前回の選択・正本・窓を残して InGame へ入り、すべて消えていることを確かめる（play_state_reset.rs は自前登録なので本番の登録漏れを見ていない） | S7,S8 | 契約は残す類（登録漏れ）だが字面依存。OnEnter から OnExit までの文字範囲を切る方式 |
| `project.rs:88` | `the_sandbox_is_not_saved_or_restored_automatically` | InGame の入退場で黙って保存・復元しない（読み書きは SAVE/LOAD を押したときだけ） | 文字列 | 置き換える | 本物の PlayPlugin で保存先を一時ディレクトリにし、盤面を変えて InGame を出入りする→ファイルが書かれず、再入場で前回の盤面が戻らないことを確かめる | S7,S8 | 契約は残す類（保存と復元）だが旧関数名6個の禁止リストという字面依存。新しい名前の自動保存は素通りする |
| `project.rs:134` | `the_sandbox_save_goes_through_capture` | 保存は capture を通って may-secret を平文で残さず、前回省いた記録を引き継ぎ、保存する中身と未保存判定が同じ組み立てを通る | 文字列 | 置き換える | run_save と track_unsaved を本物の World で回し、may-secret 値を含む状態を保存→ファイルに平文が無い・2回目の保存でも omitted が残る・保存直後に未保存表示が立たないことを確かめる（capture 単体は sandbox_save.rs が既に見ている） | S4,S7 | 契約は残す類（秘密の保護・保存）だが字面依存（&iac.omitted, という引数の書き方まで固定）。置き換えが入るまで外さないこと；✅ 置き換え済み（2026-12-20）→ `sandbox_save::pressed::a_pressed_save_is_filtered_carries_the_omissions_and_becomes_the_saved_point` |
| `project.rs:174` | `the_omissions_are_cleared_only_when_replacing` | 取り込みで省いた記録を消すのは置き換え（Replace）のときだけで、足す（Merge）では残す | 文字列 | 置き換える | 既存の play_state_reset.rs の merging_keeps_the_earlier_omissions / replacing_clears_the_earlier_omissions が本番の project::apply_import で同じ契約を見ている。枝の外へ clear を出す変異で鳴ることを確かめてから外す | S6,S7 | - |
| `project.rs:198` | `the_import_projects_the_reserved_concurrency_onto_the_board` | 取り込んだ予約並行実行数が盤面のノードへ射影される | 文字列 | 置き換える | ReservedConcurrentExecutions を持つテンプレートを本番の取り込み（iac::build の build_board）に通し、盤面ノードの上限に値が載ることを確かめる（concurrency_projection.rs に既にあれば対応づけて外す） | - | 既存の concurrency_projection.rs が取り込み経路を通しているかは未確認 |
| `project.rs:219` | `the_undecidable_variants_come_from_one_producer` | バリアント未解決の診断は作り手1本から出て取り込み直後と編集後で同じことを言い、取り込みは盤面のバリアントを当て直さない（計画を無視しない） | 文字列 | 置き換える | 同じテンプレートで取り込み直後と apply_document_to_board 後の VariantUndecidable 診断が一致すること、および計画と食い違う binding で ExistingBindingDiffersFromPlan が出ることを確かめる | S7 | 番人の doc は『件数が同じなら実行時テストは通る』と単一作り手を字面で守る意図を明記。置き換えると同値性しか見られず、重複実装そのものは検出できない |
| `project.rs:270` | `the_effective_variant_is_decided_in_one_place` | 実効バリアント（上書き ?? 導出）の決定は1か所で、配置の判断と当て直しが同じ答えを出す（上書きで置けるようになる） | 文字列 | 置き換える | 導出では Unplaced の型（InstanceType: p4d.24xlarge 等）に上書きを当てたテンプレートを build_board と apply_variants の両方に通し、建物が出て variant が上書き値であることを確かめる | S7 | doc は『たまたま同じ答えの入力を選べる』ので字面で守ると明記。振る舞いでは境界ケースの入力選びに依存する |
| `project.rs:323` | `the_restore_and_the_hud_go_through_the_same_projection` | セーブの復元と HUD の編集確定が同じ射影（バリアントと予約上限の両方）を通り、盤面のバリアントを直に書かない | 文字列 | 置き換える | 正本と食い違う古い variant を持つセーブを apply_load に通し、盤面の variant と予約上限が正本の導出に揃うこと。apply_edits 後も同じ射影結果になることを確かめる | S4,S6,S7 | 契約は残す類（保存と復元）だが字面依存。さらに不具合の疑い: 変数 load は project_src() なのに『play/save_ui.rs』と表示して検査しており save_ui.rs は見ていない。HUD 側の検査も project_src().contains(entry) で復元側と同一になり実質空振り；✅ 置き換え済み（2026-12-20）→ `sandbox_save::pressed::loading_projects_the_document_and_restores_the_serial_and_the_curve`・`play::project::type_change_count_tests::an_edited_reservation_reaches_the_board_through_the_same_projection`・`changing_the_instance_type_in_the_template_counts_once` |
| `project.rs:360` | `the_serial_is_saved_and_restored` | 論理ID の採番状態を保存・復元し、出入りで ID を再利用しない | 文字列 | 置き換える | 資源を置いて保存→apply_load で読み込み→新たに置いた資源の論理ID が保存前の ID と重複しないことを確かめる | S4,S6,S7 | 契約は残す類（保存と復元）だが字面依存（iac.allocator = restored.allocator という代入文まで固定）；✅ 置き換え済み（2026-12-20）→ `sandbox_save::pressed::loading_projects_the_document_and_restores_the_serial_and_the_curve` |
| `project.rs:384` | `the_initial_design_is_built_as_a_value_before_it_is_placed` | 入場の初期設計は InitialDesign が値として組み、enter_sandbox は Reset Command へ渡すだけで、本番で初期設計を組む道は1本 | 文字列 | 置き換える | 本物の PlayPlugin で入場し、World の設計4状態が同じ入力で InitialDesign::resolve した値と等しいことを確かめる | S4,S5,S6,S7,S8 | 『どこで組み立てるか』は振る舞いに現れない設計規約。置き換えると Coordinator 内で同じ値を組み直す形は検出できない（外す候補でもある）；✅ 置き換え済み（2026-12-20）→ `play_state_reset::entering_the_game_replaces_all_four_pieces_of_the_design`・`a_second_entry_seeds_the_same_network` ほか入場の試験。「Reset を組むのは入場だけ」は番人 `only_the_entry_builds_a_reset` へ残した |
| `project.rs:464` | `the_design_is_replaced_only_through_the_reset_command` | 設計4状態を丸ごと置き換えるのは Reset だけで4つとも同時に置き換え、Reset を組むのは入場だけで旧経路は無い | 文字列 | 置き換える | 既存の play_state_reset.rs の entering_the_game_replaces_all_four_pieces_of_the_design が4状態の置き換えを見ている。加えて Reset 後の IaCState が新しい欄も既定値になることを確かめる | S4,S5,S6,S7,S8 | 『Reset を組む場所は入場だけ』『..default() で書く』は振る舞いに出ない部分で、置き換えると落ちる；✅ 置き換え済み（2026-12-20）→ 上の試験・`entering_the_game_drops_the_rest_of_the_imported_state`。**境界の部分は番人 `only_the_entry_builds_a_reset`（残す）へ切り出した** |
| `project.rs:560` | `every_board_replacement_drops_the_selection` | 取り込み・復旧・読み込みで盤面を置き換えたら選択を落とす（振り直された NodeId を前の選択が指さない） | 文字列 | 置き換える | run_import / run_recover / run_load を本物のシステムとして World に登録し、選択を持った状態で実行→SelectedNode 等が空になることを確かめる | S4,S7 | doc は『挙動の試験が自作の擬似システムになる』ため字面にしたと書く。本物の run_* を回す結合テストなら解消する。play_state_reset.rs の replacing_the_board_by_import_also_drops_the_selection が本物の run_import を通すかは未確認；✅ 置き換え済み（2026-12-20）→ `play_state_reset::board_replacement::*`（本番の `run_import`・`run_recover`・`run_load` を回す） |
| `project.rs:587` | `the_import_paths_write_the_design_only_through_a_command` | 盤面を置き換える3系統は設計を直に可変で受けず、ProjectWrite 越しに project::apply（Command）でのみ書く | 文字列 | 置き換える | run_import 等を本物の World で回した結果が、同じ入力で project::apply(Import) を直接当てた結果と一致することを確かめる。生の ResMut を受けない部分は no_production_system_takes_the_raw_design_state と重複 | S4,S7 | ProjectWrite も同じ資源を ResMut で持つため、アクセス集合（実行時）でも生の受け取りと区別できない。引数の禁止は no_production_system_takes_the_raw_design_state と重複しているので外せる可能性がある；✅ 置き換え済み（2026-12-20）→ 残す番人 `no_production_system_takes_the_raw_design_state`・`system_params::the_play_systems_do_not_conflict`（引数の衝突）と、上の3系統の試験（盤面が置き換わる） |
| `project.rs:637` | `placement_authors_the_document_through_one_entry` | 配置と撤去は盤面と正本の両方を作る/消す入口を通り、盤面だけ置く道や採番の直接呼び出しを持たない | 文字列 | 置き換える | 本物の配置システムを World で回して建物を置く→盤面ノードに binding と正本資源が対応し、撤去後は正本からも消えて capture が通ることを確かめる | S7 | -；**撤去の条項だけ外した**（2026-12-20・まとまり C）→ `placement::…::a_right_click_*`。残りの条項は従来どおり |
| `project.rs:679` | `there_is_no_way_to_place_without_authoring` | 建物を置くと置き場所（サンドボックス/ミッション）によらず必ず正本に主リソースが作られる | 文字列 | 置き換える | サンドボックスとミッションの両方の設計で iac::author::place を呼び、どちらも正本に主リソースと binding ができることを確かめる | S7 | enum Authoring の復活禁止は型の形の規約で、振る舞いでは『分岐が作れる状態』までは見えない |
| `project.rs:724` | `the_hud_demolishes_through_the_same_entry_as_the_board` | インスペクタの撤去は盤面クリックと同じ入口を通って正本と対応表からも消し、インスペクタを描き終えてから当てる | 文字列 | 置き換える | S6 で切り出す『インスペクタの意図を当てる関数』に demolish 意図を渡し、盤面・対応表・正本から消えて capture が通ることを確かめる（author.rs の the_state_after_a_removal_can_still_be_saved と組み合わせる） | S4,S6,S7 | 『描き終えてから当てる』（同じフレームの後続パネルが変更後を読まない）は、egui を回さない限り振る舞いでは見えない；⚠️ **暫定で宛先を書き換えた**（2026-12-20・利用者決定）——`project::apply_remove(` → `confirm_ui::request_removal(`。理由と予定は §5.5；✅ 置き換え済み（2026-12-21・まとまり D1）→ `hud_apply::the_remove_button_asks_then_removes_the_building_and_its_resource`（インスペクタの「取り外す」で、正本を持つ建物は確認が出て、そのあいだ盤面にも正本にも残る。「取り外す」で盤面・正本・対応表から消え、選択も外れる）と `cancelling_the_remove_keeps_everything`。HUD が訊かずに `project::apply_remove` で消すように壊すと鳴る。「描き終えてから消す」はインスペクタが `&CityGraph` しか受けない型が守る（§5.5 の暫定は閉じた） |
| `project.rs:767` | `the_subnet_move_does_not_open_a_second_way_into_the_document` | 囲いをまたぐ移動で配置側と確認窓は正本を直接書かず、確認の答えは既存の編集経路へ流れる | 文字列 | 置き換える | 移動確認を出した状態で World を回し、答えるまで正本が変わらず、Move の答えで初めて正本が変わることを確かめる（a_move_awaiting_confirmation_writes_nothing_to_the_design の置き換えと統合できる） | S4,S6,S7 | doc は『入口は hud.rs の1本』と書くが、いまの入口は project::apply_move（project.rs）で doc が古い；✅ 置き換え済み（2026-12-20）→ `subnet_move::settle::only_yes_moves_the_building_and_the_template_changes_through_the_edit_path`（答えを当てる処理を `subnet_move_ui::settle` へ出し、本番の関数を試す） |
| `project.rs:800` | `the_confirmation_is_checked_again_when_it_is_accepted` | 移動確認で『はい』を押した時点で同じ判定（subnet_move::decide）をやり直し、成り立たなければ書かずに理由を出す | 文字列 | 置き換える | 確認窓を出した後に盤面を変え（行き先の Subnet を消す等）、Move を答えて回す→正本と pos が不変で notice が出ることを確かめる | S4,S6,S7 | hud::ui を egui なしで駆動できないため、S6 の操作適用の分離が前提；✅ 置き換え済み（2026-12-20）→ `subnet_move::settle::yes_after_the_board_changed_writes_nothing_and_says_why`（S6 を待たず、答えの処理だけ先に `hud::ui` から出した） |
| `project.rs:851` | `what_cannot_be_undone_asks_first` | 建物の撤去と遊びからの離脱は必ず確認の判断を通り判断した枝の中でだけ実行され、確認窓は前提が崩れたら失効する | 文字列 | 置き換える | 盤面の右クリック撤去を World へ送る→確認窓が出て資源は残る、Yes で消える。未保存で離脱→確認が出る。confirm_ui::expire が本物の PlayPlugin のスケジュールに載っていることをシステム名で見る | S4,S6,S7,S8 | 手前700/600文字を遡って枝を探す固定幅の方式で、腕が伸びると素通りしうる；✅ 置き換え済み（2026-12-20）→ `confirm::*`（`request_removal`・`settle_remove`・`request_leave`・`settle_leave`）・`placement::…::a_right_click_*`（本物の `place_or_remove`）・`confirm_ui::tests::the_removal_question_expires_when_its_building_is_gone`・`system_params::every_confirmation_has_its_expiry_watch_registered` |
| `project.rs:917` | `placing_a_database_in_a_vpc_reaches_the_template` | RDS を VPC 帯へ置くと既存/新規の Group を選べ、正本に付属リソース（DBSubnetGroup）が書かれ、Group はノードに結ばれない（共有できる） | 文字列 | 置き換える | 帯へ RDS を落とし NewGroup で答える→正本に DBSubnetGroup と参照ができ binding は DBInstance だけ。同じ Group で2台目が置け、1台目の撤去で Group が残ることを確かめる | S7 | 『画面側で型名を並べない』『AZ_NOT_CHECKED を出す』は規約・表示の字面で振る舞いテストには移しにくい |
| `project.rs:974` | `nothing_is_placed_while_the_clock_runs` | 走行中は建物を置けず理由を出すが、建物の選択は押した瞬間で行える | 文字列 | 置き換える | 走行中の Phase で空きマスへのクリック入力を注入→設計不変で RUNNING_CANNOT_PLACE の報せが出る。建物上のクリック→SelectedNode が Some になることを確かめる | S7 | doc 自身が『let _ = author_place; は捕まらない』と字面の限界を記録している |
| `project.rs:1051` | `a_move_awaiting_confirmation_writes_nothing_to_the_design` | 確認待ちの移動は設計（pos と正本）を書かず、取消・失効に戻す処理を持たず、囲いの枠は確定位置で描く | 文字列 | 置き換える | 枠を跨いで建物を落とし確認中にする→CityGraph.pos と正本が不変で pending_move だけ変わり、enclosure_view::current が確定位置を返す。取消・失効の後も不変であることを確かめる | S4,S5,S6,S7,S8 | pos.insert( を書いてよいファイルの許可表（本番全体走査）は字面依存。from_cell という変数名の禁止は名前依存；✅ 置き換え済み（2026-12-20）→ `subnet_move::settle::*`・`enclosure_view::tests::the_frame_of_the_moving_building_stays_too`・`an_empty_frame_does_not_dodge_the_provisional_drop`（既存の枠の試験は、囲いの外の建物を動かすので仮位置を混ぜても鳴らなかった）。`pos` を書く場所は残す番人 `the_design_changing_calls_stay_inside_the_project_module` が見る |
| `project.rs:1133` | `a_subnet_drop_uses_the_shape_of_the_write_target` | 複数 Subnet を取る型を Subnet 枠へ落とすと書き先の形で分けて窓を開き（直接書かない）、拒否プレビューも同じ判断をする | 文字列 | 置き換える | awsvpc の ECS サービスを Subnet 枠へ落とす→place_into 窓が開き正本は不変。同じマスで拒否プレビューが拒否の顔にならないことを確かめる | S7 | -；◐ 予告の条項だけ外した（2026-12-23・docs/72 順2）→ `drop_forecast::clicking_does_what_the_forecast_said`（play_ui）。予告側・本番側の片方だけ書き先の形を見なくする変異2つで鳴る。窓の組み立てが1か所であることは残す |
| `project.rs:1191` | `the_demand_region_is_applied_through_one_entry` | リクエスト元の地域は1つの入口から画面状態・次のシムの Mission・走行中の Simulation の3か所すべてへ届く | 文字列 | 置き換える | 走行中の Simulation を持つ World で地域を変える操作（apply_demand_region）を通し、3か所すべての値が変わることを確かめる | S4,S6,S7,S8 | 入口の外で書かない部分（play/ 全体の走査）は振る舞いでは見えない。// 行の除外も行頭判定だけ；✅ 置き換え済み（2026-12-21・まとまり D3）→ 3つへ届くことは `hud_apply::the_demand_region_reaches_all_three_places`（一時停止中に左パネルのリクエスト元を選び直すと、`SandboxSetup`・`MissionRes`・走行中の `Simulation` の3つが変わる）。入口の外で書かないこと（前半）は**書き込みの境界**として番人 `only_the_project_writes_the_demand_region` に切り出した（`game_app` の中の `demand_region` への代入と `set_demand_region(` は `play/project.rs` だけ） |
| `project.rs:1244` | `the_read_only_sections_take_nothing_mutable` | 左パネルの読むだけの節は描き先の ui 以外を可変で受けず、正本・保存に触れない | 文字列 | 置き換える | egui::Context::default() で節を1フレーム描画し、渡した設計状態の写しと描画後が等しいことを確かめる | S6,S7 | & 引数なら型が既に書き換えを防ぐので、振る舞いテストでは『&mut を受けない』自体は見えない。外す候補でもある |
| `project.rs:1282` | `the_property_edit_widgets_touch_only_the_editing_session_and_the_intent_box` | プロパティ編集の部品は打ちかけの編集セッションと EditAction の箱だけを触り、正本・盤面・シムに手を伸ばさない | 文字列 | 置き換える | egui::Context で iac_property_row を描画しキー入力を注入→EditAction が積まれ、正本（IaCDocument）と盤面は不変であることを確かめる | S6,S7 | - |
| `project.rs:1327` | `the_node_inspector_returns_its_intents` | 建物インスペクタは描画中に選択や盤面を動かさず意図を返し、HUD が4つの意図をすべて当て、門の反転は盤面とシムの両方へ届く | 文字列 | 置き換える | egui::Context で node_inspector を描画しボタン押下を注入→戻り値に意図が立ち World は不変。S6 で切り出す適用関数に toggle_gate を渡し、CityGraph と走行中シムのグラフの両方で門が変わることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり D1）→ `hud_apply::the_gate_button_flips_the_board_and_the_running_simulation`（一時停止中に「門を閉じる」で盤面と走行中のシムの両方の門が閉じ、選択は残る）・`the_close_button_clears_the_selection`。パネル側が盤面・選択に触れないことは引数の型（`&CityGraph`・選択を受けない）が守る。`open_override` は建物の節からは常に `None`（受け皿だけ）なので見る振る舞いが無い |
| `project.rs:1379` | `the_left_input_sections_do_not_write_the_state_they_report` | 左パネルの入力の節は押されたことを返すだけで、正本・保存・走行中のシムへ直接書かない | 文字列 | 置き換える | egui::Context で入力の節を描画しクリックを注入→戻り値に意図が立ち、正本・保存状態・シムが不変であることを確かめる | S6,S7 | &mut の許可が『行頭の字面』の列挙で、引数の並びが変わると空振り・誤検知する（開発規約 の『引数の並びを固定する』に該当）；2026-12-24 に見逃しを1つ塞いだ: 1行に収まる宣言では `ui` の後ろの `&mut` を見ていなかった（`m: &mut Mission` を足す変異で落ちることを確かめた） |
| `project.rs:1416` | `the_omitted_values_block_the_export` | セーブで省いた値があるときは書き出しを止める（欠けたテンプレートを書き出さない） | 文字列 | 置き換える | 既存の tests/export_ui.rs の a_value_omitted_from_the_save_blocks_the_export / a_value_omitted_from_the_save_stops_the_exporter_itself が同じ契約を見ている。わざと壊して鳴ることを確かめてから外す | S7 | 契約は残す類（CFn の往復・欠けた値の保護）だが検査は1式の字面一致 |
| `project.rs:1428` | `the_hud_applies_the_edit_to_the_document` | インスペクタの編集は正本へ当てられ（Unchanged も当てる側が判断する）、インスペクタを描き終えてから当てる | 文字列 | 置き換える | EditAction（Set と Unchanged）を project::apply_edits に通し、Set で正本が変わり Unchanged で不変であることを確かめる | S4,S6,S7 | 『描き終えてから当てる』順序は、S6 で適用を分離しないと振る舞いで見られない；✅ 置き換え済み（2026-12-21・まとまり D2）→ `hud_apply::editing_the_instance_type_retypes_the_building_and_counts_one_change`（欄で型を打ち直して Enter で、正本・盤面の型・変更回数が一緒に変わり、上書きには入らない）と D1 の欄の試験。`Unchanged` の扱いは `tests/edit.rs` の `an_unchanged_commit_does_not_touch_the_document` ほかが見る（HUD が `Set` だけ取り出しても観測できる違いは無い）。正本を書く入口が `play/project.rs` だけなのは既存の `only_the_project_module_authors_the_document`。「描き終えてから当てる」は D1 と同じく引数の型が守る |
| `project.rs:1471` | `the_property_rows_only_emit_edit_actions` | プロパティ行の描画は EditAction を出すだけで正本・盤面を触らず、確定の判断は edit::respond の1か所で、同じフレームの複数の操作をすべて当てる | 文字列 | 置き換える | egui::Context で行を描き、同じフレームにフォーカス外れとトグル押下を注入→EditAction が2件積まれ、apply_edits に渡すと両方が正本へ反映されることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり D1）→ `hud_apply` の3本（打って Enter で正本に入り、Esc と打っている途中では入らない／**同じフレームに決まった2件（欄のフォーカスが外れる・別の行のトグル）を両方当てる**／別の欄へ移っても打った値を落とさない）。⚠️ **置き換えで不具合を見つけて直した**: 別の行の部品を押すと、その行が `EditTarget` を確定せずに取り、**打っていた値が黙って消えていた**（番人は `drain(..)` の字面を見ていたので鳴らなかった）。`edit::take_over` で、取る前に開いていた行を確定する |
| `project.rs:1546` | `the_hud_updates_the_board_after_a_variant_edit` | バリアントを変える編集（InstanceType 等）を確定すると盤面の建物も射影し直され、HUD は盤面のバリアントを直に変えない | 文字列 | 置き換える | InstanceType の Set を apply_edits に通し、CityGraph の該当ノードの variant が変わることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり D2）→ `hud_apply::editing_the_instance_type_retypes_the_building_and_counts_one_change`（正本を変えると盤面の型も変わる——射影を外すと鳴る）。HUD が盤面の型を直に変えないことは D1 の番人 `only_the_projection_writes_the_board_variant` |
| `project.rs:1572` | `the_variant_row_is_display_only` | インスペクタ上部のバリアントは表示だけで、正本を通さずバリアントを差し替える入口が無い | 文字列 | 置き換える | egui::Context で variant_summary を描画しクリックを注入→正本・盤面・シムが不変であることを確かめる。change_variant が消えていることは型（呼べばコンパイルが落ちる）に任せる | S4,S6,S7 | CityGraph::change_variant の不在はメソッド名の字面検査で、再追加は振る舞いテストでは見えない；✅ 置き換え済み（2026-12-21・まとまり D1）→ `hud_apply::the_variant_summary_is_shown_and_changes_nothing`（上部の型の行が出て、押しても画面・盤面の型・正本の型が変わらない）。**書き込みの境界**（盤面の型を書くのは射影と上書きの宣言だけ・`service.variant` へ直に代入するのは `sim_core` の定義だけ）は番人 `only_the_projection_writes_the_board_variant` として切り出して残した——`change_variant` を戻すと鳴る（受け手の名前を変えても・欄へ直に代入しても鳴る） |
| `project.rs:1620` | `the_hud_projects_the_reserved_concurrency_onto_the_board` | 予約並行数の編集が盤面へ射影され、射影できなかった報告を捨てず、射影は編集の繰り返しの後に1回行う | 文字列 | 置き換える | ReservedConcurrentExecutions の Set を apply_edits に通し、盤面ノードの上限が変わること、射影できない値では iac.reservations に報告が残ることを確かめる | S6,S7 | 『繰り返しの後に1回』は性能・形の規約で、振る舞いでは見えない |
| `project.rs:1668` | `the_board_editing_systems_take_the_design_as_one_bundle` | 盤面を編集する系統は設計を ProjectWrite 束でのみ受け、他の束が IaCState・SimOverrides を二重に持たず（B0002）、束は設計4状態をすべて持つ | 文字列 | 置き換える | B0002 の部分は system_params.rs と placement.rs の the_placement_systems_do_not_conflict が Schedule::initialize で実行時に見る。束の4欄は ProjectWrite を World から取り出し4状態へ書けることを確かめる単体テストにする。生の ResMut の禁止は no_production_system_takes_the_raw_design_state と重複 | S4,S6,S7 | B0002（残す類）を含むが、既に実行時の番人がある。各システムが期待の入口（writer）を呼ぶ部分は呼び出し名の字面依存；**`place_or_remove` の行だけ外した**（2026-12-20・まとまり C）→ `a_right_click_*`。設計を直に受けないことは残す番人が見る（`ResMut<CityGraph>` を足すと鳴ることを確かめた）；✅ 外した（2026-12-21・まとまり D4）——条項ごとに受け持ちが既にある: 4系統が設計を直に受けないことは残す番人 `no_production_system_takes_the_raw_design_state`（全ファイル走査）、束の二重取り（`Authoring`・`IaCPanels`・`SimPanel` に設計を戻す、`hud::ui` が `Res<MissionRes>` を直に読む）は起動前に系統を組む試験 `system_params`（B0002）、書き手を通すことは A〜D3 の振る舞いの試験、束が4状態を持つことはコンパイルと残す番人。外す前に6通り壊して確かめた |
| `project.rs:1797` | `the_grabbed_move_does_not_share_the_write_with_a_new_placement` | 掴んだ移動は新規配置の書き込みを共有せず兄弟プロパティ（AssignPublicIp・既存 SG）を消さず、窓で答えた SG を当て、取消では書かない | 文字列 | 置き換える | AssignPublicIp と SG を持つ ECS サービスを同じ VPC 内で掴んで移動→窓で SG を選び直して確定→正本に新しい SG が入り AssignPublicIp が残る。取消では不変。新規配置は Properties 全体を作ることを確かめる | S7 | 開発規約 の『書き込みを共有しない』そのものに当たる契約。置き換えが入るまで外さないこと |
| `project.rs:1863` | `the_move_window_preselects_the_current_security_groups_only_inside_one_vpc` | 移動の窓は同じ VPC 内ならいまの SG を選択済みにし、跨ぐときは選ばず、落とした枠は選択済みにする | 文字列 | 置き換える | open_move_into を crossing=false と true で呼び、picked の中身（SG・subnets）を確かめる単体テスト | S7 | - |
| `project.rs:1901` | `the_edge_inspector_does_not_cut_the_board` | 接続線インスペクタは描画中に線を切らず意図を返し、HUD が盤面とシムの両方で切る | 文字列 | 置き換える | S6 で切り出す適用関数に cut 意図を渡し、CityGraph と走行中シムのグラフの両方から辺が消えることを確かめる | S4,S6,S7 | 固定幅300文字で切っている。the_node_inspector_returns_its_intents では『腕が伸びたら素通り』として brace_body に直した形がここに残っている；✅ 置き換え済み（2026-12-21・まとまり D1）→ `hud_apply::the_cut_button_removes_the_line_from_the_board_and_the_running_simulation`（一時停止中に線を選び「線を切る」で、盤面と走行中のシムの両方から消え、選択も外れる）。パネル側が切らないことは引数の型 `&CityGraph` が守る |
| `project.rs:1935` | `the_connect_rejections_are_all_pre_checked` | Graph::connect の拒否理由をセーブの復元がすべて事前に検査し、理由が増えたら気付ける | 文字列 | 置き換える | connect の拒否理由を enum で返し、restore 側で網羅的に match させて型で保証する。各拒否ケース（自己ループ・重複・端の不在）が復元で拒まれる振る舞いテストは sandbox_save.rs に既にある | - | 契約は残す類（保存と復元）だが、\|\| の数を数える強い字面依存。置き換え案は振る舞いテストでなく型（コンパイル）による保証 |
| `project.rs:1965` | `every_network_operation_goes_through_the_confirmation_window` | ネットワーク部品の操作は必ず確認窓を経て、確定した時点で計画をやり直してから正本を書く（書く口は1本） | 文字列 | 置き換える | ネットワーク操作の意図を出す→確認前は正本不変。確認待ちの間に構成を変えて確定→apply_network_op が plan で弾き正本不変。通常の確定では書かれることを確かめる（network_ops_apply.rs と統合） | S4,S6,S7 | -；✅ 置き換え済み（2026-12-20）→ `network_ops_apply::settle::*`（`network_op_ui::settle`） |
| `project.rs:2024` | `the_search_keeps_no_index_and_writes_nothing` | 盤面の検索は索引を持たず毎回いまの盤面・正本・診断から導出し、設計を書かない | 文字列 | 置き換える | 盤面に建物を足した直後に検索して新しい建物がすぐ見つかること、検索操作の前後で設計4状態が不変であることを確かめる | S7 | - |
| `project.rs:2085` | `only_the_project_module_authors_the_document` | 正本を書く入口（配置・撤去・ネットワーク・編集・射影・シムの上書き）を呼ぶのは play/project.rs だけで、そこからは実際に呼んでいる | 文字列 | 残す | - | S4,S5,S6,S7,S8 | このファイルの中心の境界（設計の持ち主を1つにする）。依存の向きに準ずるとみて残すが、呼び出し名の字面依存。呼び手は振る舞いテストでは見えないので、長期的には可視性（pub(in ...)）で型に寄せる案 |
| `project.rs:2137` | `no_production_system_takes_the_raw_design_state` | 本番の system は設計4状態を生の ResMut で受けず、ProjectWrite 束だけで受ける | 文字列 | 残す | - | S4,S5,S6,S7,S8 | 境界として残す判断。ただし型名の書き方（パス付き・'w 付き）を列挙する字面依存で、use の別名で素通りする。ProjectWrite も同じ ResMut を持つので実行時のアクセス集合では区別できない。長期的には設計リソースを project の外から名指せない型にする案 |
| `project.rs:2183` | `the_design_changing_calls_stay_inside_the_project_module` | CityGraph を変える操作（門・配置・位置・接続）は project モジュールと定義・値の構築側の外から呼ばない | 文字列 | 残す | - | S4,S5,S6,S7,S8 | doc 自身が『構造の強制ではなく字面検査』と認めている。束の欄が pub である限り振る舞いテストでは見えないため残すが、欄を非公開にする（docs/59 §18.13 の費用）と型で置き換えられる |
| `project.rs:2235` | `every_mutation_api_is_reached_from_a_real_caller` | project.rs の Mutation API はすべて本番の外部の呼び手から到達し、Command ハンドラは腕から呼ばれ、番人の表と定義が一致する | 文字列 | 残す | - | S4,S5,S6,S7,S8 | 登録漏れに相当するとみて残す。ただし行頭 pub fn apply_ の抽出と呼び出し名の字面依存。S8（デッドコード）と役割が重なる |
| `ui.rs:35` | `the_drop_flag_is_cleared_before_the_section_is_drawn` | 取り込みの受け皿は、節が描かれないフレーム（畳んだ・FILE 窓を閉じた・設定窓へ差し替えた）では必ず落ち、見えない所でファイルを取り込まない | 文字列 | 置き換える | egui 付きの World で HUD を回し、受け皿を立てたあと FILE 窓を閉じる／節を畳むフレームを回してからファイルを落とし、取り込みが起きず受け皿が false であることを確かめる | S4,S6,S7 | hud 側の呼び出しを行頭の空白=4で判定しており rustfmt とネストの字面に依存。egui を通す結合テストの土台があるか未確認；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_drop_zone_accepts_only_while_the_import_section_is_drawn`（FILE を開く・節を畳む・設定へ差し替える・FILE を閉じるを、本物の `hud::ui` で押して見る） |
| `ui.rs:96` | `the_region_badge_is_placed_after_the_top_bar_is_taken` | リージョンのバッジは上部バーの帯に重ならない | 文字列 | 置き換える | ヘッドレス egui で hud::ui を1フレーム回し、記録された上部バーの矩形の下端よりバッジの矩形の上端が下にあることを確かめる | S4,S6,S7 | egui の描画結果（矩形）をテストから読む土台の有無が未確認；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_region_badge_sits_below_the_top_bar` |
| `ui.rs:124` | `the_hud_draws_the_export_section` | FILE ダイアログを開くと書き出しの節が画面に出る（hud→file_dialog→export_ui の鎖が切れていない） | 文字列 | 置き換える | ヘッドレス egui で FILE 窓を開いた状態の HUD を回し、書き出しボタンを押した扱いにして書き出し要求が立つことを確かめる | S4,S6,S7 | docs/70 段B（直近コミット）で書き出し経路の結合テストを足していれば既に代替済みの可能性（未確認）；✅ 置き換え済み（2026-12-21・まとまり F1）→ `hud_file::pressing_export_in_the_file_window_writes_the_template`（FILE を開いて書き出しの節で「書き出す」を押し、本番の `run_export` が保存先へ書く） |
| `ui.rs:153` | `the_diagnostics_go_through_the_same_path_as_the_search` | 診断の「行く」はカメラや選択を直接触らず行動を返すだけで、HUD が検索と同じ部品でカメラを当てる。インスペクタからは「行く」を出さない | 文字列 | 置き換える | diagnostics::frame を can_go=false で呼ぶと Go が返らない単体テスト＋World で診断の Go(node) を HUD に当てた結果の BoardView・focus が検索で飛んだ時と同じ値になることを比べる | S4,S6,S7 | node.rs の検査が contains("false,") で何にでも一致し、実質空振り；✅ 置き換え済み（2026-12-21・まとまり F4）→ `hud_navigation::the_diagnostic_row_goes_to_the_building_but_not_from_the_inspector`（M1 で DB への線を1本切り、左パネルの行の「この建物へ行く」を押すと、**押したフレームのうちに**その建物を選びカメラを寄せる。インスペクタの同じ診断には「行く」を出さない）。「診断はカメラ・選択を触らない」は `diagnostics::frame` の引数（`ui`・行・`can_go`）が型で守る。空振りしていた `contains("false,")` はこれで無くなる |
| `ui.rs:209` | `the_export_readiness_is_counted_from_the_diagnostics` | 書き出し可否は診断の blocks_export 1本から数え、インスペクタの枠には出ず、HUD が独自に判定しない。code を足したとき既定へ倒れない | 文字列 | 置き換える | 秘密を落とした報告と落とさない報告で export_line の結果と書き出しボタンの可否が blocks_export と一致すること、heading の出力に書き出し文言が出ないことを単体で確かめる。_ => の禁止は網羅 match を保つことでコンパイラに任せる | S4,S6,S7 | 契約は残す類（秘密情報の保護）だが字面依存；✅ 置き換え済み（2026-12-21・まとまり F1）→ `hud_file::the_export_line_is_on_the_left_only_and_agrees_with_the_export_button`（左パネルにだけ出る・省いた値で左の行も「書き出す」も止まる）・`hud_file::the_diagnostics_heading_never_talks_about_the_export`・既存の `diagnostics` の `blocks_export` の単体テスト。`_ =>` で畳まないことは **lint `clippy::wildcard_enum_match_arm`**（`blocks_export` に `#[deny]`）へ移し、畳むと clippy が落ちることを確かめた |
| `ui.rs:268` | `the_export_reaches_missions_while_the_import_stays_closed` | ミッションでも FILE ボタンから書き出しに届き、取り込みは消さずに理由つきで無効化される | 文字列 | 置き換える | ミッション状態の World でヘッドレス egui を回し、FILE ボタン→窓に書き出しの節があり、取り込みが無効で「取り込みはサンドボックスだけ」の文言が出ることを確かめる | S4,S6,S7 | is_sandbox の閉じ判定を「改行＋空白12個＋}」の字面で見ており、インデントが変わると誤判定する；✅ 置き換え済み（2026-12-21・まとまり F1）→ `hud_file::a_mission_reaches_the_export_and_says_why_the_import_is_closed`（ミッションで FILE を押して窓が開き、書き出しの節が在り、取り込みの節は無く理由が出る） |
| `ui.rs:307` | `the_summary_sections_are_salted_by_their_heading` | 要約の節どうしで egui のウィジェット ID が衝突しない | 文字列 | 置き換える | 行数が同じで見出しが違う節を2つ持つ報告で取り込み節を1フレーム描き、egui の ID 重複警告が出ないことを確かめる | S7 | egui の ID 重複をテストから検出する手段が取れるか未確認 |
| `ui.rs:326` | `every_panel_records_the_area_it_covers` | 描いたパネルの上では盤面のジェスチャ（パン・配置）が始まらず、消えたパネルの跡地では操作が止まらない | 文字列 | 置き換える | ヘッドレス egui で HUD を回し、各パネルの領域内でクリック・ドラッグを送って配置もパンも起きないこと、インスペクタを閉じた後はその跡地で操作できることを確かめる | S4,S6,S7 | パネル数と記録数の一致は新しいパネルの足し忘れを捕まえる。振る舞い化するとパネルの列挙を別に持つ必要がある；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::every_drawn_panel_is_recorded_and_a_closed_one_is_dropped`（描かれたパネルの地をすべて記録と突き合わせ、閉じたインスペクタの跡地が外れることを見る） |
| `ui.rs:354` | `the_hud_calls_every_panel_it_delegated` | panels/ へ切り出したパネルはすべて組み立て役から呼ばれて画面に出る。請求の内訳は結果の窓と左パネルの両方から出る | 文字列 | 置き換える | ヘッドレス egui で状態（ミッション／サンドボックス・ノード選択・辺選択・結果表示・警報）ごとに HUD を回し、各パネルの見出しや ID がそのフレームに描かれたことを確かめる | S4,S6,S7 | 契約は呼び出し忘れ（登録漏れに近い）。振る舞い化には多数の状態を用意する必要がありコストが大きい；✅ 置き換え済み（2026-12-21・まとまり F2）→ `hud_top_bar::every_panel_shows_up_in_the_design_screen`（上の帯・盤面のバッジ・依頼の見出し・サンドボックスの地域・サービスの一覧・配線の要約・建物と線のインスペクタ・ミッションの地域の要約）・`every_panel_shows_up_while_running`（警報の窓と原因・結果の窓・左パネルの料金の内訳。**同じ請求の行が左パネルと結果の窓の両方に出る**ことで内訳の描き方が1つであることも見る）・`the_link_verdict_is_shown_in_words_once`（配線の判定が線と同じ色で出て、出したら消える） |
| `ui.rs:396` | `the_node_inspector_stays_an_assembler` | ノードのインスペクタ node.rs は節を持たない組み立て役に留まる（各節は別ファイル・コード280行未満） | 文字列 | 外す | 振る舞いの契約ではなく行数とファイル分割の規律で、同じ契約を見る振る舞いテストが作れない（レビューや lint の領分） | S6,S7 | 外すか残すかは方針次第。規律として残したいなら残す扱いもあり得る |
| `ui.rs:431` | `a_panel_never_switches_the_screen_by_itself` | 上部バーは押されたことを返すだけで、層の切替や窓の開閉は組み立て役が当てる（例外は地域の対を synced で決める1回） | 文字列 | 置き換える | top_bar を単体で呼べる egui 土台で「概要へ」「設定」を押し、戻り値にフラグが立つ一方で BoardView・前面の窓が変わっていないこと、HUD 全体では同フレームの後段で適用されることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F2）→ バーの側は `top_bar::tests`（本物の `top_bar` を egui で押し、フラグが立つ一方で `BoardView` を書かない）、組み立て役の側は `hud_top_bar::the_hud_applies_what_the_top_bar_asks_for`（⚙ で設定の窓・未保存で「◀ タイトル」なら確認・「◀ 全体」で概要） |
| `ui.rs:499` | `the_diagnostics_are_not_hidden_by_the_panels_around_them` | 診断は左右どちらのパネルでも折りたたみ・スクロールの中に入らず件数の見出しが常に見え、両パネルが同じレンダラと同じ文言関数を通る | 文字列 | 置き換える | ヘッドレス egui で左パネルを高さ不足にし／インスペクタの IaC 節を畳んだ状態で回し、診断の件数見出しが可視矩形内に描かれることを確かめる。文言は報告の lines() と画面の行が UnresolvedReservation::line と一致することを単体で比べる | S4,S6,S7 | 7つの観点（表3行＋契約A〜D）を1本に積んだ番人で、置き換えは複数テストへ分かれる。番人を積む規律との兼ね合いで、観点ごとの移り先表が要る；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_diagnostics_heading_stays_in_view_in_the_{left_panel,inspector}`（低い画面で下まで送る・節を開く）・`both_panels_say_the_same_diagnostic_word_for_word`・`the_diagnostics_frame_caps_its_height_and_keeps_the_heading_outside`・既存の `diagnostics::the_message_is_the_report_line_word_for_word`（文言は報告の行そのもの） |
| `ui.rs:675` | `rows_are_stacked_vertically_even_inside_a_horizontal_parent` | 複数行を持つ欄（Tags）は、横並びの器の中でも縦に積まれる | 文字列 | 置き換える | ヘッドレス egui で Tags が2行あるプロパティ行を描き、2行目の矩形の上端が1行目の下端より下にあることを確かめる | S6,S7 | - |
| `ui.rs:740` | `a_button_is_never_pushed_out_of_the_panel_by_a_greedy_text_field` | 幅を宣言しない1行入力欄とボタンを同じ横並びに置かない（ボタンがパネルの外へ押し出されない） | 文字列 | 置き換える | 保存先・取り込み・書き出しの道などの各画面をヘッドレス egui で狭いパネル幅で描き、ボタンの矩形がパネルの clip 矩形内に収まることを確かめる | S4,S6,S7,S8 | 全 UI 横断の lint 型で、振る舞い化すると新しい画面の取りこぼしを捕まえられない。また read_dir が非再帰で play/panels/ 配下（property_edit.rs など）を一切見ていない；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::no_text_is_pushed_out_sideways_on_any_screen`（2つの画面幅で、左パネル・絞り込み中・3つの道具の窓・FILE・インスペクタを描き、字が切り抜きの右へ出ないことを見る）。**置き換えで、左パネルの絞り込みの解除ボタン（×）がパネルの外へ押し出されていた不具合を見つけて直した**（番人は `play/panels/` を読まず、`small_button` も見ていなかった） |
| `ui.rs:793` | `the_simulation_section_is_not_mixed_into_the_properties` | 書き出されない SIMULATION 節と書き出される Properties 節は別の節として描かれ、互いの中身を持たない | 文字列 | 置き換える | ヘッドレス egui でノードを選んだインスペクタを描き、SIMULATION CAPACITY／INPUTS と Properties が別の折りたたみとして在り、Properties を畳んでも SIMULATION の行が残ることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_simulation_sections_stand_beside_the_properties`（「想定の型」「想定の入口」が Properties と同じ段に並び、片方を畳んでも他方の中身は出ず、互いの中身を持たない） |
| `ui.rs:836` | `the_unsaved_mark_is_not_hidden_by_the_panel_scroll` | 未保存の印は左パネルのスクロールより前の FILE ボタンに字（●）で出て畳まれず、判断は is_unsaved から来る | 文字列 | 置き換える | button_label が未保存で●を含み保存済みで含まない単体テスト＋ヘッドレス egui で左パネルを高さ不足にしても FILE ボタンが可視矩形内に在り、編集後にラベルが●付きになることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_unsaved_mark_stays_in_view_when_the_left_panel_is_scrolled`（印の字・説明・FILE の中の「未保存」）・既存の `file_dialog` の `button_label` の単体テスト |
| `ui.rs:905` | `the_file_dialog_is_wide_enough_to_read_a_path` | FILE ダイアログは絶対パスが読める幅（600以上）で、幅は1か所の定数で決まる | 混合 | 置き換える | ヘッドレス egui で FILE 窓を描き、窓の矩形の幅が 600 以上であることを確かめる | S7 | 定数値の検査は既に実行時なので、そこだけは残してもよい |
| `ui.rs:923` | `notices_are_not_mixed_into_the_diagnostics` | 一過性の報せと現状から導出する診断は別の器で、報せは時間経過では消えない | 文字列 | 置き換える | 失敗の報せを積んだ World で状態を直して診断を導き直し、報せが診断に混ざらず残ること、時間を進めても報せが消えないことを確かめる | S7 | Time・Duration を含まないという字面検査は将来の正当な利用も止める |
| `ui.rs:967` | `the_top_bar_is_drawn_before_every_side_panel` | 上部バーは全パネルより先に描かれ、右パネルの出入りで上部バー配下の egui 自動 ID がずれない | 文字列 | 置き換える | ヘッドレス egui でインスペクタあり／なしの2フレームを回し、上部バー配下のウィジェット ID が変わらない（赤枠の警告相当が出ない）ことを確かめる | S4,S6,S7 | egui の ID をテストから比較する手段が取れるか未確認；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_top_bar_spans_the_screen_whether_or_not_a_side_panel_is_open`（建物・線のインスペクタの有無で、上の帯が幅いっぱい・中身が動かない・egui の ID の衝突の字が出ない） |
| `ui.rs:1018` | `the_network_and_security_sections_stay_separate` | NETWORK 節は VPC のネットワーク部品だけ、SECURITY 節はその建物が参照する SG だけを出し、分類は network_panel の1本、空は「なし」と「不明」を分ける | 文字列 | 置き換える | network_panel を単体で呼んで SG が parts に入らず参照 SG だけが返ることを確かめ、ヘッドレス egui でインスペクタを描いて各節の行と空表示（なし／不明）を比べる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_network_and_the_security_sections_show_their_own_parts`（Route Table は NETWORK、Security Group は SECURITY の節にだけ出る。VPC に居なければ「なし」、決められなければ「不明（理由）」）。分類そのものは既存の `tests/network_panel.rs` |
| `ui.rs:1068` | `the_board_area_excludes_only_edge_docked_panels` | 盤面に使える領域は端に寄ったパネルだけを削り、並び順に依らず、浮いた窓や全画面は削らない | 実行時 | 残す | - | S7 | 純関数を直接呼ぶ振る舞いテスト。S7 ではモジュールのパス（play::gesture）だけ追随が要る |
| `ui.rs:1119` | `the_board_notices_are_not_hidden_by_the_scroll` | 盤面の報せは左パネルのスクロールの外に1か所で描かれる | 文字列 | 置き換える | ヘッドレス egui で左パネルを下までスクロールした状態で盤面の報せを立てて描き、報せの矩形が可視範囲に在ることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり E）→ `hud_layout::the_board_notice_stays_in_view_when_the_left_panel_is_scrolled`（共通の形 `× …` で描かれることも見る） |
| `ui.rs:1155` | `the_window_preselects_what_has_no_alternative` | Subnet を選ぶ窓は、落とした枠と1つしか無い SG を開いた時点で選択済みにし、SG が2つ以上なら選ばない | 文字列 | 置き換える | World で SG が1つの VPC と2つの VPC に建物を落とし、窓の選択状態が SG1つなら選択済み・2つなら空・落とした Subnet は常に選択済みであることを確かめる | S7 | - |
| `ui.rs:1205` | `the_subnet_window_has_exactly_one_owner_and_one_reader` | Subnet を選ぶ窓の持ち主は1つで読み手も1本（配置と移動が互いの窓を閉じない） | 文字列 | 置き換える | placement.rs の既存回帰試験を拡張し、配置の窓を開いた状態で移動側を、移動の窓を開いた状態で配置側を回しても窓が閉じず建物が消えないことを確かめる | S7 | 開発規約 の「状態は持ち主を1つ」の出典。読み手の数を数える部分は3本目の追加を検出するもので、振る舞いテストでは代替しにくい |
| `ui.rs:1278` | `the_words_that_replace_the_frame_come_from_the_same_judgement` | 複数 Subnet を指す建物の指定先表示は、枠に入れるかを決める subnet_membership と同じ判定から導き、画面に全件出す | 文字列 | 置き換える | Fargate・RDS など複数 Subnet を指す建物で network_of を呼び、across_subnets が subnet_membership の Multi の中身と一致すること、インスペクタに全件出ることを確かめる | S6,S7 | - |
| `ui.rs:1332` | `the_import_runs_after_the_egui_pass` | 取り込みは egui のパスが終わった後（PostUpdate の EndPass 後）に走り、同じフレームの受け皿を読む | 文字列 | 置き換える | PlayPlugin を積んだ App で PostUpdate の Schedule グラフから run_import が EguiPostUpdateSet::EndPass の後に在ることを確かめる、または egui パスで立てた取り込み要求が同じフレームで処理されることを確かめる | S7,S8 | 契約は残す類（登録・実行順）だが字面依存 |
| `ui.rs:1358` | `the_camera_is_recentered_when_entering_the_game` | ゲームへ入るとき、盤面を作った後でカメラを中心へ戻す | 文字列 | 置き換える | カメラを端へ動かした World を InGame へ遷移させ、遷移後のカメラ位置が盤面の中心であることを確かめる | S7,S8 | 契約は残す類（登録漏れ）だが字面依存 |
| `ui.rs:1382` | `the_file_hover_is_tracked_before_panning` | ファイルを掴んでいる印はパンより先に更新され、掴んだフレームに盤面のジェスチャを始めない | 文字列 | 置き換える | Schedule グラフで track_file_hover が pan_input より前に在ることを確かめる、またはファイルを掴んだフレームにドラッグしてもカメラが動かないことを確かめる | S7,S8 | 契約は残す類（実行順）だが字面依存。登録行の1行目しか見ず、折り返すと空振りする |
| `ui.rs:1401` | `the_export_runs_after_the_egui_pass` | 書き出しは egui のパスが終わった後に走り、同じフレームの書き出し要求を拾う | 文字列 | 置き換える | Schedule グラフで run_export が EguiPostUpdateSet::EndPass の後に在ることを確かめる、または書き出しボタンを押したフレームで書き出しが行われることを確かめる | S7,S8 | 契約は残す類（実行順）だが字面依存。docs/70 段B の結合テストで代替済みの可能性（未確認） |
| `ui.rs:1424` | `the_run_controls_share_one_path` | 実行操作はボタンとキーが同じ Command 経路を通り、キー処理は遷移を直接書かない | 文字列 | 置き換える | 同じ初期状態の World 2つにキー入力とボタン相当の Command をそれぞれ当て、Phase と付随状態が一致することを確かめる | S4,S6,S7,S8 | -；**キー側の条項だけ外した**（2026-12-21・まとまり G）→ `play::phase_keys_tests::the_keys_land_exactly_where_the_command_path_lands`（本物の `phase_keys`）・`only_apply_command_sets_the_phase`。HUD 側の2条項（`controls::controls(`・`apply_command(`）は**まとまり F** で上部バーを押す試験に置き換える；✅ HUD 側の2条項も置き換え済み（2026-12-21・まとまり F2）→ `hud_top_bar::the_top_bar_buttons_drive_the_run`（実行・一時停止・再開・x5・x1・中断を押し、フェーズとシムの状態を見る）。番人は外した |
| `ui.rs:1462` | `the_save_and_load_are_reachable_as_commands` | SAVE／LOAD が FILE ダイアログから押せ、保存・読込・未保存追跡は egui パスの後に走る | 文字列 | 置き換える | ヘッドレス egui で FILE 窓を開いて SAVE を押し、同じフレームで一時ディレクトリへ保存されること、LOAD で復元されることを確かめる | S4,S6,S7,S8 | 契約は残す類（保存と復元・登録）だが字面依存；**画面（FILE の窓）を見るので、まとまり F へ回した**；✅ 置き換え済み（2026-12-21・まとまり F1）→ `hud_file::the_save_result_is_shown_where_you_pressed_save`・`hud_file::the_load_is_reachable_from_the_file_window`（押すと頼みが立つ）・`system_params::the_save_systems_run_after_the_egui_pass_in_the_real_plugin`（本物の `PlayPlugin` の登録で、3つが `EndPass` の後・未保存の見張りが保存と読み込みの後） |
| `ui.rs:1510` | `the_recovery_is_reachable_from_the_export_panel` | 書き出しの節から読み直しを押せ、読み直しは egui パスの後に走る | 文字列 | 置き換える | 書き出しが止まった状態の World で読み直しボタンを押し、同じフレームで recover が走り状態が戻ることを確かめる | S7,S8 | 契約は残す類（登録）だが字面依存 |
| `ui.rs:1549` | `the_projection_is_applied_after_placing_and_before_drawing` | 置いた最初のフレームから射影が効き、描画は射影後の位置を使う。射影の規則は1本 | 文字列 | 置き換える | World で Global サービスを置いた1フレーム目に、そのスプライト位置が GLOBAL 帯に在る（元のマスに出ない）ことを確かめる | S7,S8 | 契約は残す類（実行順）だが字面依存 |
| `ui.rs:1601` | `the_wiring_sees_the_click_first_and_the_others_ask_before_acting` | 同じクリックを配線と配置・選択・パンが二重に食べない | 文字列 | 置き換える | World で建物の配線ハンドル上を押してドラッグし、配線が始まる一方で建物を掴まず選択も変わらずカメラも動かないことを確かめる | S7,S8 | 契約は残す類（実行順）だが字面依存 |
| `ui.rs:1674` | `nothing_that_touches_the_board_runs_in_the_overview` | 概要表示中は盤面を変える入力系統が走らず、描画・掃除・シムは走り続ける | 文字列 | 置き換える | 概要状態の World でクリック・キーを送って盤面と選択が変わらず、シムの tick は進み描画も更新されることを確かめる | S7,S8 | doc コメントが無い。契約は残す類（実行条件）だが字面依存 |
| `ui.rs:1714` | `the_open_edit_is_dropped_on_entering` | ゲームへ入るとき、開いたままの編集対象を次のプレイへ持ち越さない | 文字列 | 置き換える | EditTarget を設定した World で InGame へ入り直し、EditTarget が既定に戻ることを確かめる | S7,S8 | - |
| `ui.rs:1732` | `keyboard_shortcuts_yield_to_the_focused_field` | 入力欄にフォーカスがある間はフェーズ切替キーが走らない | 文字列 | 置き換える | egui の入力欄にフォーカスを与えた World で Space を送り、Phase が変わらないことを確かめる | S7,S8 | 契約は残す類（実行条件）だが字面依存。1934行の番人と重複 |
| `ui.rs:1753` | `placing_reads_only_the_drop_target` | 配置の入り先は盤面の落とし先だけで決まり左パネルの残り選択を読まない。書けない種類には帯の窓を出さない | 文字列 | 置き換える | SubnetChoice に Private を残したまま Public の枠へ落として Public に入ること、S3・ALB を落として帯の窓が開かないことを確かめる（tests/drop_target.rs を参照） | S7 | - |
| `ui.rs:1790` | `the_drop_target_is_decided_before_the_board_moves` | ドラッグ移動の落とし先は動かす前の盤面で1回だけ決め、拒否・幾何・確認が同じ答えを読む | 文字列 | 置き換える | World で Public の建物を Private の枠へドラッグして離し、確認の窓が出る（枠だけ動いて終わらない）ことを確かめる | S7 | -；✅ 置き換え済み（2026-12-23・docs/72 順2）→ `drop_forecast::letting_go_does_what_the_forecast_said`（play_ui）。先に動かしてから判定する変異で鳴る |
| `ui.rs:1832` | `the_alert_panel_moves_the_camera_to_the_cell_it_is_showing` | 警報から寄せるカメラは射影後の映している位置へ寄り、映していない建物には寄せさせない | 文字列 | 置き換える | GLOBAL 帯へ射影した建物の警報で寄せる操作をしてカメラの目標が帯の位置になること、別リージョンの建物では寄せが出ない／効かないことを確かめる | S6,S7 | -；✅ 置き換え済み（2026-12-24・UI チェック 27）→ `hud_navigation::a_search_brings_the_drawn_building_into_view`（検索・診断・警報は同じ `FocusRequest` に建物を渡し、位置は `run_focus` が射影の後に決める）と `an_alarm_cause_in_another_region_cannot_be_pressed`。設計の座標へ寄せる変異と、別地域の原因を押させる変異で落ちることを確かめた |
| `ui.rs:1860` | `only_the_command_path_changes_the_phase` | HUD はフェーズを直接変えず、Command 経由でだけ変える | 文字列 | 置き換える | ヘッドレス egui で RESULT の「設計へ戻る」を押した結果と、apply_command(BackToDesign) を当てた結果が同じ状態になることを比べる | S4,S6,S7 | いまは BackToDesign が next.set 1行なので、振る舞いテストは BackToDesign に処理が増えるまで差を出せない；✅ 置き換え済み（2026-12-21）→ 書き込みの境界の番人 `only_apply_command_sets_the_phase`（全ファイル・完全なパスと `NextState::Pending` も拾う）。振る舞いでは差が出ない（`BackToDesign` が `next.set` 1行）ので、R3-1 の「境界は残す」に従って字面の境界にした |
| `ui.rs:1881` | `placing_always_asks_for_the_name_first` | 新規配置は必ず名前の窓を経て、決めた名前が Subnet の窓を越えて正本の建物名になる。名前はパレットから来ない | 文字列 | 置き換える | サンドボックスの設計フェーズの World で建物を置く操作をして名前の窓が開くこと、名前を変えて OK し VPC 内なら Subnet の窓を経て置かれた建物の名前が入力値であることを確かめる | S7 | 「空白8個＋&name,」の出現数=2 のようにインデントの字面を固定しており脆い |
| `ui.rs:1934` | `every_system_that_reads_keys_yields_to_the_text_field` | キーを読むシステムはすべて、入力欄にフォーカスがある間は走らない | 文字列 | 置き換える | 入力欄にフォーカスした World で数字キーと Space を送り、建物の種類選択も Phase も変わらないことを確かめる | S7,S8 | 読み手の数を数える部分は表と同じ名前を contains で確かめるだけで、ButtonInput<KeyCode> を読む新しいシステムを検出しない（実質空振り） |
| `ui.rs:1966` | `the_highlighted_rect_is_the_one_you_drop_into` | 光る枠と実際に入る囲いは同じ判定から出る | 文字列 | 置き換える | World でカーソル位置ごとに強調された枠と、そこで離したときの入り先が一致することを確かめる | S7 | placement.rs 側はテストモジュールを除いておらず、テストの呼び出しでも通る |
| `ui.rs:1993` | `the_geometry_rule_is_written_in_one_place` | 矩形の重なり判定は clashing_pairs の1本で、ドラッグ可否と空き席決めは同じ misreadings を通る | 文字列 | 置き換える | 同じ盤面でドラッグ可否（worsening_clash）と席決め（empty_seats）の答えが misreadings の判定と矛盾しないことを複数の盤面で確かめる性質テスト | S7 | 「判定が1本であること」自体は振る舞いでは見えず、振る舞いテストは食い違いの症状を見るだけになる |
| `ui.rs:2043` | `the_label_positions_come_from_one_place` | 囲いのラベル位置は enclosure_label::place の1本で、実測した字幅から決まる | 文字列 | 置き換える | 隣接した囲いを持つ World で描画したラベル矩形が place の返す矩形と一致し、互いに重ならないことを確かめる | S7,S8 | - |
| `ui.rs:2068` | `a_vpc_is_dashed_and_a_subnet_is_solid` | VPC は破線・Subnet は実線のスプライトで地面と建物の間の z に描き、強調色は選択線と紛れない白 | 文字列 | 置き換える | VPC と Subnet を置いた World で draw_enclosures を回し、各枠の EnclosureSprite の数（破線は分割される）・z が 0 と 1 の間・強調色を確かめる | S7 | - |
| `ui.rs:2136` | `every_board_size_entry_reads_the_same_constants` | 盤面の大きさの入口（取り込み・recover・上書き適用・地面・カメラ範囲・囲い）はすべて同じ定数 GRID_W・GRID_H を使う | 文字列 | 置き換える | 取り込み・recover・上書き適用でできた Layout の大きさが GRID_W×GRID_H であり、カメラ可動範囲と地面判定がその大きさと一致することを確かめる | S4,S6,S7,S8 | -；✅ 置き換え済み（2026-12-21）→ `play_state_reset::board_replacement::{importing,recovering}_lays_out_on_the_whole_board`（本物の `run_import`・`run_recover` で置いた建物が盤面の中心に来る）・`city::tests::the_ground_ends_where_the_board_size_says`・既存の `camera_pan::the_board_rect_*`・`enclosure_view::tests::clamping_never_pushes_a_building_out_of_its_enclosure`。「上書き適用」の入口は今は `Layout` を作らない |
| `ui.rs:2175` | `the_enclosure_sprites_are_cleared_before_they_are_drawn` | 囲いの枠のスプライトは毎フレーム増殖せず、他のスプライトを巻き込まない | 文字列 | 置き換える | 囲いのある World で draw_enclosures を複数フレーム回し、EnclosureSprite の数が一定で他のスプライト数も変わらないことを確かめる | S7 | - |
| `ui.rs:2214` | `everything_drawn_on_the_board_reads_the_projected_position` | 盤面の印（ボトルネック・キュー・コイン・ドット）は射影後の位置に出て、映していない建物には出ない | 文字列 | 置き換える | GLOBAL 帯へ射影した建物と別リージョンの建物を持つ World で flow の系統を回し、印の位置が display_pos と一致し別リージョンの建物には印が出ないことを確かめる | S4,S7 | -；✅ 置き換え済み（2026-12-21）→ `flow::tests::every_effect_is_drawn_where_the_building_is_shown`（全建物を `GLOBAL` 帯へ射影し1つを映さず、本物の4系統を回す。ボトルネックの印は位置を出す純関数 `bottleneck_marks` を切り出して試す） |
| `ui.rs:2272` | `a_building_sprite_is_never_made_see_through` | 建物のスプライトは半透明にせず、未接続は別のバッジで示す | 文字列 | 置き換える | 未接続の建物を置いた World で外観更新を複数回回し、建物スプライトの alpha が 1.0 のままで UnconnectedBadge が1つ在ることを確かめる | S7 | - |
| `ui.rs:2298` | `the_unconnected_badges_are_cleaned_up_before_they_are_spawned` | 未接続バッジは毎フレーム増殖しない | 文字列 | 置き換える | World で sync_unconnected_badges を複数フレーム回しバッジ数が一定であること、繋いだ後にバッジが消えることを確かめる | S7 | 探す範囲が関数の中でなくファイル末尾までで、後ろの別関数の despawn を拾っても通る |
| `ui.rs:2324` | `the_enclosure_labels_are_drawn_on_a_backing_plate` | 囲いのラベルは背板を敷いてから字を描き、背板の矩形は place が決めた矩形を使う | 文字列 | 置き換える | headless の egui::Context で draw_enclosure_labels を1フレーム回し、出力 shapes に背板の RectShape が字より先に在り、その矩形が enclosure_label::place の結果と一致することを確かめる | S7 | 描画順は egui の出力形状を見るしかなく、headless egui の試験基盤が前提 |
| `ui.rs:2355` | `the_labels_over_the_board_are_clipped_away_from_the_panels` | 盤面に浮かせる字（囲いの名前・跨ぐ線の行き先名）はパネル領域で切り、パネルの前へ出さない（領域は board_area から） | 文字列 | 置き換える | headless egui でパネルを記録してから囲いラベルと跨ぐ線ラベルを描き、出力 shapes の clip_rect が gesture::board_area の矩形に収まりパネル矩形と交わらないことを確かめる | S7 | headless egui の試験基盤が前提 |
| `ui.rs:2387` | `a_refused_cell_never_looks_placeable` | 断られるマスでは落とし先の白い強調も「ここに配置」ラベルも出さない（判定は allowed の1本） | 混合 | 置き換える | 前半の allowed 単体試験は残し、後半の字面を置き換える: 断られるマスにホバーした World で draw_enclosures／draw_enclosure_labels を回し、強調もラベルも出ないことを確かめる | S7 | 前半は既に振る舞いテスト。置き換えるのは後半（2関数が allowed を呼ぶ字面）だけ |
| `ui.rs:2424` | `the_board_state_look_comes_from_pure_functions` | 建物の灯りと辺の太さ・色は純関数（node_tint・edge_live・utilization）から出し、走行中は毎tick更新、設計へ戻ると元へ戻す | 文字列 | 置き換える | PlayPlugin の World で Phase::Run に入り数tick回し、建物と辺のスプライト色・太さが node_tint／edge_live の戻り値と一致すること、設計へ戻すと既定の見た目に戻ることを確かめる | S4,S7,S8 | 走行中のシステム登録（run_if 付きの字面）と reset 系の登録は「登録漏れ」で残す類だが字面依存；✅ 置き換え済み（2026-12-21）→ `flow::tests::the_running_look_comes_from_the_pure_functions_and_resets`・`system_params::the_running_look_is_applied_and_reset_by_the_real_plugin`（本物の `PlayPlugin` の `Update` と `OnExit(Phase::Run)`）。走行中だけに絞る条件は見ない——設計中は `SimRes` が無く、どちらの系統も何もしない |
| `ui.rs:2461` | `an_unconnected_building_always_shows_its_handle` | 未接続の建物には距離に関係なく配線ハンドルを出し、接続済みの建物はカーソルが近いときだけ出す（未接続の判定はバッジと同じ1本） | 文字列 | 置き換える | 未接続と接続済みの建物を置いた World でカーソルを遠くに置いてハンドル描画の系統を回し、未接続側だけハンドルが出ること、近づけると接続済みにも出ることを確かめる（判断を should_show_handle のような純関数へ出す案も） | S7 | handle_pos の引数並びを焼き込んでいる（字面依存の典型。引数が増えた日に空振りする形） |
| `ui.rs:2499` | `the_hud_shows_the_link_verdict_in_words` | HUD は配線の判定を文言・次の一手・線と同じ色で出し、読んだら判定を消費する（離した後に残さない） | 文字列 | 置き換える | 配線の判定（hint）を置いた World で HUD を1フレーム回し、hint が取り出されて空になること、headless egui の出力に label／hint の文言と rgb の色が在ることを確かめる | S4,S6,S7 | 文言と色の検査は headless egui が前提。消費（take_hint）は Resource の状態で見られる；✅ 置き換え済み（2026-12-21・まとまり F4）→ F2 で足した `hud_top_bar::the_link_verdict_is_shown_in_words_once` を再利用（判定を出したら消える・文言・線と同じ色・次の一手）。HUD が札を呼ばない・覗くだけで消さない・別の色・次の一手を出さない、の4通りで落ちることを確かめた |
| `ui.rs:2528` | `the_hud_reports_what_the_merge_did` | テンプレートの併合結果（足したか置き換えたか）を要約に出し、足す／置き換えるを選べる | 文字列 | 置き換える | 同じテンプレートを merge と replace の両方で2度取り込み、last_merge の要約が足した件数・置き換えた件数を言うこと、merge 指定で既存リソースが残ることを確かめる | S7 | 「選べる」の UI 部分は egui でしか見られない |
| `ui.rs:2556` | `the_failed_save_is_reported_where_you_pressed_it` | 保存が拒まれたら理由を残し保存地点を動かさず押した場所に出す、成功したら保存地点を進める、別画面には出さない | 文字列 | 置き換える | capture できない状態の World で run_save を回し Failure::CannotCapture が残り state.saved が変わらないこと、正常な状態では state.saved が今回の保存になることを確かめる（描画は headless egui で failure 文言を確認） | S4,S7 | 契約は保存と復元に関わり残す類だが字面依存（枝の位置・変数名を固定）。別画面に出さない部分は消した関数名の不在検査；保存と書けなかった側は `sandbox_save::pressed::*` で見る。**画面に描く側が残るので、番人はまとまり F まで残す**；✅ 置き換え済み（2026-12-21・まとまり F1）→ `hud_file::the_save_result_is_shown_where_you_pressed_save`（本物の `run_save` を回し、書けない理由／書けた置き場が FILE の窓に出る・書けないと保存地点が進まない）・まとまり A の `sandbox_save::pressed`。⚠️ **「別画面（タイトル・ミッション選択）に出さない」の条項は外した**——その仕掛け（`save_failure_banner`）は 2026-08-06 に消しており、戻すには関数を作り直す必要がある。試験の土台は画面の切り替えを載せないので振る舞いで見られず、消した UI の再発防止は字面で守る価値が低いと判断した |
| `ui.rs:2619` | `the_diagnostic_colors_come_from_one_token` | 診断の色は severity から DiagnosticStyle の1箇所で引き、対応表は全 severity を個別に決める（レンダラは色を手打ちしない） | 文字列 | 置き換える | 全 Severity について DiagnosticStyle::of を引き、headless egui で frame を描いた行の色がトークンと一致することを確かめる。腕をまとめない規律は対応表に #[deny(clippy::wildcard_enum_match_arm)] を付けて lint へ寄せる | S7 | ③の定義1箇所・⑤の旧定数不在はリファクタの跡の再発防止で、置き換え先が弱い；2026-12-24 に対象を広げた: 診断を描く場所が3つになったので、3つとも行のレンダラ `rows` を通ることを見る（AWS の注意に色を直書きする変異で落ちることを確かめた）。振る舞いの側は `hud_mission::a_diagnostic_has_the_same_color_wherever_it_stands` |
| `ui.rs:2697` | `every_operation_result_goes_through_the_notice_channel` | 盤面操作の結果は Notices の1本を通り、盤面のそばに共通の描き方で出る（古い受け皿を残さない） | 文字列 | 置き換える | 断られる配置を World で実行し Notices の盤面向け報せに理由が積まれることを確かめ、headless egui で on_the_board の報せが notice::show と同じ形で描かれることを見る | S4,S6,S7 | last_place_error の不在検査は、フィールドが消えていればコンパイルで落ちるので不要の可能性；**まとまり F へ回した**（2026-12-21）——残る条項が HUD の描き方（`on_the_board`・`notice::show`）なので egui の土台で置き換える。報せの書き込みは `confirm`・`network_ops_apply`・`subnet_move` の試験が見ている；✅ 置き換え済み（2026-12-21・まとまり F2）→ 描く側は `hud_layout::the_board_notice_stays_in_view_when_the_left_panel_is_scrolled`（共通の印 × に加え、**`notice::color` と同じ色**で描かれることを足した）。書き込む側は既存の `confirm`・`network_ops_apply`・`subnet_move` と `placement` の単体試験が `Notices` を読む。`last_place_error` の不在はフィールドが無いのでコンパイルで落ちる |
| `ui.rs:2758` | `the_ui_only_uses_glyphs_some_loaded_font_has` | 画面に出す文字列は、読み込むどれかのフォント（同梱＋egui 既定4本）に在る字だけを使う | 文字列 | 残す | - | - | 基準表の残す類に無いが、全リテラル走査と実フォントの cmap 照合で、関数名・変数名に依存しない lint 型 |
| `ui.rs:2812` | `the_refusal_wording_differs_by_what_you_are_doing` | 移動と新規配置で断りの文言を分け、どちらも両方の名前を出し「内側へ」と断言しない（新規配置は VPC の外も示す） | 実行時 | 残す | - | S7 | S7 は use のパス更新だけ（コンパイルで気づく） |
| `ui.rs:2853` | `the_screen_never_uses_a_glyph_that_falls_through_to_a_box` | 画面の文字列に、実機で □ になった字（波ダッシュ U+301C）を使わない | 文字列 | 残す | - | - | 2758 が U+301C を捕まえるなら重複（U+301C が5フォントのどこにも無いことを確かめてから外す候補） |
| `ui.rs:2898` | `no_string_carries_a_rustfmt_wrap_into_the_screen` | 画面に出す文字列に、rustfmt の折り返しで入った空白の並び（6個以上）を入れない | 文字列 | 残す | - | - | 基準表の残す類に無いが、全リテラル走査の lint 型で実装の字面に依存しない |
| `ui.rs:2928` | `nothing_on_screen_promises_that_links_appear_by_themselves` | 画面の文字列が、消した自動配線（置けば自動で繋がる）を約束しない | 文字列 | 残す | - | - | 基準表では「文字列の有無」に当たるが、契約が画面の字そのもので全リテラル走査が最も忠実 |
| `ui.rs:2966` | `the_marks_beside_words_come_from_the_bundled_font` | 主ボタンとバッジの印は同梱フォントに在る字だけを使う（書体を混ぜない） | 文字列 | 置き換える | バッジの列挙を ALL で回して mark() を呼び、主ボタンの文言を表／関数から取り、非ASCII の字がすべて同梱フォントの cmap に在ることを確かめる | S7,S8 | 主ボタンを `label:` を含む行で拾う字面依存。置き換えにはボタン文言を関数か定数表へ出す必要がある |
| `ui.rs:3026` | `a_refused_link_leaves_a_reason` | 拒否された配線は、掴んでいる間の札と同じ文言（hint）で Notices に1回だけ残し、黙る腕では残さない | 文字列 | 置き換える | 繋げない2棟を置いた World で配線のドラッグ＆ドロップを入力として流し、Notices に hint と同じ文言が1件だけ積まれること、Say 以外の腕で落としたときは積まれないことを確かめる | S7 | - |
| `ui.rs:3067` | `not_checking_the_az_is_said_in_both_places` | AZ を見ていない但し書きを1つの定数から、配置の窓と書き出しの前（取り込んだ Group を含むとき）の両方で出す | 文字列 | 置き換える | DBSubnetGroup を含む正本で書き出し前の注記を返す関数（export_ui 側）を呼び AZ_NOT_CHECKED が含まれること、Group が無ければ含まれないこと、配置の窓の注記も同じ定数であることを確かめる | S7 | 書き出し前の注記を返す純関数が無ければ切り出しが要る（docs/70 段Bの書き出し経路と重なる可能性・未確認） |
| `ui.rs:3095` | `moving_a_database_into_a_vpc_says_it_did_nothing` | Group 経由で属す種類を VPC 枠へ動かしても所属は変わらないことを、まだ VPC に属していないときだけ報せる | 文字列 | 置き換える | VPC 外の RDS を置いた World で VPC の枠内へドラッグ入力を流し、Notices に報せが出て正本が変わらないこと、既に属している・単一 Subnet 型・VPC 外へ落とした場合は報せないことを確かめる | S7 | 引数の字面焼き込みで5度踏んだ経緯があり、置き換えの優先度が高い；✅ 置き換え済み（2026-12-23・docs/72 順2）→ `drop_forecast::only_a_loose_database_is_told_it_did_not_join_the_vpc`（play_ui）。型・所属・場所の条件をそれぞれ外す変異3つで鳴る |
| `ui.rs:3152` | `the_word_sim_never_reaches_the_screen` | 画面に出す文字列に開発語「シム」を出さない（想定／予測と言う） | 文字列 | 残す | - | - | 基準表の残す類に無いが、全リテラル走査の lint 型で実装の字面に依存しない |
| `ui.rs:3200` | `both_inspectors_say_which_building_they_mean` | 建物と線の両パネルが論理IDで対象の建物を名指しし、両パネルの幅は同じ | 文字列 | 置き換える | 同じサービスの建物3棟を置き、headless egui で建物パネルと線パネルを描いて論理IDが文字に出ることを確かめる。幅は共通の定数に寄せて番人を不要にする | S6,S7 | 幅の一致は共通定数に寄せれば型で済む（`.exact_size(` の字面切り出しは脆い） |
| `ui.rs:3513` | `the_hud_reads_iac_values_through_the_shared_view` | HUD は取り込んだ値を共有の view_for で組み、空の正本を作り直さない | 文字列 | 置き換える | テンプレートを取り込んだ World で建物を選び HUD を headless で1フレーム回し、インスペクタに出る値が IaCState::view_for の値と一致することを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_imported_value_reaches_the_field_and_the_row_alike`（取り込んだ値が編集欄に出る。空の正本を読む変異で落ちる） |
| `ui.rs:3533` | `the_hud_narrows_the_iac_details_and_offers_the_full_list` | IaC の詳細は既定で絞り込み、全件への切替・必須欠落の警告・設定先なしの注記を出す | 文字列 | 置き換える | プロパティの多いリソースを取り込んだ World でインスペクタを headless で描き、既定の行数が inspector::visible の件数であること、全件切替の文言・必須の警告・unbound の注記が出ることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_properties_are_narrowed_and_can_show_every_definition`（見出しの件数とまとまりの件数の合計が一致し、全件で増え、建物に無い型を「定義だけ」と断る。必須の欠落を警告する） |
| `ui.rs:3565` | `the_hud_flattens_a_single_resource_and_still_names_it` | 1種1件のときだけ詳細を畳み、見出しに論理IDを併記する | 文字列 | 置き換える | 1種1件と1種2件の正本でインスペクタを headless で描き、前者だけ畳まれ見出しに論理IDが入ることを確かめる（判断は detail_layout の単体試験が既に在る前提） | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::a_single_resource_is_flattened_and_named_in_the_heading`（1種1件は1段で見出しに論理ID、2種なら2段で見出しに添えない） |
| `ui.rs:3596` | `the_hud_lists_the_alarm_causes` | HUD は警報の窓に原因一覧を出し、押すと選択とカメラが寄り、盤面に無い原因は押させない | 文字列 | 置き換える | 警報が出る World で HUD を回し原因の行を押す操作（窓が返す要求）を流して、選択とカメラの焦点が当たること、on_board=false の原因では何も起きないことを確かめる | S4,S6,S7 | 押す操作は egui 経由。窓が要求を返す形へ寄せれば World だけで見られる；✅ 置き換え済み（2026-12-21・まとまり F4）→ `hud_navigation::the_alarm_causes_select_the_building_and_skip_the_removed_ones`（警報で止め、本番と同じ `alarm::causes` で数えた原因の行を押すと選び、映した位置へカメラを寄せる。盤面から消した原因は「— 撤去済み」と添え、押しても選択も寄せ先も変わらない） |
| `ui.rs:3652` | `a_shortened_value_still_offers_the_whole_text_on_hover` | 長い値は省略して出し、ホバーで全文を読めるようにする | 文字列 | 置き換える | 88字の ARN を持つリソースで headless egui に描き、表示が ellipsize されホバーの文言が全文であることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_imported_value_reaches_the_field_and_the_row_alike`（走っている間の行は省き、末尾を残し、ポインタを置くと全文） |
| `ui.rs:3674` | `the_panel_reads_the_current_value_through_the_one_shared_path` | 行と編集欄はいまの値を同じ1本（current_value）で読み、入れ子の経路でも欄に値が出る | 文字列 | 置き換える | ModelSource.CopyFrom のような入れ子の値を持つ正本で、本番の行の組み立てと欄を開く関数を呼び、両方に同じ値が出ることを確かめる | S4,S6,S7 | doc に「試験が本番の道を通らなかった」経緯がある。置き換えは本番の関数を通すことが必須；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_imported_value_reaches_the_field_and_the_row_alike`（入れ子の `ModelSource.CopyFrom` が、設計中の編集欄と走っている間の行の両方に同じ値で出る。欄を平らな `get` で読む変異で落ちる） |
| `ui.rs:3705` | `the_current_region_is_visible_and_switchable` | いまの地域を上部に出して切り替えられ、各地域の建物数を添え、切替は synced を通る（左パネルには戻さない） | 文字列 | 置き換える | 2地域に建物を置いた World で、UI が送るのと同じ切替要求を流し、見えている盤面が切り替わること・一覧の建物数が正しいことを確かめる（文言は headless egui） | S4,S6,S7 | 左パネルに SERVERS が無いことは消した UI の再発防止；✅ 置き換え済み（2026-12-21・まとまり F2）→ `hud_top_bar::the_current_region_is_shown_and_can_be_switched`（建物を置いた地域が一覧に「・建物 1」と出て、選ぶと見ている地域と置く地域が移る。**選んだフレームのうちに左パネルの配置先が揃う**ことで `synced` を通ることを見る——`board_view::settle` が次のフレームで揃え直すので、最終の状態だけでは違いが出ない。左パネルに SERVERS が無いことも見る） |
| `ui.rs:3744` | `the_diagnostic_row_opens_the_simulation_override` | 建物の無いリソースの診断行から上書き窓／削除を開け、右パネルと窓は同じ器（capacity_section）を通る | 文字列 | 置き換える | 建物の無いリソース（p4d）の診断が出る World で、行が返す RowAction::OpenOverride／Remove を HUD へ流し、上書き窓が開くこと・Group が消えることを確かめる（どの行に付くかは sim_inputs.rs の既存試験） | S4,S6,S7 | 表が腕をまとめない規律は clippy::wildcard_enum_match_arm の lint へ寄せる案も；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_diagnostic_row_opens_the_override_for_a_resource_without_a_building`（行から窓を開き、選んだ型が上書きに入る。窓とインスペクタの「想定の型」に同じ器の行が出る）・`the_diagnostic_row_removes_an_orphan_group_after_asking`（確認を経て正本から消える）。表が腕をまとめない規律は lint `clippy::wildcard_enum_match_arm` へ移した（`override_entry`） |
| `ui.rs:3822` | `the_bottleneck_axis_shows_before_the_sim_runs` | 走らせる前でもボトルネック軸を由来（見込み）付きで出し、利用率は出さない | 文字列 | 置き換える | 未走行の建物について概要の行を返す関数（切り出しが要る）を呼び、tightest の軸と（見込み）が含まれ利用率が含まれないことを確かめる。または headless egui で描いて見る | S4,S6,S7 | 行で窓（25行）を切っていて字面依存；✅ 置き換え済み（2026-12-21・まとまり F3）→ `hud_inspector::the_tightest_axis_is_shown_as_an_estimate_before_running`（CPU に偏った負荷で「詰まる軸: CPU（見込み）」が出て、利用率は出ない） |
| `ui.rs:3861` | `the_observed_lines_come_from_the_pure_functions` | 実測値の文言は observed の純関数から出し、直書きしない | 文字列 | 置き換える | シムを数tick回した World で左パネルを headless egui に描き、出た行が observed::availability_line などの戻り値と一致することを確かめる | S6,S7 | 見出し「実測値」を探索キーにし110行の窓で切る字面依存；✅ 置き換え済み（2026-12-24・UI チェック 6）→ `hud_mission::the_running_numbers_are_worded_in_one_place`（走らせた画面の行を `observed` の戻り値と比べる）。応答時間の行を直書きにする変異で落ちることを確かめた |
| `ui.rs:3906` | `the_observed_panel_asks_the_sim_state_not_just_the_option` | 実測値と課金内訳は SimState が観測を持つときだけ出し、出せない理由は状態（why_not）から取る | 文字列 | 置き換える | 設定の誤りで tick が1回も回っていない SimState の World で左パネルを描き、可用性100%などが出ず why_not の文言が出ること、課金内訳も出ないことを確かめる | S6,S7 | -；✅ 置き換え済み（2026-12-24・UI チェック 6）→ `hud_mission::numbers_appear_only_after_something_was_calculated`（設定の誤りで止まっているあいだは数字も料金の内訳も出ず、理由が出る）。常に「走っている」と答える変異で落ちることを確かめた |
| `ui.rs:3968` | `the_left_panel_has_no_subnet_chooser` | 左パネルに建物の入り先（Subnet）を選ぶ欄を出さない（入り先は落としたマスが決める） | 文字列 | 置き換える | headless egui で左パネルを描き、SUBNET の見出しや選択の欄が出ないことを確かめる | S4,S6,S7 | 消した UI の再発防止。3992 と合わせて外す選択肢もある；✅ 置き換え済み（2026-12-21・まとまり F5）→ `hud_load::the_left_panel_offers_no_subnet_to_place_into`（左パネルに SUBNET・入り先の字が描かれない） |
| `ui.rs:3992` | `the_dead_subnet_choice_state_stays_gone` | 読む者の居ない入り先選択の状態（SubnetChoice・selected_subnet）を戻さない | 文字列 | 外す | 特定の名前の復活禁止で、別名で戻れば素通りし振る舞いに対応する契約が無い。未使用状態は dead_code 警告（pub(crate) 化）と 3968 の振る舞い置き換えで足りる | S7,S8 | 契約は1行で書けるので「書けない」理由での外しではない |
| `ui.rs:4008` | `the_network_panel_never_shows_what_is_not_in_the_document` | NETWORK 節は正本から再導出した NetworkView だけを描き、答え待ちの操作を足さず正本を触らない | 文字列 | 置き換える | 答え待ちのネットワーク操作がある World で NETWORK 節を描き、正本に在るものだけが出ること・描画の前後で正本が変わらないことを確かめる（detail_network を &NetworkView だけ受け取る署名にして型で縛る案も） | S6,S7 | - |
| `ui.rs:4046` | `the_refusal_preview_reads_the_same_judgement_as_the_real_one` | 赤い縁取りの判定は本番の配置判定と同じ関数で、1マスぶんだけ行う | 文字列 | 置き換える | 断られるマス・置けるマスを含む盤面で、watch_refused_cell の結果と実際に置いたときの拒否が全ケースで一致することを World で確かめる | S7 | 「全マス走査しない」は性能の契約で振る舞いテストにしにくい；✅ 置き換え済み（2026-12-23・docs/72 順2）→ `drop_forecast::letting_go_does_what_the_forecast_said` と `clicking_does_what_the_forecast_said`（play_ui）。予告だけ別の答えを出す変異で鳴る。1マスぶんだけ見ることは、`Forecast` がマスを1つしか持たない型で守る |
| `ui.rs:4088` | `the_element_shape_line_is_wired_to_the_screen` | 要素スキーマの1行を欄の下に出し、薄字（hint_for）には混ぜない | 文字列 | 置き換える | 配列型のプロパティで hint_for を呼び element_shape の文言が含まれないこと、headless egui で欄を描くと形の1行が出ることを確かめる | S6,S7 | - |
| `ui.rs:4117` | `the_origin_of_the_unit_range_is_wired_to_the_screen` | 台数の由来（範囲・開始・ポリシー）は PERFORMANCE 節に出し、戻した理由は診断にだけ出す | 文字列 | 置き換える | カタログ既定へ戻した elastic 建物の World で、diagnostics::collect に戻した理由が含まれること、PERFORMANCE 節（headless egui）に3つの由来が出て戻した理由が出ないことを確かめる | S6,S7 | - |
| `ui.rs:4164` | `the_hud_hands_the_board_to_the_diagnostics` | HUD は診断に盤面の事実（グラフと達成条件）を渡し、盤面由来の診断（DbPathMissing）を画面に出す | 文字列 | 置き換える | DB への経路を求めるミッションで経路が無い盤面の World を作り、HUD が組む診断（Resource へ出すか headless egui）に DbPathMissing が含まれることを確かめる | S4,S6,S7 | collect の呼び出しを HUD の中から系統へ出さないと World だけでは観測できない；✅ 置き換え済み（2026-12-21・まとまり F4）→ `hud_navigation::the_board_facts_reach_the_diagnostics_in_a_mission_that_asks_for_the_db`（M1 で DB への線を切ると左パネルに出る）と `a_mission_that_does_not_ask_for_the_db_says_nothing`（同じ盤面で達成条件だけ落とすと出ない）。盤面を渡さない・空のグラフ・達成条件を常に偽／常に真、の4通りで落ちる |
| `ui.rs:4200` | `the_link_panel_asks_one_function_what_the_flow_is` | LINK 節の流量は inspector::edge_flow の1本で判断し、未実行と流量0を区別して出す | 文字列 | 置き換える | 未走行と流量0の線それぞれで LINK 節を headless egui に描き（または行を返す関数を切り出し）、異なる文言が出ることを確かめる | S6,S7 | - |
| `ui.rs:4226` | `every_place_that_prints_a_utilization_asks_the_same_function` | 利用率を数字で出す3箇所（右パネル・軸ごとのミニバー・警報の原因）は同じ書式で出す | 文字列 | 置き換える | 利用率 0.008 の建物で、右パネルの負荷・ミニバー・alarm::causes の文言が同じ百分率の綴りになることを確かめる | S6,S7 | - |
| `ui.rs:4253` | `what_a_rule_says_about_itself_is_wired_to_the_screen` | 規則の事実（何にも反応しない等）を診断に出し、EventPattern とポリシー本文の要約を編集欄に出す | 文字列 | 置き換える | 何にも反応しない規則を置いた World で diagnostics::collect に規則の問題が含まれることを確かめ、編集欄は headless egui で要約の文言を確かめる | S6,S7 | - |
| `ui.rs:4301` | `the_reset_test_world_registers_every_transient` | TransientUiReset が持つ器は、入り直しの試験世界にもすべて登録されている | 文字列 | 置き換える | play_state_reset.rs の試験世界で SystemState::<TransientUiReset>::new(&mut world) を初期化し、欠けた Resource があれば panic することで同じ契約を実行時に見る | S7,S8 | 契約は「登録漏れ」で残す類だが字面依存（ResMut<'w, 型> の書式を解析） |
| `ui.rs:4352` | `the_capacity_window_only_shows_what_the_pure_function_built` | 処理能力の総覧の窓は capacity::overview が組んだものを並べるだけで自分で数えず、組み立てる側は egui を知らない | 文字列 | 置き換える | capacity::overview の行がシムの容量（node_stats など）と一致する単体試験と、headless egui の窓の行が overview の行と一致する試験に分ける | S7 | 後半（capacity.rs が egui を知らない）はモジュール間の依存方向で残す類 |
| `ui.rs:4384` | `the_capacity_window_goes_through_the_same_path_as_the_search` | 総覧の行を押すと検索と同じ go_to_node の1本で建物へ行き、押したフレームのうちに当たる | 文字列 | 置き換える | 総覧を開いた World で行を押す要求（窓が返す NodeId）を流し、同じフレームで選択とカメラの焦点が当たることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F4）→ `hud_navigation::the_capacity_row_goes_to_the_building_in_the_same_frame`（ほかの地域へ移した EC2 の行を押すと、**押したフレームのうちに**地域を切り替え、選び、カメラを寄せる。次のフレームで当てる変異で落ちる） |
| `ui.rs:4411` | `the_capacity_overview_is_not_an_index` | 総覧の窓は開閉だけを持ち、行は毎フレーム組み直す（盤面を変えても古い数字を残さない） | 文字列 | 置き換える | 総覧を開いた World で建物を足して1フレーム回し、窓の行が増えることを確かめる | S4,S6,S7 | -；✅ 置き換え済み（2026-12-21・まとまり F4）→ `hud_navigation::the_capacity_overview_follows_the_board_while_open`（窓を開いたまま盤面から建物を消すと、その行が消える。最初の組み立てを使い続ける変異で落ちる） |
| `ui.rs:4447` | `the_lists_that_jump_to_a_building_share_one_name` | 建物へ飛ぶ一覧（警報と総覧）の行の呼び名は naming::building の1本で組む | 文字列 | 置き換える | 同じ建物について alarm::causes と capacity::overview の行の呼び名が naming::building の戻り値と一致することを確かめる | S7 | - |
| `ui.rs:4480` | `every_diagnostic_code_has_a_producer` | 宣言した診断コードは、わざと作らないもの・既知の未実装を除いてすべて作る側があり、生産者はすべて collect から呼ばれる | 文字列 | 置き換える | DiagnosticCode の全腕に発生させるフィクスチャを網羅 match で対応させ、各フィクスチャで diagnostics::collect がそのコードを出すことを確かめる（NOT_YET は None の腕で表す） | S7 | 字面解析だが変異で鍛えてあり精度は高い。置き換えはコードごとのフィクスチャが要り重い |
| `ui.rs:4617` | `the_index_of_a_job_never_reaches_the_run` | ジョブの添字はミッションを読むときだけ使い、走行は毎回 LogicalId から宛先を解き直す | 文字列 | 置き換える | ジョブ付きのミッションで1棟を撤去して置き直し（NodeId が変わる）、走らせたジョブが正しい建物を指すことを確かめる。添字の関数は可視性で initial.rs に閉じる | S7,S8 | 可視性（pub(in ...)）で型側へ寄せる案も |
| `ui.rs:4651` | `the_load_window_does_not_write_the_board` | 負荷の窓は当てたいものを返すだけで盤面を書かず、HUD が Mutation API で原子的に当て倍率も当てる（検証する側は egui を知らない） | 文字列 | 置き換える | 一部が通らない Answer::Apply と全部通る Answer::Apply を HUD へ流し、前者では盤面が1つも変わらず、後者では traffic と倍率がともに当たることを確かめる | S4,S6,S7 | load.rs が egui を知らない部分は依存方向で残す類；✅ 置き換え済み（2026-12-21・まとまり F5）→ `hud_load::the_load_window_applies_everything_or_nothing`（⚡ の窓で倍率の点だけ読めないと、入口・倍率・需要のどれも当てず、窓も閉じずに理由を出す。全部読めればまとめて当てて閉じる）。**書き込みの境界**（入口を書くのは `project.rs` だけ——`apply_traffic` は `set_traffic` 1行なので振る舞いで見分けられない）は番人 `only_the_project_writes_the_entrance_rps`、**依存の向き**（`load.rs` は egui を知らない）は `the_load_rules_do_not_know_egui` として切り出して残した |
| `ui.rs:4699` | `the_load_scale_only_bites_in_the_sandbox` | 負荷倍率はサンドボックスでだけ効き（走行と絵が同じ判断を通る）、ミッションでは倍率の節を出さない | 文字列 | 置き換える | 倍率5倍を置いて、ミッションでは走行の入口 rps が等倍・サンドボックスでは5倍であること、絵の値が走行と一致すること、ミッションでは窓に倍率の節が出ないことを World で確かめる | S4,S6,S7,S8 | -；✅ 置き換え済み（2026-12-21・まとまり F5）→ `hud_load::the_scale_bites_the_run_only_in_the_sandbox`（×5 を置いて走らせ、同じ時刻の需要がサンドボックスで5倍・ミッションで等倍）・`the_demand_curve_draws_what_the_simulation_counts`（絵も同じ判断）・`the_scale_section_shows_only_in_the_sandbox`（ミッションの窓に倍率の節が無い）。「等倍へ倒す綴りは `load.rs` だけ」は3箇所目を生ませないための番人 `only_load_effective_turns_the_scale_off` として切り出して残した |
| `ui.rs:4754` | `the_entrance_rps_has_one_owner` | 入口の rps は Graph の Node.traffic だけが持ち、それを抱える Resource を作らない | 文字列 | 残す | - | - | 基準表に無い（状態の持ち主を1つ）。振る舞いでは第2の持ち主を検出できず、crate 走査で関数名・ファイル名に依存しない |
| `ui.rs:4815` | `the_restored_load_curve_is_installed` | 保存した倍率は読み込みで資源へ戻り、入場では既定へ落とし、保存時に倍率を渡す | 文字列 | 置き換える | 倍率5倍で SAVE し、入場で既定に戻ることを確かめてから LOAD して LoadCurve が5倍に戻ることを World で確かめる | S4,S6,S7 | 契約は保存と復元で残す類だが字面依存；✅ 置き換え済み（2026-12-20）→ 上の LOAD の試験・`play_state_reset::entering_the_game_drops_the_previous_load_scale`・`unsaved_mark::changing_only_the_load_scale_is_unsaved` |
| `ui.rs:4860` | `the_capacity_overview_counts_the_units` | 総覧の上限と台数は design_capacity の1本から出し、シムも同じ伸縮の選び方（effective_elastic）を通る | 文字列 | 置き換える | min2/max10 の elastic 建物で、capacity::overview の上限が sim_core::design_capacity と一致し、シムを飽和させた上限とも一致することを確かめる | S5,S7 | sim_core/src/sim/mod.rs を読むので S5（tick 分割）で外れうる；◐ シム側の条項だけ外した（2026-12-21・S5）——`capacity_sim::the_overview_and_the_simulation_grow_to_the_same_limit`（play_ui）へ置き換えた。正本から `min 2 / max 10` を置いた ASG で、総覧の台数の上限・`design_capacity`・シムが飽和したときの台数が3つとも 10 になることを見る。シムが正本の範囲を読まない・優先を逆にする・総覧の上限や台数をいまの台数で出す、の4通りで落ちることを確かめた。画面側の条項（`.elastic` などを綴らない）は S7 で置き換える |
| `ui.rs:4899` | `the_reason_the_export_is_blocked_is_spelled_once` | 「書き出せません」の見出しは ExportBlock::line の1本で綴り、診断は書き出しの止め判定と文言を借りる（毎フレーム readiness を呼ばない） | 文字列 | 置き換える | 秘密値を含む正本・セーブに入らない値を含む正本で、書き出しの窓の見出しと診断の文言が一致し、止め判定が両者で一致することを確かめる | S7 | 「毎フレーム readiness を呼ばない」は性能の契約で振る舞いテストにしにくい |

</details>


### 5.4 外した番人と理由（2026-12-18・利用者承認）

§5.3 で「外す」に分けた4本。置き換え先は作らない（守る契約そのものを廃止するか、別の仕組みに任せる）。

| 番人 | 廃止したもの | 理由 |
|---|---|---|
| `layers.rs` `required_modules_exist` | docs/03 §5 のモジュールが在ること | 在ることそのものに振る舞いが無い。消えればコンパイルか他の試験が落ちる。S7 の再編で必ず壊れる |
| `layers.rs` `deferred_modules_are_not_created_yet` | docs/03 §5 B3 条件5「`garden`・`export` は Phase Dβ まで作らない」 | 約束の中身（使われない器を先に作らない）は、書き出しが `iac/export.rs` として在る今は失われている。見ていたのは最上位の名前だけ |
| `ui.rs` `the_node_inspector_stays_an_assembler` | `play/panels/inspector/node.rs` を 280 コード行未満に保つ上限と、節の取り込み元の字面 | **行数の上限という契約を廃止する**。行数は振る舞いではなく、上限は「節を書き戻したら気付く」ための目安だった。「1節1ファイル」の規律は `node.rs` の冒頭と docs/42 §2.14 に残し、機械では見張らない。S6・S7 で `node.rs` の形が変わる |
| `ui.rs` `the_dead_subnet_choice_state_stays_gone` | 消した型名 `SubnetChoice`・`selected_subnet` を戻さないこと | 特定の名前の復活しか見ておらず、別名で戻れば素通りする。「左パネルに入り先の欄を戻さない」は `the_left_panel_has_no_subnet_chooser` が見ている（これは置き換える側） |

参照していたコメント（`node.rs`・`watcher.rs`）と文書（docs/42・docs/36）に、外したことを書いた。

### 5.5 暫定で書き換えた番人（2026-12-20・利用者決定）

✅ **閉じた**（2026-12-21・まとまり D1）——下の1本は振る舞いの試験 `hud_apply::the_remove_button_asks_then_removes_the_building_and_its_resource` へ置き換えて外した。いま暫定の番人は無い。

開発規約 の「既存の番人を書き換えて用を足さない」の**例外**。置き換えるまでの間だけ認める。

| 番人 | 書き換え | 理由 | 置き換える予定 |
|---|---|---|---|
| `project.rs` `the_hud_demolishes_through_the_same_entry_as_the_board` | 撤去の入口の字面を `project::apply_remove(` から `confirm_ui::request_removal(` へ（2か所） | R3-2 まとまり C で、撤去の判断（訊く／すぐ外す）を `hud::ui` と盤面の右クリックの重複から `confirm_ui::request_removal` の1本へ出した。右クリック側は本物の `place_or_remove` を回す試験で置き換えたが、インスペクタの「取り外す」は egui の土台が無いと振る舞いで試せない | **まとまり D**（egui の土台で HUD を描き、「取り外す」を押して確認の窓が開く・正本を持たない建物は外れることを見る）。置き換えたらこの番人を外す |

確かめたこと: HUD が `request_removal` を通らずに直接消すように壊すと、この番人が鳴る。`request_removal` が撤去処理を呼ばないように壊すと、`confirm::a_building_without_a_resource_goes_at_once` と右クリックの試験が鳴る。

### 5.6 S7 でファイルのパスだけ直す番人（2026-12-21・利用者決定）

開発規約 の「既存の番人を書き換えて用を足さない」の**例外**。S7（`play/` のディレクトリ再編）で、ソースをファイルのパスで読む番人94本（47ファイル分）を、移動と同じコミットで**読むファイルのパスだけ**直す。検査の中身（探す字・数・順序）は変えない。

- 場所を間違えると、番人は `read_to_string(..).expect(..)` で落ちる（黙って通らない）。
- 移したファイルごとに、そのファイルを読む番人を1本わざと壊し、鳴ることを確かめる。
- 振る舞いの試験への置き換え（§5 の表で「置き換える」の番人）は、その番人が見ている処理に手を入れるときに行う。S7 では置き換えない。

**実施の記録（2026-12-21）**: 上の「探す字は変えない」は、実際には**モジュールのパスの部分だけ**変えた。番人の一部は、`play/mod.rs` の登録の行や呼び出しを `city::sync_node_sprites` のような**モジュールのパスつきの字**で探しており、移動でコードの字そのものが変わったためである。探す関数名・数・順序・「無いこと」の条件は変えていない。直したものは各コミットのメッセージに書いた。主なもの:

| コミット | 直した字（旧 → 新） |
|---|---|
| R7-3 | `project::apply_document_to_board(`・`project::apply_reserved_concurrency(` → `projection::…` |
| R7-4 | `edit::EditTarget::default()` → `project::edit::EditTarget::default()` |
| R7-5・R7-7 | `city::refresh_node_appearance` など3つ → `design::city::…` → `rendering::buildings::…`。`enclosure_label::place(` → `enclosure_labels::place(` |
| R7-6 | `camera_pan::pan_input` → `input::camera_pan::pan_input`。`wiring_input::…` → `input::wiring::…` |
| R7-7 | 概要の門 `not(board_view::is_overview)` → `not(rendering::board_view::is_overview)`。`board_view::project` → `rendering::board_view::project` |
| R7-8 | `run::tick_sim` → `simulation::run::tick_sim` |
| R7-10 | `load_ui::` など改名した11のモジュール → `ui::windows::…` |

⚠️ **ファイルを分けると、「無いこと」を見る番人は黙って通る**（R7-7 で気付いた）。`city.rs` から絵を分けたとき、`city.rs` を読んで「`set_alpha` が無いこと」を見る番人は、読み先を直さなくても緑のままだった。`city.rs` を読む番人を全部見直し、絵を見る2本を `rendering/buildings.rs` へ向けた。分けるときは、元のファイルを読む番人を全部見直すこと。

## 6. 基準値と進捗

測り方: R0-2（2026-12-18・コミット `rvtxzztp` の時点）。関数の行数は、開始行から波括弧が閉じるまでを数えた。
コメント率は `crates/*/src` の `.rs`（`ledger_generated.rs` を除く）で、`//` で始まる行（`///`・`//!` を含む）の割合。

| 指標 | 基準（2026-12-18） | 現在 |
|---|---:|---:|
| Rust テスト | 実行 2,339 件（レビュー時の実行結果）／`#[test]` 2,344 個（静的に数えた値） | 実行 2,439 件・除外 2（どちらも測定用）（2026-12-22・`ovyxruup` で `check.sh all`） |
| `tests/architecture/` | 7 ファイル・9,069 行・`#[test]` 194 本 | 7 ファイル・5,569 行・`#[test]` 134 本（2026-12-22・S9 のコメント整理と R3-3 の後） |
| `Simulation::tick()` 行数 | 1,743 行 | 120 行（2026-12-22・S9 の後。S5 の直後は 127 行・コメントを除いて 74 行。段の関数を順に呼ぶだけ。`sim/` は14ファイル） |
| `hud::ui` 行数 | 1,203 行 | 767 行（2026-12-22・S9 の後。S6 の直後は 874 行・コメントを除いて 494 行。設計は読むだけの束 `ProjectRead` で受け、確定は `hud_requests::apply_hud_requests` へ移した） |
| `game_app/src/play/` 直下 | `.rs` 48 ファイル・ディレクトリ 1（`panels/`）（R7-1 の時点 `uzyqoltu`。レビュー時は「50以上」） | `mod.rs` 1 ファイル・ディレクトリ 8（2026-12-21・S7） |
| `src/` のコメント率 | 31.1%（21,514 / 69,190 行） | 22.2%（14,473 / 65,253 行）（2026-12-22・S9。目標値は置かない） |
| フレーム時間（ノード N 個） | 未測定（R4-0 で測る） | 測った（§6.1。画面なしの debug ビルドの目安） |

### 6.1 R4-0 操作していないフレームの数え上げ（2026-12-21）

測り方: `tests/frame_census.rs`（`#[ignore]`。`cargo test -p game_app --test play_ui frame_census -- --ignored --nocapture`）。
試験の土台で本物の `PlayPlugin` を画面なしで回し、何も操作しないフレームを30回続けた。各フレームで `hud::ui` を描いたあと、
本物の `flow::rebuild_edges` と `save_ui::track_unsaved`、変更検知を数える系統を、同じ系統を使い続けるスケジュールで回した。
`capture_now` の回数は、関数の頭に一時的に出力を入れて数えた（数えたあと元に戻し、ハッシュで確かめた）。
対照として、盤面に変更の印を付けたフレームは数えること（数え上げが死んでいない）を確かめている。

| 場面（30フレーム） | 設計状態が変更扱い（`CityGraph`・`IaCState`・`SimOverrides`・`MissionRes`） | 配線の作り直し | `capture_now` | 1フレーム |
|---|---|---:|---:|---:|
| 設計中・選択なし（M1 4棟） | 4つとも 30 / 30 | 30 | 30 | 0.43 ms |
| 設計中・建物を選択 | 4つとも 30 / 30 | 30 | 30 | 0.62 ms |
| **対照: HUD を描かない** | **4つとも 0 / 30** | **0** | 30 | 0.05 ms |
| 一時停止中 | 4つとも 30 / 30 | 30 | 30 | 0.63 ms |
| 設計中・30棟・線29本 | 4つとも 30 / 30 | 30 | 30 | 0.58 ms |
| 設計中・100棟・線99本 | 4つとも 30 / 30 | 30 | 30 | 1.28 ms |

分かったこと:
- **設計状態の変更扱いと配線の作り直しは、すべて `hud::ui` を描いたことから来ている**（HUD を描かない対照では 0）。F11 は事実。直すのは R4-1
- 配線は、何もしないフレームでも毎フレーム全部消して作り直している（R4-1 で変更扱いが止まれば止まる。外観と配線を分けるのは R4-2）
- 未保存の判定は、HUD と関係なく毎フレーム保存用のデータを組み立てている（R4-3） → **R4-3 で解決**（材料が変わったフレームだけ組み立てる）

#### R4-1 の後（2026-12-21）

R4-0 の対照（HUD を描かない）は `Update` を回していなかった。`Update` も回すように測り直すと、HUD を描かなくても
`CityGraph`・`IaCState`・`SimOverrides` が毎フレーム変更扱いだった——**`ProjectWrite` を受ける系統のうち5本**
（`drag_and_select`・`place_or_remove`・`answer_name_place`・`answer_subnet_window`・`link_input`）も、頭で
`as_deref_mut()`／`&mut **` に剥がしていた。`hud::ui` の中では、確認窓の `settle` 2本（移動・ネットワーク操作）が
答えの無いフレームでも `&mut` を受けていた。

直し方: 4つを `ResMut` のまま持ち、`&mut` へ剥がすのは実際に書く呼び出しの場所だけにした（読むだけの場所では
Rust が `Deref` を選ぶ）。確認窓の `settle` は答えが出たフレームだけ呼ぶ。測った値（本番の `Update` も回す。
画面なしでは回れない gizmo の2系統だけ飛ばす）:

| 場面（30フレーム） | 設計状態が変更扱い | 配線の作り直し | `capture_now` |
|---|---|---:|---:|
| 設計中・選択なし／建物を選択／一時停止中／30棟／100棟 | 4つとも 0 / 30 | 0 | 30 |

静かにしたことで、**盤面が変わらずに映し方だけが変わる場面**で描き直さなくなるおそれがあった（これまでは毎フレーム
変更扱いだったので、偶然描き直していた）。映し方（`BoardProjection`）を読んで描く7系統のうち6本
（配線・建物の見た目・門・未接続のバッジ・権限のバッジ・映さない建物を隠す）の条件に `proj.is_changed()` を足した。
`sync_node_sprites` は映し方を絵を作るときにしか使わない（位置は `refresh_node_appearance` が合わせる）ので足していない。
試験は `tests/frame_census.rs` の5本（何もしないフレームは静か・盤面の編集を拾う・正本の編集を拾う・地域を
切り替えると配線と絵が追う・移動の確認中は設計を変えずに仮の移動先へ描く）。

#### R4-2 の後（2026-12-21）

配線は「盤面か映し方が変わった」だけで作り直していたので、門の開け閉めや型の変更（線の見た目は変わらない）でも
全部消して作り直していた。線の作り方を純関数 `flow::edge_plan` に切り出し、`rebuild_edges` は前回描いた中身と比べて、
**同じなら作り直さない**ようにした（何が変わったかを推測して条件を分けるのではなく、出す絵そのもので比べる）。
線が外から消えていたとき（シーンの片付けなど）は、中身が同じでも描き直す（数を見る）。
試験: 門を閉じても・型を変えても配線は作り直さない、建物を動かすと作り直して線の位置が変わる、消えた線は描き直す。

#### R4-3 の後（2026-12-21）

未保存の判定（`track_unsaved`）は、比べる材料（盤面・正本・シム側の上書き・倍率・需要・起点・遊び方）の
どれかが変わったフレームだけ、保存用の中身を組み立てて比べる。どれも変わらなければ前の答えのまま。
組み立てた回数は `save_ui::UnsavedChecks` に数える（測定と試験が読む）。何もしないフレームでは全場面で 0 / 30。
試験: 盤面・正本・上書き・倍率・需要のどれか1つだけを変えても、そのフレームで判定し直して印が点き、戻すと消える。
続くフレームは判定しない。起点だけが書き換わったとき（入場し直し・保存・読み込み）も判定し直す。

⚠️ 1フレームの時間は**画面なしの debug ビルド**の値で、描画（GPU）を含まない。実機のフレーム時間の代わりにはならない。
本数が増えると伸びる向きを見るための目安として残す。

## 7. やらないこと

- クレートを増やす・技術選定を変える・CFn を正本とする設計を変える（レビュー §11 と同じ）
- レビューが提案した docs のフォルダ構成（§1 の決定による）
- シムの計算順序や結果を変えること（S5 は形だけを変える）
- 数値目標（行数・本数）を合格条件にすること。§6 の値は進み具合を測るために使う
