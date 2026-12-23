//! サービスパレットの中身を決める（docs/05）。描画は `panels/left_input.rs`。
//!
//! 判断をここ（純関数）に置くのは、egui の中に書くとゲームを起動しないと確かめられないため。
//!
//! - Role 別にまとめ、入口→終端の順（`wiring::role_flow_rank`）に並べる。盤面の配置と同じ順
//!   ——別に持つと、取り込んだ盤面とパレットで並びが食い違う。
//! - 1サービス1行。絞り込みは略称と正式名の両方で（docs/44 §5.2）。
//! - 行数はここに書かない（カタログの変更ですぐ古くなる）。数は [`total_rows`] で数え、
//!   `tests/palette.rs` が固定している。
//! - カテゴリは既存の `Role` のまま——「DB / server / network」への読み替えはしない
//!   （docs/20 §2.3。根拠のない分類を作らない）。
//!
//! # バリアントを選ばせない（docs/20 §2）
//!
//! 右パネルで `MemorySize` / `InstanceType` を編集でき、変えれば再計画される。
//! バリアントは正本のプロパティからの導出値なので、同じことを2箇所で選ばせない（docs/20 §1.6）。
//! したがってパレットが渡す `variant` は常にカタログの明示既定
//! （[`sim_core::ServiceDef::default_variant`]）で、配置はその値を正本へ書かない
//! （docs/20 §2.1・`iac::author`）。

use sim_core::{Catalog, Role, ServiceRef};

use crate::board::wiring::role_flow_rank;

/// Role1つぶんのまとまり。
#[derive(Debug, Clone, PartialEq)]
pub struct RoleGroup {
    pub role: Role,
    /// 見出し（`"COMPUTE"`）。出すかどうかは [`RoleGroup::shows_label`]
    pub label: &'static str,
    pub services: Vec<ServiceRow>,
}

impl RoleGroup {
    /// 見出しを出すか。サービスが1つだけの Role は出さない——全 Role に付けると
    /// 見出しのぶん行が増え、`DATABASE` の下に `RDS` が1つ、のように同じことを二度言う。
    pub fn shows_label(&self) -> bool {
        self.services.len() > 1
    }

    /// この節が占める行数（見出し＋サービス）。
    pub fn rows(&self) -> usize {
        usize::from(self.shows_label()) + self.services.len()
    }
}

/// パレット全体の行数。
pub fn total_rows(groups: &[RoleGroup]) -> usize {
    groups.iter().map(RoleGroup::rows).sum()
}

/// サービス1行。パレットの最小単位（バリアントの行は無い）。
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceRow {
    pub id: String,
    /// このミッションで置けるか。置けなくても出す——
    /// 「どういう選択肢があるか」が見えること自体に意味がある
    pub placeable: bool,
    /// この行を押したときに置くバリアント＝カタログの明示既定（docs/20 §2.6）。
    ///
    /// ここ1箇所でカタログから引く——呼び側（egui）で決めると、押した場所ごとに別の既定が入りうる。
    /// 人が選んだ値ではないので、配置はこれを正本へ書かない（docs/20 §2.1）
    pub default_variant: String,
    /// カタログの正式名（`"EC2 Auto Scaling"`）。略称だけでは何のサービスか分からない。
    /// 右パネルもこの名前を出すので、左右で名前が割れない。
    pub name: String,
    /// いまこのサービスを選んでいる
    pub armed: bool,
}

impl ServiceRow {
    /// 行に出す字（`ASG — EC2 Auto Scaling`・docs/44 §5.1 B）。
    ///
    /// 略称も残す——id はカタログの鍵で、`asg` で絞り込む人の手掛かりになる。
    /// 字を組むのはここ1箇所（描画側で組むと、場所ごとに別の字になる）。
    pub fn label(&self) -> String {
        format!("{} — {}", self.id.to_uppercase(), self.name)
    }
}

/// Role の見出し。実世界の言葉ではなく役割で出す（docs/02 の見立て）。
pub fn role_label(role: Role) -> &'static str {
    match role {
        Role::Cache => "CACHE",
        Role::LoadBalancer => "LOAD BALANCER",
        Role::Compute => "COMPUTE",
        Role::Serverless => "SERVERLESS",
        Role::Queue => "QUEUE",
        Role::Database => "DATABASE",
        Role::Storage => "STORAGE",
        // `ROUTER` にしない——`RouteTable` と読み違える（docs/56 §4）
        Role::EventRouter => "EVENT ROUTER",
        // `AI` にしない（何の AI か分からず、他サービスにも AI 機能は在る）。`MODEL` にもしない
        // ——カタログの `Variant` を「モデル」と呼ぶ画面が在る（docs/60）
        Role::Inference => "INFERENCE",
        // `MONITORING` にしない（台帳の `ec2 / Monitoring` 等のプロパティとぶつかる）。
        // `ALARM` にもしない——Role は棚の名前で、`Alarm` は棚に載る型の名前（docs/68）
        Role::Observability => "OBSERVABILITY",
    }
}

/// 絞り込みの当たり判定。大文字小文字を区別しない。空の絞り込みは全部通す。
///
/// id と正式名の両方を見る（docs/44 §5.2 Q）——id だけだと `auto` も `load balancer` も
/// 0件になる。1つの関数で両方を見るのは、別々に受けると片方だけ見る呼び側が生まれるため
/// （docs/44 §6）。
pub fn matches_filter(service_id: &str, name: &str, filter: &str) -> bool {
    let needle = filter.trim().to_lowercase();
    needle.is_empty()
        || service_id.to_lowercase().contains(&needle)
        || name.to_lowercase().contains(&needle)
}

/// パレットに出すものを決める。純関数。
///
/// `armed` はいま選んでいるもの。
/// `can_place` はミッションが置けると言うか（サンドボックスは全部 `true`）。
pub fn build(
    catalog: &Catalog,
    armed: Option<&ServiceRef>,
    filter: &str,
    can_place: &dyn Fn(&str) -> bool,
) -> Vec<RoleGroup> {
    let mut groups: Vec<RoleGroup> = Vec::new();
    for def in &catalog.services {
        if !matches_filter(&def.id, &def.name, filter) {
            continue;
        }
        // 選択の同一性はサービスだけで見る——バリアントまで比べると、
        // 既定が変わった瞬間に「選んでいるのに印が付かない」
        let armed_here = armed.is_some_and(|a| a.service == def.id);
        let row = ServiceRow {
            id: def.id.clone(),
            placeable: can_place(&def.id),
            // 既定はカタログが宣言する（`variants` の先頭ではない・docs/20 §2.6）
            default_variant: def.default_variant().id.clone(),
            name: def.name.clone(),
            armed: armed_here,
        };
        match groups.iter_mut().find(|g| g.role == def.role) {
            Some(g) => g.services.push(row),
            None => groups.push(RoleGroup {
                role: def.role,
                label: role_label(def.role),
                services: vec![row],
            }),
        }
    }
    groups.sort_by_key(|g| role_flow_rank(g.role));
    groups
}

/// 行を押したときに次はどうなるか（純関数）。
///
/// 選んでいないサービスを押すと既定バリアントで選び、選んでいるサービスを押すと解除する。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PaletteState {
    pub armed: Option<ServiceRef>,
}

impl PaletteState {
    /// サービスの行を押した。
    ///
    /// 渡すバリアントは行が持つ既定（[`ServiceRow::default_variant`]）。ここでカタログを
    /// 引き直すと、「行に出ているもの」と「押して置かれるもの」が別々に決まる。
    pub fn toggle_service(&self, row: &ServiceRow) -> Self {
        let same = self.armed.as_ref().is_some_and(|a| a.service == row.id);
        Self {
            armed: (!same).then(|| ServiceRef::new(&row.id, &row.default_variant)),
        }
    }
}
