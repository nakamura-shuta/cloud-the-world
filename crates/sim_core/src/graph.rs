use crate::catalog::{Elastic, ServiceRef};

/// 保存できる（`Serialize`/`Deserialize`）——`iac_core` の `NodeBinding` が
/// これを持ち、セーブに入るため（docs/17 §5）。シムの側では使っていない。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct NodeId(pub u32);

/// このノードへ入る外部リクエスト（docs/25 §4）。
///
/// # なぜ `Node` に置くか
///
/// `Node.workload` と同じ棚——どちらも「保存されるが CFn には書かれない純シム入力」で、
/// CFn に「需要」という概念が無い以上、同じ値を決めようとする導出が無い（docs/25 §3）。
/// 射影は触らず、ノード撤去で自然に消える。
///
/// # ジョブとの違い
///
/// ジョブ（[`ResolvedJob`](crate::ResolvedJob)）は内部負荷（可用性の対象外）だが、こちらは
/// ユーザーリクエストの入口なので可用性に数える。混ぜると、外から来た量と内で湧いた量が
/// 同じ数字に溶ける。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrafficSource {
    /// 1秒あたりの外部リクエスト数。有限かつ正——0 にしたいなら入口ごと外す（`None` にする）。
    /// 1ノードに1件で、同じ入口への複数の需要は rps を足せば表せる
    pub rps: f64,
}

impl TrafficSource {
    /// シムへ載せられる値か。丸めない——`0` も負も NaN も「入口が無い」とは
    /// 意味が違うので、直す（外す）のは値を作った側の仕事である。
    pub fn is_valid(&self) -> bool {
        self.rps.is_finite() && self.rps > 0.0
    }
}

/// 1呼び出しあたりのトークン量（docs/60 §3.1）。
///
/// [`TrafficSource`] と同じ棚——保存されるが CFn には書かれない純シム入力。プロンプトの長さは
/// AWS の設定ではない（どこにも書く欄が無い）。
///
/// - variant にしない: モデルを変えると単価は変わるが、プロンプトの長さは変わらない（別の軸）。
/// - [`crate::mission::Workload`] に混ぜない: `Workload` は軸（CPU/IO/…）の消費で、トークンは
///   「量」であって「軸」ではない。混ぜると `AxisConsumption` の意味が壊れる。
/// - 既定は AWS の事実ではない: [`TokenUsage::GAME_DEFAULT`] はゲームの初期仮定で、出典のある
///   値ではない（docs/60 §3.1.1）。
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TokenUsage {
    /// 1呼び出しあたりの入力トークン数。有限かつ非負
    pub input_per_request: f64,
    /// 1呼び出しあたりの出力トークン数。有限かつ非負
    pub output_per_request: f64,
}

impl TokenUsage {
    /// 置いた直後の値（docs/60 §3.1）。
    ///
    /// 0 にしない——0 だと料金が出ず、「無料のサービス」に見える。出典のある値ではなく、
    /// 代表的な長さとして置いただけ（短い問い合わせと、その倍くらいの答え）。
    pub const GAME_DEFAULT: TokenUsage = TokenUsage {
        input_per_request: 1000.0,
        output_per_request: 500.0,
    };

    /// シムへ載せられる値か。丸めない——負や NaN は「未設定」とは意味が違う。
    ///
    /// 0 は許す（[`TrafficSource`] と違う）——「入力だけで出力が無い」構成（分類・埋め込み）が
    /// 在りうるためで、両方 0 でも「呼んでいるが無料」は表現として正しい（実物でも 0 トークンなら 0 円）。
    pub fn is_valid(&self) -> bool {
        self.input_per_request.is_finite()
            && self.input_per_request >= 0.0
            && self.output_per_request.is_finite()
            && self.output_per_request >= 0.0
    }
}

impl Default for TokenUsage {
    fn default() -> Self {
        Self::GAME_DEFAULT
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: NodeId,
    pub service: ServiceRef,
    /// セキュリティグループの簡易表現「門」。閉じているとインバウンドが全てBlockedになる
    pub gate_open: bool,
    /// 配置リージョン（docs/07 §10）。None = ミッション既定リージョン、または Global サービス。
    pub region: Option<String>,
    /// このノードでの1リクエストあたり処理負荷（docs/07 §9.1）。
    /// None = 4軸すべて 1.0（互換規則）
    pub workload: Option<crate::mission::Workload>,
    /// 予約した並行実行数（docs/19 §7）。`None` = 未予約＝アカウントの未予約プールを共有、
    /// `Some(n)` = その関数専用の枠（`Some(0)` は全拒否）。
    ///
    /// `IaCProperties` は持ち込まない（依存の向き・docs/18 §2）——台帳の値をここへ写すのは
    /// `game_app` の射影の仕事で、`sim_core` はどこから来た数かを知らない。
    ///
    /// 効くのは Serverless だけ（アカウント枠は Lambda の資源）。他の Role に入っていても
    /// `sim/admission.rs` の `admit_serverless` が Role で絞る（そこ1か所が判断）
    pub reserved_concurrency: Option<u32>,
    /// 常時ウォームな実行環境の数（docs/21）。`None` = 設定なし。
    ///
    /// 正本の `Alias`/`Version` の `ProvisionedConcurrencyConfig` を写すのは `game_app` の射影の仕事
    /// （docs/21 §2.5）。効くのは Serverless だけ（`reserved_concurrency` と同じ理由）
    pub provisioned_concurrency: Option<u32>,
    /// 実行時間の上限（秒）（docs/22 §4.1）。`None` = 上限なし。
    ///
    /// `duration` の上限ではない——超えた呼び出しは短縮して成功せず失敗する。
    /// 枠を握る時間だけが `min(実行時間, Timeout)` で頭打ちになる
    pub timeout_sec: Option<f64>,
    /// `/tmp` の容量（MB）（docs/22 §2.3）。`None` = 既定512MB。512MB を超えたぶんだけ追加課金される
    pub ephemeral_storage_mb: Option<u32>,
    /// このノードへの外部リクエストの入口（docs/25 §4）。`None` = 入口ではない。
    ///
    /// 接続から推測しない——付けたノードだけが入口。入次数0のような構造推定を入れると、
    /// 「何が入口か」の判定規則が二重計上の温床になる（docs/25 §5）。器だけ持ち、置くのは `game_app` の仕事
    pub traffic: Option<TrafficSource>,
    /// 台数の範囲とポリシー（docs/43 段2）。`None` = カタログの `Elastic` を使う。
    ///
    /// 正本の `AutoScalingGroup.MinSize` / `MaxSize` を写すのは `game_app` の射影の仕事。
    /// `max_units > 0` はここでも要る——カタログの読み込み検証と同じ不変条件で、0台で回る
    /// ノードは意味を持たない（`iac_core::elastic` が弾いている）。
    pub elastic: Option<Elastic>,
    /// `rate(...)` から導いた発火の量（rps・docs/56 §5.1）。`None` = スケジュール無し。
    ///
    /// `traffic` と足す（[`crate::sim::event_inflow`]）——人が打った量とは別の口。`traffic` へ畳むと、
    /// 人が打った値を上書きするか、式の値を人が消せるかのどちらかになる（docs/56 §5.1「設定値は消さない」）。
    /// `cron(...)` では入らない（換算しないと決めてある。0 にもしない）。
    ///
    /// 正本の `Events::Rule.ScheduleExpression` を読むのは `game_app` の射影の仕事。
    /// 効くのは EventRouter だけ（他の Role に入っていても [`crate::sim::event_inflow`] が絞る）。
    pub schedule_rps: Option<f64>,
    /// 人が打った発火の量が効くか（docs/56 §5.1）。既定 `true`。
    ///
    /// `traffic` を消さずに効力だけ止めるための口——正本から `EventPattern` が消えたら外からの
    /// 出来事は1つも届かないが、打った値は残す（§5.1「設定値は消さない」——戻せば元の量で動く）。
    ///
    /// 既定が `true` なのは `sim_core` が正本を知らないから（`Graph` を直に組むテストや
    /// サンドボックスでは止める根拠が無い）。`game_app` では射影（`iac::projection::apply_event_entry`）
    /// が必ず書き直す。効くのは EventRouter だけ（[`crate::sim::event_inflow`] が絞る）。
    pub hand_events_enabled: bool,
    /// 開始台数（docs/43 段2）。`None` = 範囲の下限から始める。
    ///
    /// `min_units` とは限らない——正本の `DesiredCapacity` が読めたときはその値。範囲内かの判定は
    /// 写す側の仕事（`iac_core::elastic::start_units`）で、ここでは丸めない。
    pub start_units: Option<u32>,
    /// 1呼び出しあたりのトークン量（docs/60 §3.1）。`None` = [`TokenUsage::GAME_DEFAULT`] を使う。
    ///
    /// `traffic` / `workload` と同じ棚——CFn には書かれない（プロンプトの長さは AWS の設定ではない）。
    /// 効くのは `Role::Inference` だけ（`sim/workers.rs` の推論の勘定が絞る）。
    pub tokens: Option<TokenUsage>,
}

/// 配置された部品と接続の有向グラフ。
/// カタログには依存しない（ServiceRefの解決・Role判定は利用側=シムの責務）。
/// Vecベースで挿入順を保持する（シミュレーションの決定性のため順序が安定であること）。
#[derive(Debug, Clone, Default)]
pub struct Graph {
    nodes: Vec<Node>,
    edges: Vec<(NodeId, NodeId)>,
    /// 辺ごとのアクセス定義（docs/07 §11.2-1）。既定と同じ辺は載せないので、
    /// 空＝全辺が `EdgeSpec::default()`。
    ///
    /// ここが辺仕様の置き場である理由: ミッション RON の `edge_specs` は「初期辺の添字」
    /// キーだが、シムが受け取るのはプレイヤーが編集した後のグラフで、添字はもう対応しない。
    /// 辺の情報は辺と一緒に運ぶしかない（ノードの `workload` と同じ扱い）。
    edge_specs: Vec<(NodeId, NodeId, crate::mission::EdgeSpec)>,
    /// 正本から導いて引いた辺（docs/56 §4.3）——手で引いた辺と区別する。
    ///
    /// シムは読まない。「正本から消えたら辺も消す」を、手描きの辺を巻き添えにせずにやるためだけに在る
    /// （区別が無いと、全部消すか1つも消せないかの二択になる）。
    ///
    /// 辺と一緒に運ぶ（`edge_specs` と同じ理由）。`disconnect` と `remove_node` で一緒に落とす——
    /// 印だけ残ると、次に手で引いた辺が導出辺だと名乗る。
    derived_edges: Vec<(NodeId, NodeId)>,
    next_id: u32,
}

impl Graph {
    pub fn new() -> Self {
        Self::default()
    }

    /// ノードを追加する（リージョン未指定＝ミッション既定）。
    pub fn add_node(&mut self, service: ServiceRef) -> NodeId {
        self.add_node_in(service, None)
    }

    /// リージョンを指定してノードを追加する（docs/07 §10）。
    pub fn add_node_in(&mut self, service: ServiceRef, region: Option<String>) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        self.nodes.push(Node {
            id,
            service,
            gate_open: true,
            region,
            workload: None,
            reserved_concurrency: None,
            provisioned_concurrency: None,
            timeout_sec: None,
            ephemeral_storage_mb: None,
            traffic: None,
            schedule_rps: None,
            hand_events_enabled: true,
            elastic: None,
            start_units: None,
            tokens: None,
        });
        id
    }

    /// このノードの配置リージョンを設定する（サンドボックスの引っ越し・Scenario用）。
    pub fn set_region(&mut self, id: NodeId, region: Option<String>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.region = region;
                true
            }
            None => false,
        }
    }

    /// このノードの処理負荷プロファイルを設定する（Scenario/ミッションの node_workloads 用）。
    pub fn set_workload(&mut self, id: NodeId, workload: crate::mission::Workload) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.workload = Some(workload);
                true
            }
            None => false,
        }
    }

    /// 人が打った発火の量を効かせるか（docs/56 §5.1）。
    /// `set_traffic(None)` と混ぜない——あちらは値を消す。
    pub fn set_hand_events_enabled(&mut self, id: NodeId, enabled: bool) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.hand_events_enabled = enabled;
                true
            }
            None => false,
        }
    }

    /// `rate(...)` から導いた発火の量を当てる（docs/56 §5.1）。
    /// `set_traffic` と別——人が打った量を上書きしない。
    pub fn set_schedule_rps(&mut self, id: NodeId, rps: Option<f64>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.schedule_rps = rps;
                true
            }
            None => false,
        }
    }

    /// 台数の範囲と開始台数を設定する（docs/43 段2 の射影の受け口）。
    ///
    /// 一組で置く——範囲だけ差し替えて開始台数が前のまま残ると、範囲の外から始まる
    /// （`iac_core::elastic` が一組で決めている意味が消える）。
    pub fn set_elastic(
        &mut self,
        id: NodeId,
        elastic: Option<Elastic>,
        start: Option<u32>,
    ) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.elastic = elastic;
                n.start_units = start;
                true
            }
            None => false,
        }
    }

    /// 予約した並行実行数を設定する（docs/19 §7 の射影の受け口）。
    ///
    /// `None` を渡せば未予約へ戻る——プロパティを消したときも同じ道を通すため、
    /// 「設定する」と「消す」を別の API にしていない（片方だけ直す事故を作らない）。
    pub fn set_reserved_concurrency(&mut self, id: NodeId, reserved: Option<u32>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.reserved_concurrency = reserved;
                true
            }
            None => false,
        }
    }

    /// 常時ウォームな実行環境の数を設定する（docs/21 の射影の受け口）。
    ///
    /// `None` を渡せば設定なしへ戻る——`set_reserved_concurrency` と同じ形。
    pub fn set_provisioned_concurrency(&mut self, id: NodeId, provisioned: Option<u32>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.provisioned_concurrency = provisioned;
                true
            }
            None => false,
        }
    }

    /// 実行時間の上限を設定する（docs/22 §4.1 の射影の受け口）。
    pub fn set_timeout_sec(&mut self, id: NodeId, timeout: Option<f64>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.timeout_sec = timeout;
                true
            }
            None => false,
        }
    }

    /// `/tmp` の容量を設定する（docs/22 §2.3 の射影の受け口）。
    pub fn set_ephemeral_storage_mb(&mut self, id: NodeId, mb: Option<u32>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.ephemeral_storage_mb = mb;
                true
            }
            None => false,
        }
    }

    /// 1呼び出しあたりのトークン量を設定する（docs/60 §3.1）。
    /// `set_traffic` と同じ形——付けると外すを1本で受ける（`None` は「未設定」＝既定へ倒す）。
    pub fn set_tokens(&mut self, id: NodeId, tokens: Option<TokenUsage>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.tokens = tokens;
                true
            }
            None => false,
        }
    }

    /// 外部リクエストの入口を設定する（docs/25 §4 の受け口）。
    ///
    /// `None` を渡せば入口ではなくなる——「付ける」と「外す」を別の API にしない。
    /// 値の妥当性はここで見ない（[`TrafficSource::is_valid`] は呼び側が使う）——`Graph` は数の
    /// 出どころを知らないので、直すのも知っている側の仕事。
    pub fn set_traffic(&mut self, id: NodeId, traffic: Option<TrafficSource>) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.traffic = traffic;
                true
            }
            None => false,
        }
    }

    /// 門（SG簡易表現）の開閉。存在しないノードなら false。
    pub fn set_gate(&mut self, id: NodeId, open: bool) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(node) => {
                node.gate_open = open;
                true
            }
            None => false,
        }
    }

    /// ノードと、そのノードに接続する辺をすべて取り除く。
    pub fn remove_node(&mut self, id: NodeId) {
        self.nodes.retain(|n| n.id != id);
        self.edges.retain(|(a, b)| *a != id && *b != id);
        // 辺と一緒に定義も消す。残すと、同じidが再利用されない設計でも
        // 「消したはずの重い呼び出し」が将来の同じ組で復活しうる
        self.edge_specs.retain(|(a, b, _)| *a != id && *b != id);
        // 由来の印も一緒に消す（`disconnect` と同じ3つ）——`derived_edges()` が実在辺で絞るので
        // 表示は壊れないが、「辺と一緒に運ぶ」契約が崩れ、要らない由来が溜まる
        self.derived_edges.retain(|(a, b)| *a != id && *b != id);
    }

    /// 辺にアクセス定義を付ける（docs/07 §11.2-1）。辺が無ければ false。
    ///
    /// 既定と同じ定義は保持しない——「載っている＝既定と違う」を保てば、
    /// 空かどうかを見るだけで互換モードを判定できる。
    pub fn set_edge_spec(
        &mut self,
        from: NodeId,
        to: NodeId,
        spec: crate::mission::EdgeSpec,
    ) -> bool {
        if !self.edges.contains(&(from, to)) {
            return false;
        }
        self.edge_specs.retain(|(a, b, _)| (*a, *b) != (from, to));
        if spec != crate::mission::EdgeSpec::default() {
            self.edge_specs.push((from, to, spec));
        }
        true
    }

    /// この辺のアクセス定義（未設定なら既定＝1回・呼び出し先ノードのworkload）。
    pub fn edge_spec(&self, from: NodeId, to: NodeId) -> crate::mission::EdgeSpec {
        self.edge_specs
            .iter()
            .find(|(a, b, _)| (*a, *b) == (from, to))
            .map(|(_, _, s)| *s)
            .unwrap_or_default()
    }

    /// 既定と異なる定義が付いた辺（挿入順）。表示・検証用。
    pub fn edge_specs(&self) -> &[(NodeId, NodeId, crate::mission::EdgeSpec)] {
        &self.edge_specs
    }

    /// 有向辺を張る。自己辺・重複・存在しないノードは拒否して false を返す。
    pub fn connect(&mut self, from: NodeId, to: NodeId) -> bool {
        if from == to
            || self.node(from).is_none()
            || self.node(to).is_none()
            || self.edges.contains(&(from, to))
        {
            return false;
        }
        self.edges.push((from, to));
        true
    }

    pub fn disconnect(&mut self, from: NodeId, to: NodeId) {
        self.edges.retain(|e| *e != (from, to));
        self.edge_specs.retain(|(a, b, _)| (*a, *b) != (from, to));
        // 由来の印も落とす——残すと、次に同じ2点を手で引いたときに「正本から導いた辺」だと名乗る
        // （そして次の取り込みで黙って消える）
        self.derived_edges.retain(|e| *e != (from, to));
    }

    /// この辺は正本から導いて引いたと印を付ける（docs/56 §4.3）。
    /// 辺が無ければ何もしない（印だけが浮くのを防ぐ）。
    pub fn mark_derived(&mut self, from: NodeId, to: NodeId) -> bool {
        if !self.edges.contains(&(from, to)) {
            return false;
        }
        if !self.derived_edges.contains(&(from, to)) {
            self.derived_edges.push((from, to));
        }
        true
    }

    /// 正本から導いて引いた辺か。
    pub fn is_derived(&self, from: NodeId, to: NodeId) -> bool {
        self.derived_edges.contains(&(from, to))
    }

    /// 印そのものの一覧（実在辺で絞らない）——試験が「溜まっていない」ことを見るため。
    ///
    /// 表示や撤去には使わない（[`Graph::derived_edges`] を使う）——消えた辺の印がここに残って
    /// いたら、それはこちらの掃除漏れ。
    #[cfg(test)]
    pub(crate) fn derived_edges_raw(&self) -> &[(NodeId, NodeId)] {
        &self.derived_edges
    }

    /// 正本から導いて引いた辺の一覧（盤面の順）。
    pub fn derived_edges(&self) -> impl Iterator<Item = (NodeId, NodeId)> + '_ {
        self.edges
            .iter()
            .copied()
            .filter(|e| self.derived_edges.contains(e))
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// ノードのバリアント（インスタンスタイプ）を変更する。サービス自体は変わらない。
    /// バリアントの実在チェックはカタログを持つ利用側の責務。
    pub fn set_variant(&mut self, id: NodeId, variant: &str) -> bool {
        match self.nodes.iter_mut().find(|n| n.id == id) {
            Some(node) => {
                node.service.variant = variant.into();
                true
            }
            None => false,
        }
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn edges(&self) -> &[(NodeId, NodeId)] {
        &self.edges
    }

    /// 指定サービスID（バリアント不問）のノード（挿入順）。
    pub fn nodes_of_service<'a>(
        &'a self,
        service_id: &'a str,
    ) -> impl Iterator<Item = NodeId> + 'a {
        self.nodes
            .iter()
            .filter(move |n| n.service.service == service_id)
            .map(|n| n.id)
    }

    /// id からの出力先ノード（挿入順）。
    pub fn targets_of(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.edges
            .iter()
            .filter(move |(a, _)| *a == id)
            .map(|(_, b)| *b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alb() -> ServiceRef {
        ServiceRef::new("alb", "default")
    }
    fn ec2() -> ServiceRef {
        ServiceRef::new("ec2", "t3.micro")
    }

    #[test]
    fn add_connect_and_query() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let e = g.add_node(ec2());
        assert!(g.connect(a, e));
        assert_eq!(g.targets_of(a).collect::<Vec<_>>(), vec![e]);
        assert_eq!(g.nodes_of_service("ec2").collect::<Vec<_>>(), vec![e]);
    }

    #[test]
    fn connect_rejects_self_dup_and_missing() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let b = g.add_node(ec2());
        assert!(!g.connect(a, a), "self edge");
        assert!(g.connect(a, b));
        assert!(!g.connect(a, b), "duplicate edge");
        assert!(!g.connect(a, NodeId(999)), "missing node");
    }

    #[test]
    fn set_variant_changes_only_variant() {
        let mut g = Graph::new();
        let e = g.add_node(ec2());
        assert!(g.set_variant(e, "t3.small"));
        let node = g.node(e).unwrap();
        assert_eq!(node.service.service, "ec2");
        assert_eq!(node.service.variant, "t3.small");
        assert!(!g.set_variant(NodeId(999), "t3.small"));
    }

    #[test]
    fn edge_specs_live_and_die_with_their_edge() {
        use crate::mission::{EdgeSpec, Workload};
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let b = g.add_node(ec2());
        let spec = EdgeSpec {
            calls_per_request: 10.0,
            workload: Some(Workload::default()),
        };
        assert!(!g.set_edge_spec(a, b, spec), "辺が無ければ付けられない");
        g.connect(a, b);
        assert!(g.set_edge_spec(a, b, spec));
        assert_eq!(g.edge_spec(a, b).calls_per_request, 10.0);
        assert_eq!(g.edge_specs().len(), 1);

        // 既定と同じ定義は保持しない（空＝互換モードを保つため）
        assert!(g.set_edge_spec(a, b, EdgeSpec::default()));
        assert!(g.edge_specs().is_empty(), "既定は載せない");
        assert_eq!(g.edge_spec(a, b), EdgeSpec::default(), "未設定は既定を返す");

        // 切断すると定義も消える
        g.set_edge_spec(a, b, spec);
        g.disconnect(a, b);
        assert!(g.edge_specs().is_empty(), "切断で定義も消えること");

        // ノード削除でも消える
        g.connect(a, b);
        g.set_edge_spec(a, b, spec);
        g.remove_node(b);
        assert!(g.edge_specs().is_empty(), "ノード削除で定義も消えること");
    }

    #[test]
    fn traffic_is_set_and_cleared_through_one_door() {
        // 付けると外すが同じ道（片方だけ直す事故を作らない）
        let mut g = Graph::new();
        let a = g.add_node(alb());
        assert!(g.node(a).unwrap().traffic.is_none(), "既定は入口ではない");
        assert!(g.set_traffic(a, Some(TrafficSource { rps: 12.5 })));
        assert_eq!(g.node(a).unwrap().traffic.unwrap().rps, 12.5);
        assert!(g.set_traffic(a, None));
        assert!(g.node(a).unwrap().traffic.is_none());
        assert!(
            !g.set_traffic(NodeId(999), None),
            "居ないノードには付かない"
        );
        // 0も負も NaN も「入口が無い」とは意味が違うので、器は持つが妥当ではない
        assert!(TrafficSource { rps: 0.1 }.is_valid());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(!TrafficSource { rps: bad }.is_valid(), "{bad} を通している");
        }
    }

    #[test]
    fn traffic_dies_with_its_node() {
        // ノード撤去で自然に消える（`workload` と同じ棚に在ることの帰結）
        let mut g = Graph::new();
        let a = g.add_node(alb());
        g.set_traffic(a, Some(TrafficSource { rps: 3.0 }));
        g.remove_node(a);
        assert!(g.node(a).is_none());
        assert!(g.nodes().iter().all(|n| n.traffic.is_none()));
    }

    #[test]
    fn remove_node_strips_edges() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let b = g.add_node(ec2());
        g.connect(a, b);
        g.remove_node(b);
        assert!(g.node(b).is_none());
        assert!(g.edges().is_empty());
    }

    /// 由来の印も辺と一緒に消える（docs/56 §4.3）——`remove_node` も `disconnect` と同じく3つとも消す。
    /// `derived_edges()` が実在辺で絞るので表示は壊れないが、「辺と一緒に運ぶ」契約が崩れ、
    /// 要らない由来が溜まる。
    #[test]
    fn where_an_edge_came_from_dies_with_its_node() {
        let mut g = Graph::new();
        let a = g.add_node(alb());
        let b = g.add_node(ec2());
        g.connect(a, b);
        assert!(g.mark_derived(a, b));
        g.remove_node(b);
        // 同じ組を手で引き直したときに「導出辺」を名乗らない
        let c = g.add_node(ec2());
        assert!(g.connect(a, c));
        assert!(
            !g.is_derived(a, c),
            "⚠️ **撤去したノードの由来が、次に引いた辺へ移っている**"
        );
        // 内部にも残っていない——実在辺で絞る側に頼らない
        assert!(
            g.derived_edges_raw().is_empty(),
            "⚠️ **要らない由来が溜まっている**: {:?}",
            g.derived_edges_raw()
        );
    }
}
