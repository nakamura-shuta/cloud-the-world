# 21. Provisioned Concurrency（設計SoW）

> **この文書の役割**: **常時ウォームな実行環境の下限**をシムに入れる。docs/19 §8 の手順5。
>
> 関連: in-flight・並行実行= [19](19-inflight-concurrency.md)（**§2 枠の共有** / **§9 duration**） ／
> 正本化= [20](20-place-and-author.md)（**§1.1 主リソースだけ作る**） ／
> 往復契約= [17](17-roundtrip-contract.md)（**§9.1 主リソースと関連リソース**）
>
> 作成: 2026-08-03。**レビュー2往復で §2.4 の算入式・§2.5 の Qualifier 規則・
> §2.2 の命名を確定**。**実装済み**（2026-08-03）——
> 算入式は `concurrency::{Allocation, allocated_total, unreserved_pool}` の1箇所、
> 止める検査は `concurrency::validate_provisioned`（**リージョン全体の合計**で見る）、
> 射影は `game_app::iac::projection`（Alias/Version から・`Unresolved` は止めない）。
> **単価は未収録**——SKU / rate code / effective date を取れなかったので
> 出荷カタログに数を載せていない（§4 参照）。
>
> **出典**: [Configuring provisioned concurrency for a function](https://docs.aws.amazon.com/lambda/latest/dg/provisioned-concurrency.html)（2026-08-03参照）。
> 以下「実物」と書いた箇所はこのページに基づく。

---

## 0. Reserved と Provisioned は**別のもの**

**混ぜない**。実物の言葉で並べるとこうなる:

| | Reserved（docs/19 で実装済み） | Provisioned（本SoW） |
|---|---|---|
| **何の数** | **同時実行枠の取り置き** | **事前に初期化した実行環境の数** |
| **効き方** | **上限であり下限**（他の関数は使えない） | **常時ウォームな環境の下限**。超えたぶんはオンデマンドへ溢れる |
| **料金** | **追加料金なし** | **確保しているだけで課金**（初期化・実行とは別建て） |
| **狙い** | 重要な関数に枠を確保／下流を守る | **コールドスタートを消す** |

> 実物の記述: 「Reserved concurrency acts as both a lower and upper bound」
> 「Configuring reserved concurrency for a function incurs no additional charges」／
> 「Provisioned concurrency ... pre-initialized execution environments」
> 「Provisioned concurrency runs continually and incurs separate billing from
> initialization and invocation costs」

---

## 1. v1の範囲（**狭く固定する**・2026-08-03ユーザー指定）

| | |
|---|---|
| ✅ **対象** | **固定値の Provisioned のみ**（`ProvisionedConcurrentExecutions` の整数1つ） |
| ❌ **対象外** | **Application Auto Scaling**（実物には在るが、docs/14 順位5「オートスケール」と重なるので今回は扱わない） |
| ❌ **対象外** | ウォームアップの所要時間・環境の入れ替え（実物は初期化コードを定期的に走らせ直す） |

---

## 2. 決めること

### 2.1 モデル: **常時ウォームな環境の下限**（Reserved と混ぜない）

```
provisioned = その関数の「いつでも即応できる環境の数」
到着スロット需要（docs/19 §3 の rps × duration）のうち
  ├─ provisioned に収まるぶん  → **ウォーム**（コールドスタートなし）
  └─ 溢れたぶん                → **オンデマンド**（コールドスタートあり・§2.2）
```

> **`admit` の受付判定そのものは変えない**。Provisioned は「**どれがウォームか**」を分けるだけで、
> **枠に入れるかどうか**は Reserved とアカウント枠が決める（docs/19 §3）。
> ここを混ぜると、docs/19 で `dt` 非依存にしたばかりの契約が崩れる。

### 2.2 コールドスタートは **`duration` に混ぜず、別の観測にする**

**`duration_sec` は「この関数の実行時間」のまま**（docs/19 §9）。コールドスタートは
**溢れたぶんにだけ乗る追加のレイテンシ**として別に持つ。

| 観測 | 意味 |
|---|---|
| **`on_demand_spillover_rps`** | **Provisioned から溢れて、オンデマンドへ回ったぶん**（rps） |
| `cold_start_ms` | そのぶんに乗せた追加レイテンシ |

> **`cold_start_rps` とは呼ばない**（2026-08-03レビュー指摘）——
> 状態を持たず「毎tickの溢れをすべてコールドスタート」とする以上、
> **これは実際のコールドスタート回数ではない**。
> オンデマンドの環境が**次tickも温かい可能性を捨てた近似**なので、
> 名前も画面の文言も「**追加レイテンシが発生しうる到着**」とする。
> 実測値のように見せると、実物の CloudWatch の数と比べられたときに嘘になる。

> **`duration` に足さない理由**: 足すと**スロット需要（`rps × duration`）まで太る**——
> 実物ではコールドスタートは**初期化の時間**であって、枠の消費とは別の話。
> docs/19 §3 の式に紛れ込ませると、上限の意味が変わってしまう。
>
> **P95 との関係も明記する**——コールドスタートは P95 に乗る。
> 「この関数の実行時間」（インスペクタ）と食い違って見えるので、**画面で説明する**。

**追加レイテンシの値は catalog から引く**（variant ごと。出典を `catalog-provenance.md` に記録）。
**コードに定数で書かない**。

**v1では初期化そのものを並行実行の計算に入れない**（2026-08-03レビュー指摘で明記）——
実物は初期化にも実行環境と時間が要り、`Init Duration` として課金もされるが、
**それを枠の消費として数えるとスロット需要の式が変わる**（§2.2 の理由と同じ）。
**追加レイテンシとしてだけ**表す。

### 2.3 料金は **常時確保分を別建てにする**

実物は「確保しているだけで課金」なので、**実行量に比例しない軸**が要る。

| 軸 | 課金 |
|---|---|
| 既存の `UsageBasis::Served` 等 | 実行したぶん |
| **新設: 確保しているぶん** | `provisioned × 時間`（実行が0でも掛かる） |

> **既存の `UnitUptime` で代用しない**——あれは「ノードが何台立っているか」で、
> Provisioned は**同じノードの中の別の数**である。混ぜると内訳が読めなくなる。
>
> 単価は**一次資料から取り、`catalog-provenance.md` に出典を記録**する（docs/06 の作法）。

### 2.4 Reserved との併用と、アカウント共有枠への算入

**実物の制約をそのまま契約にする**:

| # | 契約 | 実物の根拠 |
|---|---|---|
| 1 | **`provisioned ≤ reserved`**（両方設定したとき） | 「the provisioned concurrency cannot exceed the reserved concurrency」 |
| 2 | **Provisioned はアカウント枠を食う**——**使っていなくても**他の関数が使えなくなる | 「other functions ... must share the remaining 900 units ... **even if `function-a` doesn't use all 100 units**」 |
| 2' | **ただし単純合算ではない**（下記） | `ClaimedAccountConcurrency` の定義 |
| 3 | **未予約の関数のために 100 は残す**——**リージョン全体の合計**が「アカウント枠 − Σreserved − 100」を超えない | 「You can configure up to the Unreserved account concurrency in your account, **minus 100**」 |

#### **算入式**——`reserved + provisioned` と足さない（2026-08-03レビュー指摘）

実物の `ClaimedAccountConcurrency` は

```
allocated = Σ reserved（全関数）
          + Σ provisioned（**予約を持たない関数だけ**）
```

つまり**同じ関数に両方あるとき、枠を取り置くのは `max(reserved, provisioned)`
＝実質 `reserved`**（§2.4 の契約1で `provisioned ≤ reserved` なので）。

> **単純合算すると二重に引く**——`reserved` の中に `provisioned` が含まれているのに、
> もう一度足すことになる。教材として「枠がいくら残っているか」を出す以上、
> ここを間違えると**数が合わない**。
>
> 出典: [ClaimedAccountConcurrency](https://docs.aws.amazon.com/lambda/latest/dg/monitoring-concurrency.html)
> ——「allocated concurrency = the sum of total reserved concurrency and total
> provisioned concurrency (**excluding functions that use reserved concurrency**)」

**実装は `concurrency::unreserved_pool` の1箇所に寄せる**——
docs/19 で「枠の定義を2箇所に割らない」と決めた形をそのまま守る。

3は**教材として効く**——「枠を全部予約すると新しい関数が置けなくなる」を、
数で見せられる。

### 2.5 ⚠️ **どこに載っているか**——`Function` ではなく `Alias` / `Version`

**台帳を見ると `ProvisionedConcurrencyConfig` は `AWS::Lambda::Alias` と
`AWS::Lambda::Version` の行にしかない**。実物も
「provisioned concurrency must be applied to a **specific version or alias** of a function,
not the `$LATEST` version」と言っている。

**ここが docs/20 と正面からぶつかる**:

| | |
|---|---|
| docs/17 §9.1 | `Alias` / `Version` は**関連リソース**——ノードは所有しない |
| docs/20 §1.1 | 配置時に作るのは**主リソース1件だけ**（関連リソースは自動生成しない） |

したがって:

- **取り込んだテンプレート**に Alias/Version があれば、**参照を辿って読める**（§9.1 の導出）
- **ゲーム内で置いた Lambda** には Alias も Version も無いので、**設定できない**

**決めること（提案）**:

| 案 | 内容 | 採否 |
|---|---|---|
| A | **v1は「取り込んだ構成だけ」**——ゲーム内作成の Lambda には Provisioned を設定できない。UIで理由を出す | **推奨** |
| B | 配置時に `Version` + `Alias` も作る | 不採用（docs/20 §1.1 を崩す。ALBのListenerを作らないと決めたのと同じ理由） |
| C | `Function` 直下に置ける独自プロパティを作る | 不採用（**実物に無い形**を正本へ書くことになる） |

> Aを推す理由: **docs/20 で決めた「主リソースだけ」を崩さない**。
> 関連リソースを所有・更新する器（docs/20 §1.5 で別SoWにした）が要るのは同じ話なので、
> **そちらが入ったときにゲーム内作成へ広げる**のが筋。
>
> ⚠️ **v1では「Lambdaを置いてコールドスタートを消す」体験ができない**。
> 取り込んだ構成でだけ効く。**A案で確定**（2026-08-03ユーザー承認）。

#### **どの Qualifier に効くかを固定する**（2026-08-03レビュー指摘）

**PC は `Function` ではなく「どの Alias / Version に届いた呼び出しか」に効く。**
1つの `Function` に **複数の Alias / Version があって、それぞれ別の PC** を持ちうるので、
**`Function` ノードへ単純に合算してはいけない**。

**v1の規則**:

| 条件 | 扱い |
|---|---|
| その `Function` の対象 Qualifier が**ちょうど1つ**で、**モデル化している到着がその Alias / Version を指している** | **射影する** |
| Qualifier が**複数**ある | **`Unresolved`** として報告（どれに効くか決められない） |
| 到着が **`$LATEST`**（Alias/Version を指していない）へ向いている | **`Unresolved`** として報告 |

> 実物も「If your function has an event source, make sure that event source points to the
> correct function alias or version. **Otherwise, your function won't use provisioned
> concurrency environments**」と言っている——
> **指していなければ効かない**のだから、**効くことにして黙って倒さない**。
>
> 報告の形は docs/20 §1.6 の `Unresolved` と同じ（**正本は保持し、効かないことだけ言う**）。

---

## 3. 受入条件

### 正常系

1. **溢れた到着だけにコールドスタートが乗る**——`provisioned` 以内なら追加レイテンシ0
2. **`duration_sec` は変わらない**（スロット需要が太らない）
3. **確保しているだけで課金される**——到着0でも Provisioned の料金が出る
4. **アカウント枠が減る**——Provisioned を増やすと、**使っていなくても**
   他の関数の `unreserved_pool` が減る
5. **算入は二重にしない**——`reserved` と `provisioned` の**両方**がある関数は
   `reserved` のぶんだけ引かれる（`provisioned` を足さない・§2.4）
6. **Qualifier が1つで、到着がそこを指しているときだけ効く**（§2.5）
7. **決定的**——同じ入力で同じ結果。ノードや到着元の列挙順に依らない

### 異常系（**止める**）

8. **`provisioned > reserved`**（両方設定時）→ 構成エラーで止める
   （docs/19 の予約合計と同じ扱い。tick で丸めない）
9. **リージョン全体の合計**が枠を超える → 構成エラーで止める:

    ```
    Σ provisioned（**Reserved を持たない関数だけ**）
        ≤ account_limit − Σ reserved − 100
    ```

    **1件ずつ単独で比べない**（2026-08-03レビュー指摘）——未予約枠900で
    予約なしの2関数に600ずつ設定すると、**各600は900以下でも合計1200で不正**になる。
    **候補を足す・編集するときは、その候補を含めた合計**で検査する。
    **Reserved を持つ関数の Provisioned はこの合計に加えない**——
    既に `Σ reserved` で算入済みで、加えると§2.4と同じ二重算入になる
10. **Qualifier が複数ある** → **`Unresolved`** として報告（**止めない**）
11. **到着が `$LATEST` を指している** → **`Unresolved`** として報告（**止めない**）

> 10・11 を**止めない**のは、**構成として不正ではない**から——
> 実物でも設定はでき、ただ**効かない**だけである。
> 8・9 は実物が**設定を拒む**ので止める。**この線引きを混ぜない**。

### 表示

12. **インスペクタ**に「ウォーム N / 実行中 M」を出す。
    **Reserved の枠表示と混ぜない**（別の数だと分かる形）
13. **溢れたぶんは「追加レイテンシが発生しうる到着」と説明する**——
    **実測のコールドスタート回数のように見せない**（§2.2）
14. **P95 とインスペクタの実行時間が食い違って見える**理由を画面で説明する（§2.2）

---

## 4. まだ決めていないこと

- **コールドスタートの追加レイテンシの値**——variant ごとにいくらにするか。
  実物はランタイム・パッケージサイズ・VPC構成で大きく変わるので、
  **カタログの値として持ち、出典に「代表値」と明記する**必要がある
- **溢れたぶんの料金**——実物は初期化にも課金されるが、v1では
  「確保しているぶん」と「実行したぶん」の2軸だけにする（§2.3）。
  初期化ぶんを別に持つかは未決

### 決着済み（このSoWの中で）

| | |
|---|---|
| **A案**（ゲーム内作成の Lambda では設定できない） | ✅ 2026-08-03ユーザー承認 |
| **溢れた到着に状態を持たせるか** | ❌ **持たない**——毎tickの溢れをそのまま扱う近似。
docs/19 で `in_flight` の持ち越しを廃したばかりなので、同じ形を戻さない。
そのぶん**実測値のように見せない**（§2.2 の命名） |
