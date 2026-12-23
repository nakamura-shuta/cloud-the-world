"""Bedrock（`AWS::Bedrock::ApplicationInferenceProfile`）の判断。

state:  ✅モデル化 / 📦保持のみ / 📥取り込みのみ（readOnly＝自動） / ➖持たない
effect: ✅効いている / 🔨効くはずだが未実装 / ➖効かない（**実物でも性能・料金に影響しない**）

## ⚠️ 建物は「モデル」ではない（docs/60 §1.2）

⚠️ **`AWS::Bedrock::*` は19型あるが、「基盤モデル」の型は無い**（実測）——
**オンデマンドのモデルは CloudFormation で作る物ではなく、`InvokeModel` を
モデルID で呼ぶもの**である。

> ✅ **建物にするのは「アプリ用の推論プロファイル」**——
> **`ModelSource.CopyFrom` の ARN が「どのモデルを呼ぶか」を持つ**。

## ⚠️ 12プロパティのうち、書けるのは4つだけ（**実測**）

⚠️ **`readOnly` が8件**——**`Models` まで readOnly** である。
⚠️ **モデルARN を書ける口は `ModelSource.CopyFrom` ただ1つ**で、
**`Models[*].ModelArn` は AWS が埋めて返す欄**である（**書こうとしても通らない**）。

## ⚠️ `ModelSource` は `oneOf` で、枝が1つしかない（**実測**）

⚠️ **台帳の生成器は `oneOf` を展開していなかった**——**そのままだと
`CopyFrom` が1行も出ず、Bedrock の中身が台帳から丸ごと落ちる**。
✅ **枝が1つだけの `oneOf` は展開する**ようにした（`property_ledger.py`）。
⚠️ **枝が2つ以上のものは展開しない**——**どの枝かは値を見ないと決まらない**。

## ⚠️ ✅ にしたのは2件

| CFn | 対応 | sim_effect |
|---|---|---|
| `ModelSource.CopyFrom` | ⚠️ **価格帯 variant の出どころ**（4段階・docs/60 §3.2） | ⚠️ **🔨** |
| `InferenceProfileName` | ⚠️ **必須**——**打てないとデプロイできる正本にならない** | ⚠️ **➖** |

⚠️ **`InferenceProfileName` を 📦 にしていたのは間違いだった**（2026-08-20 レビュー指摘）——
⚠️ **📦 は画面で編集できない**（`Editability::HeldOnly`）ので、
⚠️ **配置が何も書かない以上、利用者に打つ手段が無かった**。
⚠️ **`✅➖`**（**編集させるが予測は変えない**）は **`Topic.TopicName` と IAM 参照8件の先例**が在る。

⚠️ **🔨 の行き先は段4**（docs/60 §5）——⚠️ **段1 では4つの variant が
料金 0 で並ぶので、どれを選んでも予測が変わらない**。
⚠️ **「効いている」と書けるのは、入出力を分けた課金が入ってから**である。

## ⚠️ 必須と「効く」は別の軸

⚠️ **`InferenceProfileName` は必須だが、シムの予測は何も変わらない**——
✅ **だから `✅➖`**（**編集はさせる／予測は変えない**）。
⚠️ **`Topic.TopicName` も同じ組み合わせ**である。

⚠️ **必須なのに 📦 にすると、画面から打てない**（`Editability::HeldOnly`）——
⚠️ **配置は何も書かない**ので、**作った正本が必ず不正なまま直せなくなる**。

## ⚠️ 秘密の本文を持つ欄は無い（**実測**）

⚠️ **`ModelSource.CopyFrom` は ARN**——**参照であって秘密ではない**（`normal`）。
⚠️ **`ApplicationInferenceProfile` にはプロンプトの欄が1つも無い**——**このリソースは
「どのモデルを呼ぶか」しか書かない**。

⚠️ **関連リソースには在る**（段5・2026-08-21）——**`Agent.Instruction` などは
`may-secret`**（下の `SENS` / `SENSITIVE_PATHS`）。⚠️ **「秘密の本文が無い」と
「秘密が混ざりうる自由記述が無い」は別**である（docs/17 §6.1）。
"""

J: dict[str, tuple[str, str, str, str, str]] = {
    # =========================================================================
    # ---- ✅ モデル化 ----
    "ApplicationInferenceProfile.ModelSource.CopyFrom": (
        "✅", "🔨", "modelSource.copyFrom", "--model-source copyFrom=...",
        "⚠️ **どのモデルを呼ぶか**——**`arn:...:foundation-model/<モデルID>`**。"
        "⚠️ **価格帯 variant（`light`/`standard`/`advanced`/`frontier`）の出どころ**で、"
        "**36のモデルIDが4つへ落ちる**（docs/60 §3.2・`MODEL_TIERS`）。"
        "⚠️ **variant は ARN から導出するシム上の近似**であって、**AWS の設定ではない**——"
        "**正本はこの ARN のまま持ち、崩さない**。"
        "⚠️ **表に無いモデルは `standard` へ落とさず `VariantNotInCatalog` で報せる**。"
        "⚠️ **親が `createOnly`** なので、**変えると作り直しになる**。段1・段4",
    ),
    "ApplicationInferenceProfile.InferenceProfileName": (
        "✅", "➖", "inferenceProfileName", "--inference-profile-name",
        "⚠️ **必須**（`required|createOnly`）——**書かないとデプロイできない**。"
        "⚠️ **配置は何も書かない**（docs/20 §1.8）ので、**画面から打てなければ"
        "「作ったテンプレートが必ず不正」になる**（2026-08-20 レビュー指摘）。"
        "⚠️ **シムの予測は何も変わらない**ので `➖`——**名前で速さも値段も変わらない**。"
        "⚠️ **`Topic.TopicName` と同じ形**（**必須と「効く」は別の軸**）",
    ),
    # =========================================================================
    # ---- 📦 保持のみ ----
    "ApplicationInferenceProfile.ModelSource": (
        "📦", "➖", "modelSource", "--model-source",
        "⚠️ **中身を入れる器**——**判断は子の `CopyFrom` に在る**。"
        "⚠️ **`oneOf` で枝は1つだけ**（実測）だが、**AWS が枝を増やせる形で書いてある**"
        "ので、**器のほうは中身を解釈せずに保持する**",
    ),

    "ApplicationInferenceProfile.Description": (
        "📦", "➖", "description", "--description",
        "**説明文**。⚠️ **`createOnly`**（後から変えられない＝別物）だが、"
        "**性能にも料金にも効かない**",
    ),
    "ApplicationInferenceProfile.Tags": (
        "📦", "➖", "tags", "--tags",
        "**タグ**。⚠️ **他サービスと同じ扱い**——**コスト配分に使えるが、"
        "この盤面の請求は variant と量から出す**ので効かない",
    ),
    # =========================================================================
    # ---- 関連リソース（docs/60 段5・2026-08-21）----
    #
    # 3型とも建物にならないが、設定できるようにする（利用者の元の要望）。📦 は画面で編集できない
    # （`Editability::HeldOnly`）ので、触らせたい欄は ✅ にし、`sim_effect` は `➖`（シムに知識の
    # 概念が無く、予測は変わらない）。入れ子の深い設定は生 JSON のまま編集する（docs/27 区分E）。
    "KnowledgeBase.Name": (
        "✅", "➖", "name", "--name",
        "⚠️ **必須**——**打てないとデプロイできない**（`InferenceProfileName` と同じ理由）。⚠️ **シムの予測は変わらない**",
    ),
    "KnowledgeBase.Description": (
        "✅", "➖", "description", "--description",
        "**説明文**。⚠️ **編集させる**——**📦 にすると画面から触れない**",
    ),
    "KnowledgeBase.RoleArn": (
        "✅", "➖", "role", "--role-arn",
        "⚠️ **必須の IAM 参照**——**知識を読む権限**。⚠️ **権限は予測に入れない**ので `➖`（`Lambda.Role` と同じ形）",
    ),
    "KnowledgeBase.KnowledgeBaseConfiguration": (
        "✅", "➖", "knowledgeBaseConfiguration", "--knowledge-base-configuration",
        "⚠️ **必須**。⚠️ **Knowledge Base の中身そのもの**（**埋め込みモデル・型**）——**📦 にすると「知識を設定できるようにする」が果たせない**（docs/60 段5 の目的）。⚠️ **入れ子が深いので生 JSON のまま編集する**（docs/27 区分E）",
    ),
    "KnowledgeBase.StorageConfiguration": (
        "✅", "➖", "storageConfiguration", "--storage-configuration",
        "⚠️ **ベクトルの置き場**（OpenSearch / Pinecone / RDS …）。⚠️ **`createOnly`**（後から変えられない＝別物）。⚠️ **生 JSON のまま編集する**（区分E）",
    ),
    "KnowledgeBase.Tags": (
        "📦", "➖", "tags", "--tags",
        "**タグ**。⚠️ **他サービスと同じ扱い**——**この盤面の請求は variant と量から出す**",
    ),
    "DataSource.Name": (
        "✅", "➖", "name", "--name",
        "⚠️ **必須**——**打てないとデプロイできない**",
    ),
    "DataSource.Description": (
        "✅", "➖", "description", "--description",
        "**説明文**。⚠️ **編集させる**",
    ),
    "DataSource.KnowledgeBaseId": (
        "✅", "➖", "knowledgeBase", "--knowledge-base-id",
        "⚠️ **どの Knowledge Base に属するか**——**必須かつ `createOnly`**。⚠️ **鎖の一部**（**建物 ← Agent → KnowledgeBase → ここ**）なので、**関連リソースとして辿れる**。⚠️ **シムの予測は変わらない**",
    ),
    "DataSource.DataSourceConfiguration": (
        "✅", "➖", "dataSourceConfiguration", "--data-source-configuration",
        "⚠️ **必須**。⚠️ **どこから取り込むか**（S3 / Web / Confluence …）——**生 JSON のまま編集する**（区分E）",
    ),
    "DataSource.VectorIngestionConfiguration": (
        "✅", "➖", "vectorIngestionConfiguration", "--vector-ingestion-configuration",
        "⚠️ **どう刻んで埋め込むか**（チャンク分割・変換）——**生 JSON のまま編集する**（区分E）",
    ),
    "DataSource.DataDeletionPolicy": (
        "✅", "➖", "dataDeletionPolicy", "--data-deletion-policy",
        "**消したときにベクトルをどうするか**（`RETAIN` / `DELETE`）。⚠️ **編集させる**",
    ),
    "DataSource.ServerSideEncryptionConfiguration": (
        "📦", "➖", "serverSideEncryption", "--server-side-encryption-configuration",
        "⚠️ **鍵の識別子を持つだけ**（**鍵そのものではない**）。⚠️ **この盤面に暗号化の概念が無い**ので保持のみ",
    ),
    "Agent.AgentName": (
        "✅", "➖", "agentName", "--agent-name",
        "⚠️ **必須**——**打てないとデプロイできない**",
    ),
    "Agent.Description": (
        "✅", "➖", "description", "--description",
        "**説明文**。⚠️ **編集させる**",
    ),
    "Agent.FoundationModel": (
        "✅", "➖", "foundationModel", "--foundation-model",
        "⚠️ **鎖の要**（docs/60 §5.7）——⚠️ **`application-inference-profile/` の ARN を受ける**（実測）ので、**ここで建物（推論プロファイル）と結ばれる**。⚠️ **`Agent` が無いと Knowledge Base はどの建物からも辿り着けない**。⚠️ **価格帯 variant はここからは導かない**——**建物の `ModelSource.CopyFrom` が正本**である",
    ),
    "Agent.KnowledgeBases": (
        "✅", "➖", "knowledgeBases", "--knowledge-bases",
        "⚠️ **鎖のもう半分**——**`KnowledgeBaseId` で Knowledge Base を指す**。⚠️ **要素の並びなので生 JSON のまま編集する**（区分E）",
    ),
    "Agent.Instruction": (
        "✅", "➖", "instruction", "--instruction",
        "⚠️ **エージェントへの指示文**（40文字以上）。⚠️ **`may-secret`**（2026-08-21 レビュー指摘で直した）——**人が自由に書く長い文**なので、**資格情報やトークンが混ざりうる**（`UserData` / Lambda の `Environment` と同じ区分・docs/17 §6.1）。⚠️ **「テンプレートに平文で書くから秘密ではない」は間違いだった**——**`UserData` も平文で書く**。⚠️ **画面ではマスクし、通常のセーブには入れない**。⚠️ **トークン量には効かない**（**量はノードの設定**・docs/60 §3.1）",
    ),
    "Agent.AgentResourceRoleArn": (
        "✅", "➖", "agentResourceRole", "--agent-resource-role-arn",
        "⚠️ **IAM 参照**——**権限は予測に入れない**ので `➖`（`Lambda.Role` と同じ形）",
    ),
    "Agent.IdleSessionTTLInSeconds": (
        "✅", "➖", "idleSessionTTL", "--idle-session-ttl-in-seconds",
        "**会話を保つ秒数**。⚠️ **編集させる**——⚠️ **シムに会話の概念が無い**ので予測は変わらない",
    ),
    "Agent.ActionGroups": (
        "📦", "➖", "actionGroups", "--action-groups",
        "⚠️ **エージェントが呼べる道具**（Lambda / API スキーマ）。⚠️ **ここから Lambda への辺は作らない**——**`Agent` は建物ではなく、盤面に居ない**（docs/60 §8）",
    ),
    "Agent.AgentCollaboration": (
        "📦", "➖", "agentCollaboration", "--agent-collaboration",
        "**他のエージェントと組むか**。保持のみ",
    ),
    "Agent.AgentCollaborators": (
        "📦", "➖", "agentCollaborators", "--agent-collaborators",
        "**組む相手の並び**。保持のみ",
    ),
    "Agent.AutoPrepare": (
        "📦", "➖", "autoPrepare", "--auto-prepare",
        "⚠️ **`writeOnly`**——**デプロイ時の振る舞い**であって、実状態には出ない",
    ),
    "Agent.SkipResourceInUseCheckOnDelete": (
        "📦", "➖", "skipResourceInUseCheckOnDelete", "--skip-resource-in-use-check-on-delete",
        "⚠️ **`writeOnly`**——**消すときの振る舞い**",
    ),
    "Agent.CustomOrchestration": (
        "📦", "➖", "customOrchestration", "--custom-orchestration",
        "**独自の進行制御**。保持のみ",
    ),
    "Agent.CustomerEncryptionKeyArn": (
        "📦", "➖", "customerEncryptionKey", "--customer-encryption-key-arn",
        "⚠️ **鍵の識別子であって鍵ではない**（`KmsMasterKeyId` と同じ判断）",
    ),
    "Agent.GuardrailConfiguration": (
        "📦", "➖", "guardrailConfiguration", "--guardrail-configuration",
        "⚠️ **ガードレールは台帳に入れていない**（docs/60 §3.3）——**参照だけ保持する**",
    ),
    "Agent.MemoryConfiguration": (
        "📦", "➖", "memoryConfiguration", "--memory-configuration",
        "**記憶の設定**。保持のみ",
    ),
    "Agent.OrchestrationType": (
        "📦", "➖", "orchestrationType", "--orchestration-type",
        "**進行の型**。保持のみ",
    ),
    "Agent.PromptOverrideConfiguration": (
        "📦", "➖", "promptOverrideConfiguration", "--prompt-override-configuration",
        "⚠️ **既定のプロンプトを差し替える**。⚠️ **中身は解釈しない**——**トークン量はノードの設定**であって、ここからは導かない",
    ),
    "Agent.Tags": (
        "📦", "➖", "tags", "--tags",
        "**タグ**。他サービスと同じ扱い",
    ),
    "Agent.TestAliasTags": (
        "📦", "➖", "testAliasTags", "--test-alias-tags",
        "**テスト別名のタグ**。保持のみ",
    ),
}

# 感度（docs/17 §6）。秘密の本文を持つ欄は無い（実測）——`ModelSource.CopyFrom` は ARN（参照）。
# ただし関連リソースにはプロンプトの欄が在る（下の4件）。
SENS: dict[str, str] = {
    # 秘密が混ざりうる自由記述（docs/17 §6.1）——「秘密の本文が無い」とは別。プロンプトは人が書く
    # 長い文なので資格情報が入りうる（`UserData` / Lambda の `Environment` と同じ）。
    # 保持はするが、画面ではマスクし、通常のセーブには入れない。
    "Agent.Instruction": "may-secret",
    # 入れ子の中にプロンプトを持つ行——行ごとマスクすると参照まで消えるので、
    # 子のパスだけに感度を付ける（`SENSITIVE_PATHS`・Lambda の `Code` と同じ形）。
    "Agent.AgentCollaborators": "has-sensitive-child",
    "Agent.PromptOverrideConfiguration": "has-sensitive-child",
    "DataSource.VectorIngestionConfiguration": "has-sensitive-child",
}
SENS.update(dict.fromkeys([
    "ApplicationInferenceProfile.CreatedAt",
    "ApplicationInferenceProfile.Description",
    "ApplicationInferenceProfile.InferenceProfileArn",
    "ApplicationInferenceProfile.InferenceProfileId",
    "ApplicationInferenceProfile.InferenceProfileIdentifier",
    "ApplicationInferenceProfile.InferenceProfileName",
    "ApplicationInferenceProfile.ModelSource",
    "ApplicationInferenceProfile.ModelSource.CopyFrom",
    "ApplicationInferenceProfile.Models",
    "ApplicationInferenceProfile.Status",
    "ApplicationInferenceProfile.Tags",
    "ApplicationInferenceProfile.Type",
    "ApplicationInferenceProfile.UpdatedAt",
    # --- 関連リソース（docs/60 段5・2026-08-21）---
    # 秘密の本文を持つ欄は無い（実測）——`Instruction` は平文の指示文（混ざりうるので上で may-secret）、
    # `CustomerEncryptionKeyArn` は鍵の識別子、`RoleArn` は参照。
    "KnowledgeBase.CreatedAt",
    "KnowledgeBase.Description",
    "KnowledgeBase.FailureReasons",
    "KnowledgeBase.KnowledgeBaseArn",
    "KnowledgeBase.KnowledgeBaseConfiguration",
    "KnowledgeBase.KnowledgeBaseId",
    "KnowledgeBase.Name",
    "KnowledgeBase.RoleArn",
    "KnowledgeBase.Status",
    "KnowledgeBase.StorageConfiguration",
    "KnowledgeBase.Tags",
    "KnowledgeBase.UpdatedAt",
    "DataSource.CreatedAt",
    "DataSource.DataDeletionPolicy",
    "DataSource.DataSourceConfiguration",
    "DataSource.DataSourceId",
    "DataSource.DataSourceStatus",
    "DataSource.Description",
    "DataSource.FailureReasons",
    "DataSource.KnowledgeBaseId",
    "DataSource.Name",
    "DataSource.ServerSideEncryptionConfiguration",
    "DataSource.UpdatedAt",
    "Agent.ActionGroups",
    "Agent.AgentArn",
    "Agent.AgentCollaboration",
    "Agent.AgentId",
    "Agent.AgentName",
    "Agent.AgentResourceRoleArn",
    "Agent.AgentStatus",
    "Agent.AgentVersion",
    "Agent.AutoPrepare",
    "Agent.CreatedAt",
    "Agent.CustomOrchestration",
    "Agent.CustomerEncryptionKeyArn",
    "Agent.Description",
    "Agent.FailureReasons",
    "Agent.FoundationModel",
    "Agent.GuardrailConfiguration",
    "Agent.IdleSessionTTLInSeconds",
    "Agent.KnowledgeBases",
    "Agent.MemoryConfiguration",
    "Agent.OrchestrationType",
    "Agent.PreparedAt",
    "Agent.RecommendedActions",
    "Agent.SkipResourceInUseCheckOnDelete",
    "Agent.Tags",
    "Agent.TestAliasTags",
    "Agent.UpdatedAt",
], "normal"))

# 入れ子の中のプロンプト（docs/17 §6.1）。行ごとマスクしない——`ModelArn` や `ParsingStrategy`
# のような参照・設定まで消える（Lambda の `Code` も `ZipFile` だけ may-secret）。
# 経路は `describe-type` の `definitions` を辿って実測で確かめた。
SENSITIVE_PATHS: dict[str, dict[str, str]] = {
    # 他のエージェントへの指示文——`Instruction` と同じ自由記述
    "Agent.AgentCollaborators": {"[*].CollaborationInstruction": "may-secret"},
    # 既定のプロンプトを丸ごと差し替える欄——いちばん長い自由記述
    "Agent.PromptOverrideConfiguration": {
        ".PromptConfigurations[*].BasePromptTemplate": "may-secret"
    },
    # 取り込み時に文書を読ませるプロンプト
    "DataSource.VectorIngestionConfiguration": {
        ".ParsingConfiguration.BedrockFoundationModelConfiguration"
        ".ParsingPrompt.ParsingPromptText": "may-secret"
    },
}
