#!/bin/bash
# CloudFormation Registry から対象リソース型のスキーマを取得する（公式・読み取り専用API）。
#
# 入口の約束（docs/42 §8.2）:
# - 入力:   引数の出力先（既定 `.schemas/`）と、対象リソース型の一覧（このファイル内）
# - 出力:   `<出力先>/*.json` と `<出力先>/fetch-manifest.txt`（取得条件の記録）
# - 副作用: AWS API を叩く（`cloudformation describe-type`・読み取り専用）ので
#           資格情報とネットワークが要る。全型に成功したときだけ出力先を差し替える
# - check:  無い（`fetch-manifest.txt` に取得条件を残して後から突き合わせる）
#
# 1つでも失敗したら出力先を触らず異常終了する——古いスキーマが部分的に混ざったまま台帳を
# 作り直すと、取れなかった型のプロパティが消えたことに気付けない。
# manifest（取得日時・方法・エンドポイント・CLI版）は台帳の冒頭に、型ごとの SHA-256 と載る。
#
# 使い方: aws-vault exec default -- bash tools/fetch_schemas.sh [出力先]
set -euo pipefail

REGION="${REGION:-ap-northeast-1}"
OUT="${1:-$(dirname "$0")/../.schemas}"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# 台帳の対象境界。`tools/property_ledger.py` の SERVICE_RESOURCES と一致させる
# （ずれると property_ledger.py 側の検査で落ちる）。
TYPES=(
  "AWS::ElasticLoadBalancingV2::LoadBalancer"
  "AWS::ElasticLoadBalancingV2::TargetGroup"
  "AWS::ElasticLoadBalancingV2::Listener"
  "AWS::ElasticLoadBalancingV2::ListenerRule"
  "AWS::EC2::Instance"
  "AWS::AutoScaling::AutoScalingGroup"
  "AWS::AutoScaling::ScalingPolicy"
  "AWS::EC2::LaunchTemplate"
  "AWS::ECS::TaskDefinition"
  "AWS::ECS::Service"
  "AWS::ECS::Cluster"
  "AWS::Lambda::Function"
  "AWS::Lambda::Alias"
  "AWS::Lambda::Version"
  "AWS::SQS::Queue"
  "AWS::S3::Bucket"
  "AWS::CloudFront::Distribution"
  "AWS::CloudFront::CachePolicy"
  "AWS::RDS::DBInstance"
  # --- ネットワークの境界（docs/28・2026-08-07に追加。2026-08-12に9型へ）---
  # 9型をまとめて取る。`SubnetRouteTableAssociation` を外すと、RouteTable と Subnet の
  # 1対多の結び付きが台帳から落ちる（docs/28 §2.3）
  "AWS::EC2::VPC"
  "AWS::EC2::Subnet"
  "AWS::EC2::RouteTable"
  "AWS::EC2::SubnetRouteTableAssociation"
  "AWS::EC2::Route"
  "AWS::EC2::InternetGateway"
  "AWS::EC2::VPCGatewayAttachment"
  "AWS::EC2::NatGateway"
  "AWS::EC2::SecurityGroup"
  # --- アプリ層のキャッシュ（docs/46・2026-08-14に追加）---
  # 2型で1組——実物は `CacheCluster`（Memcached・単ノード Redis）と `ReplicationGroup`
  # （レプリカ付き Redis）に分かれる。ElastiCache の `SubnetGroup` は入れない——
  # `CacheSubnetGroupName` は `enclosure::subnet_of` が見ないので所属に効かない（docs/46 §7）。
  # RDS の `DBSubnetGroup` は所属を決めるのに使うので入れる（docs/52）
  "AWS::ElastiCache::CacheCluster"
  "AWS::ElastiCache::ReplicationGroup"
  # --- RDS を VPC の中に置く（docs/52・2026-08-16に追加）---
  # `DBInstance` は `SubnetId` を持たず `DBSubnetGroupName` で参照するので、この型が無いと
  # どの Subnet 群に置いたかを正本に書けない
  "AWS::RDS::DBSubnetGroup"
  "AWS::DynamoDB::Table"
  # --- API Gateway（HTTP API・docs/54・2026-08-17に追加）---
  # 主リソースだけだと `API → Lambda` の経路が復元できない
  "AWS::ApiGatewayV2::Api"
  "AWS::ApiGatewayV2::Route"
  "AWS::ApiGatewayV2::Integration"
  "AWS::ApiGatewayV2::Stage"
  # --- IAM（docs/55・2026-08-18に追加）---
  # 建物にはならず、関係・設定として扱う（docs/55 §3）。4型で既存の参照先を覆う:
  # `Lambda.Role` / ECS の2件 / `RDS.MonitoringRoleArn` / `ASG.ServiceLinkedRoleARN` は `Role` を、
  # `EC2.IamInstanceProfile` は `InstanceProfile` を指す。`ManagedPolicy` と `Policy` が無いと、
  # ポリシーを別リソースに切った実テンプレートで「未対応」の行が出る（docs/55 §2）。
  # User / Group / AccessKey は入れない——人のアカウントは別軸で、`AccessKey` は秘密を含む（docs/55 §12）
  "AWS::IAM::Role"
  "AWS::IAM::InstanceProfile"
  "AWS::IAM::ManagedPolicy"
  "AWS::IAM::Policy"
  # --- EventBridge（docs/56・2026-08-18に追加）---
  # 2型で1組——`Rule` だけだとどのバスに載っているか読めない。既定バス（`default`）は
  # テンプレートに書かれないので、`EventBus` が在るのは独自のバスのときだけ。
  # `Rule` は必須プロパティが無い（実測）ので、空の規則は診断で言う（docs/56 §6）。
  # `Connection` / `ApiDestination` は外部への配り先で、盤面に「街の外」が無いので入れない（docs/56 §10）
  "AWS::Events::Rule"
  "AWS::Events::EventBus"
  # --- SNS（docs/57・2026-08-19に追加）---
  # 3型で1組——配り先の書き方が2通りある（別リソースの `Subscription` と
  # `Topic.Subscription[*]` の入れ子・docs/57 §3.1）。片方だけだと線が出ない（docs/54 §3.1）。
  # `TopicPolicy` は建物にならない（IAM のポリシーと同じ・docs/55）が、書いてあるものを落とさない
  # ために入れる。`PlatformApplication`（モバイルプッシュ）は盤面に出しようがないので入れない
  "AWS::SNS::Topic"
  "AWS::SNS::Subscription"
  "AWS::SNS::TopicPolicy"

  # --- Bedrock（docs/60・2026-08-20に追加）---
  # 1型だけ（`AWS::Bedrock::*` は19型ある・docs/60 §1.2 で実測）。基盤モデルの CFn 型は無い
  # （オンデマンドのモデルは `InvokeModel` をモデルIDで呼ぶ）。建物になるのは推論プロファイル。
  # `KnowledgeBase` / `DataSource` は段5で別に入れた（docs/60 §3.3.1）——入れ子の定義が
  # 78件・60件あり（実測）、同じコミットだと原因が分からなくなる（docs/56 §8.1）
  "AWS::Bedrock::ApplicationInferenceProfile"

  # --- Bedrock の関連リソース（docs/60 段5・2026-08-21に追加）---
  # 3型とも建物にならず、設定できるようにするために入れる（📦 は画面で編集できない）。
  # `Agent` が要点（docs/60 §5.7）——`Agent.FoundationModel` が推論プロファイルの ARN を受け、
  # `Agent.KnowledgeBases[*].KnowledgeBaseId` が Knowledge Base を指す（実測）。推論プロファイルは
  # Knowledge Base を指さないので、`Agent` が無いと Knowledge Base へ辿り着けない。
  # `Guardrail` / `Flow` / `Prompt` は入れない——鎖に要らず、数だけ増える
  "AWS::Bedrock::KnowledgeBase"
  "AWS::Bedrock::DataSource"
  "AWS::Bedrock::Agent"
)

failed=()
for t in "${TYPES[@]}"; do
  f="$TMP/$(echo "$t" | tr ':' '-').json"
  if aws cloudformation describe-type --type RESOURCE --type-name "$t" \
      --region "$REGION" --output json > "$f" 2>/dev/null && [ -s "$f" ]; then
    echo "  ok     $t"
  else
    echo "  FAIL   $t"
    failed+=("$t")
  fi
done

if [ ${#failed[@]} -ne 0 ]; then
  echo "取得に失敗した型があるため確定しない: ${failed[*]}" >&2
  exit 1
fi

# 監査用の記録（台帳ヘッダへ載る）
{
  echo "fetched_at_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "method=aws cloudformation describe-type --type RESOURCE --type-name <T> --region $REGION"
  echo "api_endpoint=cloudformation.$REGION.amazonaws.com (AWS公式・読み取り専用API)"
  echo "doc=https://docs.aws.amazon.com/cloudcontrolapi/latest/userguide/resource-types.html"
  echo "cli_version=$(aws --version 2>&1 | head -1)"
  echo "resource_types=${#TYPES[@]}"
} > "$TMP/fetch-manifest.txt"

# 全部揃ってから同じ親ディレクトリ内で mv で差し替える。中断されても古いのと新しいのが
# 混ざった状態は残らない（rm→cp だと残りうる）
mkdir -p "$(dirname "$OUT")"
STAGE="$(dirname "$OUT")/.schemas.staging.$$"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp "$TMP"/*.json "$TMP/fetch-manifest.txt" "$STAGE/"
rm -rf "$OUT.old"
[ -d "$OUT" ] && mv "$OUT" "$OUT.old"
mv "$STAGE" "$OUT"
rm -rf "$OUT.old"
echo "確定: $OUT に ${#TYPES[@]} 型 + manifest"
