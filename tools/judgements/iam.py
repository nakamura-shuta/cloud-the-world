"""IAM（`Role` / `InstanceProfile` / `ManagedPolicy` / `Policy`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## なぜ足したか（docs/55）

⚠️ **既に8つのプロパティが IAM を指している**のに、**指した先の型が台帳に無かった**——
`Lambda.Role` / `EC2.IamInstanceProfile` / ECS の2件 / `RDS` の2件 / `ASG.ServiceLinkedRoleARN`。
⚠️ **取り込むと Role の全プロパティが「未対応」と出る**状態だった。

## ⚠️ 建物にはならない

⚠️ **カタログに `iam` は無い**（`NOT_IN_CATALOG` へ登録）——**`vpc` と同じ扱い**。
⚠️ **1リソース1ノードの縛りに、共有される Role が入らない**（docs/55 §3）。

## ⚠️ `sim_effect` は全件 ➖

⚠️ **権限はトラフィックにも料金にも効かない**——**シムに計測点が無いのではなく、
実物でも性能・料金に影響しない**。⚠️ **`🔨`（未実装）にしない**——
**「いつか効くようになる」という嘘になる**（docs/55 §12 で「効かせない」と決めた）。

## ⚠️ 全件 📦（✅ は1件も無い）——**当初 ✅ にしようとして間違えた**

⚠️ **最初は「関連欄の辿り先を決めている5件を ✅ にする」と書いた**（docs/55 §8.1 の初版）。
⚠️ **前提が間違っていた**——**関連の辿りは台帳を読まない。**
**`related_with_reason` は `iac_core::derive_references(props)`＝正本の参照だけを見る**ので、
⚠️ **`📦` のままでも Role は関連欄に出る。**

⚠️ **さらに契約に当たった**——**`iac_core/tests/ledger.rs` の
`a_row_that_does_not_affect_anything_is_not_the_same_as_one_we_have_not_built` が
「✅モデル化 なのに ➖効かない」を禁じている**（**➖なら写像先が無いということ**）。

⚠️ **`✅🔨` へ逃げることもできた**が、**それは「実物では効くが未実装」という意味**で、
⚠️ **権限を予測に入れる気は無い**と決めてある（docs/55 §12）ので**嘘になる**。

> ✅ **`state` の ✅ が実際に変えるのは「編集できるか」だけ**であり、
> **ゲームは IAM を書かないと決めた**（docs/55 §2）。**だから全件 📦 でよい。**

⚠️ **ただし「IAM を指す側の8件」は別**（docs/55 §8.2・段2）——**あちらは
取り込んだ Role を手で指せるようにするため、編集可にする必要が現にある。**

## ⚠️ `Groups` / `Users` も同じく 📦

⚠️ **`User` / `Group` を台帳に入れていない**ので、**辿る先が無い**（docs/55 §2）。

## ⚠️ ポリシー本文は 📦（表示のみ）

⚠️ **`AssumeRolePolicyDocument` / `PolicyDocument` は opaque 保持**（docs/55 §7）。
⚠️ **要約は出すが、編集はさせない**——**ゲームは IAM を書かないと決めた**（docs/55 §2）。
⚠️ **往復の合格条件は「構造・JSON の型・参照式が保たれ、正規化後に一致」**
（**文字列一致では見ない**。`CfnValue::Map` は `BTreeMap` でキー順が正規化される）。

## ⚠️ 秘密は1件も無い（実測）

⚠️ **`PolicyDocument` に ARN とアカウントIDが入る**が **`normal`** とする——
**ARN は正本の一部で、伏せると往復が壊れる**。⚠️ **`may-secret` は
「自由記述に秘密が混ざりうる」もの**（`UserData` など）に限る。
⚠️ **秘密を含む `AWS::IAM::AccessKey` は対象に入れていない**（docs/55 §12）。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- 📦 関連欄の辿り先を決めている（辿りは正本を読むので 📦 のままで働く）----
    "Role.ManagedPolicyArns": (
        "📦", "➖", "managedPolicies", "--managed-policy-arns",
        "⚠️ **Role → ManagedPolicy の辿り先**（docs/55 §6.2）。"
        "⚠️ **`Ref` はポリシー ARN を返す**ので、そのまま並べるのが普通。"
        "⚠️ **AWS 管理ポリシーの ARN（`arn:aws:iam::aws:policy/…`）はテンプレート外**なので、"
        "**辿れないのが正しい**（docs/55 §6.1.2 の「外部または未解決」）",
    ),
    "Role.PermissionsBoundary": (
        "📦", "➖", "permissionsBoundary", "--permissions-boundary",
        "⚠️ **Role → ManagedPolicy の辿り先**。⚠️ **「上限を課す」意味は画面に出さない**"
        "（docs/55 §12）——**権限の計算をしていないのに「制限されている」と読ませると嘘になる**",
    ),
    "InstanceProfile.Roles": (
        "📦", "➖", "roles", "--role-name",
        "⚠️ **InstanceProfile → Role の辿り先**。⚠️ **必須**（スキーマ実測）。"
        "⚠️ **実質1件**——**API は配列だが、AWS は1つしか受け付けない**",
    ),
    "Policy.Roles": (
        "📦", "➖", "roles", "--role-name",
        "⚠️ **Policy → Role の辿り先**（docs/55 §5.1.1）——⚠️ **参照は Policy 側から出る**ので、"
        "**Role から見ると逆向き**である。⚠️ **「IAM へ辿り着いたら IAM の型だけ辿る」規則が"
        "必要なのはこのため**——**順方向だけに絞ると、付いたポリシーが見えなくなる**",
    ),
    "ManagedPolicy.Roles": (
        "📦", "➖", "roles", "--role-name",
        "⚠️ **ManagedPolicy → Role の辿り先**（`Policy.Roles` と同じ向き）。"
        "⚠️ **`Role.ManagedPolicyArns` と両方向が在りうる**——**どちらで書いても関連は繋がる**",
    ),
    # =========================================================================
    # ---- 📦 保持のみ: 往復では落とさないが、盤面の判断には使わない ----
    "Role.AssumeRolePolicyDocument": (
        "📦", "➖", "assumedBy", "--assume-role-policy-document",
        "⚠️ **信頼ポリシー**（**誰がこの Role を引き受けられるか**）。⚠️ **必須**（スキーマ実測）。"
        "⚠️ **opaque 保持**（docs/55 §7）——**要約は出すが編集はさせない**。"
        "⚠️ **`lambda.amazonaws.com` が Principal に居るかで「これは Lambda 用の Role か」が読める**が、"
        "**v1 では読まない**（docs/55 §12）",
    ),
    "Role.Policies": (
        "📦", "➖", "inlinePolicies", "--",
        "⚠️ **インラインポリシー**（Role の中に直接書く形）。"
        "⚠️ **`AWS::IAM::Policy` を別リソースに切る形とは別**——**こちらは Role の一部**なので、"
        "**関連欄には出ない**（辿る参照が無い）",
    ),
    "Role.RoleName": (
        "📦", "➖", "roleName", "--role-name",
        "⚠️ **`createOnly`**（スキーマ実測）。⚠️ **省略すると CFn が物理IDを振る**。"
        "⚠️ **名前を書くと `CAPABILITY_NAMED_IAM` が要る**（[公式]"
        "(https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/using-iam-template.html)）"
        "——**デプロイ時の追加確認になるので、実テンプレートでは省くことが多い**",
    ),
    "Role.Description": ("📦", "➖", "description", "--description", "説明文。往復で落とさない"),
    "Role.MaxSessionDuration": (
        "📦", "➖", "maxSessionDuration", "--max-session-duration",
        "引き受けたセッションの有効時間（秒）。**シムに時間の概念が無い**",
    ),
    "Role.Path": (
        "📦", "➖", "path", "--path",
        "⚠️ **`createOnly`**。**IAM の名前空間**（`/service-role/` など）。**整理用で、権限には効かない**",
    ),
    "Role.Tags": ("📦", "➖", "", "--tags", "タグ。**全サービス共通で📦**"),
    "InstanceProfile.InstanceProfileName": (
        "📦", "➖", "instanceProfileName", "--instance-profile-name",
        "⚠️ **`createOnly`**。⚠️ **`Ref` が返すのはこの名前**（[公式]"
        "(https://docs.aws.amazon.com/AWSCloudFormation/latest/UserGuide/aws-resource-iam-instanceprofile.html)）"
        "——**`EC2.IamInstanceProfile` は名前を受けるので `Ref` が正しい形**（docs/55 §6.1.1）",
    ),
    "InstanceProfile.Path": ("📦", "➖", "path", "--path", "名前空間。`Role.Path` と同じ"),
    "ManagedPolicy.PolicyDocument": (
        "📦", "➖", "document", "--policy-document",
        "⚠️ **ポリシー本文**。⚠️ **必須**（スキーマ実測）。**opaque 保持＋要約**（docs/55 §7）",
    ),
    "ManagedPolicy.ManagedPolicyName": (
        "📦", "➖", "managedPolicyName", "--policy-name",
        "⚠️ **`createOnly`**。⚠️ **`Ref` が返すのは名前ではなくポリシー ARN**（docs/55 §6.1.1）"
        "——**`Role.ManagedPolicyArns` にそのまま並べられるのはこのため**",
    ),
    "ManagedPolicy.Description": (
        "📦", "➖", "description", "--description",
        "⚠️ **`createOnly`**（スキーマ実測）——**説明文なのに作り直しになる**",
    ),
    "ManagedPolicy.Path": ("📦", "➖", "path", "--path", "名前空間。`Role.Path` と同じ"),
    "ManagedPolicy.Groups": (
        "📦", "➖", "groups", "--group-name",
        "⚠️ **`AWS::IAM::Group` を台帳に入れていない**ので、**辿る先が無い**（docs/55 §2）。"
        "⚠️ **✅ にすると「関係を決めている」と読めるが、実際には何も繋がらない**",
    ),
    "ManagedPolicy.Users": (
        "📦", "➖", "users", "--user-name",
        "⚠️ **`AWS::IAM::User` を台帳に入れていない**（`ManagedPolicy.Groups` と同じ理由）",
    ),
    "Policy.PolicyDocument": (
        "📦", "➖", "document", "--policy-document",
        "⚠️ **ポリシー本文**。⚠️ **必須**（スキーマ実測）。**opaque 保持＋要約**（docs/55 §7）",
    ),
    "Policy.PolicyName": (
        "📦", "➖", "policyName", "--policy-name",
        "⚠️ **必須**（スキーマ実測）。⚠️ **`Role.Policies` のインライン側にも同じ名前の欄が在る**"
        "——**別リソースに切ったか、Role の中に書いたかの違い**",
    ),
    "Policy.Groups": (
        "📦", "➖", "groups", "--group-name",
        "⚠️ **`AWS::IAM::Group` を台帳に入れていない**（`ManagedPolicy.Groups` と同じ理由）",
    ),
    "Policy.Users": (
        "📦", "➖", "users", "--user-name",
        "⚠️ **`AWS::IAM::User` を台帳に入れていない**（`ManagedPolicy.Groups` と同じ理由）",
    ),
}

# 感度（docs/17 §6.1）。秘密は1件も無い（docs/55 §4 で実測）。`PolicyDocument` の
# ARN・アカウントIDは `normal`——ARN は正本の一部で、伏せると往復が壊れる。
SENS: dict[str, str] = {
    "Role.Arn": "normal",
    "Role.AssumeRolePolicyDocument": "normal",
    "Role.Description": "normal",
    "Role.ManagedPolicyArns": "normal",
    "Role.MaxSessionDuration": "normal",
    "Role.Path": "normal",
    "Role.PermissionsBoundary": "normal",
    "Role.Policies": "normal",
    "Role.RoleId": "normal",
    "Role.RoleName": "normal",
    "Role.Tags": "normal",
    "InstanceProfile.Arn": "normal",
    "InstanceProfile.InstanceProfileName": "normal",
    "InstanceProfile.Path": "normal",
    "InstanceProfile.Roles": "normal",
    "ManagedPolicy.AttachmentCount": "normal",
    "ManagedPolicy.CreateDate": "normal",
    "ManagedPolicy.DefaultVersionId": "normal",
    "ManagedPolicy.Description": "normal",
    "ManagedPolicy.Groups": "normal",
    "ManagedPolicy.IsAttachable": "normal",
    "ManagedPolicy.ManagedPolicyName": "normal",
    "ManagedPolicy.Path": "normal",
    "ManagedPolicy.PermissionsBoundaryUsageCount": "normal",
    "ManagedPolicy.PolicyArn": "normal",
    "ManagedPolicy.PolicyDocument": "normal",
    "ManagedPolicy.PolicyId": "normal",
    "ManagedPolicy.Roles": "normal",
    "ManagedPolicy.UpdateDate": "normal",
    "ManagedPolicy.Users": "normal",
    "Policy.Groups": "normal",
    "Policy.Id": "normal",
    "Policy.PolicyDocument": "normal",
    "Policy.PolicyName": "normal",
    "Policy.Roles": "normal",
    "Policy.Users": "normal",
}

# 子に感度のあるパスは無い（docs/55 §4 で実測）。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {}
