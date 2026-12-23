//! 配線ルール（docs/06 §3）。ここがゲーム層における配線の正本。
//!
//! sim_core のゴールデンはグラフを直接組み立ててこの層を通らないので、ここは自前の試験で
//! 契約を固定する（純関数に切り出してあるのはそのため）。
//!
//! 置くのは「この向きに流れるか」という事実（[`can_connect`]）だけ（docs/47）。
//! 「どう繋ぐのが自然か」という意見（旧 `auto_connections_for` / `proposed_connections_for`）は
//! 正しさの基準が無く試験で守れないので消した（[docs/46 §12](../../../../docs/history/46-next-service.md)）。
//! 引ける辺の集合が非巡回であることは、`play::input::wiring` の
//! `the_edges_that_can_actually_be_drawn_are_still_acyclic` がカタログの全サービスで確かめる。
//! これが後で難しくすること: 「教習モードでは自動で繋ぐ」をやるなら規則ごと書き直しになる。

use sim_core::{Catalog, Graph, NodeId, Role, ServiceDef, Variant};

/// この2サービスの接続が意味を持つか（向きも含む）。手動配線の妥当性検査に使う。
///
/// 経路: `[CDN] → [LB] → [Compute/Serverless] → [DB | Queue]`、`Queue → [Serverless]`、
/// `[Compute/Serverless] → [アプリ層キャッシュ] → [DB]`。
/// CDN は LB が無ければ Storage を直接オリジンにできる。
///
/// Role では決められない（docs/46 §12）——`Role::Cache` は2つの位置に立つ（CloudFront は
/// 最前段の `Cache → LB`、ElastiCache は `Compute → Cache → Database` の中間）。Role 単位で
/// 両方を許すと `Cache → LB → Compute → Cache` の輪ができる。どちらの位置かは
/// [`ServiceDef::edge_cache`] が宣言する（docs/46 §11）。そのため Role の表だけでは引ける辺が
/// 分からない。輪が無いことは `play::input::wiring` の非巡回の試験がサービス単位で確かめる。
///
/// `Storage → Queue|Serverless` は発火の辺（docs/41 §5-1）——通り道ではなく、置いたことを
/// きっかけに下流へ負荷が生まれる。書いた人は待たないので、入口のレイテンシにも可用性にも乗らない。
pub fn can_connect(from: &ServiceDef, to: &ServiceDef) -> bool {
    let pair = (from.role, to.role);
    let flow = match pair {
        // 入口の CDN だけが最前段に立つ——アプリ層のキャッシュを LB や S3 の前に置けると輪が戻る
        (Role::Cache, Role::LoadBalancer) | (Role::Cache, Role::Storage) => from.edge_cache,
        // アプリの手前のキャッシュ（`Compute → Cache → Database`）。CDN にはこの2組を許さない。
        //
        // Serverless も同じ位置に立つ（[docs/48](../../../../docs/history/48-lambda-app-cache.md)。
        // VPC 内の Lambda は SDK で ElastiCache を使える）。サービス単位のままにする——
        // `(Serverless, Cache)` を Role 単位へ広げると `Lambda → CloudFront` が引けてしまう。
        //
        // シム側では LB から来た Lambda にしか効かない。キュー消費経路（`Queue → Lambda`）は
        // アプリ層キャッシュのモデルに参加させていない（`sim_core::sim::workers`・docs/48 §3）。
        // 引けるのに効かない組が在るということで、実物で使わないという主張ではない。
        (Role::Compute | Role::Serverless, Role::Cache) => !to.edge_cache,
        (Role::Cache, Role::Database) => !from.edge_cache,
        // Cache が絡まない組は Role で決まってよい（docs/46 §11 の線引き）
        _ => matches!(
            pair,
            (Role::LoadBalancer, Role::Compute)
                | (Role::LoadBalancer, Role::Serverless)
                | (Role::Compute, Role::Database)
                | (Role::Compute, Role::Queue)
                | (Role::Queue, Role::Serverless)
                | (Role::Serverless, Role::Database)
                // アプリからモデルを呼ぶ（docs/60 §3.4）。`Compute` と `Serverless` の両方から。
                // `Inference` から出る組は書かない——終端なので、書かないことで輪ができない。
                // `Queue → Inference`（非同期）は docs/60 §8
                | (Role::Compute, Role::Inference)
                | (Role::Serverless, Role::Inference)
        ),
    };
    flow || is_event_edge(from.role, to.role)
}

/// variant まで見た接続の可否（docs/57 §4.3）。[`can_connect`]（サービス同士がこの向きに
/// 流れるか）のうえで、この型では引けない組を除く。
///
/// 狭めるだけで、`can_connect` が false のものを true にしない
/// （`a_variant_only_ever_narrows_what_can_connect` が全サービス×全 variant で確かめる）。
/// だから非巡回の試験はサービス単位の [`can_connect`] で足りる。
///
/// 接続の答えが2段なので、`can_connect` だけで「引ける」と判断すると間違う。
/// 画面から引く道（`link_action` と `CityGraph::connect`）は必ずこちらを通す。
pub fn can_connect_variant(from: (&ServiceDef, &Variant), to: (&ServiceDef, &Variant)) -> bool {
    can_connect(from.0, to.0) && variant_allows(from, to.0)
}

/// variant が配り先を狭める表（docs/57 §4.3）。
///
/// - `sns` の `fifo` → SQS だけ。公式: *"Only Amazon SQS queues can receive notifications from
///   an Amazon SNS FIFO topic."* 標準 Queue も購読できる（順序が保たれないだけ）ので、受け側の
///   variant では絞らない。`FIFO Topic → Lambda` が引けると、実デプロイできない構成を正常に見せる。
///
/// `_ => true` なのはサービス ID が文字列だから（Role の `match` の規律とは別）。足し忘れが
/// 試験に出ないので、新しい制約は必ず試験を対にして書く。
fn variant_allows(from: (&ServiceDef, &Variant), to: &ServiceDef) -> bool {
    match (from.0.id.as_str(), from.1.id.as_str()) {
        ("sns", "fifo") => to.role == Role::Queue,
        _ => true,
    }
}

/// 発火の辺か。判断は [`sim_core::is_event_edge`] の1本（docs/56 §4。シムと写しを持つと、
/// 片方だけ直して「繋げるのに流れない」辺ができる）。
///
/// ここは呼び出し側のために残した名前——[`can_connect`]・線の描き方（`rendering::traffic`）・
/// 配線中の文言（`input::wiring::link_action`）がこの名前で呼ぶ。
pub(crate) fn is_event_edge(from: Role, to: Role) -> bool {
    sim_core::is_event_edge(from, to)
}

/// 入口から終端への Role の並び順（docs/06 §3 の経路と同じ向き）。パレットの見出しがこれで並ぶ
/// （`play/ui/palette.rs`）。盤面の席は [`service_flow_rank`] が決める（`Role::Cache` が2つの
/// 位置に立つため）。パレットでは CloudFront と ElastiCache が同じ `CACHE` 見出しに並ぶ（docs/46 §12.6）。
///
/// 全変種を書き出す——`_ =>` にすると、新しい Role が黙って末尾へ回る。
pub fn role_flow_rank(role: Role) -> u8 {
    match role {
        Role::Cache => 0,
        Role::LoadBalancer => 1,
        Role::Compute => 2,
        Role::Serverless => 3,
        // 配るものは処理の後・溜めるものの前（docs/56 §4）——S3 や Lambda が発火して配る。
        // `Queue` の直前なのは、どちらも次へ渡すもので、溜めるか配るかだけが違うから
        Role::EventRouter => 4,
        Role::Queue => 5,
        // モデルは終端（docs/60 §3.4）。`Database` の前なのは、アプリが問い合わせる先として
        // データ層と同じ側に立つから
        Role::Inference => 6,
        Role::Database => 7,
        Role::Storage => 8,
        // 見張るもの（docs/68 §2 ②）は要求の流れの中に席が無いので、列の外（末尾）に出す。
        // 先頭に置かない——入口だと読める位置は嘘になる。
        Role::Observability => 9,
    }
}

/// Role の席の刻み（[`service_flow_rank`] が [`role_flow_rank`] を何倍するか）。
/// 空けてあるのは Role の間に席を作るため（アプリ層のキャッシュが入る）。
pub(crate) const ROLE_SEAT_STRIDE: u8 = 10;

/// 入口から終端への並び順をサービス単位で返す（docs/46 §12）。盤面の席（取り込み時の並び）は
/// これで決める——`Role::Cache` が2つの位置に立つので [`role_flow_rank`] では足りない。
///
/// アプリ層のキャッシュは Database の直前に置く——目的が DB の手前で受けて負荷を下げることで、
/// 隣り合っていれば盤面でその意図が読める。
///
/// [`role_flow_rank`] と尺度が違うので混ぜて比べない（パレットと盤面で並びが一致しない）。
pub fn service_flow_rank(def: &ServiceDef) -> u8 {
    // アプリ層のキャッシュだけが Role の席から外れる。`Database` の席から引いて出す
    // （直書きすると、Role の並びを変えたときに取り残される）
    if def.role == Role::Cache && !def.edge_cache {
        return role_flow_rank(Role::Database) * ROLE_SEAT_STRIDE - ROLE_SEAT_STRIDE / 2;
    }
    role_flow_rank(def.role) * ROLE_SEAT_STRIDE
}

/// このノードが `scope=Global`（リージョンに属さないエッジ網＝CloudFront）か。
pub(crate) fn is_global(catalog: &Catalog, graph: &Graph, id: NodeId) -> bool {
    graph
        .node(id)
        .and_then(|n| catalog.resolve(&n.service))
        .is_some_and(|(def, _)| def.scope == sim_core::Scope::Global)
}

/// このノードの有効リージョン。シム側 `resolve_nodes` と同じ規則で解決する:
///
/// - `scope=Global`（CloudFront）→ `None`（エッジ網なのでどこにも属さない）
/// - それ以外 → ノードの指定、無ければ既定リージョン
///
/// 生の `node.region` で比べると、`None`（既定）と同じリージョンの `Some(...)` が別扱いになり、
/// 同じ場所なのに繋げなくなる。
pub(crate) fn effective_region<'a>(
    catalog: &Catalog,
    graph: &'a Graph,
    default_region: Option<&'a str>,
    id: NodeId,
) -> Option<&'a str> {
    let node = graph.node(id)?;
    let (def, _) = catalog.resolve(&node.service)?;
    if def.scope == sim_core::Scope::Global {
        return None;
    }
    node.region.as_deref().or(default_region)
}

/// この2ノードを繋いでよいリージョン関係か（docs/07 §10.2-1）。
///
/// ここが判定の正本。手動配線も取り込みの配線もここを通す——別々に書くと、どれか1つが
/// リージョンを跨ぐ線を黙って引く（`Graph::connect` を直に呼ぶと迂回になる）。
pub(crate) fn regions_allow_link(
    catalog: &Catalog,
    graph: &Graph,
    default_region: Option<&str>,
    from: NodeId,
    to: NodeId,
) -> bool {
    // Globalスコープ（CloudFront）はエッジ網なので、どのリージョンのオリジンへも繋げる（§10.2-6）
    if is_global(catalog, graph, from) || is_global(catalog, graph, to) {
        return true;
    }
    effective_region(catalog, graph, default_region, from)
        == effective_region(catalog, graph, default_region, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog {
        Catalog::slice_default()
    }

    /// カタログの定義を id で引く（接続規則はサービス単位なので試験もサービスで書く）。
    fn def<'a>(c: &'a Catalog, id: &str) -> &'a ServiceDef {
        c.service(id)
            .unwrap_or_else(|| panic!("{id} がカタログに無い"))
    }

    /// S3 を発火源として引ける（docs/41 §5-1）。向きは片方向。
    #[test]
    fn storage_can_be_wired_as_an_event_source() {
        let c = catalog();
        let can = |a: &str, b: &str| can_connect(def(&c, a), def(&c, b));
        assert!(can("s3", "sqs"));
        assert!(can("s3", "lambda"));
        // 逆向きは無い
        assert!(!can("sqs", "s3"));
        assert!(!can("lambda", "s3"));
        // Compute や DB へは繋げない（発火先は非同期に受けられる2つだけ）
        assert!(!can("s3", "ec2"));
        assert!(!can("s3", "rds"));
    }

    #[test]
    fn connection_validity_follows_the_pipeline_direction() {
        let c = catalog();
        let can = |a: &str, b: &str| can_connect(def(&c, a), def(&c, b));
        assert!(can("alb", "ec2"));
        assert!(can("ec2", "rds"));
        assert!(can("sqs", "lambda"));
        assert!(can("cloudfront", "s3"));

        // 経路を飛ばす・逆向き・自明に無意味な組み合わせは拒否
        assert!(!can("alb", "rds"), "LB→DB直結は不可");
        assert!(!can("rds", "ec2"), "逆向きは不可");
        assert!(!can("ec2", "alb"));
        assert!(!can("s3", "rds"));
    }

    // =========================================================================
    // Cache は2つの位置に立つ（docs/46 §12）
    // =========================================================================

    /// 入口の CDN は最前段にだけ立つ（`Compute → CloudFront` を許すと輪ができる）。
    #[test]
    fn a_cdn_sits_in_front_of_everything_and_nowhere_else() {
        let c = catalog();
        let can = |a: &str, b: &str| can_connect(def(&c, a), def(&c, b));
        assert!(can("cloudfront", "alb"), "CDN → LB");
        assert!(can("cloudfront", "s3"), "CDN → Storage（LB が無い構成）");
        assert!(
            !can("ec2", "cloudfront"),
            "⚠️ **CDN はアプリの後ろに立たない**"
        );
        assert!(
            !can("cloudfront", "rds"),
            "⚠️ **CDN は DB のキャッシュではない**"
        );
    }

    /// アプリ層のキャッシュは中間にだけ立つ。
    #[test]
    fn an_app_layer_cache_sits_between_the_worker_and_the_database() {
        let c = catalog();
        let can = |a: &str, b: &str| can_connect(def(&c, a), def(&c, b));
        assert!(can("ec2", "elasticache"), "Compute → Cache");
        assert!(can("elasticache", "rds"), "Cache → Database");
        // `Cache → LB` を許すと `Compute → Cache → LB → Compute` が回る
        assert!(
            !can("elasticache", "alb"),
            "⚠️ **アプリ層のキャッシュを LB の前に置かせない**"
        );
        assert!(
            !can("elasticache", "s3"),
            "⚠️ **アプリ層のキャッシュは S3 のオリジンを持たない**"
        );
    }

    /// アプリ層のキャッシュには Compute も Serverless も繋がる
    /// （[docs/48](../../../../docs/history/48-lambda-app-cache.md)）。
    ///
    /// 起点はカタログの項目（docs/47 §5.1）——サービス名を直書きすると、次に足したワーカーや
    /// キャッシュがこの試験から漏れる（docs/46 §12.8）。土台に CDN が居ることも先に確かめる
    /// ——居ないと `!to.edge_cache` を常に真へ壊しても素通りする。
    #[test]
    fn every_worker_reaches_the_app_layer_cache_and_none_of_them_reaches_the_cdn() {
        let c = catalog();
        let pick = |f: &dyn Fn(&ServiceDef) -> bool| -> Vec<&ServiceDef> {
            c.services.iter().filter(|d| f(d)).collect()
        };
        let workers = pick(&|d| matches!(d.role, Role::Compute | Role::Serverless));
        let app_caches = pick(&|d| d.role == Role::Cache && !d.edge_cache);
        let edge_caches = pick(&|d| d.role == Role::Cache && d.edge_cache);
        // 前提が消えたら鳴らない試験になるので、土台を先に確かめる
        assert!(
            workers.iter().any(|d| d.role == Role::Compute)
                && workers.iter().any(|d| d.role == Role::Serverless),
            "土台: Compute と Serverless が両方カタログに要る（実際: {:?}）",
            workers.iter().map(|d| d.id.as_str()).collect::<Vec<_>>()
        );
        assert!(
            !app_caches.is_empty() && !edge_caches.is_empty(),
            "土台: アプリ層のキャッシュと入口のキャッシュが両方要る"
        );
        for w in &workers {
            for cache in &app_caches {
                assert!(
                    can_connect(w, cache),
                    "⚠️ **{} → {} が引けない**——アプリ層のキャッシュはワーカーの手前に立つ",
                    w.id,
                    cache.id
                );
            }
            for cdn in &edge_caches {
                assert!(
                    !can_connect(w, cdn),
                    "⚠️ **{} → {} が引けてしまう**——CDN はワーカーの後ろに立たない",
                    w.id,
                    cdn.id
                );
            }
        }
    }

    /// 盤面の席はサービスで決まる（docs/46 §12）。アプリ層のキャッシュは Compute と Database の間。
    #[test]
    fn the_app_layer_cache_takes_its_seat_between_the_worker_and_the_database() {
        let c = catalog();
        let rank = |id: &str| service_flow_rank(def(&c, id));
        assert!(rank("cloudfront") < rank("alb"), "CDN は最前段のまま");
        assert!(rank("ec2") < rank("elasticache"));
        assert!(rank("elasticache") < rank("rds"));
        // 既存の相対順は保つ
        let flow = ["cloudfront", "alb", "ec2", "lambda", "sqs", "rds", "s3"];
        let ranks: Vec<u8> = flow.iter().map(|id| rank(id)).collect();
        let mut sorted = ranks.clone();
        sorted.sort_unstable();
        assert_eq!(ranks, sorted, "既存の並びが崩れた: {ranks:?}");
    }

    // =========================================================================
    // variant が接続を狭める（docs/57 §4.3）
    // =========================================================================

    /// カタログの定義と variant を id で引く。
    fn dv<'a>(c: &'a Catalog, id: &str, variant: &str) -> (&'a ServiceDef, &'a Variant) {
        let d = def(c, id);
        let v = d
            .variant(variant)
            .unwrap_or_else(|| panic!("{id}/{variant} がカタログに無い"));
        (d, v)
    }

    /// 公式: *"Only Amazon SQS queues can receive notifications from an Amazon SNS FIFO topic."*
    #[test]
    fn a_fifo_topic_can_only_deliver_to_a_queue() {
        let c = catalog();
        // 標準トピックはどちらへも配れる——対にしないと「全部禁止」でも通る
        assert!(can_connect_variant(
            dv(&c, "sns", "standard"),
            dv(&c, "sqs", "standard")
        ));
        assert!(can_connect_variant(
            dv(&c, "sns", "standard"),
            dv(&c, "lambda", "mem-128")
        ));
        assert!(can_connect_variant(
            dv(&c, "sns", "fifo"),
            dv(&c, "sqs", "standard")
        ));
        assert!(
            !can_connect_variant(dv(&c, "sns", "fifo"), dv(&c, "lambda", "mem-128")),
            "⚠️ **FIFO トピックから Lambda を購読させられてしまう**（実物では作れない）"
        );
        // 標準 Queue も購読できる（順序が保たれないだけ）——受け側では絞らない
        for q in c.service("sqs").expect("sqs").variants.iter() {
            assert!(
                can_connect_variant(dv(&c, "sns", "fifo"), (def(&c, "sqs"), q)),
                "⚠️ **受け側の variant で絞っている**: sqs/{}",
                q.id
            );
        }
    }

    /// variant は狭めるだけ。破れると、サービス単位で見ている非巡回の試験が意味を失う。
    #[test]
    fn a_variant_only_ever_narrows_what_can_connect() {
        let c = catalog();
        for a in &c.services {
            for b in &c.services {
                let wide = can_connect(a, b);
                for va in &a.variants {
                    for vb in &b.variants {
                        let narrow = can_connect_variant((a, va), (b, vb));
                        assert!(
                            !narrow || wide,
                            "⚠️ **variant が辺を増やした**: {}/{} → {}/{}",
                            a.id,
                            va.id,
                            b.id,
                            vb.id
                        );
                    }
                }
            }
        }
    }

    /// 狭める表が空回りしていない（上の試験は `variant_allows` が常に true でも通るので対にする）。
    #[test]
    fn at_least_one_pair_is_actually_narrowed_by_its_variant() {
        let c = catalog();
        let narrowed: Vec<String> = c
            .services
            .iter()
            .flat_map(|a| c.services.iter().map(move |b| (a, b)))
            .filter(|(a, b)| can_connect(a, b))
            .flat_map(|(a, b)| {
                a.variants.iter().flat_map(move |va| {
                    b.variants
                        .iter()
                        .filter(move |vb| !can_connect_variant((a, va), (b, vb)))
                        .map(move |vb| format!("{}/{} → {}/{}", a.id, va.id, b.id, vb.id))
                })
            })
            .collect();
        assert_eq!(
            narrowed,
            vec![
                "sns/fifo → lambda/mem-128".to_string(),
                "sns/fifo → lambda/mem-128-arm64".to_string(),
                "sns/fifo → lambda/mem-1024".to_string(),
                "sns/fifo → lambda/mem-1024-arm64".to_string()
            ],
            "⚠️ **狭まる組が変わった**（増やすなら docs/57 §4.3 に理由を書くこと）"
        );
    }
}
