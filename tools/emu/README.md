# CFn 書き出しのエミュレーター測定

[docs/69](../../docs/69-emulator-export-validation.md) の道具。1周の手順と止まる条件は
開発用の手順書（公開しない）。

## 使い方

```bash
bash tools/emu/loop.sh --new-session   # ループの最初の周（周回の数え直し）
bash tools/emu/loop.sh                 # 2周目以降（書き出しから測り直す）
bash tools/emu/loop.sh --reuse .sandbox/emu-export/<前回>   # 台帳だけ直した周（cargo を省く）
bash tools/emu/stop.sh                 # 止める（エミュレーター内の状態は消える）
```

手で CLI を打つときは `source tools/emu/env.sh` の後、必ず
`aws sts get-caller-identity` で Account が `000000000000` であることを見る。

## 中身

| ファイル | 役割 |
|---|---|
| `Dockerfile` / `start.sh` / `stop.sh` | 公式 RPM からイメージを作り、`127.0.0.1:9297` だけで起動・停止する。テレメトリ off |
| `env.sh` | 手で CLI を打つための接続先（実 AWS の資格情報を外す） |
| `crates/game_app/tests/emu_export.rs` | **書き出し入口**。`EMU_EXPORT_DIR` があるときだけ CFn と `manifest.json` を書く。普段はケースが組めて書き出しを通ることだけを見る |
| `deploy.py` | 1本ずつ `create-stack` → 結果 → 削除。**STS で Account を確かめてから動く**。結果は `.sandbox/emu/<実行ID>/` |
| `triage.py` | 分類台帳と突き合わせ、回帰・新規・解消と「次の1件」を出す |
| `triage.tsv` | **分類台帳**（1行＝1つの拒否の型）。裏付けの無い分類・テスト名の無い修正済は `triage.py` が拒む |
| `loop.sh` | 上の全部を1周。**周回の上限・進展なしで止まる** |

## 終了コード（`loop.sh`）

| | |
|---|---|
| 0 | 未分類も回帰も無い（`次: なし` なら完了） |
| 1 | 未分類がある |
| 2 | 分類台帳の誤り |
| 3 | 回帰がある |
| 4 | 前提を満たさない（他の cargo が走っている・空きメモリ 20% 未満） |
| 5 / 6 | 書き出し／デプロイの失敗 |
| 7 | 進展なし（同じ「次の1件」が3周） |
| 8 | 周回の上限（`EMU_MAX_ITER`・既定 6） |

## やらないこと

- `tools/check.sh` やコミット前ゲートへの組み込み（Docker と 2GiB が要る）
- 実 AWS へのデプロイ、`cdk deploy`
