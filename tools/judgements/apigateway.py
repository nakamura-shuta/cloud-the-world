"""API Gateway（HTTP API・`AWS::ApiGatewayV2::*`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/54）

⚠️ **`Role::LoadBalancer` にサービスが1つ（ALB）しか無かった**——
**`API → Lambda` という典型構成が盤面で作れなかった。**

| | ALB | API Gateway |
|---|---|---|
| 課金 | **時間＋LCU** | ⚠️ **リクエストだけ**（使わなければ0円） |
| 詰まり方 | **遅くなる** | ⚠️ **`429` で弾く**（token bucket） |
| 置き場所 | **VPC の中** | ⚠️ **VPC の外**（`Loose`） |

## ✅ にしたのは3件だけ

| CFn | 対応 | sim_effect |
|---|---|---|
| `Api.ProtocolType` | ⚠️ **variant の出どころ**（`http` / `websocket`） | ⚠️ **🔨** |
| `Integration.IntegrationUri` | ⚠️ **Lambda への結び付き**——**辺の復元がここに懸かる** | ⚠️ **🔨** |
| `Stage.DefaultRouteSettings` | ⚠️ **スロットリングの値**——**「弾く」量の出どころ** | ⚠️ **🔨** |

### ⚠️ 3件とも 🔨 である（**正直に書く**）

⚠️ **`ProtocolType`**: **variant の名前は変わるが、予測は変わらない**——
**シムに「繋ぎっぱなし」の概念が無い**（docs/54 §2.2 で承知のうえで入れた）。

⚠️ **`IntegrationUri`**: **辺の復元は別の段**（docs/54 §3.1）——
**`Api.Target` の直指しと2通りある**ので、**まとめて実装する回に ✅ へ上げる。**

⚠️ **`DefaultRouteSettings`**: **`429` で弾く仕組みがシムに無い**（docs/54 §4）——
**容量を超えたら遅くなる**のが、いまの唯一の詰まり方である。

## 📦 が多い理由

⚠️ **API の中身（経路・認可・変換）は、シムに計測点が無い**——
**このゲームの負荷モデルは「入口に何 rps 来たか」まで**で、
**どの経路を通ったかを持たない。**

⚠️ **それでも 📦 で持つ**のは、**往復で落とさない**ためである。

## ⚠️ `CredentialsArn` は秘密ではない

⚠️ **IAM ロールの ARN**であって、**鍵そのものではない**——**`normal` である。**
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化 ----
    "Api.ProtocolType": (
        "✅", "🔨", "protocolType", "--protocol-type",
        "⚠️ **variant の出どころ**（docs/54 §2.2）。**`HTTP` → `http` ／ `WEBSOCKET` → `websocket`**。"
        "⚠️ **createOnly**（後から変えられない＝別物である）。"
        "⚠️ **まだ効かない**——**シムに「繋ぎっぱなし」の概念が無い**ので、"
        "**選べるが予測は変わらない**",
    ),
    "Integration.IntegrationUri": (
        "✅", "🔨", "integrationUri", "--integration-uri",
        "⚠️ **Lambda への結び付き**——**`AWS_PROXY` なら関数の ARN が入る**。"
        "⚠️ **辺の復元がここに懸かる**が、⚠️ **まだ繋いでいない**（docs/54 §3.1）——"
        "**`Api.Target` の直指しと2通りある**ので、**まとめて実装する回に ✅ へ上げる**",
    ),
    "Stage.DefaultRouteSettings": (
        "✅", "🔨", "defaultRouteSettings", "--default-route-settings",
        "⚠️ **スロットリングの値**（`ThrottlingRateLimit` / `ThrottlingBurstLimit`）——"
        "**「弾く」量の出どころ**。⚠️ **既定はアカウント単位で 10,000 rps・バースト 5,000**（公式実測）。"
        "⚠️ **まだ効かない**——**`429` で弾く仕組みがシムに無い**（容量超過は遅くなる）",
    ),
    # =========================================================================
    # ---- 📦 保持のみ ----
    "Api.Name": ("📦", "➖", "apiName", "--name", "**名前**。性能にも料金にも効かない"),
    "Api.Description": ("📦", "➖", "description", "--description", "説明文"),
    "Api.Version": ("📦", "➖", "version", "--version", "版の文字列"),
    "Api.Target": (
        "📦", "🔨", "target", "--target",
        "⚠️ **クイック作成**（CLI 実測: `create-api --target arn:aws:lambda:...`）——"
        "⚠️ **`Route` も `Integration` も作らずに Lambda へ繋がる**。"
        "⚠️ **辺の復元で見落とすと「繋がっているのに線が出ない」**（docs/54 §3.1）",
    ),
    "Api.RouteKey": (
        "📦", "➖", "routeKey", "--route-key",
        "**クイック作成の経路**（`GET /items` 等）。**`Target` と対で使う**",
    ),
    "Api.RouteSelectionExpression": (
        "📦", "➖", "routeSelectionExpression", "--route-selection-expression",
        "**どのフィールドで経路を選ぶか**（WebSocket で使う）。**シムに経路の概念が無い**",
    ),
    "Api.ApiKeySelectionExpression": (
        "📦", "➖", "apiKeySelectionExpression", "--api-key-selection-expression",
        "**API キーの取り出し方**（WebSocket 専用）。**認可はシムに無い**",
    ),
    "Api.CorsConfiguration": (
        "📦", "➖", "corsPreflight", "--cors-configuration",
        "**ブラウザからの呼び出しの許可**。**シムに「どこから来たか」が無い**",
    ),
    "Api.CredentialsArn": (
        "📦", "➖", "credentialsArn", "--credentials-arn",
        "⚠️ **IAM ロールの ARN**——**鍵そのものではない**。**権限はシムに無い**（IAM は順位19）",
    ),
    "Api.DisableExecuteApiEndpoint": (
        "📦", "➖", "disableExecuteApiEndpoint", "--disable-execute-api-endpoint",
        "**既定のエンドポイントを塞ぐ**（独自ドメインだけにする）。**到達性はシムに無い**",
    ),
    "Api.DisableSchemaValidation": (
        "📦", "➖", "disableSchemaValidation", "--disable-schema-validation",
        "**OpenAPI 取り込み時の検証を切る**。**作成時だけの指示**",
    ),
    "Api.FailOnWarnings": (
        "📦", "➖", "failOnWarnings", "--fail-on-warnings",
        "**警告で作成を止めるか**。**作成時だけの指示**",
    ),
    "Api.BasePath": (
        "📦", "➖", "basePath", "--base-path",
        "**OpenAPI の basePath の扱い**（`ignore` / `prepend` / `split`）。**取り込み時だけ**",
    ),
    "Api.Body": (
        "📦", "➖", "body", "--body",
        "⚠️ **OpenAPI 定義そのもの**——**ここに経路も統合も全部書ける**。"
        "⚠️ **中身は読まない**（読むと OpenAPI の解釈がまるごと要る）",
    ),
    "Api.BodyS3Location": (
        "📦", "➖", "bodyS3Location", "--body-s3-location",
        "**OpenAPI 定義の置き場所**（S3）。**同上で中身は読まない**",
    ),
    "Api.IpAddressType": (
        "📦", "➖", "ipAddressType", "--ip-address-type",
        "**IPv4 / dualstack**。**シムに IP の概念が無い**",
    ),
    "Api.Tags": ("📦", "➖", "tags", "--tags", "**タグ**。課金の内訳を分けるが、計算には効かない"),
    # ---- Route ----
    "Route.ApiId": (
        "📦", "🔨", "api", "--api-id",
        "⚠️ **どの API のものか**——**必須**。⚠️ **辺の復元で使う**（docs/54 §3.1）",
    ),
    "Route.RouteKey": (
        "📦", "➖", "routeKey", "--route-key",
        "⚠️ **必須**。`GET /items` 等。**シムに経路の概念が無い**",
    ),
    "Route.Target": (
        "📦", "🔨", "target", "--target",
        "⚠️ **繋ぎ先の統合**（`integrations/{IntegrationId}`）——**辺の復元の途中経路**",
    ),
    "Route.AuthorizationType": (
        "📦", "➖", "authorizationType", "--authorization-type",
        "**認可の方式**（`NONE` / `AWS_IAM` / `JWT`）。**権限はシムに無い**",
    ),
    "Route.AuthorizerId": (
        "📦", "➖", "authorizer", "--authorizer-id",
        "**どの Authorizer を使うか**。⚠️ **Authorizer 型は台帳に入れていない**（docs/54 §4）",
    ),
    "Route.AuthorizationScopes": (
        "📦", "➖", "authorizationScopes", "--authorization-scopes",
        "**JWT のスコープ**。同上",
    ),
    "Route.ApiKeyRequired": (
        "📦", "➖", "apiKeyRequired", "--api-key-required",
        "**API キーを要るか**（WebSocket 専用）。**認可はシムに無い**",
    ),
    "Route.OperationName": (
        "📦", "➖", "operationName", "--operation-name",
        "**OpenAPI の operationId**。表示用",
    ),
    "Route.ModelSelectionExpression": (
        "📦", "➖", "modelSelectionExpression", "--model-selection-expression",
        "**どのモデルで検証するか**（WebSocket）。**Model 型は台帳に入れていない**",
    ),
    "Route.RequestModels": (
        "📦", "➖", "requestModels", "--request-models",
        "**要求の検証モデル**。同上",
    ),
    "Route.RequestParameters": (
        "📦", "➖", "requestParameters", "--request-parameters",
        "**必須パラメータの宣言**（WebSocket）。**シムに要求の中身が無い**",
    ),
    "Route.RouteResponseSelectionExpression": (
        "📦", "➖", "routeResponseSelectionExpression", "--route-response-selection-expression",
        "**応答の選び方**（WebSocket）。**シムに応答の種類が無い**",
    ),
    # ---- Integration ----
    "Integration.ApiId": (
        "📦", "🔨", "api", "--api-id",
        "⚠️ **どの API のものか**——**必須**。⚠️ **辺の復元で使う**",
    ),
    "Integration.IntegrationType": (
        "📦", "🔨", "integrationType", "--integration-type",
        "⚠️ **必須**。⚠️ **HTTP API で使えるのは `AWS_PROXY`（Lambda）と `HTTP_PROXY` の2つだけ**"
        "（CLI 実測・`AWS` / `HTTP` / `MOCK` は WebSocket 専用）。"
        "⚠️ **繋ぎ先の種類が決まる**ので、**辺の復元で見る**",
    ),
    "Integration.IntegrationMethod": (
        "📦", "➖", "integrationHttpMethod", "--integration-method",
        "**バックエンドへ投げるメソッド**。**シムにメソッドの概念が無い**",
    ),
    "Integration.IntegrationSubtype": (
        "📦", "➖", "integrationSubtype", "--integration-subtype",
        "**AWS サービス直叩きの種類**（`SQS-SendMessage` 等）。"
        "⚠️ **繋ぎ先が Lambda 以外になる道**だが、**この回では辿らない**",
    ),
    "Integration.ConnectionType": (
        "📦", "🔨", "connectionType", "--connection-type",
        "⚠️ **`INTERNET` / `VPC_LINK`**——**VPC の中へ届くかどうか**。"
        "⚠️ **`VpcLink` 型は台帳に入れていない**（docs/54 §4）ので、**まだ辿れない**",
    ),
    "Integration.ConnectionId": (
        "📦", "🔨", "vpcLink", "--connection-id",
        "**どの VpcLink を使うか**。同上",
    ),
    "Integration.CredentialsArn": (
        "📦", "➖", "credentialsArn", "--credentials-arn",
        "⚠️ **IAM ロールの ARN**——**鍵ではない**。**権限はシムに無い**",
    ),
    "Integration.Description": ("📦", "➖", "description", "--description", "説明文"),
    "Integration.ContentHandlingStrategy": (
        "📦", "➖", "contentHandling", "--content-handling-strategy",
        "**バイナリの扱い**（`CONVERT_TO_BINARY` 等）。**シムに本文が無い**",
    ),
    "Integration.PassthroughBehavior": (
        "📦", "➖", "passthroughBehavior", "--passthrough-behavior",
        "**変換テンプレートに合わない要求をどうするか**（WebSocket）。**同上**",
    ),
    "Integration.PayloadFormatVersion": (
        "📦", "➖", "payloadFormatVersion", "--payload-format-version",
        "**Lambda へ渡す形の版**（`1.0` / `2.0`）。**シムに本文が無い**",
    ),
    "Integration.RequestParameters": (
        "📦", "➖", "requestParameters", "--request-parameters",
        "**バックエンドへ渡す前の書き換え**。**同上**",
    ),
    "Integration.RequestTemplates": (
        "📦", "➖", "requestTemplates", "--request-templates",
        "**VTL の変換テンプレート**（WebSocket）。**同上**",
    ),
    "Integration.ResponseParameters": (
        "📦", "➖", "responseParameters", "--response-parameters",
        "**応答の書き換え**。**同上**",
    ),
    "Integration.TemplateSelectionExpression": (
        "📦", "➖", "templateSelectionExpression", "--template-selection-expression",
        "**どのテンプレートを使うか**（WebSocket）。**同上**",
    ),
    "Integration.TimeoutInMillis": (
        "📦", "🔨", "timeout", "--timeout-in-millis",
        "⚠️ **バックエンドの待ち時間の上限**（HTTP API は既定 30秒）。"
        "⚠️ **タイムアウトの仕組みはシムに在る**（docs/22）が、**入口の側では見ていない**",
    ),
    "Integration.TlsConfig": (
        "📦", "➖", "tlsConfig", "--tls-config",
        "**バックエンドの証明書の検証**。**シムに TLS が無い**",
    ),
    # ---- Stage ----
    "Stage.ApiId": ("📦", "➖", "api", "--api-id", "⚠️ **どの API のものか**——**必須**"),
    "Stage.StageName": (
        "📦", "➖", "stageName", "--stage-name",
        "⚠️ **必須**。`prod` / `$default` 等。**公開の単位の名前**",
    ),
    "Stage.AutoDeploy": (
        "📦", "➖", "autoDeploy", "--auto-deploy",
        "**変更を自動で反映するか**（HTTP API の既定の使い方）。**運用の設定**",
    ),
    "Stage.DeploymentId": (
        "📦", "➖", "deployment", "--deployment-id",
        "**どの Deployment を指すか**。⚠️ **`Deployment` 型は台帳に入れていない**"
        "（**HTTP API は `AutoDeploy` が普通**なので、経路の復元に要らない）",
    ),
    "Stage.RouteSettings": (
        "📦", "🔨", "routeSettings", "--route-settings",
        "⚠️ **経路ごとのスロットリング**——**`DefaultRouteSettings` の上書き**。"
        "⚠️ **経路の概念がシムに無い**ので、**まとめてしか見られない**",
    ),
    "Stage.AccessLogSettings": (
        "📦", "➖", "accessLogSettings", "--access-log-settings",
        "**アクセスログの出し先**。⚠️ **別料金**（CloudWatch Logs）だが、**シムに計測点が無い**",
    ),
    "Stage.ClientCertificateId": (
        "📦", "➖", "clientCertificate", "--client-certificate-id",
        "**バックエンドへ提示する証明書**（WebSocket）。**シムに TLS が無い**",
    ),
    "Stage.Description": ("📦", "➖", "description", "--description", "説明文"),
    "Stage.StageVariables": (
        "📦", "➖", "variables", "--stage-variables",
        "**ステージごとの変数**（統合先の切り替えに使う）。⚠️ **辿ると経路が動的になる**ので読まない",
    ),
    "Stage.Tags": ("📦", "➖", "tags", "--tags", "**タグ**"),
}

# 感度（docs/17 §6）。API Gateway に秘密の本文を持つ欄は無い——`CredentialsArn` は
# IAM ロールの ARN で、`ClientCertificateId` も証明書の参照である。
SENS: dict[str, str] = dict.fromkeys([
    "Api.ApiEndpoint", "Api.ApiId", "Api.ApiKeySelectionExpression", "Api.BasePath",
    "Api.Body", "Api.BodyS3Location", "Api.CorsConfiguration", "Api.CredentialsArn",
    "Api.Description", "Api.DisableExecuteApiEndpoint", "Api.DisableSchemaValidation",
    # 2026-08-20 に AWS 側で増えた（スキーマ再取得で気付いた）。`readOnly` なので状態は自動で 📥。
    # ARN は参照であって秘密ではないので `normal`（`Api.ApiEndpoint` と同じ）
    "Api.ExecuteApiArn",
    "Api.FailOnWarnings", "Api.IpAddressType", "Api.Name", "Api.ProtocolType",
    "Api.RouteKey", "Api.RouteSelectionExpression", "Api.Tags", "Api.Target", "Api.Version",
    "Route.ApiId", "Route.ApiKeyRequired", "Route.AuthorizationScopes",
    "Route.AuthorizationType", "Route.AuthorizerId", "Route.ModelSelectionExpression",
    "Route.OperationName", "Route.RequestModels", "Route.RequestParameters", "Route.RouteId",
    "Route.RouteKey", "Route.RouteResponseSelectionExpression", "Route.Target",
    "Integration.ApiId", "Integration.ConnectionId", "Integration.ConnectionType",
    "Integration.ContentHandlingStrategy", "Integration.CredentialsArn",
    "Integration.Description", "Integration.IntegrationId", "Integration.IntegrationMethod",
    "Integration.IntegrationSubtype", "Integration.IntegrationType", "Integration.IntegrationUri",
    "Integration.PassthroughBehavior", "Integration.PayloadFormatVersion",
    "Integration.RequestParameters", "Integration.RequestTemplates",
    "Integration.ResponseParameters", "Integration.TemplateSelectionExpression",
    "Integration.TimeoutInMillis", "Integration.TlsConfig",
    "Stage.AccessLogSettings", "Stage.ApiId", "Stage.AutoDeploy", "Stage.ClientCertificateId",
    "Stage.DefaultRouteSettings", "Stage.DeploymentId", "Stage.Description",
    "Stage.RouteSettings", "Stage.StageName", "Stage.StageVariables", "Stage.Tags",
], "normal")

# パス単位の感度は無い——秘密の本文を持つ欄が1つも無いため。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}


# どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。型の末尾 -> 組の並び。
# 生スキーマの `required` には載らない（2026-11-16 に5型で確認）ので、人が書く判断である。
# 根拠: https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-apigatewayv2-api.html（2026-11-16 確認）——Name は OpenAPI（Body / BodyS3Location）で取り込むとき以外に要る
REQUIRED_ANY: dict[str, list[tuple[str, ...]]] = {
    "Api": [("Name", "Body", "BodyS3Location")],
}
