//! モデルID と価格帯の照合表の番人（docs/60 §1.2・順位24）。
//!
//! 価格表がモデルIDではなく表示名で書かれているため、この表は手で結んだ（自動で結べたのは
//! 48件中22件）。手で書いたものは機械照合する（`PRIMARY_RESOURCES` / `EVENT_HOPS` /
//! `PROPERTY_DISPLAY` と同じ規律）。

use iac_core::model_tier::{
    MODEL_TIERS, MODELS_NOT_PRICED, PROFILE_REGION_PREFIXES, REPRESENTATIVES, TIER_ARN_REGION,
    TIER_BOUNDS, arn_for_variant, model_id_of_arn, variant_of_model,
};
use std::collections::BTreeSet;

/// 単価が価格帯の帯に収まっている——これが表の正しさの本体。人が手で結んだ表なので、
/// 写し間違いはここでしか捕まらない。
///
/// これが崩れる変異: 1行の variant を隣の帯へ書き換える。
#[test]
fn every_model_sits_inside_the_price_band_it_claims() {
    for t in &MODEL_TIERS {
        let (_, lo, hi) = TIER_BOUNDS
            .iter()
            .find(|(v, _, _)| *v == t.variant)
            .unwrap_or_else(|| {
                panic!("{}: 価格帯 {} が TIER_BOUNDS に無い", t.model_id, t.variant)
            });
        assert!(
            t.input_usd_per_1k >= *lo && t.input_usd_per_1k < *hi,
            "{}（{}）: 入力単価 {} が {} の帯 [{lo}, {hi}) の外に在る",
            t.model_id,
            t.price_list_name,
            t.input_usd_per_1k,
            t.variant
        );
        // 0 で緑にしない——単価を全部 0 にする変異が、帯の下限0で通ってしまう
        assert!(
            t.input_usd_per_1k > 0.0 && t.output_usd_per_1k > 0.0,
            "{}: 単価が 0（実測を写していない）",
            t.model_id
        );
    }
}

/// 帯どうしが重ならず、隙間も無い。
///
/// これが崩れる変異: 境目の数を1つずらす（`0.00035` → `0.0004`）。
#[test]
fn the_price_bands_tile_the_line_without_gaps_or_overlaps() {
    let mut bounds: Vec<(f64, f64)> = TIER_BOUNDS.iter().map(|(_, lo, hi)| (*lo, *hi)).collect();
    bounds.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(bounds[0].0, 0.0, "いちばん下の帯が 0 から始まっていない");
    assert!(
        bounds.last().expect("帯が在る").1.is_infinite(),
        "いちばん上の帯が閉じている（**高いモデルが増えたら表から落ちる**）"
    );
    for w in bounds.windows(2) {
        assert_eq!(
            w[0].1, w[1].0,
            "帯のあいだに隙間か重なりが在る: {:?} と {:?}",
            w[0], w[1]
        );
    }
}

/// 代表は必ず自分の価格帯へ戻る（往復が閉じる）。
///
/// これが崩れる変異: 代表を別の帯のモデルに差し替える。
/// `every_catalog_variant_can_be_recovered_from_the_document` でも鳴るが、こちらのほうが
/// 何が壊れたか直接に言う。
#[test]
fn every_representative_maps_back_to_its_own_band() {
    for (variant, model_id) in &REPRESENTATIVES {
        assert_eq!(
            variant_of_model(model_id),
            Some(*variant),
            "{variant} の代表 {model_id} が別の価格帯へ落ちる"
        );
        let arn = arn_for_variant(variant).expect("代表の ARN が作れる");
        assert_eq!(
            model_id_of_arn(&arn),
            Some(*model_id),
            "{variant}: 作った ARN から元のモデルIDへ戻らない"
        );
        assert!(
            arn.contains(TIER_ARN_REGION),
            "{variant}: ARN にリージョンが入っていない（{arn}）"
        );
    }
}

/// カタログの variant と価格帯が過不足なく一致する。
///
/// これが崩れる変異: カタログから `advanced` を消す／表に無い帯を書く。
#[test]
fn the_bands_and_the_catalog_variants_are_the_same_set() {
    let catalog = sim_core::Catalog::slice_default();
    let def = catalog
        .service("bedrock")
        .expect("カタログに bedrock が在る");
    let in_catalog: BTreeSet<&str> = def.variants.iter().map(|v| v.id.as_str()).collect();
    let in_bounds: BTreeSet<&str> = TIER_BOUNDS.iter().map(|(v, _, _)| *v).collect();
    let in_table: BTreeSet<&str> = MODEL_TIERS.iter().map(|t| t.variant).collect();
    let in_reps: BTreeSet<&str> = REPRESENTATIVES.iter().map(|(v, _)| *v).collect();
    assert_eq!(in_catalog, in_bounds, "カタログと帯の一覧がずれた");
    assert_eq!(
        in_catalog, in_table,
        "⚠️ **どのモデルも落ちてこない帯が在る**（または表に無い帯が在る）"
    );
    assert_eq!(in_catalog, in_reps, "カタログと代表の一覧がずれた");
}

/// カタログの単価が、代表モデルの実測とちょうど一致する。
///
/// `catalog.ron` は実測を手で転記した8つの数で、比率だけ見ると `0.002032411` を `0.0021` と
/// 写しても通る。`the_hand_written_table_matches_what_was_measured` は `MODEL_TIERS` までしか
/// 見ない——カタログはその先に在る。
#[test]
fn the_catalog_rates_match_the_measured_price_of_each_representative() {
    use sim_core::{BillingMeter, UsageBasis};
    let catalog = sim_core::Catalog::slice_default();
    let def = catalog
        .service("bedrock")
        .expect("カタログに bedrock が在る");
    let mut checked = 0;
    for (variant, model_id) in &REPRESENTATIVES {
        let t = MODEL_TIERS
            .iter()
            .find(|t| t.model_id == *model_id)
            .unwrap_or_else(|| panic!("{variant}: 代表 {model_id} が表に無い"));
        let v = def
            .variant(variant)
            .unwrap_or_else(|| panic!("カタログに {variant} が無い"));
        for (basis, expected) in [
            (UsageBasis::InputTokens, t.input_usd_per_1k),
            (UsageBasis::OutputTokens, t.output_usd_per_1k),
        ] {
            let c = v
                .pricing
                .iter()
                .find(|c| c.usage_basis == basis)
                .unwrap_or_else(|| panic!("{variant}: {basis:?} の明細が無い"));
            // 完全一致——丸めを許すと転記の誤りが通る
            assert_eq!(
                c.rate_usd, expected,
                "⚠️ **{variant} の {basis:?} がカタログと実測でずれた**\n\
                 （カタログ {} / 実測 {expected}・代表 {model_id}）",
                c.rate_usd
            );
            // 単位も見る——`quantity_per_rate` が 1,000 でないと桁が3つ狂う
            assert_eq!(
                c.quantity_per_rate, 1000.0,
                "{variant}: 1,000トークン単位でない"
            );
            assert_eq!(
                c.meter,
                BillingMeter::TokensThousand,
                "{variant}: メーターがトークンでない"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 8, "⚠️ **4つの帯 × 入出力の8件を見ていない**");
}

/// 同じモデルを2度書いていない——書いていたら、後の行は永久に効かない。
#[test]
fn no_model_appears_twice() {
    let ids: BTreeSet<&str> = MODEL_TIERS.iter().map(|t| t.model_id).collect();
    assert_eq!(ids.len(), MODEL_TIERS.len(), "同じモデルIDが2行に在る");
    let names: BTreeSet<&str> = MODEL_TIERS.iter().map(|t| t.price_list_name).collect();
    assert_eq!(
        names.len(),
        MODEL_TIERS.len(),
        "同じ価格表の表示名を2つのモデルに結んでいる（**照合を写し間違えている**）"
    );
}

/// 「対象外」と「表に在る」が重ならない。
///
/// これが崩れる変異: 対象外の一覧へ表に在るモデルを足す（値段が出るのに
/// `VariantNotInCatalog` になる、という食い違いを作る）。
#[test]
fn a_model_is_either_priced_or_explicitly_out_of_scope_but_never_both() {
    let priced: BTreeSet<&str> = MODEL_TIERS.iter().map(|t| t.model_id).collect();
    for (model_id, why) in &MODELS_NOT_PRICED {
        assert!(
            !priced.contains(model_id),
            "{model_id}: 表に在るのに「対象外」にも書いてある"
        );
        assert!(!why.is_empty(), "{model_id}: 対象外にする理由が空");
    }
}

/// 表に無いモデルは既定へ落とさない（docs/60 §3.2）。
///
/// これが崩れる変異: `variant_of_model` が `None` のとき `standard` を返す。
#[test]
fn an_unknown_model_is_not_quietly_turned_into_the_default() {
    assert_eq!(variant_of_model("nosuch.model-v9"), None);
    // 実在するが対象外のモデルでも同じ——embedding に生成の値段は付かない
    assert_eq!(variant_of_model("amazon.titan-embed-text-v1"), None);
    assert_eq!(
        variant_of_model("anthropic.claude-3-haiku-20240307-v1:0"),
        None
    );
}

/// ARN の読み方——`foundation-model/` のときだけモデルIDが決まる。
///
/// `inference-profile/` も同じ欄に書ける（スキーマの `pattern`）が、そちらは「別のプロファイルを
/// 写す」形なのでモデルが決まらない。
///
/// これが崩れる変異: 最後の `/` から後ろを無条件に取る（推論プロファイル名をモデルIDとして扱う）。
#[test]
fn only_a_foundation_model_arn_yields_a_model_id() {
    assert_eq!(
        model_id_of_arn("arn:aws:bedrock:ap-northeast-1::foundation-model/zai.glm-5"),
        Some("zai.glm-5")
    );
    // リージョンが空の ARN も書ける（`pattern` が許す）
    assert_eq!(
        model_id_of_arn("arn:aws:bedrock:::foundation-model/zai.glm-5"),
        Some("zai.glm-5")
    );
    // システム定義の推論プロファイル（CFn が正式に受け付ける形）は、接頭辞を剥がして解決する。
    // 実測した32件はすべて `<接頭辞>.<モデルID>` だった
    assert_eq!(
        model_id_of_arn(
            "arn:aws:bedrock:ap-northeast-1::inference-profile/apac.amazon.nova-lite-v1:0"
        ),
        Some("amazon.nova-lite-v1:0"),
        "⚠️ **正当な CFn が未判定になる**"
    );
    assert_eq!(
        model_id_of_arn("arn:aws:bedrock:ap-northeast-1::inference-profile/jp.zai.glm-5"),
        Some("zai.glm-5")
    );
    // 知らない接頭辞は解決しない——利用者が作った独自プロファイルは、中身のモデルが
    // テンプレートに書かれていない
    assert_eq!(
        model_id_of_arn("arn:aws:bedrock:ap-northeast-1:123456789012:inference-profile/my-profile"),
        None,
        "⚠️ **独自プロファイル名をモデルIDとして扱ってはいけない**"
    );
    assert_eq!(
        model_id_of_arn(
            "arn:aws:bedrock:ap-northeast-1:123456789012:inference-profile/my.own.profile"
        ),
        None,
        "⚠️ **`.` が在るだけで剥がしてはいけない**（接頭辞が表に無い）"
    );
    assert_eq!(model_id_of_arn("zai.glm-5"), None, "ARN でない字面");
    assert_eq!(model_id_of_arn(""), None);
    assert_eq!(
        model_id_of_arn("arn:aws:bedrock:ap-northeast-1::foundation-model/"),
        None,
        "モデルIDが空"
    );
}

/// システム定義プロファイル経由でも価格帯が決まる（docs/60）——東京で使える多くのモデルは
/// プロファイル経由でしか呼べない（実測32件）ので、`foundation-model/` しか見ないと
/// 正当な構成がまるごと未判定になる。
#[test]
fn a_system_defined_profile_resolves_to_the_same_band_as_its_model() {
    for prefix in &PROFILE_REGION_PREFIXES {
        let arn = format!(
            "arn:aws:bedrock:ap-northeast-1::inference-profile/{prefix}.amazon.nova-lite-v1:0"
        );
        assert_eq!(
            model_id_of_arn(&arn).and_then(variant_of_model),
            Some("light"),
            "{prefix}: プロファイル経由で価格帯が決まらない"
        );
    }
    // 表に無いモデルは、プロファイル経由でも既定へ落ちない
    let unknown =
        "arn:aws:bedrock:ap-northeast-1::inference-profile/jp.anthropic.claude-sonnet-4-6";
    assert_eq!(
        model_id_of_arn(unknown),
        Some("anthropic.claude-sonnet-4-6")
    );
    assert_eq!(
        model_id_of_arn(unknown).and_then(variant_of_model),
        None,
        "⚠️ **東京の価格表に無いモデルが黙って値段を持ってはいけない**"
    );
}

/// 手で書いた対応表を、2つの生データと突き合わせる。
///
/// これが無いと番人が自己完結する——`36 + 12 = 48` は「対象外表に重複が在り、別のモデルが
/// 丸ごと落ちている」状態でも通り、同じ帯の中での単価の誤記も帯の検査では捕まらない
/// （`DeepSeek V3.1` を丸めて写していたのが実際に見つかった）。
///
/// 生データと判断を分ける——`model_id` と `price_list_name` の対応づけ自体がこちらの判断
/// （48件中26件は手で結んだ）なので、判断を含んだ表と照合しても自分自身と照合するだけになる。
///
/// | `bedrock-models-apne1.tsv` | `list-foundation-models` の応答そのまま（48件） |
/// |---|---|
/// | `bedrock-prices-apne1.tsv` | 公開の価格表 JSON そのまま（42行・名前は価格表の綴り） |
/// | [`MODEL_TIERS`] | この2つを結ぶ判断——ここだけが手書き |
#[test]
fn the_hand_written_table_matches_what_was_measured() {
    let models = measured("bedrock-models-apne1.tsv");
    let prices = measured("bedrock-prices-apne1.tsv");
    assert_eq!(
        models.len(),
        48,
        "⚠️ **実測したモデルの一覧が48件でなくなった**"
    );
    assert_eq!(prices.len(), 42, "⚠️ **実測した価格表の行数が変わった**");

    let model_ids: BTreeSet<&str> = models.iter().map(|r| r[0]).collect();
    assert_eq!(model_ids.len(), models.len(), "モデルの一覧に重複が在る");
    // 名前の無い行は照合の相手にならない（実データに1件在る——ファイルの注意2）
    let priced: std::collections::BTreeMap<&str, (f64, f64)> = prices
        .iter()
        .filter(|r| !r[0].is_empty())
        .map(|r| (r[0], (number(r[1]), number(r[2]))))
        .collect();
    assert_eq!(
        priced.len(),
        41,
        "価格表の名前に重複が在る（または注意2が変わった）"
    );

    // ① 表に載せた36件——モデルは実在し、単価は価格表と完全一致する
    for t in &MODEL_TIERS {
        assert!(
            model_ids.contains(t.model_id),
            "⚠️ **{} は東京で ON_DEMAND が使えるモデルの一覧に無い**（どこから来た？）",
            t.model_id
        );
        let (input, output) = *priced.get(t.price_list_name).unwrap_or_else(|| {
            panic!(
                "⚠️ **{}: 価格表に「{}」という名前が無い**（対応づけを間違えている）",
                t.model_id, t.price_list_name
            )
        });
        // 丸めを許さない——同じ帯の中の誤記はここでしか捕まらない
        assert_eq!(
            t.input_usd_per_1k, input,
            "{}: 入力単価が実測と違う",
            t.model_id
        );
        assert_eq!(
            t.output_usd_per_1k, output,
            "{}: 出力単価が実測と違う",
            t.model_id
        );
    }

    // ② 対象外の12件——モデルは実在する（架空のIDを書いていない）
    for (model_id, _) in &MODELS_NOT_PRICED {
        assert!(
            model_ids.contains(model_id),
            "⚠️ **{model_id} は実測の一覧に無い**（対象外にする以前に存在しない）"
        );
    }

    // ③ 48件が漏れなく、どちらか一方に入っている——重複も欠落も同時に捕まる
    // （数の足し算では捕まらない）
    let accounted: BTreeSet<&str> = MODEL_TIERS
        .iter()
        .map(|t| t.model_id)
        .chain(MODELS_NOT_PRICED.iter().map(|(id, _)| *id))
        .collect();
    assert_eq!(
        accounted, model_ids,
        "⚠️ **実測した48件と、価格帯＋対象外の集合が一致しない**"
    );
}

/// `assets/measured/` の TSV を読む（`#` の行と見出しを落とす）。
fn measured(name: &str) -> Vec<Vec<&'static str>> {
    let path = format!(
        "{}/../../assets/measured/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw: &'static str = Box::leak(
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("{path} が読めない: {e}"))
            .into_boxed_str(),
    );
    raw.lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .skip(1)
        .map(|l| l.split('\t').collect())
        .collect()
}

fn number(text: &str) -> f64 {
    text.parse()
        .unwrap_or_else(|_| panic!("数でない: {text:?}"))
}

/// 数を釘で打つ——0件で緑にしない（`EXPECTED_JUDGEMENTS` と同じ考え方）。
///
/// 東京で `ON_DEMAND` が使えるのは48モデル（2026-08-20 実測）で、36件を4つの帯へ、
/// 12件を「対象外」にした。
#[test]
fn the_table_still_covers_every_model_that_was_measured() {
    assert_eq!(MODEL_TIERS.len(), 36, "価格帯に載せたモデルの数が変わった");
    assert_eq!(
        MODELS_NOT_PRICED.len(),
        12,
        "対象外にしたモデルの数が変わった"
    );
    assert_eq!(
        MODEL_TIERS.len() + MODELS_NOT_PRICED.len(),
        48,
        "⚠️ **実測した48モデルのどれかが、どちらの表にも居ない**"
    );
    // どの帯も空にしない——空の帯はカタログに出ても取り込みの行き先が無い
    for (variant, _, _) in &TIER_BOUNDS {
        assert!(
            MODEL_TIERS.iter().any(|t| t.variant == *variant),
            "{variant}: この帯に落ちるモデルが1つも無い"
        );
    }
}
