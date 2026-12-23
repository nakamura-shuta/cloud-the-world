#!/usr/bin/env python3
"""サービスプロパティ台帳（docs/15）の骨をCFn Registryスキーマから生成する。

入口の約束（docs/42 §8.2）:
- 入力:   `<schema_dir>`（`.schemas/` の生スキーマJSON・gitignore 済み）と
          既存の `assets/property-ledger.tsv`（人が埋めた列を引き継ぐため）と
          `tools/judgements/`（判断の正本）
- 出力:   `assets/property-ledger.tsv` と `assets/element-schema.tsv`
          （**同じ実行の中で両方**。走らせ忘れを増やさない）
- 副作用: ⚠️ **上の2ファイルを上書きする**。ネットワークもAWS資格情報も使わない
- check:  無い（生成物の差分をレビューする。突き合わせは `judgement_check.py`）

**なぜスクリプトにするか**: 9サービス＝13リソース型で数百プロパティある。
手で書き写すと抜けるし、写し間違いを検出できない（`catalog-provenance.md` を
人間向けの散文にして機械照合できなくなった反省）。列挙は機械に任せ、
**人が埋めるのは判断（state / sim_effect / note）だけ**にする。

入力: `aws cloudformation describe-type --type RESOURCE --type-name <T>` の出力JSON群
出力: TSV（1行=1プロパティ）。既存の台帳があれば**人が埋めた列を引き継ぐ**

使い方:
    python3 tools/property_ledger.py <schema_dir> assets/property-ledger.tsv"""

from __future__ import annotations

import hashlib
import json
import pathlib
import re
import sys

# ゲーム内サービスID → 対象に含めるCFnリソース型。
#
# 1サービス=1リソースではない（albは4つ）。ここが台帳の対象境界そのものなので、
# 「含める型」と「対象外にする型＋理由」を両方書く——書かないと「全件台帳」を
# 名乗りながら関連型が黙って抜ける。
#
# 判断の基準: その構成をゲームの盤面として成立させるのに必要な設定を持つ型を含める。
# 実物のスタックに必要でも、v1のRole抽象に写像先が無いもの（VPC・IAMポリシー文書）は
# 対象外にして理由を残す。
SERVICE_RESOURCES: list[tuple[str, str, str]] = [
    # (service, cfn_resource, なぜこの型を含めるか)
    ("alb", "AWS::ElasticLoadBalancingV2::LoadBalancer", "ALB本体（スキーム・サブネット・属性）"),
    ("alb", "AWS::ElasticLoadBalancingV2::TargetGroup", "振り分け先とヘルスチェック"),
    ("alb", "AWS::ElasticLoadBalancingV2::Listener", "受け口（ポート・プロトコル）"),
    ("alb", "AWS::ElasticLoadBalancingV2::ListenerRule", "パス/ホストによる振り分け＝どの経路へ流すか"),
    ("ec2", "AWS::EC2::Instance", "EC2インスタンス"),
    ("asg", "AWS::AutoScaling::AutoScalingGroup", "台数の下限上限と分散"),
    ("asg", "AWS::AutoScaling::ScalingPolicy", "スケーリング方針（ターゲット追跡/ステップ）"),
    ("asg", "AWS::EC2::LaunchTemplate", "起動するインスタンスの設定"),
    ("fargate", "AWS::ECS::TaskDefinition", "タスクのCPU/メモリとコンテナ"),
    ("fargate", "AWS::ECS::Service", "希望タスク数・配置・デプロイ方式"),
    ("fargate", "AWS::ECS::Cluster", "タスクを動かす器（監視設定・容量提供者）"),
    ("lambda", "AWS::Lambda::Function", "関数本体（メモリ・予約並行数・タイムアウト）"),
    ("lambda", "AWS::Lambda::Alias", "**プロビジョニング済み並行数はここに在る**（Functionには無い）"),
    ("lambda", "AWS::Lambda::Version", "同上（Versionにも設定できる）"),
    ("sqs", "AWS::SQS::Queue", "キュー"),
    ("s3", "AWS::S3::Bucket", "バケット"),
    ("cloudfront", "AWS::CloudFront::Distribution", "ディストリビューション"),
    ("cloudfront", "AWS::CloudFront::CachePolicy", "**TTLはここに在る**（hit_ratioの導出元にしたい値）"),
    ("rds", "AWS::RDS::DBInstance", "DBインスタンス"),
    # RDS を VPC の中に置くために要る（docs/52）——`DBInstance` は `SubnetId` を持たず
    # `DBSubnetGroupName` で参照するので、この型が無いと置いた Subnet 群を正本に書けない。
    ("rds", "AWS::RDS::DBSubnetGroup", "**RDS の配置先**。`SubnetIds` が VPC 内の所属を決める（docs/52）"),
    # 同じ Role（`Role::Database`）に2つ目のサービスが立つ（docs/51・順位16）。
    # VPC には属さない（S3 と同じ `Loose`）。
    ("dynamodb", "AWS::DynamoDB::Table", "テーブル本体（課金方式・確保容量・キー）"),
    # ALB と対になる入口（docs/54・順位18）。HTTP API（v2）だけ（2026-08-17 決定）——
    # REST（v1）は別の型なので、1サービス＝1型の縛りで variant には割れない。
    # 4型を1組で入れる——主リソースだけだと `API → Lambda` の結び付きが読めず、
    # 盤面に辺を復元できない（ALB が `TargetGroup` を入れているのと同じ理屈）。
    ("apigateway", "AWS::ApiGatewayV2::Api", "HTTP API 本体（プロトコル・CORS）"),
    ("apigateway", "AWS::ApiGatewayV2::Route", "経路（`RouteKey` と繋ぎ先の `Target`）"),
    ("apigateway", "AWS::ApiGatewayV2::Integration", "**Lambda への結び付き**。`IntegrationUri` が関数を指す"),
    ("apigateway", "AWS::ApiGatewayV2::Stage", "公開の単位（スロットリング・ログ）"),
    # --- IAM（docs/55）。建物にならない——カタログに `iam` は無い
    # （`NOT_IN_CATALOG` へ理由つきで登録してある。`vpc` と同じ扱い）
    ("iam", "AWS::IAM::Role", "権限の主体。Lambda / ECS / RDS / ASG が指す先"),
    ("iam", "AWS::IAM::InstanceProfile", "EC2 が Role を受け取る器（`IamInstanceProfile` の指す先）"),
    ("iam", "AWS::IAM::ManagedPolicy", "別リソースに切ったポリシー（`ManagedPolicyArns` の指す先）"),
    ("iam", "AWS::IAM::Policy", "Role に付くインラインポリシー（**Role を指す側**）"),
    # --- EventBridge（docs/56・順位20）。Rule は建物になる（IAM とは逆）——
    # 1 Rule = 1 リソースで共有されないので、「1ノード1リソース」の縛りに掛からない
    ("eventbridge", "AWS::Events::Rule", "**配る規則**。`Targets` がイベント辺の出どころ"),
    ("eventbridge", "AWS::Events::EventBus", "**独自のバス**。⚠️ **既定バスはテンプレートに書かれない**"),
    # --- SNS（docs/57・順位21）。`Role::EventRouter` の2つ目——
    # EventBridge とは配り先の決まり方が逆（購読側が申し込む・docs/57 §2）
    ("sns", "AWS::SNS::Topic", "**配るもの**。⚠️ **`Subscription[*]` の入れ子でも配り先を書ける**"),
    ("sns", "AWS::SNS::Subscription", "⚠️ **購読側から `TopicArn` を指す**——**参照の向きが流れと逆**"),
    ("sns", "AWS::SNS::TopicPolicy", "⚠️ **誰が publish してよいか**。**建物にならない**（IAM と同じ扱い）"),
    # --- CloudWatch（docs/68・順位15）。`Role::Observability` の1つ目——
    # `AWS::CloudWatch::*` は9型あるが入れるのは `Alarm` だけ（残り8つは docs/68 §1.5.5 で
    # 「v1 では扱わない管理用リソース」に分類）。`Dashboard` は画面の定義で docs/68 §3 の対象外。
    ("cloudwatch", "AWS::CloudWatch::Alarm", "**見張るもの**。⚠️ **`AlarmActions` は直接経路**——**このシムが読むのは EventBridge 経路**（docs/68 §2 ① 論点3）"),
    # --- Bedrock（docs/60・順位24）。`Role::Inference` の1つ目——
    # 建物は「モデル」ではなく「アプリ用の推論プロファイル」（docs/60 §1.2 で実測）
    (
        "bedrock",
        "AWS::Bedrock::ApplicationInferenceProfile",
        "⚠️ **どのモデルを呼ぶか**。⚠️ **`ModelSource.CopyFrom` の ARN が正本**"
        "——**価格帯 variant はそこから導出する近似**である",
    ),
    # --- Bedrock の関連リソース（docs/60 段5）。3型とも建物にならない——
    # `Agent` は「持ち主の鎖」を繋ぐためだけに入れる（docs/60 §5.7）
    (
        "bedrock",
        "AWS::Bedrock::KnowledgeBase",
        "⚠️ **モデルに読ませる知識**。⚠️ **推論プロファイルを指さない**"
        "（**`Agent` が両方を指す**）",
    ),
    (
        "bedrock",
        "AWS::Bedrock::DataSource",
        "⚠️ **知識の取り込み元**。⚠️ **`primaryIdentifier` が2つ**"
        "（`KnowledgeBaseId` ＋ `DataSourceId`）だが、⚠️ **この道具立ては "
        "`primaryIdentifier` を読んでいない**（2026-08-21 実測）——**論理IDで引くので関係しない**",
    ),
    (
        "bedrock",
        "AWS::Bedrock::Agent",
        "⚠️ **建物にしないが台帳へ入れる**——**`FoundationModel` と "
        "`KnowledgeBases[*]` の両方を指すので、ここでしか鎖が繋がらない**",
    ),
    # --- ネットワークの境界（docs/28・2026-08-07に追加。2026-08-12に9型へ）---
    #
    # 9型をまとめて入れる。`SubnetRouteTableAssociation` を外すと、RouteTable と Subnet の
    # 1対多の結び付きが台帳から落ちる（docs/28 §2.3）。
    # 判断は4群——囲いの主リソース候補（VPC/Subnet）／取り込み・建物表示のみ（NAT）／
    # 取り込み・関係表示のみ（RouteTable系・IGW）／保持・表示のみで到達判定には未使用（SecurityGroup）
    ("vpc", "AWS::EC2::VPC", "**囲いの主リソース候補**（docs/28 §2.1）。リージョン内のネットワーク境界"),
    ("vpc", "AWS::EC2::Subnet", "**囲いの主リソース候補**。AZごとの配置先で、public/privateはルートで決まる"),
    ("vpc", "AWS::EC2::RouteTable", "⚠️ **VPCに属する**（Subnetではない）。v1は取り込み・関係表示のみ"),
    ("vpc", "AWS::EC2::SubnetRouteTableAssociation", "⚠️ **RouteTable と Subnet の結び付きはこの型**。1つのRouteTableが複数Subnetに関連しうる"),
    ("vpc", "AWS::EC2::Route", "⚠️ **RouteTableに属する**。行き先がIGWかNATかでpublic/privateが決まる"),
    ("vpc", "AWS::EC2::InternetGateway", "VPCの外向き口。v1は取り込み・関係表示のみ"),
    ("vpc", "AWS::EC2::VPCGatewayAttachment", "⚠️ **IGW は `VpcId` を持たない**——VPCとの結び付きはこの型だけが持つ（docs/35 §1）"),
    ("vpc", "AWS::EC2::NatGateway", "⚠️ **課金される実体**なので建物として描く（docs/28 §2.3.1）。v1では作れない"),
    ("vpc", "AWS::EC2::SecurityGroup", "⚠️ **保持・表示のみ**。到達判定には使わない（ポートの概念が盤面に無い・docs/28 §3.3）"),
    # --- アプリ層のキャッシュ（docs/46・2026-08-14）---
    ("elasticache", "AWS::ElastiCache::CacheCluster", "Memcached・単ノード Redis の本体（ノード種別・台数・エンジン）"),
    ("elasticache", "AWS::ElastiCache::ReplicationGroup", "レプリカ付き Redis。実物のテンプレートはこちらが多い"),
]

# 対象外にする関連型と理由。台帳ヘッダへそのまま書き出す。
# 「調べた上で持たない」と言える状態にするための記録で、後で昇格させる余地も残す。
EXCLUDED_RESOURCES: list[tuple[str, str, str]] = [
    ("alb", "AWS::ElasticLoadBalancingV2::ListenerCertificate", "TLS証明書の管理。v1にHTTPS/証明書の表現が無い"),
    ("alb", "AWS::ElasticLoadBalancingV2::TrustStore", "mTLS。同上"),
    ("ec2", "AWS::EC2::Volume", "EBSは**EC2のIOPSプロパティとして扱う**方針（docs/14 §4）。別ノードにはしない"),
    ("ec2", "AWS::EC2::VolumeAttachment", "同上"),
    ("ec2", "AWS::EC2::NetworkInterface", "ENI/EIPはVPC=島（§11）の題材で、v1のRole抽象に写像先が無い"),
    ("asg", "AWS::AutoScaling::ScheduledAction", "時刻でのスケール。ジョブ（07 §11.2-2）と役割が重なるので後で判断する"),
    ("asg", "AWS::AutoScaling::LifecycleHook", "起動/終了時のフック。v1に相当する表現が無い"),
    ("asg", "AWS::AutoScaling::WarmPool", "事前起動プール。段階2以降"),
    ("fargate", "AWS::ECS::CapacityProvider", "v1のFargateは容量提供者が単一前提"),
    ("fargate", "AWS::ECS::TaskSet", "Blue/Greenデプロイ。v1に配信戦略の表現が無い"),
    ("lambda", "AWS::Lambda::EventSourceMapping", "SQS→Lambdaの接続は**辺**で表現済み（docs/06 §3）"),
    ("lambda", "AWS::Lambda::Permission", "IAMポリシー文書。§11のセキュリティ章"),
    ("lambda", "AWS::Lambda::LayerVersion", "コードの配布単位。ゲームはコードを扱わない"),
    ("lambda", "AWS::Lambda::Url", "関数URL。v1の入口はALB/CloudFrontに限っている"),
    ("sqs", "AWS::SQS::QueuePolicy", "IAMポリシー文書。§11のセキュリティ章"),
    ("s3", "AWS::S3::BucketPolicy", "同上"),
    ("s3", "AWS::S3::AccessPoint", "アクセス経路の分割。v1に相当する表現が無い"),
    ("s3", "AWS::S3::StorageLens", "分析機能。ゲームの観測はシム側が持つ"),
    ("cloudfront", "AWS::CloudFront::OriginRequestPolicy", "オリジンへ渡すヘッダの制御。hit率への寄与が間接的で、CachePolicyを先に扱う"),
    ("cloudfront", "AWS::CloudFront::ResponseHeadersPolicy", "応答ヘッダ。シム効果が無く図鑑の題材としても薄い"),
    ("cloudfront", "AWS::CloudFront::Function", "エッジでのコード実行。ゲームはコードを扱わない"),
    ("cloudfront", "AWS::CloudFront::KeyGroup", "署名付きURL。§11のセキュリティ章"),
    ("cloudfront", "AWS::CloudFront::OriginAccessControl", "オリジンへのアクセス制御。同上"),
    ("rds", "AWS::RDS::DBParameterGroup", "エンジン内部設定。v1の範囲外（📦にも載せない＝型ごと対象外）"),
    ("rds", "AWS::RDS::OptionGroup", "同上"),
    ("rds", "AWS::RDS::DBCluster", "Aurora。**サービス追加候補**（docs/14 §4）として別途扱う"),
    ("rds", "AWS::RDS::EventSubscription", "通知。CloudWatch連携（§11）とセットで判断する"),
]

# 1段だけ展開するネスト型（docs/15 の例外）。
# CloudFrontは `DistributionConfig` が実質本体（オリジン・キャッシュ挙動・証明書が全部この中）
# なので、そこだけ中を開く。配列要素より下の再帰展開はしない。
EXPAND: dict[tuple[str, str], str] = {
    ("AWS::CloudFront::Distribution", "DistributionConfig"): "DistributionConfig",
    # TTLを親行に埋もれさせない（2026-07-31レビュー指摘）。CloudFrontの核心は
    # DefaultTTL / MaxTTL / MinTTL とキャッシュキーで、6項目の親1行にまとめると
    # 「✅モデル化」が実態より強く見える
    ("AWS::CloudFront::CachePolicy", "CachePolicyConfig"): "CachePolicyConfig",
    # どのモデルを呼ぶかを親1行に埋もれさせない（docs/60・順位24）——`ModelSource.CopyFrom`
    # の ARN が価格帯 variant の出どころで、Bedrock の中身そのもの。`oneOf` なので
    # `type_of` の但し書きに掛かる
    ("AWS::Bedrock::ApplicationInferenceProfile", "ModelSource"): "InferenceProfileModelSource",
}


def expandable_properties(inner_def: dict) -> tuple[dict, set[str]]:
    """展開する子の `(properties, required)`。

    ⚠️ **枝が1つだけの `oneOf` は、その枝を中身として扱う**（2026-08-20・docs/60）——
    ⚠️ **`InferenceProfileModelSource` は `properties` を持たず、
    `oneOf` の唯一の枝の中に `CopyFrom` が在る**（実測）。**そのままでは1行も出ない。**

    ⚠️ **枝が2つ以上のときは展開しない**——**どの枝なのかは値を見ないと決まらない**
    （`TargetObjectKeyFormat` / `LaunchTemplateSpecification` が該当・実測）。
    ⚠️ **無理に混ぜると「実際には同時に書けない欄」が並ぶ**。
    """
    props = inner_def.get("properties") or {}
    required = set(inner_def.get("required", []))
    if props:
        return props, required
    branches = inner_def.get("oneOf") or []
    if len(branches) == 1:
        only = branches[0]
        return (only.get("properties") or {}), set(only.get("required", []))
    return {}, required

# 人が埋める列（再生成時に引き継ぐ）。
JUDGEMENT_COLUMNS = ["state", "sim_effect", "cdk_prop", "cli_flag", "note"]

COLUMNS = [
    "service",
    "cfn_resource",
    "cfn_property",
    "type",
    "flags",
        # 秘密の感度（docs/17 §6.1）。判断ではなく安全の属性なので、note に埋めずに列にする
        # ——列なら機械的に検査できる（"secret"は必ず➖・"may-secret"は必ず📦）。
        # 正本は `tools/judgements/__init__.py` の SENSITIVITY
    "sensitivity",
    *JUDGEMENT_COLUMNS,
]


def pointer_paths(pointers: list[str]) -> set[str]:
    """`/properties/Foo/Bar` を `Foo.Bar` に正規化する。
    
    **先頭の名前だけを拾ってはいけない**——そうすると親のフラグが子の事実として
    扱われ、CloudFrontの `DistributionConfig` 配下27件が丸ごと親の
    `required|deprecated` を継いで自動除外されていた（2026-07-30レビュー指摘）。
    フラグは**そのプロパティ自身のパス**で判定する。
    """
    out = set()
    for p in pointers:
        parts = [x for x in p.split("/") if x and x != "properties"]
        if parts:
            out.add(".".join(parts))
    return out


def type_of(prop: dict, defs: dict) -> str:
    """プロパティの型を短い文字列で表す（レビューで読める粒度に留める）。"""
    if "$ref" in prop:
        return prop["$ref"].split("/")[-1]
    # `oneOf` は最初の枝を採る（2026-08-17・docs/51）。決めた時点では
    # `AWS::DynamoDB::Table.KeySchema` の1件だけ——配列形（普通の書き方）か、オブジェクト形
    # （`AWS::LanguageExtensions` 等）の二択で、台帳の型欄は和集合を表せない。
    # `?` のまま流すと型解析で落ちるので、扱える形だけ先に通す。
    # 枝が増えたら、ここを読んで判断し直すこと（黙って最初の枝で通さない）。
    if "oneOf" in prop and prop["oneOf"]:
        return type_of(prop["oneOf"][0], defs)
    t = prop.get("type")
    if t == "array":
        items = prop.get("items", {})
        inner = items.get("$ref", "").split("/")[-1] or items.get("type", "?")
        return f"array<{inner}>"
    if t == "object":
        return "object"
    if isinstance(t, list):
        # 並べ替えて1つの綴りに寄せる——スキーマは `["object","string"]` とも逆順とも書く
        # （`EventBus.Policy` と `Rule.EventPattern` が逆だった）。読む側（`property_defs.py`）は
        # 綴りで照合するので、同じ型が2通りに化けると「解析できない」で落ちる
        return "|".join(sorted(t))
    if t:
        # 列挙は選択肢がそのままUIの候補になるので短く残す
        if "enum" in prop:
            vals = ",".join(str(v) for v in prop["enum"][:6])
            more = "…" if len(prop["enum"]) > 6 else ""
            return f"enum({vals}{more})"
        return str(t)
    return "?"


def element_rows(resource: str, schema: dict) -> list[tuple[str, str, str, str, str]]:
    """**要素スキーマ**（ネスト型の中身）を1行1フィールドで返す（docs/38 §5.2）。

    ⚠️ **`(リソース型, 要素型名)` で引けるようにする**——要素型の名前は
    **一意ではない**（`EphemeralStorage` は Lambda `{Size}` / ECS `{SizeInGiB}`）。
    ⚠️ **名前だけで引くと、嘘の必須が出る**（docs/38 §3.3）。

    ⚠️ **打ち切らない**——`note` 列の要約（`summarize_nested`）は8件で切るが、
    こちらは**画面で「必須はこれ」と言う根拠**なので全件持つ。

    ⚠️ **1段だけ**（`definitions` を辿らない）——辿ると 146 → 387 組へ増える
    （docs/38 §3.5）。**まず1段で閉じる**。
    """
    out: list[tuple[str, str, str, str, str]] = []
    defs = schema.get("definitions", {})
    # 並べ替える（§4.1 と同じ規律）——上流のキー順で差分が出ない
    for name in sorted(defs.keys()):
        d = defs[name]
        # 枝が1つだけの `oneOf` はその枝を中身にする（2026-08-20・docs/60）。台帳の展開と
        # 同じ規則（`expandable_properties`）を使う——別々に書くと「台帳には出るが要素スキーマ
        # には出ない」型ができる（`InferenceProfileModelSource` で起きた）
        props, required = expandable_properties(d)
        if not props:
            # `properties` を持たない定義は出さない——列挙や `patternProperties`
            # だけの定義で、「必須のフィールド」という形にならない（docs/38 §3.4）
            continue
        for field in sorted(props.keys()):
            out.append(
                (
                    resource,
                    name,
                    field,
                    "required" if field in required else "",
                    type_of(props[field], defs),
                )
            )
    return out


def summarize_nested(name: str, defs: dict) -> str:
    """ネスト型の中身の概要（noteの下書き）。1段だけ・名前の列挙に留める。"""
    d = defs.get(name)
    if not d or "properties" not in d:
        return ""
    # 並べ替える——スキーマ側のキー順は上流の都合で入れ替わり、中身が同じでも台帳に
    # 差分が出る（2026-08-12: S3 の8行が順序だけで動いた）。
    keys = sorted(d["properties"].keys())
    head = ", ".join(keys[:8])
    more = f" …他{len(keys) - 8}件" if len(keys) > 8 else ""
    return f"ネスト型（{len(keys)}項目: {head}{more}）"


# 秘密の本文らしい名前 / 参照らしい語尾（docs/15 の線引き: 識別子・参照は秘密ではない）
SECRET_WORD = re.compile(r"(Secret|Password|Credential|PrivateKey|Passphrase)", re.I)
REFERENCE_SUFFIX = re.compile(r"(Arn|Parameter|Id|Name|Ref|Uri|Url)$")


def resolve_path(schema: dict, prop: str, path: str) -> tuple[str | None, dict | None]:
    """`Actions` + `[*].AuthenticateOidcConfig.ClientSecret` を実スキーマ上で辿る。

    **在ることを確かめずに「ここに秘密がある」と書けてしまう**のを防ぐための解決器
    （2026-07-31レビュー指摘）。`ClientSecret` を別名に書き間違えても、
    対応表と印が揃っていれば通ってしまっていた。

    戻り値は `(終端の名前, 終端の定義)`。辿れなければ `(None, None)`。
    """
    defs = schema.get("definitions", {})

    def deref(node: dict) -> dict:
        seen = 0
        while isinstance(node, dict) and "$ref" in node and seen < 10:
            node = defs.get(node["$ref"].split("/")[-1], {})
            seen += 1
        return node if isinstance(node, dict) else {}

    node = deref((schema.get("properties") or {}).get(prop, {}))
    name = prop
    for token in path.replace("[*]", ".[*]").split("."):
        if not token:
            continue
        if token == "[*]":
            node = deref(node.get("items", {}))
        else:
            node = deref((node.get("properties") or {}).get(token, {}))
            name = token
        if not node:
            return (None, None)
    return (name, node)


def is_secret_body(name: str, node: dict) -> bool:
    """**秘密の本文**か（参照・識別子ではないか）。docs/15 の線引きをそのまま使う。"""
    return bool(
        SECRET_WORD.search(name)
        and node.get("type") == "string"
        and not REFERENCE_SUFFIX.search(name)
    )


def rows_for(service: str, resource: str, schema: dict) -> list[dict]:
    defs = schema.get("definitions", {})
    read_only = pointer_paths(schema.get("readOnlyProperties", []))
    create_only = pointer_paths(schema.get("createOnlyProperties", []))
    write_only = pointer_paths(schema.get("writeOnlyProperties", []))
    deprecated = pointer_paths(schema.get("deprecatedProperties", []))
    required = set(schema.get("required", []))

    rows: list[dict] = []

    def emit(prop_path: str, prop: dict, is_required: bool, parent_note: str = "") -> None:
        """1行を作る。**フラグは `prop_path`（そのプロパティ自身のパス）で判定する**。"""
        flags = []
        if is_required:
            flags.append("required")
        if prop_path in read_only:
            flags.append("readOnly")
        if prop_path in create_only:
            flags.append("createOnly")
        if prop_path in write_only:
            flags.append("writeOnly")
        if prop_path in deprecated:
            flags.append("deprecated")
        t = type_of(prop, defs)
        notes = []
        if "$ref" in prop or t.startswith("array<"):
            inner = prop.get("$ref", "").split("/")[-1] or t[6:-1]
            nested = summarize_nested(inner, defs)
            if nested:
                notes.append(nested)
        # 親の事実は子のフラグにはせず note へ回す（判断の材料としては要る）
        if parent_note:
            notes.append(parent_note)
        rows.append(
            {
                "service": service,
                "cfn_resource": resource,
                "cfn_property": prop_path,
                "type": t,
                "flags": "|".join(flags),
                "state": "",
                "sim_effect": "",
                "cdk_prop": "",
                "cli_flag": "",
                "note": " / ".join(notes),
            }
        )

    for name, prop in sorted(schema.get("properties", {}).items()):
        emit(name, prop, name in required)
        # 例外指定のネスト型だけ1段展開する
        key = (resource, name)
        if key in EXPAND:
            inner_def = defs.get(EXPAND[key], {})
            # 子の required は子定義自身のものを使う（親のものを継がない）
            inner_props, inner_required = expandable_properties(inner_def)
            prop_path_of_parent = name
            # `createOnly` は親から note で伝える（2026-08-20・docs/60）——親が `createOnly` なら
            # 子を変えても作り直しになる。フラグ欄はそのパス自身の事実だけなので入れないが、
            # note に出さないと「後から変えられる」に見える（順位22 の「作り直しになる」印）。
            parent_flags = [f for f in ("required", "createOnly", "deprecated") if
                            (f == "required" and name in required)
                            or (f == "createOnly" and prop_path_of_parent in create_only)
                            or (f == "deprecated" and name in deprecated)]
            parent_note = f"親={name}" + (f"（{'|'.join(parent_flags)}）" if parent_flags else "")
            for sub, subprop in sorted(inner_props.items()):
                emit(f"{name}.{sub}", subprop, sub in inner_required, parent_note)
    return rows


def apply_judgements(rows: list[dict], auto_rows: set[int]) -> tuple[int, list[str]]:
    """`tools/judgements/` の判断を行へ適用する。

    **判断はコードが正本で、台帳は生成物**。以前は台帳側に書き込んで再生成で
    引き継ぐ形にしていたが、**自動で振った状態まで引き継いで生成側のバグが固着した**
    （2026-07-30）。生成のたびに判断を適用し直す形なら、その事故は起きない。

    自動で決まる行（readOnly/deprecated）に判断を書いていたら**誤りとして報告する**
    ——二重管理になり、どちらが効いているか分からなくなるため。
    """
    from judgements import BY_SERVICE, key_for

    applied, problems = 0, []
    seen: dict[str, set[str]] = {svc: set() for svc in BY_SERVICE}
    # 1つの判断キーが複数行に効いていないか（感度側と同じ穴）。修飾なしの `Description` は
    # Function/Alias/Version の3行へ一括適用され、別物なのに同じ判断が付いたことに気付けない
    hits: dict[tuple[str, str], int] = {}
    for row in rows:
        table = BY_SERVICE.get(row["service"])
        if not table:
            continue
        k = key_for(table, row["cfn_resource"], row["cfn_property"])
        if k is not None:
            hits[(row["service"], k)] = hits.get((row["service"], k), 0) + 1
    for (svc, k), n in sorted(hits.items()):
        if n > 1:
            problems.append(
                f"{svc}/{k}: 1つの判断キーが{n}行に効いている（`<型>.<プロパティ>` で修飾すること）"
            )
    for i, row in enumerate(rows):
        table = BY_SERVICE.get(row["service"])
        if not table:
            continue
        # キーの解決は `judgements.key_for` の1箇所（2026-08-04レビュー指摘）——
        # 写すと、判断とTSVのずれを見張る道具が自分自身のずれを持ちうる
        name = key_for(table, row["cfn_resource"], row["cfn_property"])
        if name is None:
            continue
        seen[row["service"]].add(name)
        if i in auto_rows:
            problems.append(
                f"{row['service']}/{name}: 自動で決まる行（{row['flags']}）に判断が書かれている"
            )
            continue
        state, effect, cdk, cli, note = table[name]
        row["state"] = state
        row["sim_effect"] = effect
        row["cdk_prop"] = cdk
        row["cli_flag"] = cli
        row["note"] = f"{row['note']} / {note}" if row["note"] else note
        applied += 1

    for svc, table in BY_SERVICE.items():
        for name in sorted(set(table) - seen.get(svc, set())):
            problems.append(f"{svc}/{name}: 台帳に無いプロパティ（誤字か対象外の型）")
    return applied, problems


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    schema_dir = pathlib.Path(sys.argv[1])
    out_path = pathlib.Path(sys.argv[2])
    # 要素スキーマは台帳の隣へ（`assets/element-schema.tsv`）
    element_path = out_path.with_name("element-schema.tsv")
    elements: list[tuple[str, str, str, str, str]] = []
    sys.path.insert(0, str(pathlib.Path(__file__).parent))

    manifest: list[str] = []
    fetch_info = schema_dir / "fetch-manifest.txt"
    if fetch_info.exists():
        manifest.append("# --- 取得の記録（監査用）---")
        for line in fetch_info.read_text().splitlines():
            if line.strip():
                manifest.append(f"#   {line}")
    manifest.append("# --- 対象外にした関連型と理由（調べた上で持たない） ---")
    for service, resource, why in EXCLUDED_RESOURCES:
        manifest.append(f"#   {service}\t{resource}\t{why}")
    manifest.append("# --- リソース型ごとの SHA-256（スキーマ本文のハッシュ）---")
    rows: list[dict] = []
    schemas: dict[str, dict] = {}
    for service, resource, why in SERVICE_RESOURCES:
        f = schema_dir / (resource.replace(":", "-") + ".json")
        if not f.exists():
            print(f"missing schema: {f}", file=sys.stderr)
            return 1
        raw = json.loads(f.read_text())
        schema_text = raw["Schema"]
        digest = hashlib.sha256(schema_text.encode()).hexdigest()
        schema = json.loads(schema_text)
        manifest.append(
            f"#   {resource}\tsha256={digest}\tprops={len(schema.get('properties', {}))}\t{why}"
        )
        schemas[resource] = schema
        rows.extend(rows_for(service, resource, schema))
        # 要素スキーマ（docs/38 §5.2）も同じ実行の中で書き出す——スクリプトを増やすと
        # 「どれを走らせ忘れたか」が増える
        elements.extend(element_rows(resource, schema))

    # 機械的に決まる行は毎回計算し直す（事実なので引き継がない）。人の判断だけを引き継ぐ
    # ——自動で振った状態まで引き継ぐと、生成側のバグで付いた誤りが再生成しても直らない
    # （親のフラグを継いで CloudFront の27行が全部➖になった件が生き残った）。
    # - readOnly: 設定できない出力値 → 📥 取り込みのみ（下の `auto_rows`）
    # - deprecated は自動で決めない（2026-07-31・docs/17 の往復契約）——非推奨でも設定できる
    #   ので往復させる。持たないかどうかは判断で、judgements に書く（rds の
    #   TdeCredentialPassword は非推奨かつ秘密の本文で、理由が違う）。
    #
    # 秘密の感度を振る（docs/17 §6.1）。中身は走査せず、プロパティ単位の属性として持つ。
    # 既定 normal の自動適用はしない（理由は `judgements/__init__.py`）——サービス別表に
    # 全プロパティを明示させ、キー集合の一致を検査して抜け・余りをエラーにする。
    from judgements import SENSITIVE_PATHS_BY_SERVICE, SENSITIVITY_BY_SERVICE, key_for

    sens_problems: list[str] = []
    for svc, table in SENSITIVITY_BY_SERVICE.items():
        mine = [r for r in rows if r["service"] == svc]
        # 1つのキーが複数行に効いていないかを先に見る——修飾なしの `Description` は
        # 同名が3リソース型に在ると3行へ一括適用され、抜けも余りも出ないまま通る。
        # 曖昧なら修飾を必須にする。
        by_key: dict[str, list[dict]] = {}
        for row in mine:
            # 感度も判断と同じキーの規則なので、同じ関数を呼ぶ。
            # 効く感度が無い行は、修飾なしの名前で束ねて下の `key not in table` が拾う
            key = key_for(table, row["cfn_resource"], row["cfn_property"]) or row["cfn_property"]
            by_key.setdefault(key, []).append(row)
        used: set[str] = set()
        for key, matched in by_key.items():
            if key not in table:
                r = matched[0]
                sens_problems.append(
                    f"{svc}/{r['cfn_resource'].split('::')[-1]}::{r['cfn_property']}: "
                    "感度が未記載（SENSへ足すこと）"
                )
                continue
            if len(matched) > 1:
                sens_problems.append(
                    f"{svc}/{key}: 1つの感度キーが{len(matched)}行に効いている"
                    "（`<型>.<プロパティ>` で修飾すること）"
                )
                continue
            used.add(key)
            matched[0]["sensitivity"] = table[key]
        for extra in sorted(set(table) - used):
            sens_problems.append(f"{svc}/{extra}: 感度表に余分なキー（台帳に無い）")

        # has-sensitive-child は SENSITIVE_PATHS と対で無ければならない。片方だけだと
        # 「秘密があると書いたのに捨てる場所が無い」か「捨てる場所はあるのに印が無い」になる
        paths = SENSITIVE_PATHS_BY_SERVICE.get(svc, {})
        for key, level in table.items():
            if level == "has-sensitive-child" and not paths.get(key):
                sens_problems.append(f"{svc}/{key}: has-sensitive-child なのに SENSITIVE_PATHS が無い")
        for key in paths:
            if table.get(key) != "has-sensitive-child":
                sens_problems.append(f"{svc}/{key}: SENSITIVE_PATHS が在るのに has-sensitive-child でない")
        # パスが実スキーマに在り、かつ秘密の本文であることまで確かめる。存在確認をしないと、
        # `ClientSecret` を書き間違えても対応表と印が揃っているだけで通り、実物の秘密は捨てられない
        for key, subs in paths.items():  # subs: {パス: 感度}
            row = next(
                (
                    r
                    for r in mine
                    if f"{r['cfn_resource'].split('::')[-1]}.{r['cfn_property']}" == key
                ),
                None,
            )
            if row is None:
                sens_problems.append(f"{svc}/{key}: SENSITIVE_PATHS のキーが台帳に無い")
                continue
            schema = schemas.get(row["cfn_resource"])
            for sub, level in subs.items():
                if level not in ("secret", "may-secret"):
                    sens_problems.append(f"{svc}/{key}: 子の感度 {level!r} は secret / may-secret のみ")
                    continue
                leaf, node = resolve_path(schema or {}, row["cfn_property"], sub)
                if leaf is None:
                    sens_problems.append(
                        f"{svc}/{key}: 感度のパス {sub!r} がスキーマ上に存在しない"
                    )
                elif level == "secret" and not is_secret_body(leaf, node or {}):
                    # secret は本文であることまで確かめる。may-secret は「自由記述に混ざりうる」
                    # なので名前からは判定できず、存在確認まで
                    sens_problems.append(
                        f"{svc}/{key}: 秘密のパス {sub!r} の終端 {leaf!r} は"
                        "秘密の本文に見えない（参照・識別子ではないか確認すること）"
                    )
        # 子のパスを note へ出す（生成物。手書きしない）
        for row in mine:
            short = row["cfn_resource"].split("::")[-1]
            key = f"{short}.{row['cfn_property']}"
            for sub, level in paths.get(key, {}).items():
                what = "破棄" if level == "secret" else "マスク・セーブ除外"
                row["note"] = (
                    (row["note"] + " / " if row["note"] else "") + f"{level}の子: {sub}（{what}）"
                )
    for row in rows:
        if not row.get("sensitivity"):
            row["sensitivity"] = "pending"

    auto_rows = set()
    for i, row in enumerate(rows):
        flags = row["flags"].split("|")
        if "readOnly" in flags:
            # ➖（持たない）ではない（2026-07-31・docs/17 §2）。実アカウントから取り込むと入って
            # くる値（インスタンスID・公開IP・状態）で、捨てると正しく表示できない。一方これは
            # 入力ではないので書き戻すとテンプレートが壊れる——「取り込む・書き出さない」の第3の状態。
            row["state"] = "📥"
            row["sim_effect"] = "➖"
            row["note"] = (
                (row["note"] + " / " if row["note"] else "")
                + "出力値（設定できない）。実状態のimportでは保持し、exportには出さない"
            )
            auto_rows.add(i)

    # 判断を適用する（tools/judgements/ が正本）
    applied, problems = apply_judgements(rows, auto_rows)
    problems = sens_problems + problems

    header_note = pathlib.Path(__file__).with_name("ledger_header.txt")
    head = header_note.read_text() if header_note.exists() else ""
    body = ["\t".join(COLUMNS)]
    for row in rows:
        body.append("\t".join(row[c].replace("\t", " ").replace("\n", " ") for c in COLUMNS))
    out_path.write_text(head + "\n".join(manifest) + "\n#\n" + "\n".join(body) + "\n")
    # --- 要素スキーマ（docs/38 §5.2）---
    #
    # `(cfn_resource, element_type, field)` で整列（`DEFS` と同じ規律）。
    # 打ち切らない——画面で「必須はこれ」と言う根拠なので全件持つ。
    elements.sort()
    element_head = (
        "# 要素スキーマ（ネスト型の中身。docs/38 §5.2）\n"
        "#\n"
        "# **このファイルは自動生成**。手で編集しない——`property_ledger.py` が\n"
        "# 台帳と**同じ実行の中で**書き出す（走らせ忘れを増やさないため）。\n"
        "#\n"
        "# ⚠️ **引くときは `(cfn_resource, element_type)`**——要素型の名前は一意ではない。\n"
        "#     `EphemeralStorage` は Lambda が `{Size}`・ECS が `{SizeInGiB}` で中身が違う。\n"
        "#     ⚠️ **名前だけで引くと、嘘の必須が出る**（docs/38 §3.3）。\n"
        "#\n"
        "# ⚠️ **1段だけ**（`definitions` を辿らない）——辿ると 146 → 387 組へ増える。\n"
        "#\n"
        "# 再生成: python3 tools/property_ledger.py <schema_dir> assets/property-ledger.tsv\n"
        "#\n"
    )
    element_body = ["\t".join(["cfn_resource", "element_type", "field", "required", "type"])]
    element_body += ["\t".join(r) for r in elements]
    element_path.write_text(element_head + "\n".join(element_body) + "\n")
    print(f"{element_path}: {len(elements)}行 / 要素型 {len({(r[0], r[1]) for r in elements})}組")
    todo = sum(1 for r in rows if not r["state"])
    print(f"{out_path}: {len(rows)}行 / 判断適用 {applied} / 自動 {len(auto_rows)} / 判断待ち {todo}")
    for msg in problems:
        print(f"  ! {msg}", file=sys.stderr)
    # 感度の抜け・余りは終了コードを落とす（安全に関わる軸なので、stderr だけだと見落とす）。
    # 抜けは pending のまま残り `tests/ledger.rs` でも落ちるが、余分なキー（台帳に無い）は
    # 台帳に痕跡が残らないのでここが唯一の検出点
    if sens_problems:
        sys.exit(1)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
