"""EventBridge（`AWS::Events::Rule` / `AWS::Events::EventBus`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/56）

⚠️ **7つの `Role` に「配るもの」が1つも無かった**——
**`LoadBalancer` は分ける**（1つの要求は1つの配下へ）、
⚠️ **こちらは配る**（1つの出来事が**全員に届く**）。
⚠️ **8つ目の `Role::EventRouter` は段1で入れてある。**

## ⚠️ この段の 🔨 は「この回の後の段でやる」（**空手形ではない**）

⚠️ **`✅🔨` は「実物では効くが未実装」**——**IAM で「やる気の無い将来を8件登録した」と
指摘された形**（docs/55 §8.2）を繰り返さないため、**ここでの 🔨 は行き先を明記する**。

| 行 | 🔨 を外す段 |
|---|---|
| `Rule.Targets` | ⚠️ **段4**（**正本からイベント辺を復元する共通の器**） |
| `Rule.EventPattern` | ⚠️ **段5・段6**（**有無で入口の種類が決まる**／**要約を出す**） |
| `Rule.ScheduleExpression` | ⚠️ **段5**（`rate()` を rps へ換算） |
| `Rule.State` | ⚠️ **段6**（`DISABLED` は**線を残して流量だけ 0**） |
| `Rule.EventBusName` | ⚠️ **段6**（**スケジュール × カスタムバス**の診断・docs/56 §5.2） |

⚠️ **`EventPattern` の中身で分岐はしない**（docs/56 §10）——**`Targets` に在れば配る**。
⚠️ **だから 🔨 が指しているのは「合致判定」ではなく「有無を読むこと」**である。

## ⚠️ `Rule.RoleArn` は `✅➖`（**Lambda の `Role` と同じ判断**）

⚠️ **📦 のままだと編集できない**——**取り込んだ Role を手で指せない**（docs/55 §8.2 段2）。
⚠️ **`sim_effect` は ➖**——**権限を予測に入れる気は無い**ので、
**🔨（将来の実装漏れ）として登録するのは嘘**である。
⚠️ **`IAM_REFS` にも足した**（`Optional`）——**逆向きの番人**
（`no_iam_pointing_property_is_missing_from_the_table`）**が要求する**。
⚠️ **`Optional` にした理由**——**Lambda / SNS / SQS を配り先にするときは要らない**
（**呼ばれる側のリソースベースポリシーで許す**）。**要るのは ECS・Step Functions 等**。

## ⚠️ CFn の1型が API では2本に分かれている（**CLI 実測・2026-08-18**）

| `Rule.Targets` | ⚠️ **`put-rule` に `--targets` は無い**——**`put-targets --rule <名前> --targets`** |
|---|---|
| `EventBus.Policy` | ⚠️ **`create-event-bus` に `--policy` は無い**——**`put-permission --policy`** |

⚠️ **`cli_flag` 欄にはその別コマンドの側を書く**——
**「同じ名前の引数がある」と読めるほうが害が大きい。**

## ⚠️ 秘密の本文を持つ欄は無い

⚠️ **`EventBus.Policy` は IAM のポリシー本文と同じ扱い**（docs/55 §7）——
**ARN とアカウントIDが入るが `normal`**（**伏せると往復が壊れる**）。
⚠️ **`KmsKeyIdentifier` は鍵の識別子であって鍵そのものではない**。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化（Rule）----
    "Rule.Targets": (
        "✅", "🔨", "targets", "put-targets --targets",
        "⚠️ **配る先**——**イベント辺の出どころ**。⚠️ **1つの規則が最大5つまで持てる**"
        "（公式のクォータ）ので、**ここが fan-out の実体**である。"
        "⚠️ **段4で復元する**——**S3 の `NotificationConfiguration` と共通の器に載せる**"
        "（docs/56 §2・順位6a を吸収）。"
        "⚠️ **`put-rule` にこの引数は無い**（CLI 実測）——**`put-targets` が別コマンド**",
    ),
    "Rule.EventPattern": (
        "✅", "🔨", "eventPattern", "--event-pattern",
        "⚠️ **何に反応するか**。⚠️ **有無が入口の種類を決める**（docs/56 §5.1）——"
        "**これだけ在る規則は「上流の量を人が入れる」入口**になる。"
        "⚠️ **中身では分岐しない**（docs/56 §10）——**合致判定は実物の意味論そのもの**で、"
        "**入れると「実物と違う」が増える**。⚠️ **1行の要約だけ出す**（段6・docs/56 §7）",
    ),
    "Rule.ScheduleExpression": (
        "✅", "🔨", "scheduleExpression", "--schedule-expression",
        "⚠️ **`rate(N 単位)` は rps へ換算する**（`rate(1 minute)` → `1/60 rps`）——"
        "⚠️ **手入力させない**（**式が正本**）。"
        "⚠️ **`cron(...)` は換算しない**——**「読めません」と言う**。"
        "⚠️ **`0 rps` にしない**（**「動かない」という嘘**になる）。"
        "⚠️ **既定バスでしか使えない**（公式・docs/56 §5.2）が、**CFn では書けてしまう**。段5",
    ),
    "Rule.State": (
        "✅", "🔨", "state", "--state",
        "⚠️ **`ENABLED` / `DISABLED` / `ENABLED_WITH_ALL_CLOUDTRAIL_MANAGEMENT_EVENTS`**"
        "（**スキーマ実測の3値**）。⚠️ **止まっている規則は配らない**が、"
        "⚠️ **線は残して流量だけ 0 にする**（docs/56 §4.3）——"
        "**線が消えると「設定が無い」と区別できない**。"
        "⚠️ **設定値も消さない**（**戻せば元の値で動く**）。段6",
    ),
    "Rule.EventBusName": (
        "✅", "🔨", "eventBusName", "--event-bus-name",
        "⚠️ **どのバスに載っているか**。⚠️ **省略すると既定バス（`default`）**なので、"
        "**テンプレートに書かれていないことのほうが普通**である。"
        "⚠️ **スケジュール規則と併用できない**（公式・docs/56 §5.2）——"
        "**CFn のスキーマでは表せない制約**なので、**診断に出す**。段6",
    ),
    "Rule.RoleArn": (
        "✅", "➖", "roleArn", "--role-arn",
        "⚠️ **配り先を呼ぶときに使うロール**。⚠️ **要らない配り先のほうが多い**——"
        "**Lambda / SNS / SQS は呼ばれる側のポリシーで許す**ので、"
        "**要るのは ECS・Step Functions 等**（`IAM_REFS` では `Optional`）。"
        "⚠️ **✅ にしたのは編集させるため**（docs/55 §8.2 段2 と同じ）——"
        "⚠️ **➖ は「実物でも性能・料金に影響しない」**で、**🔨 ではない**"
        "（**権限を予測に入れる気が無い以上、将来の実装漏れとして登録するのは嘘**）",
    ),
    # =========================================================================
    # ---- 📦 保持のみ（Rule）----
    "Rule.Name": (
        "📦", "➖", "name", "--name",
        "⚠️ **createOnly**（後から変えられない）。⚠️ **`Targets` から名前で指される**"
        "（`put-targets --rule`）が、**CFn では同じ型の中に書く**",
    ),
    "Rule.Description": ("📦", "➖", "description", "--description", "説明文"),
    "Rule.Tags": ("📦", "➖", "tags", "--tags", "**タグ**。課金の内訳を分けるが、計算には効かない"),
    # =========================================================================
    # ---- 📦 保持のみ（EventBus）----
    "EventBus.Name": (
        "📦", "➖", "name", "--name",
        "⚠️ **必須かつ createOnly**（**スキーマ実測**——`Rule` には必須が1つも無いのと対照的）。"
        "⚠️ **`default` は作れない**（**最初から在る**）ので、"
        "**この型が在るのは「独自のバスを立てた」ときだけ**である",
    ),
    "EventBus.Description": ("📦", "➖", "description", "--description", "説明文"),
    "EventBus.EventSourceName": (
        "📦", "➖", "eventSourceName", "--event-source-name",
        "⚠️ **パートナーイベントバス**（SaaS から直接受ける）の元になる名前。"
        "⚠️ **writeOnly**（**作成時だけ渡し、読み出せない**）。**外部との接続は v1 の対象外**",
    ),
    "EventBus.KmsKeyIdentifier": (
        "📦", "➖", "kmsKeyIdentifier", "--kms-key-identifier",
        "⚠️ **バスの中の出来事を保管時に暗号化する鍵**。"
        "⚠️ **鍵そのものではなく識別子**なので `normal`。**シムに暗号化の概念が無い**",
    ),
    "EventBus.Policy": (
        "📦", "➖", "policy", "put-permission --policy",
        "⚠️ **誰がこのバスへ送ってよいか**（リソースベースポリシー）。"
        "⚠️ **IAM のポリシー本文と同じく opaque 保持**（docs/55 §7）——**中身は解釈しない**。"
        "⚠️ **`create-event-bus` にこの引数は無い**（CLI 実測）——**`put-permission` が別コマンド**",
    ),
    "EventBus.DeadLetterConfig": (
        "📦", "🔨", "deadLetterConfig", "--dead-letter-config",
        "⚠️ **配れなかった出来事の行き先**（SQS キュー）。"
        "⚠️ **実物では効く**——**溜まるし、そのキューに料金が付く**——が、"
        "⚠️ **シムに「失敗した要求の行き先」が無い**（詰まりは遅くなる形でしか表せない）",
    ),
    "EventBus.LogConfig": (
        "📦", "➖", "logConfig", "--log-config",
        "⚠️ **バスのログをどこへ出すか**。⚠️ **別料金**（CloudWatch Logs 等）だが、"
        "**シムに計測点が無い**（API Gateway の `AccessLogSettings` と同じ扱い）",
    ),
    "EventBus.Tags": ("📦", "➖", "tags", "--tags", "**タグ**"),
}

# 感度（docs/17 §6）。秘密の本文を持つ欄は無い——`Policy` はポリシー本文（ARN・アカウントIDは
# 正本の一部）、`KmsKeyIdentifier` は鍵の識別子であって鍵ではない。
SENS: dict[str, str] = dict.fromkeys([
    "Rule.Arn", "Rule.Description", "Rule.EventBusName", "Rule.EventPattern",
    "Rule.Name", "Rule.RoleArn", "Rule.ScheduleExpression", "Rule.State",
    "Rule.Tags", "Rule.Targets",
    "EventBus.Arn", "EventBus.DeadLetterConfig", "EventBus.Description",
    "EventBus.EventSourceName", "EventBus.KmsKeyIdentifier", "EventBus.LogConfig",
    "EventBus.Name", "EventBus.Policy", "EventBus.Tags",
], "normal")

# パス単位の感度は無い——秘密の本文を持つ欄が無いため。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}


# どれか1つが要る組（CFn の「Required: Conditional」・docs/69）。型の末尾 -> 組の並び。
# 生スキーマの `required` には載らない（2026-11-16 に5型で確認）ので、人が書く判断である。
# 根拠: https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-resource-events-rule.html（2026-11-16 確認）——どちらも無い規則は何にも反応しない
REQUIRED_ANY: dict[str, list[tuple[str, ...]]] = {
    "Rule": [("EventPattern", "ScheduleExpression")],
}
