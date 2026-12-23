"""Lambda（`AWS::Lambda::{Function,Alias,Version}`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない

**キーは全て `<型>.<プロパティ>` で修飾する**——`Description` / `FunctionName` /
`FunctionScalingConfig` / `ProvisionedConcurrencyConfig` が複数リソース型に在り、
修飾しないと**1つの判断が複数行へ黙って適用される**（生成器がエラーにする）。

## `MemorySize` が実際に何に効いているか（実装から確認）

`catalog.ron` の variant は `mem-128` / `mem-1024` で、**メモリ設定そのもの**。
効果を実測すると:

| | mem-128 | mem-1024 |
|---|---|---|
| `capacity_rps` | 400 | **400（同じ）** |
| `base_latency_ms` | 45 | **15** |
| duration課金の `pt_to_unit` | 0.005625 | **0.015** |

つまり **レイテンシと料金には効いているが、容量には効いていない**。
docs/16 §3.3 が決めた「LambdaのCPUはメモリ設定から導出する」は**まだ入っていない**
（S3が保留中）。この事実を note に書く——「✅効いている」とだけ書くと、
容量にも効いていると誤解される。

## 並行実行の扱い（A-2の焦点）

`ReservedConcurrentExecutions` は **2026-08-03に ✅（モデル化・効いている）へ昇格**した
（docs/19 手順3）。シムが同時実行数を持ち、リージョンごとのアカウント枠を
需要比で配るようになったので、予約は**その関数の上限**であると同時に
**未予約プールから取り置く**ものとして効く。

⚠️ **タプルの2つ目は `sim_effect`**（`property_ledger.py::apply_judgements` が
`state, effect, cdk, cli, note` に展開する）。2026-08-02にTSV側だけ `➖ → 🔨` へ
手で直し、**ここが `➖` のまま残っていた**——再生成すれば黙って `➖` に戻る状態だった。
TSVは生成物なので、**直すのは必ずここ**。

`ProvisionedConcurrencyConfig` / `FunctionScalingConfig` は引き続き
**docs/16 §3.2 で別SoWへ送った**項目なので📦。
ただし **`sim_effect` は 🔨**——実物では効く（レイテンシ・追加料金）ので
`➖`（実物でも影響しない）は嘘になる。

## 感度

`Function.Environment`（環境変数）と `Function.Code`（`ZipFile` でインラインコードを
持てる）は **`may-secret`**——どちらも**自由記述に資格情報が入りうる**。
スキーマ走査では Lambda に「秘密の本文」と分類できる葉は無かったので `SENSITIVE_PATHS` は空。

cli_flag は `aws lambda {create-function,create-alias,publish-version,put-function-concurrency,
put-function-recursion-config,put-provisioned-concurrency-config} help` をローカル実行して照合した。
**並行実行系は `create-function` に無く別コマンド**——ここを確かめずに書くと、
「CFnには在るのにCLIには無い」ように見えて判断を誤る。
cdk_prop は `aws-cdk-lib.aws_lambda.Function` 系で確実なものだけ書き、
**一対一でないものは「部分対応」と明記**する（EC2で受けた指摘と同じ扱い）。
"""

# IAM を指す行に共通の注記（docs/55 §8.2）。行ごとに写さず、ここから足す（写すと片方だけ古くなる）。
COMMON = (
    '⚠️ **2026-08-18 に 📦 から ✅ へ上げた**（docs/55 §8.2 段2）——⚠️ **📦 は編集できない**ので、**取り込んだ Role を手で指せなかった**。⚠️ **「シムに効かない」と「設定できない」は別**である（docs/54 §11 の `createOnly` と同じ判断）。⚠️ **`sim_effect` は ➖**——**実物でも性能・料金には影響しない**。⚠️ **🔨 にしない**（2026-08-18 レビュー指摘）——**🔨 は「実物では効くが、このシムがまだ見ていない」**であり、**権限を予測に入れる気は無い以上、将来の実装漏れとして登録するのは嘘**である。'
)

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ✅ モデル化
    # =========================================================================
    "Function.MemorySize": ("✅", "✅", "memorySize", "--memory-size",
        "**variant そのもの**（`mem-128` / `mem-1024`）。**レイテンシと料金に効いている**"
        "——`base_latency_ms` 45→15ms、GB秒課金の `pt_to_unit` 0.005625→0.015。"
        "**ただし容量には効いていない**（`capacity_rps` は両方400）——"
        "docs/16 §3.3 の「CPUはメモリ設定から導出」はS3保留中で未実装。"
        "実単位化が入れば容量にも効く"),
    "Function.VpcConfig": ("✅", "🔨", "vpc / vpcSubnets / securityGroups", "--vpc-config",
        "**VPC Lambda か通常の Lambda か**——実システムの選択肢として大きい"
        "（2026-07-31ユーザー指摘）。中身は `SecurityGroupIds` + `SubnetIds` + `Ipv6AllowedForDualStack`。"
        "**近似**: 現行の門（docs/07）はSGを開閉2値で表すだけで、グループIDもサブネットも持たない"
        "（RDSの `VPCSecurityGroups`・ALB/EC2の SG と同じ扱い）。"
        "**§11のパブリック/プライベート可視化にも直結**する。"
        "**CDKは部分対応**——`vpc`/`vpcSubnets`/`securityGroups` の3propsに割れる"),
    "Function.EphemeralStorage": ("✅", "✅", "ephemeralStorageSize", "--ephemeral-storage",
        "`/tmp` の容量。**512MBを超えると課金される**ので料金構造に効く。"
        "**2026-08-04に `sim_effect` を✅へ**（docs/22 手順2）——"
        "超過ぶん（GB）× 枠を握る時間 × 実行回数 を **GB秒**として課金する。"
        "単価は Pricing API から実取得（`catalog-provenance.md#aws-lambda-mem-128-ephemeral-storage`）。"
        "Fargateの `TaskDefinition.EphemeralStorage` を✅にしたのと**同じ基準**"
        "（同一サービス内の課金。CloudWatch料金で📦にした `Monitoring` とは別）"),
    "Function.Architectures": ("✅", "✅", "architecture", "--architectures",
        "x86_64 / arm64。**arm64は実行時間ベースの単価が20%安い**（duration / provisioned）。"
        "**2026-08-04に✅へ昇格**（docs/22 §4.2・手順2'-b）——"
        "**variantは `MemorySize` × `Architectures` から導出**する形にした"
        "（`mem-128` / `mem-128-arm64`。正本はCFnプロパティで、variantは導出値）。"
        "**リクエスト単価と `/tmp` は同額**（安くなるのは実行時間ベースの2軸だけ）。"
        "**性能差は付けていない**——`capacity_rps` / `base_latency_ms` / `cold_start_ms` は"
        "x86_64 と据え置き（ワークロード次第で一次資料に数値が無い・決定5）。"
        "**未指定は正本へ書き足さず、導出のときだけ x86_64** として扱う（決定3。"
        "`mem-128` を置いても `Architectures` は書かない）。"
        "**要素がちょうど1つのリスト**だけ読み、空・複数値・参照式・未対応値は"
        "`Unplaced`（汎用外観＋「シムに効いていない」報告）"),
    "Function.Tags": ("✅", "🔨", "", "--tags",
        "**コスト配分タグ**（docs/15）。CDKはL2に専用propsが無く `Tags.of(...)` を使う"),

    # =========================================================================
    # 📦 保持のみ — スケーリング（A-2の焦点。効かせると決めたら✅へ昇格）
    # =========================================================================
    "Function.ReservedConcurrentExecutions": ("✅", "✅", "reservedConcurrentExecutions",
        "--reserved-concurrent-executions",
        "**予約並行実行数**（CLIは `create-function` ではなく **`put-function-concurrency`**）。"
        "**2026-08-03に✅へ昇格**（docs/19 手順3）——シムが同時実行数を状態として持つようになった。"
        "**アカウントの並行実行枠（リージョンごと・既定1000）の予約**で、その関数の上限であると同時に"
        "**他の関数から枠を取り置く**（他が使えなくなる）。"
        "※**実行中の環境数やウォーム環境の下限ではない**——環境はオンデマンドで作られる。"
        "シムでの効き方: 到着rps × 実行時間（`base_latency_ms`）を**スロット**に直し、"
        "予約済みは `min(要求, 予約数)`、未予約は残りのプールを需要比で分ける（docs/19 §3）。"
        "**上限は `枠 ÷ 実行時間`**（45msなら約22,000rps）。"
        "**`0` は未設定ではない**——実物の「関数を止める」操作で、全呼び出しがthrottleされる。"
        "**参照式や範囲外の値はシムへ射影できない**ものとして扱い、"
        "既定値へ黙って倒さず理由を画面へ出す（docs/19 §7）。"
        "**同一リージョンの予約合計がアカウント枠を超える構成は構成エラー**（実物でも作れない）"),
    "Alias.ProvisionedConcurrencyConfig": ("✅", "✅", "provisionedConcurrentExecutions",
        "--provisioned-concurrent-executions",
        "**プロビジョニング済み同時実行数**。事前に初期化した環境を用意しておくもので、"
        "効くのは**コールドスタート＝レイテンシ**（と追加料金）。"
        "シムにコールドスタートの概念が無い。**CLIは `put-provisioned-concurrency-config`**（別コマンド）"),
    "Version.ProvisionedConcurrencyConfig": ("✅", "✅", "", "", "同上（バージョンに付ける版）"),
    "Function.FunctionScalingConfig": ("📦", "🔨", "", "",
        "関数単位のスケーリング設定。**未実装の方式は📦**（ASGの予測/ステップスケーリングと同じ扱い）"),
    "Version.FunctionScalingConfig": ("📦", "🔨", "", "", "同上（バージョンに付ける版）"),
    "Function.SnapStart": ("📦", "🔨", "snapStart", "--snap-start",
        "初期化済みスナップショットからの復元（**コールドスタート短縮**）。"
        "レイテンシに効くが、シムにコールドスタートの概念が無い。`writeOnly`"),
    "Function.Timeout": ("✅", "✅", "timeout", "--timeout",
        "**実行時間の上限**。**2026-08-04に✅へ昇格**（docs/22 §4.1・手順1）。"
        "**`duration` の上限ではなく「失敗」**——実物はタイムアウトした呼び出しを"
        "**短縮して成功させない**。シムでの効き方: 時間を3つに分け、"
        "`occupied = min(実行時間, Timeout)` が枠を握る時間、"
        "`timeout_duration = 実行時間 + コールドスタート` が判定用、"
        "超えたぶんは `timed_out_rps` として失敗する（`throttled`・`dropped` と別の箱）。"
        "**追加レイテンシは判定にだけ効き、スロット需要は太らない**（docs/21 の近似と両立）。"
        "**未指定は正本へ書き足さず、導出のときだけ実物の既定3秒**を当てる。"
        "参照式・範囲外は `Unresolved` として報告し「効かない」側へ倒す"),

    # =========================================================================
    # 📦 保持のみ — 何が動いているか
    # =========================================================================
    "Function.Code": ("📦", "➖", "code", "--code",
        "関数の中身（S3参照 / **`ZipFile` でインラインコード** / イメージURI）。"
        "**`ZipFile` の子だけ `may-secret`**——インラインコードに資格情報が書かれうる。"
        "**親ごとマスクしない**（`S3Bucket`/`S3Key`/`ImageUri` はただの参照で、"
        "除外すると秘密を含まない参照まで往復が壊れる。2026-07-31レビュー指摘）。"
        "ゲームに『何が動いているか』の概念が無い"),
    "Function.Handler": ("📦", "➖", "handler", "--handler",
        "エントリポイント。中身の話なのでシムに効かない"),
    "Function.Runtime": ("📦", "🔨", "runtime", "--runtime",
        "**RDSの `Engine`・EC2の `ImageId` と同じ構図**——v1では選ばせない"
        "（Roleで振る舞いが決まる）。中身を選ばせると決めたら✅へ昇格する"),
    "Function.PackageType": ("📦", "🔨", "", "--package-type",
        "Zip / Image。CDKはコンストラクタが別（`Function` vs `DockerImageFunction`）"),
    "Function.ImageConfig": ("📦", "➖", "", "--image-config",
        "コンテナイメージ利用時の上書き（ENTRYPOINT等）。`PackageType=Image` とセット"),
    "Function.Layers": ("📦", "🔨", "layers", "--layers",
        "レイヤーの**参照**（ARN配列）。共有コードの話でシムに効かない"),
    "Function.Environment": ("📦", "➖", "environment", "--environment",
        "環境変数。**`sensitivity=may-secret`**——**自由記述なので資格情報やトークンが入りうる**"
        "（docs/17 §6.1）。保持はするがマスクし、通常セーブには入れない。"
        "**中身を走査して秘密を検出する方式は採らない**"),
    "Function.FileSystemConfigs": ("📦", "🔨", "filesystem", "--file-system-configs",
        "EFSマウントの**参照**。v1にファイルシステムの概念が無い"),

    # =========================================================================
    # 📦 保持のみ — 権限・鍵・運用
    # =========================================================================
    "Function.Role": ("✅", "➖", "role", "--role",
        "実行ロールの**参照**（ARN）。参照であって秘密の本文ではないので保持する。"
        "⚠️ **`required`**（スキーマ実測）——**空のままでは CFn がデプロイを拒否する**ので、"
        "**盤面の鍵の印はこの行を読む**（docs/55 §6.1 の `Required`）。"
        "⚠️ **`Ref` ではなく `Fn::GetAtt(Arn)` が要る**——**`Ref` はロール名を返す**（docs/55 §6.1.1）。"
        + COMMON),
    "Function.KmsKeyArn": ("📦", "➖", "environmentEncryption", "--kms-key-arn",
        "環境変数の暗号化に使う鍵の**参照**。**参照なので `may-secret` にはしない**"),
    "Function.CodeSigningConfigArn": ("📦", "➖", "codeSigningConfig", "--code-signing-config-arn",
        "コード署名設定の**参照**。改ざん防止の仕組みでシムに効かない"),
    "Function.DeadLetterConfig": ("📦", "🔨", "deadLetterQueue", "--dead-letter-config",
        "失敗したイベントの送り先（SQS/SNSの**参照**）。"
        "**イベント駆動の要点**だが、v1にリトライ・失敗の概念が無い（docs/14「イベント駆動の接続」）"),
    "Function.TracingConfig": ("📦", "🔨", "tracing", "--tracing-config",
        "X-Rayトレース。**追加料金はX-Rayの料金**で、本作に追跡サービスが無い"
        "（`Monitoring` をCloudWatch料金で📦にしたのと同じ理由）。**性能そのものには影響しない**"),
    "Function.LoggingConfig": ("📦", "🔨", "loggingFormat / applicationLogLevel", "--logging-config",
        "ログの形式・レベル・送り先。**CloudWatch Logsの料金**は provenance §3 で ⬜v1除外。"
        "⚠️ **2026-09-08 に据え置きと決めた**（docs/68 §2 ③④）——**今回 `LogGroup` は置かない**ので、"
        "**`LogGroup` の取り込み料金をモデル化する段で再評価する**"),
    "Function.RecursiveLoop": ("📦", "🔨", "", "--recursive-loop",
        "再帰呼び出しの検出時に止めるか（CLIは **`put-function-recursion-config`**）。**v1は需要駆動の循環辺を拒否**している（07 §11）ので、"
        "そもそも再帰が作れない"),
    "Function.RuntimeManagementConfig": ("📦", "➖", "runtimeManagementMode", "",
        "ランタイム更新の方式（Auto / FunctionUpdate / Manual）。運用の話"),
    "Version.RuntimePolicy": ("📦", "➖", "", "", "同上（バージョンに固定する版）"),
    "Function.TenancyConfig": ("📦", "➖", "", "",
        "テナンシー設定。EC2の `Tenancy` と同じく料金の前提に関わるが、v1では選ばせない"),
    "Function.CapacityProviderConfig": ("📦", "➖", "", "",
        "キャパシティプロバイダの設定（Managed Instances 系）。v1の粒度に無い"),
    "Function.DurableConfig": ("📦", "➖", "", "",
        "永続実行の設定。長時間実行の話で、v1のtick粒度（1分）と噛み合わない"),
    "Function.PublishToLatestPublished": ("📦", "➖", "", "",
        "更新時に自動でバージョンを発行するか。`writeOnly`。デプロイ運用の話"),

    # =========================================================================
    # 📦 保持のみ — 識別子・バージョン・エイリアス
    # =========================================================================
    "Function.FunctionName": ("📦", "➖", "functionName", "--function-name",
        "関数名。ゲームのNodeIdが相当（docs/15の線引きで識別子は📦）"),
    "Function.Description": ("📦", "➖", "description", "--description", "説明文。表示のみ"),
    "Alias.Name": ("📦", "➖", "aliasName", "--name",
        "エイリアス名（`prod` 等）。**v1にバージョン・エイリアスの概念が無い**"),
    "Alias.FunctionName": ("📦", "➖", "", "--function-name", "エイリアスが指す関数の**参照**"),
    "Alias.FunctionVersion": ("📦", "➖", "version", "--function-version",
        "エイリアスが指すバージョン。バージョンの概念が無い"),
    "Alias.Description": ("📦", "➖", "description", "--description",
        "エイリアスの説明。**`Function.Description` とは別物**なので別行"),
    "Alias.RoutingConfig": ("📦", "🔨", "additionalVersions", "--routing-config",
        "**重み付きルーティング**（カナリアリリース）。"
        "v1の辺は重みを持たない（LBの容量加重分配とは別の概念）"),
    "Version.FunctionName": ("📦", "➖", "", "--function-name", "バージョンが属する関数の**参照**"),
    "Version.Description": ("📦", "➖", "description", "--description",
        "バージョンの説明。**`Function.Description` とは別物**"),
    "Version.CodeSha256": ("📦", "➖", "codeSha256", "--code-sha256",
        "発行時にコードのハッシュを検証する値。**ハッシュであって秘密ではない**"),
}


# 秘密の感度（docs/17 §6.1）。全プロパティを明示する。複数リソース型に在る名前
# （Description / FunctionName / FunctionScalingConfig / ProvisionedConcurrencyConfig）は
# 修飾必須——修飾しないと1キーが複数行へ効く。
SENS: dict[str, str] = dict.fromkeys([
    "Alias.AliasArn",
    "Alias.Description",
    "Alias.FunctionName",
    "Alias.FunctionVersion",
    "Alias.Name",
    "Alias.ProvisionedConcurrencyConfig",
    "Alias.RoutingConfig",
    "Function.Architectures",
    "Function.Arn",
    "Function.CapacityProviderConfig",
    "Function.CodeSigningConfigArn",
    "Function.DeadLetterConfig",
    "Function.Description",
    "Function.DurableConfig",
    "Function.EphemeralStorage",
    "Function.FileSystemConfigs",
    "Function.FunctionName",
    "Function.FunctionScalingConfig",
    "Function.Handler",
    "Function.ImageConfig",
    "Function.KmsKeyArn",
    "Function.Layers",
    "Function.LoggingConfig",
    "Function.MemorySize",
    "Function.PackageType",
    "Function.PublishToLatestPublished",
    "Function.RecursiveLoop",
    "Function.ReservedConcurrentExecutions",
    "Function.Role",
    "Function.Runtime",
    "Function.RuntimeManagementConfig",
    "Function.SnapStart",
    "Function.SnapStartResponse",
    "Function.Tags",
    "Function.TenancyConfig",
    "Function.Timeout",
    "Function.TracingConfig",
    "Function.VpcConfig",
    "Version.CodeSha256",
    "Version.Description",
    "Version.FunctionArn",
    "Version.FunctionName",
    "Version.FunctionScalingConfig",
    "Version.ProvisionedConcurrencyConfig",
    "Version.RuntimePolicy",
    "Version.Version",
], "normal") | {
    # 自由記述に秘密が混ざりうる（docs/17 §6.1）。保持はするがマスクする。
    # 環境変数はキーも値も任意なので行単位
    "Function.Environment": "may-secret",
    # Code は親ごと may-secret にしない——`S3Bucket`/`S3Key`/`ImageUri` はただの参照で、
    # マスク・セーブ除外すると往復が壊れる。秘密が入りうるのは `ZipFile`（インラインコード）だけ
    "Function.Code": "has-sensitive-child",
}


# パス単位の感度（docs/17 §6.1）。`Code.ZipFile` はインラインのソースコードで資格情報が
# 書かれうる。`S3Bucket`/`S3Key`/`ImageUri`/`SourceKMSKeyArn` は参照なので触らない。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {
    "Function.Code": {".ZipFile": "may-secret"},
}
