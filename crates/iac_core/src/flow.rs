//! 参照を辿ってリクエストが流れる経路を出す（docs/17 §9.3）。
//!
//! # なぜ「主リソース同士」を直接見られないか
//!
//! ALB が EC2 へ流すことは、テンプレートのどこにも1本の参照としては書かれていない。
//! 実際に在るのは4本で、しかも向きがばらばら:
//!
//! ```text
//! Listener1.LoadBalancerArn                  → LoadBalancer1   （所属。流れとは逆）
//! Listener1.DefaultActions[0].TargetGroupArn → TargetGroup4    （転送先。流れと同じ）
//! TargetGroup4.Targets[0].Id                 → Instance1       （登録先。流れと同じ）
//! Group1.TargetGroupARNs[0]                  → TargetGroup4    （登録。流れとは逆）
//! ```
//!
//! 参照の向き＝流れの向きではない。`Listener.LoadBalancerArn` は「この Listener はこの LB のもの」で、
//! リクエストは LB から Listener へ流れる（ASG の `TargetGroupARNs` も同じ）。
//! そこで規則ごとに [`Direction`] を持ち、流れの向きに揃えた辺を作ってから辿る。
//!
//! # 関連リソースを経由する
//!
//! `Listener` も `TargetGroup` も主リソースではない（docs/17 §9-1）。主リソースから主リソースへ、
//! 関連リソースだけを通って辿り着けたら1本の経路とし、経由したものは [`TrafficPath::via`] に残す。
//!
//! # 書いていないものは作らない
//!
//! EC2→RDS・Lambda→SQS はテンプレートに現れない（接続先はアプリの設定に在る）。環境変数の中身を
//! 読んで推測すると、たまたま当たったときだけ正しい線を引くことになる。出せるのはテンプレートが
//! 経路として書いているものだけで、残りはプレイヤーが繋ぐ（docs/06 §3 の Manual 配線）。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::cfn::{CfnValue, LogicalId, PropertyBag};
use crate::model::IaCProperties;
use crate::relation::{ReferenceTarget, derive_references, primary_service_of};

/// 参照の向きと、流れの向きの関係。
///
/// `Ord` を導出してある——番人 `every_event_hop_declares_how_to_count_repeats`
/// （`tests/flow.rs`）が `(型, 向き)` で束ねる。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
    /// 参照の向き＝流れの向き（`Listener → TargetGroup`）
    Downstream,
    /// 参照の向きと流れが逆（`Listener.LoadBalancerArn` は所属を指す）
    Upstream,
}

/// 経路を1本作る参照（docs/17 §9.3）。
///
/// `property` は `[*]` を含む経路の型で、実際の `DefaultActions[0].TargetGroupArn` に当てる。
/// `to_cfn_type` は規則が何を指すつもりかを表に残す——違うものを指していたら辿らず、
/// [`TrafficDerivation::unexpected`] に載せる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrafficHop {
    pub from_cfn_type: &'static str,
    pub property: &'static str,
    pub to_cfn_type: &'static str,
    pub direction: Direction,
}

/// 手書きだが機械照合する（`tests/flow.rs`）——型もプロパティも台帳に実在し、主リソース表と噛み合うこと。
///
/// ここに無いものは経路にならない。足りないより、間違った線が引かれるほうが悪い。
pub static TRAFFIC_HOPS: [TrafficHop; 12] = [
    // --- ALB: LoadBalancer → Listener → TargetGroup → 後段 ---
    hop(
        "AWS::ElasticLoadBalancingV2::Listener",
        "LoadBalancerArn",
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        Direction::Upstream,
    ),
    hop(
        "AWS::ElasticLoadBalancingV2::Listener",
        "DefaultActions[*].TargetGroupArn",
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        Direction::Downstream,
    ),
    hop(
        "AWS::ElasticLoadBalancingV2::ListenerRule",
        "ListenerArn",
        "AWS::ElasticLoadBalancingV2::Listener",
        Direction::Upstream,
    ),
    hop(
        "AWS::ElasticLoadBalancingV2::ListenerRule",
        "Actions[*].TargetGroupArn",
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        Direction::Downstream,
    ),
    // --- TargetGroup の後段は3通り。登録する側から書く2つは逆向き ---
    hop(
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        "Targets[*].Id",
        "AWS::EC2::Instance",
        Direction::Downstream,
    ),
    hop(
        "AWS::AutoScaling::AutoScalingGroup",
        "TargetGroupARNs[*]",
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        Direction::Upstream,
    ),
    hop(
        "AWS::ECS::Service",
        "LoadBalancers[*].TargetGroupArn",
        "AWS::ElasticLoadBalancingV2::TargetGroup",
        Direction::Upstream,
    ),
    // --- CloudFront のオリジン。主リソース同士が直接つながる規則 ---
    hop(
        "AWS::CloudFront::Distribution",
        "DistributionConfig.Origins[*].DomainName",
        "AWS::ElasticLoadBalancingV2::LoadBalancer",
        Direction::Downstream,
    ),
    // --- API Gateway: Api → Route → Integration → Lambda（docs/54 §3.1）---
    //
    // `Integration.ApiId` は入れない——Route から指されていない Integration はトラフィックを
    // 受けないので、入れると在りもしない線が引かれる。
    hop(
        "AWS::ApiGatewayV2::Route",
        "ApiId",
        "AWS::ApiGatewayV2::Api",
        Direction::Upstream,
    ),
    // `Target` は `integrations/{id}` の文字列——`Fn::Sub` の中の参照（`${MyIntegration}`）を拾う。
    hop(
        "AWS::ApiGatewayV2::Route",
        "Target",
        "AWS::ApiGatewayV2::Integration",
        Direction::Downstream,
    ),
    // `AWS_PROXY` なら関数を指す。`Ref` / `GetAtt` / `Sub` のどれでも拾えるが、
    // 素の ARN 文字列（テンプレートの外）は辿れない。
    hop(
        "AWS::ApiGatewayV2::Integration",
        "IntegrationUri",
        "AWS::Lambda::Function",
        Direction::Downstream,
    ),
    // クイック作成（docs/54 §3.1）——`Route` も `Integration` も作らずに繋ぐ道。
    // 見落とすと「繋がっているのに線が出ない」。主リソース同士が直接つながる2つ目の規則。
    hop(
        "AWS::ApiGatewayV2::Api",
        "Target",
        "AWS::Lambda::Function",
        Direction::Downstream,
    ),
];

// =============================================================================
// イベント辺（docs/41 §5-1・docs/56 §4）
// =============================================================================

/// 正本からイベント辺を作る参照（docs/56 §2「共通の器」）。
///
/// [`TrafficHop`] と意味が違うので分けてある:
///
/// | [`TrafficHop`] | 要求が通る道。関連リソースを経由して主から主へ辿る |
/// |---|---|
/// | [`EventHop`] | 置いたことをきっかけに下流へ負荷が生まれる。経由しない——両端とも主リソース |
///
/// 指し先の型は複数許す——`Rule.Targets[*].Arn` は Lambda も SQS も指す。[`TrafficHop`] と同じ
/// 1つにすると `find` が最初の1つしか見ず、片方の型が黙って `unexpected` に落ちる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventHop {
    pub from_cfn_type: &'static str,
    pub property: &'static str,
    pub to_cfn_types: &'static [&'static str],
    /// 参照の向きと、出来事の流れの向きの関係（docs/68 §2 ⑧）。
    ///
    /// ほとんどは「参照を書いた側が発火元」（`Downstream`）だが、`Rule.EventPattern.resources[*]` は
    /// 規則が Alarm を指し、出来事は Alarm から規則へ流れる（docs/68 §1.5.6）。
    ///
    /// 既定値を設けない（2026-09-08 利用者指定）——Hop を足す人に、コンパイラで向きを決めさせる。
    pub direction: Direction,
    /// 同じ宛先を複数回指したとき、何倍発火するか
    pub fan_out: FanOut,
    /// 同じ要素の隣の欄で宛先の型を照合する（docs/57 §4.1）。
    ///
    /// `Some("Protocol")` なら `Subscription[0].Endpoint` に対して `Subscription[0].Protocol` を読む
    /// （添字まで同じ要素）。照合しないと実物では届かない線が出る——`Protocol: sqs` で Lambda を
    /// 指したテンプレートは CFn では通るが SNS は配信しない。`to_cfn_types` を狭める向きにしか働かない。
    pub protocol: Option<&'static str>,
}

/// 設定の数を倍率にしてよいか（docs/56 §4.3）。「同じ宛先への設定が2つ」の意味がサービスごとに違う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FanOut {
    /// 設定の数だけ発火する（`Events::Rule.Targets`）——`Targets` は無条件に全部へ配るので、
    /// 同じ関数を2つ書けば2回呼ばれる（`Id` が違えば別の宛先。公式のクォータも「1規則5つまで」で数える）。
    PerSetting,
    /// 数えない（S3 の通知設定）——発火する条件（`Event` と `Filter`）が設定ごとに違う。
    ///
    /// 同じ宛先への2つの設定は排他のことがある（`ObjectCreated` と `ObjectRemoved`）。公式も
    /// 「同じイベント型で重なるフィルターは拒否する」と言っている（[通知のフィルタリング]）。
    /// 条件をモデル化するまで 1倍にする（docs/56 §10）——多いほうへ倒すと「書いた覚えのない負荷」が常時出る。
    ///
    /// [通知のフィルタリング]: https://docs.aws.amazon.com/AmazonS3/latest/userguide/notification-how-to-filtering.html
    Once,
}

/// 手書きだが機械照合する（`tests/flow.rs`）——[`TRAFFIC_HOPS`] と同じ規律。
/// ここに無いものはイベント辺にならない。
///
/// # 入れられなかったもの
///
/// | `NotificationConfiguration.EventBridgeConfiguration` | 中身は `{EventBridgeEnabled: bool}` だけで宛先を書かない。どの `Rule` へ届くかは `EventPattern` の合致で決まるが、合致判定はしない（docs/56 §10）ので、`S3 → Rule` の辺は正本から復元できない（手で引く） |
/// |---|---|
/// | `Rule.Targets[*].Arn` が指す ECS / Step Functions 等 | 盤面に受けられる Role が無い（docs/56 §4） |
/// | `Rule.Targets[*].Arn` が指す SNS | AWS では正当だが、シムの都合で除外（docs/57 §4.2）——`is_event_edge` が `(EventRouter, EventRouter)` を許していない（1段しか配らない・docs/56 §8.3）。含めるなら多段の配りと循環対策が要る |
/// | Lambda / EC2 → SNS（`Publish`） | 正本に現れない（アプリコード）。手で引く道も v1 では開けない——`Serverless → EventRouter` を許すと `SNS → Lambda` と輪になり、発火が再帰する（§8） |
pub static EVENT_HOPS: [EventHop; 6] = [
    // --- S3 の通知（docs/41・docs/56 §2）---
    //
    // 設定の数を倍率にしない（`FanOut::Once`）——発火する条件が設定ごとに違う。
    event_hop(
        "AWS::S3::Bucket",
        "NotificationConfiguration.LambdaConfigurations[*].Function",
        &["AWS::Lambda::Function"],
        FanOut::Once,
        // バケットが関数を指し、バケットが発火する
        Direction::Downstream,
    ),
    event_hop(
        "AWS::S3::Bucket",
        "NotificationConfiguration.QueueConfigurations[*].Queue",
        &["AWS::SQS::Queue"],
        FanOut::Once,
        Direction::Downstream,
    ),
    // --- EventBridge の規則（docs/56）---
    //
    // `Arn` はスキーマで必須（`Id` も必須だが、そちらは名前）。1つの規則が最大5つまで持てる
    // （公式クォータ・調整不可）。`Targets` は条件を持たず在るものへ全部配るので、設定の数が倍率になる。
    event_hop(
        "AWS::Events::Rule",
        "Targets[*].Arn",
        &["AWS::Lambda::Function", "AWS::SQS::Queue"],
        FanOut::PerSetting,
        // 規則が配り先を指し、規則から出来事が出る
        Direction::Downstream,
    ),
    // --- SNS（docs/57 §4.2）---
    //
    // `FanOut::Once`——S3 の通知は宛先が SNS でも条件つきで発火する。
    event_hop(
        "AWS::S3::Bucket",
        "NotificationConfiguration.TopicConfigurations[*].Topic",
        &["AWS::SNS::Topic"],
        FanOut::Once,
        Direction::Downstream,
    ),
    // トピックの中に書く配り先（docs/57 §4.1 の「直接型」）。同じ購読が `AWS::SNS::Subscription`
    // としても書ける（下の [`EVENT_JOINS`]）——両方読まないと「繋がっているのに線が出ない」。
    // 入れ子の要素は `Endpoint` と `Protocol` の2つだけで、`Protocol` と照合する。
    //
    // `FanOut::Once`（docs/57 §4.4）——購読は `FilterPolicy` を持てるので、同じ宛先への2本が
    // 両方届くとは限らない（無条件に全部配る `Targets` とは逆の判断）。
    event_hop_checked(
        "AWS::SNS::Topic",
        "Subscription[*].Endpoint",
        &["AWS::Lambda::Function", "AWS::SQS::Queue"],
        FanOut::Once,
        // トピックが購読先を指し、トピックから配る
        Direction::Downstream,
        "Protocol",
    ),
    // --- CloudWatch アラームの状態変化（docs/68 §2 ⑧）---
    //
    // `EVENT_HOPS` で唯一の `Upstream`——参照は規則 → Alarm だが、出来事は Alarm → 規則へ流れる
    // （docs/68 §1.5.6）。`Alarm` 側に規則への参照は無い（規則の側が選ぶ）。
    // `resources[*]` に `Fn::GetAtt: [Alarm, "Arn"]` を書く形は fixture で実証済み
    // （docs/68 §2 ① 論点4・`assets/fixtures/cloudwatch-alarm-rule.json`）。
    //
    // `FanOut::Once`——同じ Alarm を2回書いても、状態変化の出来事は1つ。
    //
    // ここは辺を引くだけ。受け手として認めるか（`source` と `detail-type` も読む5条件・
    // docs/68 §2 ① 論点3）は診断（`alarm_problems`）が決める。
    event_hop(
        "AWS::Events::Rule",
        "EventPattern.resources[*]",
        &["AWS::CloudWatch::Alarm"],
        FanOut::Once,
        Direction::Upstream,
    ),
];

// =============================================================================
// 結合型の規則（docs/57 §4.1）
// =============================================================================

/// 1つのリソースが2つの参照を結合して初めて辺になる規則。
///
/// [`EventHop`] は「1つの参照から1つの辺」で、始点は必ずその参照を書いたリソース自身。
/// `AWS::SNS::Subscription` はどちらの端でもない:
///
/// ```text
/// Subscription1.TopicArn → Topic1     上流はこっち（参照の向き ≠ 流れの向き）
/// Subscription1.Endpoint → Fn1        下流はこっち
///                        ⇒ 作りたい辺は Topic1 → Fn1
/// ```
///
/// 向きを逆にするだけでは `Topic1 → Subscription1` までしか作れず、`Subscription1` は建物にならないので
/// 行き止まりになる（docs/57 §4.1）。器は2つだが、畳む先（[`EventPath`]）は [`EVENT_HOPS`] と同じで、
/// 同期・表示・撤去の経路は1本のまま。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventJoin {
    /// 2つの参照を書いているリソースの型（辺の端にはならない）
    pub joiner_cfn_type: &'static str,
    /// 上流を指す欄
    pub from_property: &'static str,
    pub from_cfn_types: &'static [&'static str],
    /// 下流を指す欄
    pub to_property: &'static str,
    pub to_cfn_types: &'static [&'static str],
    /// 宛先の型と照合する欄（[`EventHop::protocol`] と同じ規則）
    pub protocol: &'static str,
    pub fan_out: FanOut,
}

/// 手書きだが機械照合する（`tests/flow.rs`）——[`EVENT_HOPS`] と同じ規律。
pub static EVENT_JOINS: [EventJoin; 1] = [EventJoin {
    joiner_cfn_type: "AWS::SNS::Subscription",
    from_property: "TopicArn",
    from_cfn_types: &["AWS::SNS::Topic"],
    to_property: "Endpoint",
    to_cfn_types: &["AWS::Lambda::Function", "AWS::SQS::Queue"],
    protocol: "Protocol",
    // 入れ子の購読と同じ数え方でなければならない——同じものが2通りに書けるので、
    // 書き方で負荷が変わると「取り込み方で予測が変わる」（docs/57 §4.4）
    fan_out: FanOut::Once,
}];

// =============================================================================
// 宛先の型との照合（docs/57 §4.1）
// =============================================================================

/// `Protocol` の値と、盤面で受けられる型の対応（公式の値は小文字）。
///
/// ここに無い値（`email` / `https` / `sms` / `firehose` / `application`）は盤面の外——辺にしないが、
/// 正本には残す（docs/57 §4.2）。`to_cfn_types` を狭めるためだけの表で、広げる用途に使わない。
pub static SUBSCRIPTION_PROTOCOLS: [(&str, &str); 2] = [
    ("lambda", "AWS::Lambda::Function"),
    ("sqs", "AWS::SQS::Queue"),
];

/// `Protocol` を見て辺にしなかったという事実（黙って飛ばさない）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MismatchedProtocol {
    /// その欄を書いているリソース（入れ子なら Topic、結合型なら Subscription）
    pub holder: LogicalId,
    /// 宛先を書いている欄の位置（添字つき）
    pub property_path: String,
    /// 指していた先
    pub to: LogicalId,
    pub problem: ProtocolProblem,
}

/// なぜ辺にしなかったか。3つを混ぜない——人に見せる文言が違う。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProtocolProblem {
    /// 書いてある型と指し先が食い違う（`Protocol: sqs` で Lambda を指した）——
    /// CFn は通るが、実物では配信されない
    DoesNotMatchTarget {
        protocol: String,
        expects_cfn_type: &'static str,
        actual_cfn_type: String,
    },
    /// 盤面が受けられない宛先（`email` / `https` / `firehose` …）——間違いではなく、線にしないだけ
    NotOnTheBoard { protocol: String },
    /// 読めない（`Ref` や `Fn::Sub`・書かれていない）——参照は解決しない（docs/17 §5）ので
    /// 照合できない。「合っているものとして通す」ことはしない
    Unreadable,
}

const fn event_hop(
    from_cfn_type: &'static str,
    property: &'static str,
    to_cfn_types: &'static [&'static str],
    fan_out: FanOut,
    direction: Direction,
) -> EventHop {
    EventHop {
        from_cfn_type,
        property,
        to_cfn_types,
        fan_out,
        direction,
        protocol: None,
    }
}

/// 宛先の型を隣の欄と照合する規則（docs/57 §4.1）。
const fn event_hop_checked(
    from_cfn_type: &'static str,
    property: &'static str,
    to_cfn_types: &'static [&'static str],
    fan_out: FanOut,
    direction: Direction,
    protocol: &'static str,
) -> EventHop {
    EventHop {
        protocol: Some(protocol),
        ..event_hop(from_cfn_type, property, to_cfn_types, fan_out, direction)
    }
}

/// 主リソースから主リソースへのイベント辺1本（docs/56 §4.3）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct EventPath {
    pub from: LogicalId,
    pub to: LogicalId,
    /// 同じ2ノード間の設定を全部持つ（昇順）——盤面は多重辺を持たないので1本へ畳むが、
    /// いくつ畳んだかは捨てない。[`FanOut::PerSetting`] のときは `calls_per_request` がこの数
    /// （2つの `Targets` が同じ Lambda を指せば2倍発火するのが実物・docs/56 §4.3）。
    pub property_paths: Vec<String>,
    /// 設定の数を倍率にしてよいか
    pub fan_out: FanOut,
}

impl EventPath {
    /// 1回の発火でいくつ生まれるか。`FanOut::Once` なら常に 1.0（docs/56 §10）。
    pub fn calls_per_request(&self) -> f64 {
        match self.fan_out {
            FanOut::PerSetting => self.property_paths.len() as f64,
            FanOut::Once => 1.0,
        }
    }
}

/// 導出の結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventDerivation {
    /// `(from, to)` の昇順
    pub paths: Vec<EventPath>,
    /// 規則が期待した型と違うものを指していた——黙って飛ばさない
    pub unexpected: Vec<UnexpectedTarget>,
    /// `Protocol` を見て辺にしなかった（docs/57 §4.1）。[`UnexpectedTarget`]（表に無い型）とは
    /// 分ける——こちらは「型は表に在るが `Protocol` と食い違う」で、文言も直し方も違う
    pub mismatched: Vec<MismatchedProtocol>,
}

/// 正本からイベント辺を導出する。保存しない（呼ぶたびに作る）。
///
/// docs/56 §4.3 の要——`EventBinding` は保存された関係表ではなく、正本から作り直す派生値。
/// 取り込みのときだけ作ると「プロパティを消したのに線が残る」。
///
/// 未解決・外部 ARN は辺にしない——指し先がテンプレートの外なので、正本には残るが盤面には出ない
/// （docs/55 §6.1.2 と同じ判断）。
pub fn derive_event_paths(props: &IaCProperties, provider: &str) -> EventDerivation {
    let mut out = EventDerivation::default();
    let mut folded: BTreeMap<(LogicalId, LogicalId), (Vec<String>, FanOut)> = BTreeMap::new();
    // 両方の規則が同じ参照の列を読む（docs/57 §4.1）——2度作らない
    let refs = derive_references(props);
    // 両端とも主リソースであること——経由はしない（[`TrafficHop`] との違い）
    let is_primary = |id: &LogicalId| {
        props
            .get(id)
            .is_some_and(|res| primary_service_of(provider, &res.cfn_type).is_some())
    };

    for r in refs.iter().cloned() {
        // Parameter・擬似パラメータ宛と素の ARN 文字列は、どちらもテンプレートの外なので辺にしない
        let ReferenceTarget::Resource(to) = &r.to else {
            continue;
        };
        let Some(from_res) = props.get(&r.from_logical_id) else {
            continue;
        };
        let normalized = normalize_indices(&r.property_path);
        let Some(rule) = EVENT_HOPS
            .iter()
            .find(|h| h.from_cfn_type == from_res.cfn_type && h.property == normalized)
        else {
            continue;
        };
        let actual = props
            .get(to)
            .map(|res| res.cfn_type.clone())
            .unwrap_or_default();
        if !rule.to_cfn_types.contains(&actual.as_str()) {
            out.unexpected.push(UnexpectedTarget {
                from: r.from_logical_id.clone(),
                property_path: r.property_path.clone(),
                to: to.clone(),
                // 代表として先頭を出す（全部は表に在る）
                expected_cfn_type: rule.to_cfn_types[0],
                actual_cfn_type: actual,
            });
            continue;
        }
        if !is_primary(&r.from_logical_id) || !is_primary(to) {
            continue;
        }
        // 隣の欄で宛先の型を照合する（docs/57 §4.1）。表に無い型は上で `unexpected` になっている
        if let Some(protocol) = rule.protocol
            && let Err(problem) =
                protocol_verdict(from_res.props(), &r.property_path, protocol, &actual)
        {
            out.mismatched.push(MismatchedProtocol {
                holder: r.from_logical_id.clone(),
                property_path: r.property_path.clone(),
                to: to.clone(),
                problem,
            });
            continue;
        }
        // 同じ2ノード間に違う `fan_out` の規則は来ない（`(型, プロパティ)` で1つに決まる）が、
        // 万一混ざったら「数えない」ほうへ倒す（多いほうへ倒すと嘘の負荷が出る）。
        // 向きは規則から読む（docs/68 §2 ⑧）——`Upstream` は「参照を書いた側が受け手」。
        let (edge_from, edge_to) = match rule.direction {
            Direction::Downstream => (r.from_logical_id.clone(), to.clone()),
            Direction::Upstream => (to.clone(), r.from_logical_id.clone()),
        };
        let slot = folded
            .entry((edge_from, edge_to))
            .or_insert_with(|| (Vec::new(), rule.fan_out));
        slot.0.push(r.property_path.clone());
        if slot.1 != rule.fan_out {
            slot.1 = FanOut::Once;
        }
    }

    // --- 結合型（docs/57 §4.1）---
    //
    // 始点が「参照を書いたリソース」ではないので上のループとは別に回すが、畳み込む先は同じ `folded`。
    for (joiner_id, joiner) in props.iter() {
        let Some(join) = EVENT_JOINS
            .iter()
            .find(|j| j.joiner_cfn_type == joiner.cfn_type)
        else {
            continue;
        };
        let one = |prop: &str| {
            refs.iter().find(|r| {
                &r.from_logical_id == joiner_id && normalize_indices(&r.property_path) == prop
            })
        };
        // 両方の参照が揃って初めて辺になる。未解決（外部トピック・外部の宛先）もここで落ちる
        // ——正本には残るが盤面には出ない（docs/55 §6.1.2）
        let (Some(from_ref), Some(to_ref)) = (one(join.from_property), one(join.to_property))
        else {
            continue;
        };
        let (ReferenceTarget::Resource(from), ReferenceTarget::Resource(to)) =
            (&from_ref.to, &to_ref.to)
        else {
            continue;
        };
        let type_of = |id: &LogicalId| {
            props
                .get(id)
                .map(|res| res.cfn_type.clone())
                .unwrap_or_default()
        };
        // 上流の型も見る——`TopicArn` に Topic 以外を書くと CFn では通らないが、
        // 取り込むのは人が書いた任意のファイル
        let (from_type, to_type) = (type_of(from), type_of(to));
        // 欄と指し先を対で持つ——結合型は1リソースが2つの参照を持つので、片方の変数を使い回すと
        // 「どの欄が、どこを指していて誤りなのか」が食い違う
        for (expected, actual, path, pointed_at) in [
            (
                join.from_cfn_types,
                &from_type,
                &from_ref.property_path,
                from,
            ),
            (join.to_cfn_types, &to_type, &to_ref.property_path, to),
        ] {
            if !expected.contains(&actual.as_str()) {
                out.unexpected.push(UnexpectedTarget {
                    from: joiner_id.clone(),
                    property_path: path.clone(),
                    to: pointed_at.clone(),
                    expected_cfn_type: expected[0],
                    actual_cfn_type: actual.clone(),
                });
            }
        }
        if !join.from_cfn_types.contains(&from_type.as_str())
            || !join.to_cfn_types.contains(&to_type.as_str())
        {
            continue;
        }
        if !is_primary(from) || !is_primary(to) {
            continue;
        }
        if let Err(problem) = protocol_verdict(
            joiner.props(),
            &to_ref.property_path,
            join.protocol,
            &to_type,
        ) {
            out.mismatched.push(MismatchedProtocol {
                holder: joiner_id.clone(),
                property_path: to_ref.property_path.clone(),
                to: to.clone(),
                problem,
            });
            continue;
        }
        let slot = folded
            .entry((from.clone(), to.clone()))
            .or_insert_with(|| (Vec::new(), join.fan_out));
        // 書いた場所を論理IDまで含めて持つ——設定を書いているのは辺の両端ではない第三のリソースなので、
        // 付けないと「どこを直せばよいか」が読めない
        slot.0
            .push(format!("{}.{}", joiner_id.as_str(), to_ref.property_path));
        if slot.1 != join.fan_out {
            slot.1 = FanOut::Once;
        }
    }

    for ((from, to), (mut property_paths, fan_out)) in folded {
        property_paths.sort();
        property_paths.dedup();
        out.paths.push(EventPath {
            from,
            to,
            property_paths,
            fan_out,
        });
    }
    out.paths.sort();
    out.unexpected.sort();
    out.unexpected.dedup();
    out.mismatched.sort();
    out.mismatched.dedup();
    out
}

/// 同じ要素の隣の欄を読んで、宛先の型と照合する（docs/57 §4.1）。
///
/// `Subscription[0].Endpoint` に対して `Subscription[0].Protocol`——添字まで同じ要素。
/// 添字を落とすと、購読が2本あるとき隣の購読の `Protocol` で照合してしまう。
fn protocol_verdict(
    bag: Option<&PropertyBag>,
    endpoint_path: &str,
    protocol_property: &str,
    actual_cfn_type: &str,
) -> Result<(), ProtocolProblem> {
    let path = sibling_path(endpoint_path, protocol_property);
    let Some(CfnValue::Str(raw)) = bag.and_then(|b| value_at(b, &path)) else {
        return Err(ProtocolProblem::Unreadable);
    };
    let Some((_, expects)) = SUBSCRIPTION_PROTOCOLS.iter().find(|(name, _)| name == raw) else {
        return Err(ProtocolProblem::NotOnTheBoard {
            protocol: raw.clone(),
        });
    };
    if *expects != actual_cfn_type {
        return Err(ProtocolProblem::DoesNotMatchTarget {
            protocol: raw.clone(),
            expects_cfn_type: expects,
            actual_cfn_type: actual_cfn_type.to_string(),
        });
    }
    Ok(())
}

/// 末尾のキーだけ差し替える（`A[0].Endpoint` → `A[0].Protocol`・`Endpoint` → `Protocol`）。
fn sibling_path(path: &str, sibling: &str) -> String {
    match path.rfind('.') {
        Some(i) => format!("{}.{sibling}", &path[..i]),
        None => sibling.to_string(),
    }
}

// 経路で値を引くのは `cfn.rs`（書く側の `insert_at` と隣に置く・docs/60）
use crate::cfn::value_at;

const fn hop(
    from_cfn_type: &'static str,
    property: &'static str,
    to_cfn_type: &'static str,
    direction: Direction,
) -> TrafficHop {
    TrafficHop {
        from_cfn_type,
        property,
        to_cfn_type,
        direction,
    }
}

/// 主リソースから主リソースへの1本（docs/17 §9.3）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TrafficPath {
    pub from: LogicalId,
    pub to: LogicalId,
    /// 経由した関連・共有リソース（流れの順）。空なら直接つながっている。
    /// 画面で「なぜ繋がっているか」を出すために持つ
    pub via: Vec<LogicalId>,
}

/// 規則が期待した型と違うものを指していた参照。黙って飛ばさない——
/// `Listener.DefaultActions[0].TargetGroupArn` が Bucket を指しているなら、
/// テンプレートが壊れているか、こちらの規則が古い
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnexpectedTarget {
    pub from: LogicalId,
    pub property_path: String,
    pub to: LogicalId,
    pub expected_cfn_type: &'static str,
    pub actual_cfn_type: String,
}

/// 導出の結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrafficDerivation {
    /// `(from, to, via)` の昇順
    pub paths: Vec<TrafficPath>,
    pub unexpected: Vec<UnexpectedTarget>,
}

/// 正本から経路を導出する。保存しない（呼ぶたびに作る＝docs/17 §9-1）。
pub fn derive_traffic_paths(props: &IaCProperties, provider: &str) -> TrafficDerivation {
    let mut out = TrafficDerivation::default();
    // 流れの向きに揃えた隣接表
    let mut next: BTreeMap<LogicalId, BTreeSet<LogicalId>> = BTreeMap::new();

    for r in derive_references(props) {
        // Parameter・擬似パラメータ宛はリソースではないので辿らない（docs/17 §9-1）
        let ReferenceTarget::Resource(to) = &r.to else {
            continue;
        };
        let Some(from_res) = props.get(&r.from_logical_id) else {
            continue;
        };
        let normalized = normalize_indices(&r.property_path);
        let Some(rule) = TRAFFIC_HOPS
            .iter()
            .find(|h| h.from_cfn_type == from_res.cfn_type && h.property == normalized)
        else {
            continue;
        };
        let actual = props
            .get(to)
            .map(|res| res.cfn_type.clone())
            .unwrap_or_default();
        if actual != rule.to_cfn_type {
            out.unexpected.push(UnexpectedTarget {
                from: r.from_logical_id.clone(),
                property_path: r.property_path.clone(),
                to: to.clone(),
                expected_cfn_type: rule.to_cfn_type,
                actual_cfn_type: actual,
            });
            continue;
        }
        let (a, b) = match rule.direction {
            Direction::Downstream => (r.from_logical_id.clone(), to.clone()),
            Direction::Upstream => (to.clone(), r.from_logical_id.clone()),
        };
        next.entry(a).or_default().insert(b);
    }

    let is_primary = |id: &LogicalId| {
        props
            .get(id)
            .is_some_and(|res| primary_service_of(provider, &res.cfn_type).is_some())
    };

    for (start, _) in props.iter() {
        if !is_primary(start) {
            continue;
        }
        walk_from(start, &next, &is_primary, &mut out.paths);
    }
    out.paths.sort();
    out.paths.dedup();
    out.unexpected.sort();
    out.unexpected.dedup();
    out
}

/// 主リソースに着くまで、関連リソースだけを通って進む。
///
/// 幅優先で、`via` に通ってきた道を持ち回る。同じリソースを2度通らない。
///
/// この輪の防ぎはいまの [`TRAFFIC_HOPS`] では発火しない（非主リソース型だけで輪ができない）が、
/// 消さない——表に1行足すだけで輪はでき、そのときキューが伸び続ける無限ループになる
/// （docs/11 §2.1）。表に輪が無いことは `tests/flow.rs` が機械照合する。
fn walk_from(
    start: &LogicalId,
    next: &BTreeMap<LogicalId, BTreeSet<LogicalId>>,
    is_primary: &impl Fn(&LogicalId) -> bool,
    out: &mut Vec<TrafficPath>,
) {
    let mut queue: VecDeque<(LogicalId, Vec<LogicalId>)> = VecDeque::new();
    queue.push_back((start.clone(), Vec::new()));
    // 経路ごとに印を持つ（全体で1つにすると、先に見つけた道が他の道を塞ぎ、2つ目以降の後段が消える）
    while let Some((at, via)) = queue.pop_front() {
        let Some(children) = next.get(&at) else {
            continue;
        };
        for child in children {
            if child == start || via.contains(child) {
                continue;
            }
            if is_primary(child) {
                out.push(TrafficPath {
                    from: start.clone(),
                    to: child.clone(),
                    via: via.clone(),
                });
                // 主リソースに着いたら止める。その先はその主リソースが自分の経路として出す
                // ——通り抜けると、盤面に「LB から DB への直通」が生える
                continue;
            }
            let mut next_via = via.clone();
            next_via.push(child.clone());
            queue.push_back((child.clone(), next_via));
        }
    }
}

/// `"DefaultActions[0].TargetGroupArn"` → `"DefaultActions[*].TargetGroupArn"`。
///
/// 添字を伏せて規則と突き合わせる。規則側に添字を書かせない——`[0]` と書くと2つ目の要素が黙って外れる。
fn normalize_indices(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(open) = rest.find('[') {
        let Some(close_rel) = rest[open..].find(']') else {
            break;
        };
        let close = open + close_rel;
        let inside = &rest[open + 1..close];
        out.push_str(&rest[..open]);
        // 添字でないもの（将来の別記法）はそのまま通す
        if !inside.is_empty() && inside.bytes().all(|b| b.is_ascii_digit()) {
            out.push_str("[*]");
        } else {
            out.push_str(&rest[open..=close]);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}
