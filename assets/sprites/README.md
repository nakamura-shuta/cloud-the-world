# スプライトアセット仕様（AI生成→取り込みパイプライン）

## 置き場所とファイル名

生成AIの出力（サイズ不問・PNG推奨）を **`assets/sprites/raw/`** に以下の名前で置く:

| ファイル名 | 用途 | 最終サイズ（こちらで変換） |
|---|---|---|
| `tile_light.png` / `tile_dark.png` | 地面タイル明/暗（市松） | 64×32 菱形 |
| `alb.png` | ALB（ゲート/ロータリー） | 64×48 |
| `ec2.png` | EC2（オフィスビル） | 64×96 |
| `rds.png` | RDS（銀行/金庫） | 64×80 |
| `asg.png` | Auto Scaling（同じビルが3棟束） | 64×96 |
| `fargate.png` | Fargate（積んだ貨物コンテナ） | 64×72 |
| `lambda.png` | Lambda（呼ばれたときだけ現れる無人窓口） | 48×48 |
| `cloudfront.png` | CloudFront（2連の屋台） | 64×48 |
| `elasticache.png` | ElastiCache（保冷ロッカーの壁） | 64×48（**中身は 64×46・上2pxは透明**） |
| `sqs.png` | SQS（ホッパー付きの仕分けコンベア） | 64×64（**中身は 57×64・左右に余白**） |
| `s3.png` | S3（倉庫） | 64×64 |
| `dynamodb.png` | DynamoDB（鍵で一区画へ直行する回転式保管庫） | 64×64（**中身は 64×56・上8pxは透明**） |
| `apigateway.png` | API Gateway（街の入口の総合案内所つき受付ゲート） | 64×64（**中身は 64×59・上5pxは透明**） |
| `bedrock.png` | ⚠️ **Bedrock（空に浮かぶ飛行船）** | 64×104（⚠️ **中身は 64×68・下36px が透明**——**浮かせるため**） |
| `cloudwatch.png` | ⚠️ **CloudWatch（見張り塔）** | 48×84（⚠️ **生成は 948×1660・比 1.75** で、**その比のまま縮めたので歪みが無い**。⛔ **64 の族より細い**——**幅48 は `lambda` と同じだが、高さ84 は他に無い**） |
| `badge_key_blocked.png` | ⚠️ **建物に付く印**（白い円・金の鍵・赤い斜線＝**権限に問題がある**） | 20×20（⚠️ **建物ではない**——下記の別扱い） |
| `dot_person.png` | リクエスト（歩行者） | 16×16 |
| `dot_car.png` | リクエスト（車、任意） | 16×16 |
| `construction.png` | 工事中ビル（任意・クラウド庭園用） | 64×96 |

- **バリアント専用外観**: `<service>_<variant>.png`（例: `ec2_t3.small.png`）を置くと、そのインスタンスタイプ専用の絵として共通画像より優先される。無い場合は共通画像がカタログの `scale` 倍率で拡大表示される
- 最終加工（縮小・背景キー抜き）は下記のコマンドで行う。
  ⚠️ **`tools/` に取り込みツールは無い**（2026-08-14実測）——**この文書は在る前提で書かれていた**。
  ⚠️ **手で叩く1行を正本にする**（片方だけ古くなるのを避けるため、スクリプトは作っていない）:

  > ⚠️ **`crates/sprite_prep` は在るが、既に古い**（2026-08-17実測）——
  > ⚠️ **`SPECS` に `elasticache` と `dynamodb` が無く、`sqs` は不採用の 64×32 のまま**である。
  > ⚠️ **`cargo run -p sprite_prep` を走らせると、`raw/` に在る全部を作り直す**ので、
  > **SQS が却下版の寸法へ戻り、他も `box` から `Nearest` へ落ちる**（輪郭の1pxが飛ぶ）。
  > ⚠️ **走らせないこと。** ⚠️ **消すか直すかは別途判断する**（この回では触っていない）。

  ```bash
  # <name> と最終サイズ <W>x<H> は上の表を見る。<H2> は縦横比を保った中身の高さ
  magick assets/sprites/raw/<name>.png -fuzz 12% -transparent '#FF00FF' -trim +repage \
    -filter box -resize '<W>x<H2>!' -background none -gravity south -extent <W>x<H> \
    assets/sprites/<name>.png
  ```

  ⚠️ **切り落としが要るものは `-trim` の直後に `-crop` を挟む**（2026-08-18・`eventbridge`）:

  ```bash
  # 右上に浮いていた小包を落とす（1378x788 の上118px を捨てる）
  magick assets/sprites/raw/mail-sorting-hub.png -fuzz 12% -transparent '#FF00FF' -trim +repage \
    -crop 1378x670+0+118 +repage \
    -filter box -resize '64x31!' -background none -gravity south -extent 64x40 \
    assets/sprites/eventbridge.png
  ```

  ⚠️ **`-filter box`（面積平均）であって point ではない**（2026-08-14に実測して変更）——
  **既存の絵が既にそうだった**（`cloudfront.png` は 64×48 で **1466色**。
  ニアレストネイバー縮小なら元の限られた色数のまま残るはずで、残っていない）。
  ⚠️ **point で作ると輪郭の1pxが飛んで点線になる**（実際に比べて確かめた）。
  ⚠️ **`-gravity south`** は**アンカーが底辺中央**だから——**余白は上に置く**。
  **地面に立つ絵はこれでよい**（**絵の底＝マスの底**になる）。

  ⚠️ **ただし「浮いている」絵だけは `north`**（**余白を下に置く**）——
  **2026-08-20 の `bedrock.png`（飛行船）が唯一**。
  ⚠️ **south のまま作ると、余白が上に付いて絵がマスに接地して見える**
  （**実際に作って気付いた**）。**浮かせたいなら向きを逆にすること**。
- 透過背景で出せるツールならそのまま、無理なら**背景を単色マゼンタ(#FF00FF)**で生成
- **AWSのロゴ・商標マークを絵に入れない**（名称はゲーム内テキストのみで表示）
- 生成に使ったツール名・日付を下の台帳に記録すること（ライセンス出所管理）

## 生成台帳

| 日付 | ファイル | 生成ツール | 備考 |
|---|---|---|---|
| 2026-07-28 | ~~ec2.png / alb.png / rds.png / construction.png / dot_person.png / dot_car.png / tile_light.png / tile_dark.png~~ | 「AWS City」（ユーザー申告のセッション名・基盤サービス不明） | ⚠️ **2026-12-23 に8点とも作り直して置き換えた**（次の行）——**生成元を確かめられず、公開前に再配布の可否を判断できなかったため** |
| 2026-12-23 | ec2.png / alb.png / rds.png / construction.png / dot_person.png / dot_car.png / tile_light.png / tile_dark.png | **OpenAI ImageGen（Codex 内蔵の画像生成）**（⚠️ **ツール名は利用者申告**） | **プロンプトは下に全文記録**（「2026-12-23 の作り直し」）。**AWSロゴ・商標・文字・数字なしを利用者が目視確認済み**。建物・人・車はマゼンタ背景から抜いて縮小: ec2 334×787→41×96、alb 1445×511→64×23（上25px 透明で 64×48）、rds 787×799→64×65（64×80）、construction 725×1428→49×96（64×96）、dot_person 466×881→8×16、dot_car 529×458→16×14（どちらも中央寄せで 16×16）。⚠️ **タイル2枚は全面の正方形テクスチャ**（1254×1254）を `64x32!` へ縮め、**旧タイルの菱形の透明度をそのまま写した**（下のコマンド）。⚠️ **地面の色が緑の芝から灰緑の舗装へ変わった**。⚠️ **明るさを 55% に落とした**（`-modulate 55,100,100`）——**生成のままでは VPC（青）・Subnet（緑）の枠線と混ざって見にくかった**（2026-12-23 実機・利用者指摘）。100/70/55/45% を枠線つきで並べて 55% を選んだ |
| 2026-07-31 | lambda.png（**v3が採用版**。v1/v2/v2.5は不採用——理由は下表） | **OpenAI 組み込み画像生成（image_gen）** | **プロンプトは下に全文記録**（v1プリアンブル＋Lambdaの被写体ブロック v2）。**v1（オレンジ）はALBと色が衝突**したため**ライムグリーンで再生成**。1774×887 → 48×48。**AWSロゴ・商標・文字が入っていないことを目視確認済み** |
| 2026-07-31 | s3.png / cloudfront.png / sqs.png / asg.png / fargate.png | **OpenAI 組み込み画像生成（image_gen）** | **プロンプトは下に全文記録**。色は既存と衝突しないよう事前に割り当て（下表）。**9体を並べて色・シルエット・48〜96pxでの潰れを確認済み**。**AWSロゴ・商標・文字なしを目視確認済み** |
| 2026-08-14 | sqs.png（**v2**。v1 は 64×32 で不採用——理由は下表） | **Codex の画像生成** | **プロンプトは下に全文記録**。1254×1254（中身 915×1024）→ 57×64 → 左右に余白で 64×64。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **色は変えていない**（アンバー黄＋黒黄ハザード） |
| 2026-08-14 | elasticache.png | **Codex の画像生成**（出力は `~/.codex/generated_images/`。⚠️ **ツール名は利用者申告**） | **プロンプトは下に全文記録**。1536×1024（中身 1097×788）→ 64×46 → 上2px 透明で 64×48。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **色は白＋アイスブルー**——**Fargate のスチールグレー＋シアンと近い**ので、**盤面で並べての確認は未**（下表の注記） |

| 2026-08-18 | eventbridge.png | **Codex の画像生成**（⚠️ **ツール名は利用者申告**。原本 `raw/mail-sorting-hub.png`） | **プロンプトは下に全文記録**。1774×887（**マゼンタ背景**・中身 1378×788）→ ⚠️ **右上の小包を切り落として** 1378×670 → **64×31** → 上9px 透明で **64×40**。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **盤面でいちばん低く横に広い**（配るので幅が要る）。⚠️ **小包を落としたのは、64px では4px の点になり塵に見えた**ため——**扇形の4本の腕だけで「配る」が読める**。⚠️ **色は紫の筐体＋シアンの発光**で、**RDS の紫より青く暗い**（`service_color` も同じ向きに合わせた） |
| 2026-08-18 | badge_key_blocked.png | **Codex の画像生成**（⚠️ **ツール名は利用者申告**）＋ ⚠️ **派生は機械的**（下記「印の絵」） | ⚠️ **これだけ扱いが違う**。1254×1254（白い線画・**背景は初めから透明**）→ **円の内側を白で塗る** → **鍵だけ金 `#F5CC55`** → **状態ごとに円を塗り分けて 20×20 を2枚**。**AI 生成は1回きり**で、**2枚とも同じ元画像からの派生**。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **16 と 20 を実機の1.4倍で並べて 20 を選んだ**（16 は鍵の歯がぎりぎり）。⚠️ **未接続の黄（7×7）と並べても、形で分かれることを確認済み**。⚠️ **2026-08-18 に鍵を `#D4A017` → `#F5CC55` へ明るくした**（実機——**赤い円の上で沈んで読めなかった**）。⚠️ **赤と灰で見え方が逆になる**（**暗い金は赤で沈み、明るい金は灰で浮く**）ので、**「すぐ直すべき」赤のほうを優先した** |
| 2026-08-17 | apigateway.png | **Codex の画像生成**（⚠️ **ツール名は利用者申告**） | **プロンプトは下に全文記録**。1402×1122（中身 1010×929）→ **64×59** → 上5px 透明で 64×64。**AWSロゴ・商標・文字なしを目視確認済み**（⚠️ **看板は矢印3本のみで字が無い**——**プロンプトで `no letters, no numbers, no text of any kind` を明示した**）。⚠️ **ALB・CloudFront・EC2・Lambda と並べて 64px で見分けが付くことを確認済み**——**ALB は低く横長の橙、これは背丈のある赤紫の四阿**。⚠️ **遮断バーだけ赤白の縞で CloudFront の日除けと同じ配色**だが、**面積が小さく混同しない**（並べて確認済み） |
| 2026-08-17 | dynamodb.png | **Codex の画像生成**（⚠️ **ツール名は利用者申告**） | **プロンプトは下に全文記録**。1774×887（中身 876×765）→ **64×56** → 上8px 透明で 64×64。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **RDS・Fargate・ElastiCache・S3 と並べて 64px で見分けが付くことを確認済み**——**丸いのはこれだけ**。⚠️ **Fargate の絵は青いコンテナ**なので、**盤面の箱色（ティール）で心配していた衝突は起きない** |
| 2026-08-19 | sns.png | **Codex の画像生成**（⚠️ **ツール名は利用者申告**） | ⚠️ **台帳への記録が漏れていた**（2026-08-20 に気付いて追記）——**プロンプトの全文は残っていない**。478×1367（中身）→ **39×112** → **左右に余白で 64×112**。⚠️ **盤面でいちばん高い**（既存の最高は EC2 の 96）。⚠️ **色は黄緑**——**既存13色で空いていた唯一の色相**で、**赤は過負荷の赤いビルと混ざるので使えなかった**。⚠️ **同じ `Role::EventRouter` の EventBridge（紫・高さ40）とは高さで完全に分かれる** |
| 2026-08-20 | bedrock.png | **利用者の画像生成**（原本 `raw/bedrock.png`） | **プロンプトは下に全文記録**。1024×1536（**マゼンタ背景**・中身 954×1008）→ **64×68** → ⚠️ **下36px を透明にして 64×104**。**AWSロゴ・商標・文字なしを目視確認済み**。⚠️ **既存で唯一「浮いている」**——**余白を下に置く**（**既存はすべて上に置いていた**）。⚠️ **88 / 96 / 104 を作ってタイル上で比べた**——**88 ではゴンドラがタイルに掛かって接地して見えた**。⚠️ **色は藍＋真鍮**で、**EC2 の青（H=220）と近い**が、**紡錘形＋尾翼は既存に無い輪郭**なので混同しない（並べて確認済み） |

## 2026-12-23 の作り直し（8点）

### プロンプト

建物・人・車は**共通プリアンブル（v1）**に被写体ブロックを足し、全部に次の1文を足した:

```
Original game asset. No logos, trademarks, text, letters, numbers, or watermarks.
```

| ファイル | 被写体ブロック | 利用者が足した文 |
|---|---|---|
| ec2.png | `a small modern office building, tall and narrow, blue color scheme, rows of lit windows, small server antenna on the rooftop, footprint fits a single isometric tile` | — |
| alb.png | `a low wide traffic gate with a small roundabout, orange color scheme with cream trim and dark orange shadows, three open lanes passing through, few but large details, must stay readable when scaled down to 64x48 pixels, very low and wide, fitting a single isometric tile` | `Use a distinctly saturated warm orange; no yellow-green.` |
| rds.png | `a sturdy bank vault building with a heavy round vault door on the front, purple color scheme with gold trim and dark purple shadows, thick stone walls, few but large details, must stay readable when scaled down to 64x80 pixels, medium-tall, fitting a single isometric tile` | `Use distinctly red-leaning royal purple rather than blue-purple.` |
| construction.png | `an office building under construction, light sky-blue steel frame with scaffolding, one orange tower crane beside it, some floors unfinished, few but large details, must stay readable when scaled down to 64x96 pixels, tall and narrow, fitting a single isometric tile` | — |
| dot_person.png | `one tiny pedestrian walking, simple chunky shapes, warm colors, must stay readable when scaled down to 16x16 pixels` | `Depict exactly one isolated full-body walking human sprite, with an orange shirt and brown trousers. The person is the entire subject, centered and large enough to crop. No buildings, scenery, ground tile, pavement, or other objects anywhere. Use a square canvas.` |
| dot_car.png | `one tiny compact car seen from the isometric angle, simple chunky shapes, bright color, must stay readable when scaled down to 16x16 pixels` | — |

⚠️ **タイル2枚はプリアンブルを使わない**（プリアンブルは斜めから見た単体の物を求める）:

```
top-down flat seamless square ground texture, pixel art, 16-bit SNES era style,
limited color palette, crisp clean pixels, no objects, no text, fills the whole square
```

- tile_light.png: 上に `light grey-green paved ground` を足す
- tile_dark.png: 上に `slightly darker grey-green paved ground, same style as the light one` を足し、さらに
  `Use the newly generated light ground texture as the visual reference. Preserve its paving pattern, texture scale and muted grey-green palette. Shift the whole texture only slightly darker (approximately 10–15% lower brightness), suitable for alternating checkerboard tiles. Full-bleed square.`
  を足して、**tile_light を参照画像として渡した**

### 加工

建物（`south`）と人・車（`center`）は上の1行と同じ。**中身の縦横比を保ち、枠に収まる最大の大きさ**にした。

```bash
# タイル: 全面テクスチャを 64x32 へ縮め、菱形の透明度を旧タイルから写す（<old> は置き換え前の完成品）
magick assets/sprites/raw/tile_light.png -filter box -resize '64x32!' -modulate 55,100,100 \
  \( <old>/tile_light.png -alpha extract \) -alpha off -compose CopyOpacity -composite \
  assets/sprites/tile_light.png
```

⚠️ **菱形の透明度は旧タイルの物を流用している**——**次にタイルを作るときも、今の `tile_light.png` の透明度を写せばよい**。

## ⚠️ 印の絵は扱いが違う（2026-08-18・`badge_key.png`）

⚠️ **建物のスプライトではなく、建物に付く印**である（docs/55 §5.2）。**3つ違う**:

| ⚠️ **アイソメトリックにしない** | **正面向きの平らな絵**。⚠️ **共通プリアンブルは「2:1 のアイソメトリック投影」を要求している**ので、**そのまま使うと斜めの鍵が出る**——**印だけ別のプリアンブルを使う** |
|---|---|
| ⚠️ **白と黒だけで描く** | ⚠️ **ゲーム側で色を掛けて2状態を作る**（`Required`＝赤 `#E03A2F` ／ `Expected`＝灰 `#B4B4B8`）。⚠️ **色掛けは乗算**なので、**白は染まり、黒は黒のまま**——**元が色付きだと濁る** |
| ⚠️ **マゼンタ背景ではない** | **生成物の背景が初めから透明**だった。⚠️ **キー抜きの1行は使わない** |

### ⚠️ 1枚に統合した（2026-08-18実機・**強さで色を分けない**）

⚠️ **赤（強い）と灰（弱い）の2枚にしていたが、実機で「灰色は OK？」と読まれた**——
**灰色は「無効・中立」に見える**。✅ **印は「権限に問題がある」の1種類**にし、
**強さは選んだときの文言が言う**（docs/55 §6.1）。

⚠️ **`鍵にバッテン` を試したが、20px では×が鍵を食い潰した**——✅ **斜線1本**にした。

```bash
# 「白い円＋黒い輪郭＋金の鍵」（下記 /tmp/gold.png）に、赤い斜線を1本引く
magick /tmp/gold.png -stroke '#D62E22' -strokewidth 150 -draw "line 330,924 924,330" /tmp/blocked.png
magick /tmp/blocked.png -fuzz 20% -fill '#F2F2F4' -opaque white \
  -trim +repage -filter box -resize 20x20 -background none -gravity center -extent 20x20 \
  assets/sprites/badge_key_blocked.png
```

### ⚠️ （履歴）色は掛けずに焼く（2026-08-18・**測って決めた**）

⚠️ **当初は「白い絵1枚 ＋ ゲーム側で色を掛ける」**にしていた。⚠️ **鍵を金にしたくなって崩れた。**

> ⚠️ **Bevy の色掛けは乗算**——**白は染まるが、金 × 赤 = 暗いオレンジ**になり、
> ⚠️ **赤い円に鍵が埋もれて見えなくなる**（**並べて実測**）。

✅ **状態ごとに1枚ずつ焼く**——**状態が2つなので2枚**。⚠️ **3つ目が要るなら3枚目になる。**
⚠️ **利点**: **見えるものがそのままファイルに在る**ので、**目で確かめられる**
（**色掛けだと「絵」と「実際の見え方」が別の場所に散る**）。

### ⚠️ 円の中を白で塗る（**実物にして初めて分かった**）

⚠️ **生成された絵は線画で、円の中が透明だった**——**色を掛けても黒×赤は黒**なので、
⚠️ **赤い円にならず、鍵だけが少し赤くなる**という見た目になっていた。
⚠️ **画面に出して初めて気付いた**（**縮小前の絵では白く見えていた**）。

```bash
# 1) 透明な領域のマスクを作り、外側だけ塗りつぶして「円の内側」を得る
magick assets/sprites/raw/badge_key.png -alpha extract -threshold 50% -negate /tmp/holes.png
magick /tmp/holes.png -fill black -draw "color 0,0 floodfill" -alpha off /tmp/inside.png
# 2) 内側を白で塗り、線画をその上に載せる
magick \( /tmp/inside.png -alpha copy -fill white -colorize 100 \) \
  assets/sprites/raw/badge_key.png -compose Over -composite /tmp/filled.png
# 3) 鍵だけを金にする（**円周の輪郭は黒のまま**）——
#    円のマスクを削って「内側」を得て、そこに在る暗い画素＝鍵だけを置換する
magick /tmp/filled.png -alpha extract -threshold 50% -morphology Erode Disk:30 /tmp/eroded.png
magick /tmp/filled.png -alpha off -colorspace gray -threshold 50% -negate /tmp/darkmask.png
magick /tmp/eroded.png /tmp/darkmask.png -compose Multiply -composite /tmp/keymask.png
magick /tmp/filled.png \( +clone -fill "#F5CC55" -colorize 100 \) \
  /tmp/keymask.png -compose Over -composite /tmp/gold.png

# 4) 赤い斜線を引いて 20×20 へ（**アンカーは中央**——建物と違って底辺基準ではない）
magick /tmp/gold.png -stroke '#D62E22' -strokewidth 150 -draw "line 330,924 924,330" /tmp/blocked.png
magick /tmp/blocked.png -fuzz 20% -fill '#F2F2F4' -opaque white \
  -trim +repage -filter box -resize 20x20 -background none -gravity center -extent 20x20 \
  assets/sprites/badge_key_blocked.png
```

⚠️ **`#` で始まる色をクォートせずに渡さない**——**シェルがコメントとして落とし、
`#E03A2F.png` という名前のファイルができた**（2026-08-18 に実際にやった）。

### プロンプト（印・正本）

```
retro pixel art UI icon, 16-bit SNES era style, limited color palette,
crisp clean pixels, no anti-aliasing, flat front-facing view,
NOT isometric, no perspective, no 3D shading,
single object only, centered with generous empty margins, no drop shadow,
flat solid magenta background (#FF00FF)

a small circular badge token with a key symbol in the middle,
the badge is a filled solid WHITE disc with a thick near-black outline,
inside it a simple old-fashioned key drawn in near-black:
a round bow at the top, a straight shaft, and two square teeth at the bottom,
white and near-black only, no other hues, no grey gradients, no highlights,
the key must stay readable as a silhouette when scaled down to 16x16 pixels,
few but large shapes, thick strokes, no thin 1-pixel lines,
no text, no letters, no numbers
```

⚠️ **`filled solid WHITE disc` と書いたのに線画が出た**——**次に印を作るときは、
`the inside of the circle must be completely filled with solid white, not hollow`
まで書くこと**（**言い方を強めないと通じない**）。

---

## プロンプト（正本）

**docs/08 §6 は「全素材についてプロンプトを台帳に残す」と定めている**のに、
本文が残っていなかった（台帳には「プロンプトv1一式」とだけ書いてあった）。
2026-07-31 にユーザーから v1 の本文を受領して記録する。

### 共通プリアンブル（v1・全アセット共通）

```
retro isometric pixel art game asset, 2:1 isometric projection like SimCity 2000,
16-bit SNES era style, limited color palette, crisp clean pixels, no anti-aliasing,
single object only, centered with generous empty margins, no drop shadow,
flat solid magenta background (#FF00FF)
```

### 色の割り当て（**新規生成前に必ず確認する**）

| サービス | 色 | 形の特徴（**色だけに頼らない**） |
|---|---|---|
| ec2 | 青 | 1棟の高いビル（64×96） |
| asg | **ティール** | **3棟が束**（64×96） |
| fargate | **スチールグレー/青＋シアン** | **積んだ貨物コンテナ**（64×72） |
| rds | 紫 | 金庫（64×80） |
| alb | オレンジ | 低く横長のゲート（64×48） |
| cloudfront | **赤＋白ストライプ** | **2連の屋台**（64×48） |
| lambda | ライムグリーン | **実体1台＋淡いシルエット1台**（48×48）＝「呼ばれた分だけ増える」 |
| sqs | **アンバー黄＋黒黄ハザード** | **建物ではない機械**（64×64）——⚠️ **2026-08-14に 64×32 から作り直した**。**低く平たいままでは隣の EC2（96）の3分の1で、荷物が4pxしかなく読めなかった**。⚠️ **壁も屋根も無い**ので建物とは混ざらない |
| s3 | **茶/ベージュ** | シャッター付き倉庫（64×64） |
| **elasticache** | **白＋アイスブルー** | **保冷ロッカーの壁**（2段×3列の扉・1枚だけ開いて発光。64×48）＝「取りに行くと即もらえる」。⚠️ **CloudFront と同じ寸法・同じ `Role::Cache`** なので**輪郭で見分ける**。⚠️ **Fargate（スチールグレー＋シアン）と近い**——**並べての確認が残っている** |
| **apigateway** | **赤紫（ローズ）＋クリーム＋真鍮** | ⚠️ **四阿（あずまや）型の受付**（角錐の屋根・大きなカウンター窓・矢印看板・斜めに上げた遮断バー。64×64）＝「**止まって用件を伝える窓口**」。⚠️ **ALB と同じ `Role::LoadBalancer`** なので**高さで分ける**（ALB は 48 の低い横長ゲート＝通り抜ける）。⚠️ **CloudFront（クリムゾン＋クリーム）と赤系が近い**——**硬い屋根と壁**があるのがこちら（あちらは布の日除けで壁が無い）。**並べて確認済み** |
| **dynamodb** | **深緑＋真鍮** | ⚠️ **円柱**（8つの扇形・1つだけ開いて発光。64×64）——⚠️ **既存はすべて「箱」**なので、**丸いのはこれだけ**。⚠️ **同じ `Role::Database` の RDS（紫の四角い金庫）とは色も形も違う**（並べて確認済み） |
| **sns** | **黄緑** | ⚠️ **細長い塔**（64×112）——**盤面でいちばん高い**。⚠️ **同じ `Role::EventRouter` の EventBridge（紫・40）とは高さで分かれる**。⚠️ **赤は過負荷の赤いビルと混ざるので使えなかった** |
| **bedrock** | **藍＋真鍮＋クリーム** | ⚠️ **空に浮かぶ飛行船**（64×104・**中身は上64×68 で下36px が透明**）——⚠️ **既存で唯一「地面に接していない」**。**紡錘形＋尾翼＋吊り下げたゴンドラ**。⚠️ **EC2 の青と色相が近い**が、**輪郭がまったく違う**（あちらは箱型のビル） |
| construction | 水色＋橙クレーン | 建設中（64×96・庭園用） |

**盤面で隣り合っても見分けがつくこと**が条件。色が近いと、形が違っても
48×48では判別しにくい（v1のLambdaで実際に起きた）。

### 被写体ブロック（サービスごと）

上のプリアンブルに続けて1ブロックだけ足す。**サービス名は絵に入れない**
（AWSのロゴ・商標マーク禁止。名称はゲーム内テキストのみ）。

```
EC2 = オフィスビル（ec2.png）
a small modern office building, tall and narrow, blue color scheme,
rows of lit windows, small server antenna on the rooftop,
footprint fits a single isometric tile
```

```
Lambda = 呼ばれたときだけ現れる無人窓口（lambda.png）※採用版 v3・2026-07-31
a small unmanned service window kiosk that appears only when called,
lime green color scheme with cream highlights and dark green shadows,
the front unit is a solid finished counter window with a small automated
dispenser slot and one blinking status lamp,
behind it exactly ONE more identical unit, drawn as a FLAT SILHOUETTE
filled with a pale desaturated green, no interior details, no outline-only
wireframe, showing that another window appears automatically when it gets busy,
all pixels fully opaque, no transparency, no alpha fade, no thin 1-pixel lines,
few but large shapes, must stay readable when scaled down to 48x48 pixels,
low and small, clearly smaller and less solid than a permanent building,
compact footprint fitting a single isometric tile
```

```
S3 = 倉庫（s3.png）※採用版・2026-07-31
a sturdy storage warehouse with a wide roller shutter door,
warm brown and tan color scheme with cream trim and dark brown shadows,
corrugated metal walls, a few stacked crates visible beside the entrance,
a simple flat roof with a ventilation duct,
few but large details, must stay readable when scaled down to 64x64 pixels,
low and wide, compact footprint fitting a single isometric tile
```

```
CloudFront = 街の入口に並ぶ屋台（cloudfront.png）※採用版・2026-07-31
a row of two small market stalls side by side with striped fabric awnings,
crimson red and cream color scheme with dark red shadows,
open counters facing the viewer, small goods displayed on the counters,
thin wooden poles holding the awnings,
few but large details, must stay readable when scaled down to 64x48 pixels,
very low and wide, clearly wider than tall, fitting a single isometric tile
```

```
SQS = ベルトコンベア（sqs.png）※採用版・2026-07-31
an industrial belt conveyor segment running diagonally,
amber yellow and dark grey color scheme with black-and-yellow hazard stripes,
a few parcel boxes sitting on the belt, simple roller frame and support legs,
no building, no walls, just the conveyor,
few but large details, must stay readable when scaled down to 64x32 pixels,
extremely low and flat, ground-level machinery fitting a single isometric tile
```

```
Auto Scaling = 同じビルが増える（asg.png）※採用版・2026-07-31
three identical narrow office towers standing close together as one cluster,
the front tower fully built, the two behind slightly shorter as if still growing,
teal and blue-green color scheme with cream lit windows and dark teal shadows,
a small connecting walkway between the towers at the base,
few but large details, must stay readable when scaled down to 64x96 pixels,
tall and narrow overall, fitting a single isometric tile
```

```
Fargate = コンテナヤード（fargate.png）※採用版・2026-07-31
a stack of shipping containers on a small platform, three containers stacked neatly,
slate grey and steel blue color scheme with cyan accent panels and dark grey shadows,
container doors with vertical locking bars facing the viewer,
no crane, no people, just the stacked containers and the platform,
few but large details, must stay readable when scaled down to 64x72 pixels,
medium height, compact footprint fitting a single isometric tile
```

> **不採用になった版と、その理由**（同じ失敗を繰り返さないため）:
>
> | 版 | 何が違ったか | なぜ不採用か |
> |---|---|---|
> | **v1** | オレンジ・折りたたみブース | **ALBが既にオレンジ**で盤面上で見分けがつかない。ec2(青)とrds(紫)だけ見て「オレンジは空いている」と判断したのが誤り——**既存全アセットを確認する** |
> | **v2** | ライムグリーン・折りたたみブース | 色は解決したが、**「増える」が絵に無い**。見立てを「呼ばれたときだけ現れ、混雑に応じて自動で増える無人窓口」へ変更（2026-07-31ユーザー指定） |
> | **v2.5** | 後方2台を `OUTLINE ONLY` の輪郭線で | **48×48に縮小すると輪郭線が破線に千切れてノイズになる**——1px線をニアレストネイバーで縮小すると、拾われる行/列と落ちる行/列ができる。**ピクセルアートでは輪郭より塗りのほうが縮小に強い** |
>
> **v3（採用）で効いた3点**: ①後方を**1台に減らす**（48×48に3体は入らない）
> ②`OUTLINE ONLY` → **`FLAT SILHOUETTE filled with a pale desaturated green`**
> ③**`no thin 1-pixel lines`** を明示。

**Lambdaの見立ての根拠**（v3）: 「**呼ばれたときだけ出現し、混雑に応じて自動で増える無人窓口**」
（2026-07-31ユーザー指定）。**ASGの「3棟束」と意味が重なる**ので、**実体感**で描き分けた——
ASGは3棟とも実体のあるビル（台数が増える＝台数分の家賃）、Lambdaは**実体1台＋淡いシルエット**
（同時実行数が増える＝**呼ばれなければ0**）。旧v2の根拠は下記:

学びの核心は **EC2＝常設のビル（家賃がかかる）との対比**
（固定費0・従量課金）なので、**建物の「常設感」を落とす**ことで対比が絵で伝わる。
「呼ばれた瞬間に組み上がり、終わると畳まれる」はコールドスタート（docs/02 §4の
差し替え候補「Lambdaコールドスタート編」）にも繋がる。
屋台は CloudFront が使用済みなので避けた。**色は既存と衝突しないオレンジ**
（EC2=青 / RDS=紫）。**高さは EC2 より低く**（64×64 想定 / EC2は64×96）——
高さの差がそのまま「常設 vs 一時的」の対比になる。

> **見立ては docs/02 の図鑑（4部構成）と対で確定させる**。
> 絵だけ先に決めると、図鑑の①「街では」と食い違う。


```
ElastiCache = 保冷ロッカーの壁（elasticache.png）※採用版・2026-08-14
a bank of refrigerated pickup lockers, a low wide cabinet with SIX large
locker doors arranged in two rows of three, one door standing open and
glowing with a bright cyan light from inside, a small parcel visible in the
open compartment, cool near-white body with ice blue doors and dark navy
shadows, a thin frost rim along the top edge, chunky rounded handles,
few but large shapes, no thin 1-pixel lines, no text, no letters, no symbols,
must stay readable when scaled down to 64x64 pixels,
low and wide, clearly wider than tall, fitting a single isometric tile
```

> ⚠️ **プロンプトは 64×64 と書いてあるが、最終は 64×48 である**——
> **生成された絵の中身が 1097×788（横長）だった**ため、
> ⚠️ **縦に引き伸ばさず、縦横比のまま 64×46 にして上2pxを透明で足した**。
> ⚠️ **次に同じ被写体を作るときは、プロンプト側を `64x48` に直すこと。**

```
DynamoDB = 鍵ひとつで一区画へ直行する回転式保管庫（dynamodb.png）※採用版・2026-08-17
a round rotary storage drum on a low plinth, the flat circular top divided by
radial lines into eight identical wedge shaped compartments, exactly ONE wedge
standing open and glowing with a pale mint light, a single stubby key spindle
standing at the exact center of the drum, a small chute opening on the front of
the plinth with one parcel just delivered onto a short lip,
deep emerald green body with pale mint highlights, a brass colored rim band
around the drum and brass hinges, near black green shadows,
the ring of identical wedges must read as interchangeable slots that could be
extended further, chunky rounded forms, few but large shapes,
no thin 1-pixel lines, no text, no letters, no symbols,
must stay readable when scaled down to 64x64 pixels,
rounded and squat, clearly a cylinder rather than a box, so it never reads like
the rectangular vault standing next to it,
compact footprint fitting a single isometric tile
```

> ⚠️ **「隣の四角い金庫には見えないこと」を明示的に指示した**のが要点——
> **同じ `Role::Database` の RDS と並ぶ**ので、**色だけでなく形で分ける**必要があった。
> ⚠️ **DynamoDB の性質を絵に落とした対応**: **中央の鍵の軸**＝キーで直接引く／
> **同型の8区画**＝増やせるパーティション／**1つだけ開いて光る**＝当たった区画へ直行／
> **正面にもう出ている荷物**＝待たされない。

```
API Gateway = 街の入口の総合案内所つき受付ゲート（apigateway.png）※採用版・2026-08-17
a small civic reception pavilion standing at the entrance of a district,
rose magenta and cream color scheme with dark plum shadows and brass trim,
one wide open service counter window facing the viewer with a thick brass ledge,
a solid hard roof with a deep overhang shading the counter,
one THICK striped barrier bar beside the counter, raised diagonally upward,
a small blank direction signboard on the roof edge bearing three simple arrow
shapes pointing different ways, no letters, no numbers, no text of any kind,
solid walls, not a fabric awning, not a market stall,
few but large shapes, no thin 1-pixel lines, all pixels fully opaque,
must stay readable when scaled down to 64x64 pixels,
medium height, clearly taller than a low road gate,
compact footprint fitting a single isometric tile
```

> ⚠️ **「布の日除けではない・屋台ではない」を明示的に指示した**のが要点——
> **CloudFront が既に「クリムゾンの2連屋台」**なので、**赤系が近い分、
> 壁と硬い屋根の有無で分ける**必要があった。
> ⚠️ **もう一つの隣人は ALB**（**同じ `Role::LoadBalancer`**）——
> **`clearly taller than a low road gate` で背丈を離した**。
> ⚠️ **API Gateway の性質を絵に落とした対応**: **カウンター窓**＝受け付けてから通す
> （素通りのゲートではない）／**矢印3本の行先看板**＝経路で行先が変わる（ルーティング）／
> **遮断バー**＝流量制限と認可／**四阿の常設感が薄い小屋**＝実体は持たず取り次ぐだけ。

```
EventBridge = 無人の仕分けハブ（eventbridge.png）※2026-08-18

```
isometric pixel art game asset, 2:1 isometric projection like SimCity 2000,
16-bit SNES era style, limited color palette, crisp clean pixels, no anti-aliasing,
single object only, centered with generous empty margins, no drop shadow,
flat solid magenta background (#FF00FF)

a small automated mail sorting hub with no staff and no doors,
a low hexagonal pedestal with a glowing central hub on top,
three or four short chutes fanning outward from the hub in different directions,
each chute ending in an open mouth pointing away, one small parcel in flight
above one of the chutes, deep indigo and violet color scheme with pale cyan
glow on the hub and cream chute rims, dark indigo shadows,
the fan-out shape must read as "one thing in, several out",
no walls, no roof, no windows, nothing that looks like an occupied building,
few but large shapes, no thin 1-pixel lines,
must stay readable when scaled down to 64x64 pixels,
low and wide, compact footprint fitting a single isometric tile
```

> ⚠️ **狙いは3つ**——**扇形に広がる樋**（**「1つ入って複数出る」が形になる**。
> **この街で fan-out を表す絵は初めて**）／**人も扉も無い**（**サーバレス**——
> **Lambda と同じ「常設感の無さ」を、壁と屋根を持たないことで出す**）／
> **藍・すみれ＋淡いシアン**（**空いている色**。**SQS のアンバー黄とも別**——
> **あちらは一列のコンベア、こちらは放射状**）。
>
> ⚠️ **`one small parcel in flight` は絵には出たが、最終素材では切り落とした**——
> **64px では4px の点になり、塵に見えた**。⚠️ **次に作るなら小包は樋に触れさせること**
> （**浮かせると縮小で分離してしまう**）。
> ⚠️ **プロンプトは 64×64 と書いてあるが、最終は 64×40 である**——
> **`low and wide` のほうが効いて 1378×670（≒2:1）で出た**。
> ⚠️ **次に同じ被写体を作るときは、プロンプト側を `64x40` に直すこと。**


SQS = ホッパー付きの仕分けコンベア（sqs.png）※採用版 v2・2026-08-14
an industrial parcel sorting station, a short belt conveyor on a sturdy raised
steel frame with thick support legs, a tall boxy hopper chute rising above one
end of the belt and feeding parcels onto it, four large parcel boxes queued
along the belt, amber yellow and dark grey color scheme with black-and-yellow
hazard stripes on the frame and on the hopper,
no building walls, no roof, no doors, clearly machinery rather than architecture,
few but large shapes, no thin 1-pixel lines, no text, no letters, no symbols,
must stay readable when scaled down to 64x64 pixels,
roughly as tall as it is wide, fitting a single isometric tile
```

> ⚠️ **v1（64×32・2026-07-31）が不採用になった理由**（2026-08-14実機指摘）——
> **絵そのものは良かったが、寸法が小さすぎた**。⚠️ **隣の EC2 が 96px なのに 32px**で、
> **荷物が4pxしか無く「何の機械か分からない」**。
> ⚠️ **`texture_px` を伸ばすだけでは縦に1.5〜2倍歪む**ので、**高さの出る被写体（ホッパー）を足して作り直した**。
>
> ⚠️ **「建物ではない低い機械」という v1 の意図は落としていない**——
> **`no building walls, no roof, no doors` を明示**し、**S3 の倉庫と輪郭で衝突させない**。
> ⚠️ **中身が 915×1024（縦長）だったので、高さを 64 に合わせ幅は 57 のまま中央へ置いた**
> （**縦横比を保つ**）。⚠️ **次に作るときはプロンプトの「roughly as tall as it is wide」を
> 「slightly wider than tall」へ寄せると余白が減る。**

```
Bedrock = 空に浮かぶ飛行船（bedrock.png）※採用版・2026-08-20
a large airship floating high in the air, seen from a slightly low angle,
deep indigo envelope with warm brass fittings and cream trim,
a rounded streamlined hull with three vertical fins at the tail,
a small enclosed gondola cabin hanging beneath the hull on two short struts,
a row of small warm-lit portholes along the gondola,
one large calm glowing lens on the front of the gondola, pale cyan light,
nothing touches the ground, no mast, no mooring tower, no rope, no cable,
no ground, no terrain, no tile, no base plate under the object,
the entire object floats freely with empty magenta space below it,
no letters, no numbers, no text of any kind, no logos,
few but large shapes, thick strokes, no thin 1-pixel lines,
all pixels fully opaque, no transparency, no alpha fade,
must stay readable as a silhouette when scaled down to 64 pixels wide
```

⚠️ **地面に触れない指定を5回重ねた**（`no mast` / `no mooring tower` / `no rope` /
`no ground` / `no base plate`）——⚠️ **生成AIは「置く」方へ寄せがち**なので、**否定を厚くした**。

⚠️ **変換だけ他と違う**——**余白を下に置く**:

```bash
magick assets/sprites/raw/bedrock.png -fuzz 12% -transparent '#FF00FF' -trim +repage \
  -filter box -resize '64x68!' -background none -gravity north -extent 64x104 \
  assets/sprites/bedrock.png
```

⚠️ **`-gravity south` ではない**（**既存はすべて south**）——**south だと余白が上に付き、
飛行船が地面に接地して見える**（**実際に作って確かめた**）。
