"""サービスごとの判断（state / sim_effect / cdk_prop / cli_flag / note）。

**判断はここが正本で、`assets/property-ledger.tsv` は生成物**。
当初は「台帳に人が書き込み、再生成で引き継ぐ」形にしていたが、
引き継ぎが**自動で振った状態まで引き継いでしまい、生成側のバグが台帳に固着した**
（CloudFrontのネスト行が親フラグを継いだ件）。判断をコードに置けば:

- なぜその判断にしたかがコメントとして残る（noteに書ききれない背景も）
- 再生成が冪等になる（引き継ぎの順序を気にしなくてよい）
- 判断の差分がレビューできる（TSVの差分は行の移動で読みにくい）

各モジュールは `J: dict[str, tuple[str, str, str, str, str]]` を公開する。
キーはCFnプロパティ名（ネストは `Parent.Child`）。
"""

from . import alb, apigateway, asg, bedrock, cloudfront, cloudwatch, dynamodb, ec2
from . import elasticache
from . import eventbridge
from . import fargate, iam, rds, sns
from . import s3, sqs, vpc
from . import lambda_  # `lambda` は予約語なので末尾にアンダースコア

# service -> {cfn_property: (state, sim_effect, cdk_prop, cli_flag, note)}
BY_SERVICE = {
    "alb": alb.J,
    "apigateway": apigateway.J,
    "asg": asg.J,
    "bedrock": bedrock.J,
    "cloudfront": cloudfront.J,
    "cloudwatch": cloudwatch.J,
    "dynamodb": dynamodb.J,
    "ec2": ec2.J,
    "elasticache": elasticache.J,
    "eventbridge": eventbridge.J,
    "fargate": fargate.J,
    "iam": iam.J,
    "lambda": lambda_.J,
    "rds": rds.J,
    "s3": s3.J,
    "sns": sns.J,
    "sqs": sqs.J,
    "vpc": vpc.J,
}


# =============================================================================
# 判断キー → 台帳の行
# =============================================================================


def key_for(table: dict, cfn_resource: str, cfn_property: str) -> str | None:
    """この行に効く判断キーを返す。効く判断が無ければ `None`。

    **`<型の短縮名>.<プロパティ>` が在ればそれ、無ければ修飾なしのプロパティ名**。
    修飾を許すのは、1サービスが複数のリソース型に跨るとき**同名の別物**が在るため
    （albの `TargetGroup.Port` と `Listener.Port` は別物）。

    **生成器（`property_ledger.py::apply_judgements`）と番人（`judgement_check.py`）が
    どちらもこれを呼ぶ**（2026-08-04レビュー指摘）。書き写すと、片方だけ規則が変わったとき
    **番人が生成器と別の行を見る**——判断とTSVのずれを見張る道具が、
    そこで自分自身のずれを持つことになる。
    """
    qualified = f"{cfn_resource.split('::')[-1]}.{cfn_property}"
    if qualified in table:
        return qualified
    if cfn_property in table:
        return cfn_property
    return None


# =============================================================================
# 秘密の感度（docs/17 §6.1）
# =============================================================================
# サービスごとに全プロパティを明示する（2026-07-31レビュー指摘で変更）——既定 normal にすると、
# 新しいサービスで感度を登録し忘れても pending→normal になって通ってしまう。
# 生成器がキー集合の一致を検査し、抜けも余りもエラーにする。
#
#   "normal"     … 通常
#   "may-secret" … 任意の文字列に秘密が混ざりうる。➖以外なら何でもよい
#                   （感度は状態と独立の軸）。マスクし通常セーブに入れない
#   "secret"     … 秘密の本文そのもの。➖のみ
#   "has-sensitive-child" … 子に感度がある（SENSITIVE_PATHS に列挙）。行は保持する
#   "pending"    … まだ判断していないサービス（生成器が自動で振る）
SENSITIVITY_BY_SERVICE = {
    "alb": alb.SENS,
    "apigateway": apigateway.SENS,
    "asg": asg.SENS,
    "bedrock": bedrock.SENS,
    "cloudfront": cloudfront.SENS,
    "cloudwatch": cloudwatch.SENS,
    "dynamodb": dynamodb.SENS,
    "ec2": ec2.SENS,
    "elasticache": elasticache.SENS,
    "eventbridge": eventbridge.SENS,
    "fargate": fargate.SENS,
    "iam": iam.SENS,
    "lambda": lambda_.SENS,
    "rds": rds.SENS,
    "s3": s3.SENS,
    "sns": sns.SENS,
    "sqs": sqs.SENS,
    "vpc": vpc.SENS,
}


def non_normal() -> list[tuple[str, str, str]]:
    """**マスク・除外の対象を一覧する**（安全の要なので、散らばったままにしない）。

    サービス別表に移したことで一望性が失われるので、派生ビューとして復元する。
    """
    return sorted(
        (svc, key, level)
        for svc, table in SENSITIVITY_BY_SERVICE.items()
        for key, level in table.items()
        if level != "normal"
    )


# パス単位の感度（docs/17 §6.1）。row_key -> {子のパス: 感度}。
# 行を丸ごと扱うと往復が壊れるので、その子だけに感度を付ける——
# 例: Lambdaの `Code` は `ZipFile`（インラインコード）だけが may-secret で、
# `S3Bucket`/`ImageUri` はただの参照。親ごとマスクすると参照まで消える。
SENSITIVE_PATHS_BY_SERVICE = {
    "alb": alb.SENSITIVE_PATHS,
    "apigateway": apigateway.SENSITIVE_PATHS,
    "dynamodb": dynamodb.SENSITIVE_PATHS,
    "asg": asg.SENSITIVE_PATHS,
    "bedrock": bedrock.SENSITIVE_PATHS,
    "cloudfront": cloudfront.SENSITIVE_PATHS,
    "cloudwatch": cloudwatch.SENSITIVE_PATHS,
    "ec2": ec2.SENSITIVE_PATHS,
    "elasticache": elasticache.SENSITIVE_PATHS,
    "eventbridge": eventbridge.SENSITIVE_PATHS,
    "fargate": fargate.SENSITIVE_PATHS,
    "iam": iam.SENSITIVE_PATHS,
    "lambda": lambda_.SENSITIVE_PATHS,
    "rds": rds.SENSITIVE_PATHS,
    "s3": s3.SENSITIVE_PATHS,
    "sns": sns.SENSITIVE_PATHS,
    "sqs": sqs.SENSITIVE_PATHS,
}


# どれか1つが要る組（docs/69）。service -> {型の末尾: [組, …]}。
# 行にならない判断（組は複数の行にまたがる）なので、SENSITIVE_PATHS と同じく TSV を通らず、
# `property_defs.py` が Rust の表（`REQUIRED_ANY`）へ直接出す。
# 無条件の必須（生スキーマの `required`）はここに書かない——「1つだけの組」として台帳の旗が持つ。
REQUIRED_ANY_BY_SERVICE = {
    "alb": alb.REQUIRED_ANY,
    "apigateway": apigateway.REQUIRED_ANY,
    "asg": asg.REQUIRED_ANY,
    "ec2": ec2.REQUIRED_ANY,
    "eventbridge": eventbridge.REQUIRED_ANY,
}
