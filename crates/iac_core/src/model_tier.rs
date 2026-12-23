//! モデル ID と価格帯の照合表（docs/60 §1.2・§3.2）。
//!
//! 東京で `ON_DEMAND` が使えるモデル（`list-foundation-models`・2026-08-20 実測）を、
//! [`MODEL_TIERS`] と [`MODELS_NOT_PRICED`] に分けて全部載せてある。価格表はモデル ID ではなく
//! 表示名で書かれていて（`zai.glm-4.7-flash` ↔ `GLM 4.7 Flash`）自動では結べず、手で結んだ
//! ——だから機械照合する（`tests/model_tier.rs`）。
//!
//! # 4つに畳むのはシムの近似であって AWS の設定ではない
//!
//! カタログの variant は「シムが再現できる型」（docs/22 §4.2）で、モデルごとに variant にすると
//! パレットが壊れる。正本は `ModelSource.CopyFrom` の ARN のまま持ち、崩さない。
//!
//! # 逆向きは一意でない（多対一）
//!
//! variant から ARN は決まらないので、価格帯ごとに代表を1つ宣言する（[`REPRESENTATIVES`]）。
//! これは往復の番人と表示のためだけの道で、本番で人が打った ARN を書き換えない
//! （docs/40 §4.4.2・`variant_properties` は本番では通らない）。
//!
//! # 表に無いモデルは既定へ落とさない
//!
//! [`MODELS_NOT_PRICED`] は意図的に表に入れていない（embedding・rerank・画像・動画・音声と、
//! 東京の価格表に入出力の行が無い `anthropic.claude-3-haiku`）。`standard` へ落とすと
//! 「値段が出ているのに実は当てずっぽう」になるので、`VariantNotInCatalog` で報せる。

/// 1モデルぶんの照合。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModelTier {
    /// `list-foundation-models` の `modelId`（ARN の `/` から後ろ）
    pub model_id: &'static str,
    /// 価格表側の表示名——照合の相手（根拠は `assets/catalog-provenance.md`）
    pub price_list_name: &'static str,
    /// 入力 USD / 1,000トークン（東京・オンデマンド・2026-08-20 実測）
    pub input_usd_per_1k: f64,
    /// 出力 USD / 1,000トークン（同上）
    pub output_usd_per_1k: f64,
    /// カタログの variant ID
    pub variant: &'static str,
}

const fn m(
    model_id: &'static str,
    price_list_name: &'static str,
    input_usd_per_1k: f64,
    output_usd_per_1k: f64,
    variant: &'static str,
) -> ModelTier {
    ModelTier {
        model_id,
        price_list_name,
        input_usd_per_1k,
        output_usd_per_1k,
        variant,
    }
}

/// 手書きだが機械照合する（`tests/model_tier.rs`）——単価が [`TIER_BOUNDS`] の帯からはみ出すと落ちる。
pub static MODEL_TIERS: [ModelTier; 36] = [
    m(
        "amazon.nova-lite-v1:0",
        "Nova Lite",
        7.2e-05,
        0.000144,
        "light",
    ),
    m("google.gemma-3-4b-it", "Gemma 3 4B", 5e-05, 0.0001, "light"),
    m(
        "google.gemma-3-12b-it",
        "Gemma 3 12B",
        0.00011,
        0.00035,
        "light",
    ),
    m(
        "mistral.ministral-3-3b-instruct",
        "Ministral 3B 3.0",
        6e-05,
        0.00012,
        "light",
    ),
    m(
        "mistral.voxtral-mini-3b-2507",
        "Voxtral Mini 1.0",
        5e-05,
        5e-05,
        "light",
    ),
    m(
        "mistral.voxtral-small-24b-2507",
        "Voxtral Small 1.0",
        0.00012,
        0.00018,
        "light",
    ),
    m(
        "nvidia.nemotron-nano-3-30b",
        "Nemotron Nano 3 30B",
        7e-05,
        0.00015,
        "light",
    ),
    m(
        "nvidia.nemotron-nano-9b-v2",
        "NVIDIA Nemotron Nano 2",
        3e-05,
        0.00028,
        "light",
    ),
    m(
        "nvidia.nemotron-nano-12b-v2",
        "NVIDIA Nemotron Nano 2 VL",
        0.00012,
        0.00036,
        "light",
    ),
    m(
        "openai.gpt-oss-20b-1:0",
        "gpt-oss-20b",
        8e-05,
        0.00018,
        "light",
    ),
    m(
        "openai.gpt-oss-safeguard-20b",
        "GPT OSS Safeguard 20B",
        8e-05,
        0.00024,
        "light",
    ),
    m(
        "openai.gpt-oss-safeguard-120b",
        "GPT OSS Safeguard 120B",
        9e-05,
        0.00036,
        "light",
    ),
    m(
        "qwen.qwen3-coder-30b-a3b-v1:0",
        "Qwen3 Coder 30B A3B",
        9e-05,
        0.000365,
        "light",
    ),
    m(
        "zai.glm-4.7-flash",
        "GLM 4.7 Flash",
        8e-05,
        0.00048,
        "light",
    ),
    m(
        "google.gemma-3-27b-it",
        "Gemma 3 27B",
        0.00028,
        0.00046,
        "standard",
    ),
    m(
        "mistral.ministral-3-8b-instruct",
        "Ministral 8B 3.0",
        0.00018,
        9e-05,
        "standard",
    ),
    m(
        "mistral.ministral-3-14b-instruct",
        "Ministral 14B 3.0",
        0.00024,
        0.00012,
        "standard",
    ),
    m(
        "nvidia.nemotron-super-3-120b",
        "NVIDIA Nemotron 3 Super 120B A12B",
        0.00018,
        0.00078,
        "standard",
    ),
    m(
        "openai.gpt-oss-120b-1:0",
        "gpt-oss-120b",
        0.00018,
        0.00036,
        "standard",
    ),
    m(
        "qwen.qwen3-32b-v1:0",
        "Qwen3 32B",
        0.00018,
        0.000365,
        "standard",
    ),
    m(
        "qwen.qwen3-235b-a22b-2507-v1:0",
        "Qwen3 235B A22B 2507",
        0.00027,
        0.00106,
        "standard",
    ),
    m(
        "qwen.qwen3-next-80b-a3b",
        "Qwen3 Next 80B A3B",
        0.000168,
        0.00144,
        "standard",
    ),
    m(
        "qwen.qwen3-vl-235b-a22b",
        "Qwen3 VL 235B A22B",
        0.00032,
        0.00322,
        "standard",
    ),
    m(
        "deepseek.v3-v1:0",
        "DeepSeek V3.1",
        0.000350833,
        0.002032411,
        "advanced",
    ),
    m(
        "minimax.minimax-m2",
        "Minimax M2",
        0.00036,
        0.00145,
        "advanced",
    ),
    m(
        "minimax.minimax-m2.1",
        "Minimax M2.1",
        0.00036,
        0.00144,
        "advanced",
    ),
    m(
        "minimax.minimax-m2.5",
        "MiniMax M2.5",
        0.00036,
        0.00144,
        "advanced",
    ),
    m(
        "mistral.devstral-2-123b",
        "Devstral",
        0.00048,
        0.0024,
        "advanced",
    ),
    m(
        "mistral.magistral-small-2509",
        "Magistral Small 1.2",
        0.00061,
        0.00182,
        "advanced",
    ),
    m(
        "mistral.mistral-large-3-675b-instruct",
        "Mistral Large 3",
        0.00061,
        0.00182,
        "advanced",
    ),
    m(
        "qwen.qwen3-coder-480b-a35b-v1:0",
        "Qwen3 Coder 480B A35B",
        0.00054,
        0.00109,
        "advanced",
    ),
    m(
        "deepseek.v3.2",
        "DeepSeek v3.2",
        0.00074,
        0.00222,
        "frontier",
    ),
    m(
        "moonshot.kimi-k2-thinking",
        "Kimi K2 Thinking",
        0.00073,
        0.00303,
        "frontier",
    ),
    m(
        "moonshotai.kimi-k2.5",
        "Kimi K2.5",
        0.00072,
        0.0036,
        "frontier",
    ),
    m("zai.glm-4.7", "GLM 4.7", 0.00072, 0.00264, "frontier"),
    m("zai.glm-5", "GLM 5", 0.0012, 0.00384, "frontier"),
];

/// 価格帯の境目（`(variant, 入力単価の下限, 上限)`・USD / 1,000トークン）。下限は以上、上限は未満。
///
/// 入力単価だけで切る——出力単価は入力の 0.5〜15倍とばらつき（`Ministral 8B` は出力のほうが安く、
/// `Nova 2.0 Lite` は15倍）、並べる軸にならない。
pub static TIER_BOUNDS: [(&str, f64, f64); 4] = [
    ("light", 0.0, 0.00015),
    ("standard", 0.00015, 0.00035),
    ("advanced", 0.00035, 0.0007),
    ("frontier", 0.0007, f64::INFINITY),
];

/// 価格帯ごとの代表モデル——variant から正本の字面へ戻すときの1つ。
///
/// 本番では通らない（`variant_properties` の doc を参照）。往復の番人
/// （`every_catalog_variant_can_be_recovered_from_the_document`）が通る道なので、
/// 代表が自分の価格帯へ戻ることを機械照合する。
pub static REPRESENTATIVES: [(&str, &str); 4] = [
    ("light", "google.gemma-3-4b-it"),
    ("standard", "openai.gpt-oss-120b-1:0"),
    ("advanced", "deepseek.v3-v1:0"),
    ("frontier", "zai.glm-5"),
];

/// 東京で呼べるが、この表に載せないモデルとその理由（実測）。
///
/// 「調べていない」ではなく「対象外だと決めた」ことを残す（なぜ無いのかを調べ直さずに済むように）。
pub static MODELS_NOT_PRICED: [(&str, &str); 12] = [
    (
        "anthropic.claude-3-haiku-20240307-v1:0",
        "東京のオンデマンド価格表に入出力の行が無い（実測）",
    ),
    ("amazon.rerank-v1:0", "rerank——トークン課金ではない"),
    ("cohere.rerank-v3-5:0", "rerank——トークン課金ではない"),
    ("amazon.titan-embed-text-v1", "embedding——生成ではない"),
    ("amazon.titan-embed-text-v2:0", "embedding——生成ではない"),
    ("cohere.embed-english-v3", "embedding——生成ではない"),
    ("cohere.embed-multilingual-v3", "embedding——生成ではない"),
    ("cohere.embed-v4:0", "embedding——生成ではない"),
    (
        "amazon.nova-canvas-v1:0",
        "画像——1枚いくらの課金（docs/60 §6）",
    ),
    ("amazon.nova-reel-v1:0", "動画——同上"),
    ("amazon.nova-sonic-v1:0", "音声——同上"),
    ("amazon.nova-2-sonic-v1:0", "音声——同上"),
];

/// システム定義の推論プロファイル ID に付く地域の接頭辞（2026-08-20 実測）。
///
/// `list-inference-profiles --type-equals SYSTEM_DEFINED` の全件がこの3つのどれかで、
/// ID は `<接頭辞>.<モデルID>`、末尾は `models[*].modelArn` と一致した。
pub static PROFILE_REGION_PREFIXES: [&str; 3] = ["global", "apac", "jp"];

/// `ModelSource.CopyFrom` の ARN からモデル ID を取る。
///
/// CFn は2つの形を受け付ける（[公式](https://docs.aws.amazon.com/AWSCloudFormation/latest/TemplateReference/aws-properties-bedrock-applicationinferenceprofile-inferenceprofilemodelsource.html)・
/// スキーマの `pattern` でも確認）:
///
/// | `foundation-model/<モデルID>` | そのまま |
/// |---|---|
/// | `inference-profile/<接頭辞>.<モデルID>` | 接頭辞を剥がす（システム定義のプロファイル） |
///
/// 知っている接頭辞の付かない `inference-profile/` は `None`——利用者が作った独自プロファイルで、
/// 中身のモデルはテンプレートに書かれていない。
///
/// 単価は同じモデルの東京オンデマンド価格で近似する（`global` / `apac` の実際の単価は未確認・docs/60 §8）。
pub fn model_id_of_arn(arn: &str) -> Option<&str> {
    if let Some((_, id)) = arn.split_once(":foundation-model/") {
        return (!id.is_empty()).then_some(id);
    }
    let (_, profile) = arn.split_once(":inference-profile/")?;
    let (prefix, model_id) = profile.split_once('.')?;
    // 知っている接頭辞のときだけ——独自プロファイル名（`my-profile.v2` など）をモデル ID として扱わない
    PROFILE_REGION_PREFIXES
        .contains(&prefix)
        .then_some(model_id)
        .filter(|id| !id.is_empty())
}

/// モデル ID → 価格帯 variant。表に無ければ `None`（既定へ落とさない）。
pub fn variant_of_model(model_id: &str) -> Option<&'static str> {
    MODEL_TIERS
        .iter()
        .find(|t| t.model_id == model_id)
        .map(|t| t.variant)
}

/// 価格帯 variant → 代表モデルの ARN。[`model_id_of_arn`] と対で置く——離すと「読める字面」と
/// 「書く字面」がずれる（`VariantShape` の2つと同じ理由）。
///
/// リージョンは東京で固定。モデルの表と単価は東京でしか測っていない（上の表・2026-08-20 実測）。
/// 他のリージョンのモデルを扱うときは、ここも直す。
pub fn arn_for_variant(variant: &str) -> Option<String> {
    REPRESENTATIVES
        .iter()
        .find(|(v, _)| *v == variant)
        .map(|(_, id)| format!("arn:aws:bedrock:{TIER_ARN_REGION}::foundation-model/{id}"))
}

/// 代表 ARN に書くリージョン（東京固定。理由は [`arn_for_variant`]）。
pub const TIER_ARN_REGION: &str = "ap-northeast-1";
