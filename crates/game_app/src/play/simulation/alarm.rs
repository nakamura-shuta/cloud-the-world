//! 警報から原因の建物へ連れて行く（docs/14「警報から原因ノードへの導線」）。
//!
//! ここは「何が起きているか」を建物ごとに列挙する純関数。押したときに選択とカメラを動かすのは
//! `play::ui::panels::alert`。
//!
//! 警報の種別で列挙を絞らない（2026-08-02 利用者指定で門も対象）——同時に複数の問題が起きている
//! のが普通で、片方だけ直して再開するとすぐまた止まる。いま盤面に在る問題を全部出す。

use sim_core::{Graph, NodeId, NodeStat, RegionConcurrency};

/// 何が起きているか。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CauseKind {
    /// 門（SG）が閉じている。通れないので他が健全でも流れない
    GateClosed,
    /// 並行実行の枠で弾かれている（docs/19 §4）。容量ではなく枠の問題
    ConcurrencyThrottled,
    /// `Timeout` を超えて失敗している（docs/22 §4.1）。処理が長いか `Timeout` が短い
    TimedOut,
    /// 容量を超えた。増強するか分散する
    Overloaded,
    /// キューに溜まっている。処理する側を足す
    QueuePiling,
}

impl CauseKind {
    /// 並び順。小さいほど先に出す。
    ///
    /// - 門が先頭——閉じていると、過負荷を直して再開しても同じ場所で止まる。
    /// - 並行実行は過負荷より前（docs/19 §11-B）——枠で弾かれているときにタイプを上げても直らない。
    ///   「容量を増やす」という誤った対処へ誘導しない。
    /// - タイムアウトは並行実行の後・過負荷の前（docs/22 §4.1）——枠で弾かれた呼び出しはそもそも
    ///   始まらないのでタイムアウトしようがなく、一方でタイプを上げても直らない。
    pub fn rank(self) -> u8 {
        match self {
            CauseKind::GateClosed => 0,
            CauseKind::ConcurrencyThrottled => 1,
            CauseKind::TimedOut => 2,
            CauseKind::Overloaded => 3,
            CauseKind::QueuePiling => 4,
        }
    }

    /// なぜ止めたか。止めた時点の話なので過去形で言う——直した後もこの行は残る。
    pub fn stopped_by(self) -> &'static str {
        match self {
            CauseKind::GateClosed => "閉じている門（赤いバー）で、通信が止まりました",
            CauseKind::ConcurrencyThrottled => {
                "Lambda の同時に実行できる数が上限に達し、呼び出しが断られました"
            }
            // 短くなって成功することは無いと言い切る（docs/22 §4.1）
            CauseKind::TimedOut => "制限時間（Timeout）を超えた呼び出しが、失敗しました",
            CauseKind::Overloaded => "処理が追いつかない建物が出ました",
            CauseKind::QueuePiling => "キューに、処理待ちの仕事がたまりました",
        }
    }

    /// この種別に対して人がすること。
    ///
    /// 「プロパティ」は設計中しか編集できない——止めたまま直せるように書くと、押せない欄を探させる。
    /// 過負荷は依頼で許されている操作が違うので、画面では [`remedy`] を通す。
    pub fn advice(self) -> &'static str {
        match self {
            CauseKind::GateClosed => "建物を選び、「セキュリティ」で門を開けます",
            CauseKind::ConcurrencyThrottled => {
                "設計に戻り、「プロパティ」で直します: 予約を増やす／メモリを上げて処理時間を短くする／関数を分ける"
            }
            CauseKind::TimedOut => {
                "設計に戻り、「プロパティ」で直します: Timeout を伸ばす／メモリを上げて処理時間を短くする／処理を分ける"
            }
            CauseKind::Overloaded => "タイプを上げるか、同じ役割の建物を追加します",
            // 自動配線は無い（docs/47）ので「置けば繋がる」と言わない
            CauseKind::QueuePiling => {
                "処理する側（Lambda など）を追加し、キューから線を引いてつなぎます"
            }
        }
    }
}

/// この依頼でできる直し方（純関数）。窓の本文と、原因の行のホバーが同じ1本を読む。
///
/// 過負荷だけは依頼によって変わる——置けない建物を「足して」と言うと、一覧に無いものを探させる。
pub fn remedy(
    kind: CauseKind,
    service: &str,
    mission: &sim_core::Mission,
    catalog: &sim_core::Catalog,
) -> String {
    if kind != CauseKind::Overloaded {
        return kind.advice().to_string();
    }
    let name = catalog
        .service(service)
        .map_or(service, |def| def.name.as_str());
    if mission.can_place(service) {
        format!("左の一覧から {name} を追加し、前後の建物と線でつなぎます")
    } else if mission.can_tune(service) {
        format!("{name} を選び、「予測に使うタイプ」で処理能力の高いタイプに変えます")
    } else {
        format!("この依頼では {name} を変えられません。前後の建物で、届く量を減らせないか見ます")
    }
}

/// 止まった理由の見出しを1つ選ぶ。
///
/// 順位は `CauseKind::rank()` が唯一の正本——ここで別の順を書かない（優先順を2か所に分けていた
/// ころ、原因一覧の並びは正しいのに見出しだけが誤った対処を指していた）。
/// 一覧は全件出す。これが決めるのは「何から言うか」だけ。
pub fn headline(
    gate_closed: bool,
    throttled: bool,
    timed_out: bool,
    overloaded: bool,
    queue_piling: bool,
) -> Option<CauseKind> {
    [
        (gate_closed, CauseKind::GateClosed),
        (throttled, CauseKind::ConcurrencyThrottled),
        (timed_out, CauseKind::TimedOut),
        (overloaded, CauseKind::Overloaded),
        (queue_piling, CauseKind::QueuePiling),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .map(|(_, kind)| kind)
    .min_by_key(|kind| kind.rank())
}

/// 盤面が発行するカスタムメトリクスの名前（[docs/68](../../../../../docs/68-cloudwatch.md) §2 ① 論点1）。
///
/// `CauseKind` ごと・リージョンごとに1本で、`Dimensions` は付けない。`AWS::CloudWatch::Alarm` の
/// `MetricName` に書く値で、プレイヤーが「どの原因を見張るか」を選ぶ唯一の欄。
/// 正本（CFn テンプレート）に出る値なので、表示用の日本語ではなく PascalCase に揃える。
impl CauseKind {
    /// この原因のメトリクス名。
    pub fn metric_name(self) -> &'static str {
        match self {
            CauseKind::GateClosed => "GateClosed",
            CauseKind::ConcurrencyThrottled => "ConcurrencyThrottled",
            CauseKind::TimedOut => "TimedOut",
            CauseKind::Overloaded => "Overloaded",
            CauseKind::QueuePiling => "QueuePiling",
        }
    }

    /// メトリクス名から引く。知らない名前は `None`——既定へ倒すと
    /// 「書いた覚えのない原因を見張る建物」ができる。
    pub fn from_metric_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.metric_name() == name)
    }

    /// 全種別。画面の選択肢と、この一覧を2か所に書かない。
    pub const ALL: [CauseKind; 5] = [
        CauseKind::GateClosed,
        CauseKind::ConcurrencyThrottled,
        CauseKind::TimedOut,
        CauseKind::Overloaded,
        CauseKind::QueuePiling,
    ];
}

/// この観測がいま鳴らしている原因（純関数）。並びは [`CauseKind::rank`] の順。
///
/// 「鳴っているか」の判断はここ1本——[`causes`] もこれを使う。見張るもの（docs/68）が
/// 別に数え直すと、警報の一覧と食い違う。
pub fn kinds_of(stat: &NodeStat) -> Vec<CauseKind> {
    let mut out = Vec::new();
    if !stat.gate_open {
        out.push(CauseKind::GateClosed);
    }
    if stat.throttled_rps > THROTTLE_NOISE {
        out.push(CauseKind::ConcurrencyThrottled);
    }
    if stat.timed_out_rps > TIMED_OUT_NOISE {
        out.push(CauseKind::TimedOut);
    }
    if stat.overloaded {
        out.push(CauseKind::Overloaded);
    }
    if stat.queue_len > BACKLOG_NOISE {
        out.push(CauseKind::QueuePiling);
    }
    out
}

/// 原因1件。どの建物かが分かる形で持つ。
#[derive(Debug, Clone, PartialEq)]
pub struct Cause {
    /// 押したらここを選ぶ。`on_board` が偽なら押させない
    pub node: NodeId,
    /// いま盤面に居るか。
    ///
    /// 観測は直前の tick のもので、その後に撤去されていることがある。居ないものを押させると
    /// 存在しない `NodeId` が選択に残り、カメラも寄れない。原因としては出す（黙って消すと、
    /// なぜ止まったか分からなくなる）
    pub on_board: bool,
    /// 一覧の行に出す呼び名（`Instance1（ec2 t3.micro）`）。組むのは
    /// [`crate::play::placement::naming::building`] だけ
    pub name: String,
    /// 何がどれだけ（`143%` / `滞留 4200`）
    pub detail: String,
    pub kind: CauseKind,
}

/// キューの滞留を「在る」とみなす下限。
///
/// シムの警報と同じ考え方（`run.rs` の `blocked_rps > 0.5`）——浮動小数の残りかすを
/// 問題として出さないためだけの境。
const BACKLOG_NOISE: f64 = 0.5;

/// 枠で弾かれた量を「在る」とみなす下限。Blocked と同じ閾値（docs/19 §11-B）。
pub(crate) const THROTTLE_NOISE: f64 = 0.5;

/// タイムアウトを「在る」とみなす下限。Blocked と同じ閾値。
pub(crate) const TIMED_OUT_NOISE: f64 = 0.5;

/// いま盤面で起きている問題を、直すべき順に並べる（純関数）。
///
/// `stats` は直近の tick の観測、`graph` は名前と予約を引くため、`regions` は未予約が
/// 分け合っている共有プールを引くため（docs/19 §11-B）。
/// 盤面から消えたノードの観測が混ざっていても落とさずに出す——名前が引けないだけで、
/// 原因であることは変わらない。
pub fn causes(
    stats: &[NodeStat],
    graph: &Graph,
    bindings: &iac_core::NodeBindings,
    regions: &[RegionConcurrency],
) -> Vec<Cause> {
    let mut out: Vec<Cause> = Vec::new();
    for stat in stats {
        let on_board = graph.node(stat.id).is_some();
        // 呼び名を組むのは `naming::building` の1本（docs/50 §3.1）——ここで綴ると、総覧と違う名前になる
        let name = crate::play::placement::naming::building(graph, bindings, stat.id);

        // 鳴っているかの判断は `kinds_of` の1本。ここが決めるのは「どう言うか」だけ
        for kind in kinds_of(stat) {
            let detail = match kind {
                // 止まった後に開けた門を「閉じています」と言わない——観測は止まった時点のもの
                CauseKind::GateClosed => {
                    if graph.node(stat.id).is_some_and(|n| n.gate_open) {
                        "門が閉じていました（いまは開いています）".to_string()
                    } else {
                        "門が閉じています".to_string()
                    }
                }
                // 枠で弾かれた理由の文言はインスペクタと同じ1本（`inspector::concurrency_detail`）——
                // 「この関数の値」と「リージョンの共有資源」の分け方を2か所に書くと食い違う
                CauseKind::ConcurrencyThrottled => crate::play::ui::inspector::concurrency_detail(
                    stat.id,
                    graph.node(stat.id).and_then(|n| n.reserved_concurrency),
                    stat.in_flight,
                    regions,
                ),
                CauseKind::TimedOut => format!("{:.0}件/秒 がタイムアウト", stat.timed_out_rps),
                // 割合で出す（「過負荷」だけだと、あと少しなのか倍要るのか分からない）。桁の規則は
                // 右パネルと同じ1本（docs/50 §4.2 判断3）——別々に書くと警報が `1%`、右パネルが `0.8%` になる
                CauseKind::Overloaded => {
                    crate::play::ui::inspector::utilization(stat.utilization).text
                }
                CauseKind::QueuePiling => format!("処理待ち {:.0}件", stat.queue_len),
            };
            out.push(Cause {
                node: stat.id,
                name: name.clone(),
                detail,
                kind,
                on_board,
            });
        }
    }
    // 種別の順 → 同種の中は重いものから（過負荷は割合、滞留は本数）
    out.sort_by(|a, b| {
        a.kind
            .rank()
            .cmp(&b.kind.rank())
            .then_with(|| severity(b, stats).total_cmp(&severity(a, stats)))
            .then_with(|| a.node.0.cmp(&b.node.0))
    });
    out
}

/// 同じ種別の中での重さ。観測から引く——`detail` の字面を読み直さない。
fn severity(cause: &Cause, stats: &[NodeStat]) -> f64 {
    let Some(stat) = stats.iter().find(|s| s.id == cause.node) else {
        return 0.0;
    };
    match cause.kind {
        // 閉じているかは二値なので、同種の中では順序を付けない（`NodeId` 順に落ちる）
        CauseKind::GateClosed => 0.0,
        CauseKind::ConcurrencyThrottled => stat.throttled_rps,
        CauseKind::TimedOut => stat.timed_out_rps,
        CauseKind::Overloaded => stat.utilization,
        CauseKind::QueuePiling => stat.queue_len,
    }
}
