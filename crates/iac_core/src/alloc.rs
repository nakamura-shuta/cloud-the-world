//! `LogicalId` の採番（docs/17 §9.2）。
//!
//! 採番するのはノードではなくリソース（ALB 1つで `LoadBalancer` / `TargetGroup` / `Listener` の3つ）。
//! 規則（理由は docs/17 §9.2）:
//!
//! - 連番は全体で1つ（`next_serial`）。サービス別に持たない
//! - 削除した ID は再利用しない
//! - 1ノード分は原子的に割り当てる（途中で失敗して番号だけ進めない）
//! - 接頭辞は CFn リソース型から決める（サービス ID からではない）

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::cfn::LogicalId;

/// CFnリソース型から論理IDの接頭辞を取る。末尾のセグメントだけを使う
/// （`AWS::ElasticLoadBalancingV2::TargetGroup` → `"TargetGroup"`）。
///
/// サービス名を足さない（docs/17 §9.2）——サービスだけだと ALB の3リソースが `Alb5` `Alb6` `Alb7`
/// で見分けられず、サービスと型だと `ElasticLoadBalancingV2LoadBalancer5` と長くなる。
/// 末尾が重なっても連番は全体で1つなので ID は衝突しない（読みにくくなるだけ）。
///
/// `::` を含まない字面は拒否する——呼び出し側は常に本物の CFn 型を持っているので、
/// `"Instance"` のような短縮形が通ると打ち間違いが静かに成立する。`Custom::MyThing` は通す。
pub fn prefix_for(cfn_type: &str) -> Option<&str> {
    let parts: Vec<&str> = cfn_type.split("::").collect();
    // 2段以上（`AWS::EC2::Instance` / `Custom::MyThing`）。空のセグメントは不可
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    let last = parts[parts.len() - 1];
    if !last.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // 実在する型はすべて英字始まり。数字始まり（`1Thing5`）は拒否して気付けるようにする
    if !last.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    Some(last)
}

/// 採番の状態。セーブに入るのは `next_serial` だけ（docs/17 §9.2）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalIdAllocator {
    /// 次に使う番号。前へしか進まない
    next_serial: u32,
}

/// 採番できなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllocError {
    /// CFnリソース型から接頭辞を作れない
    UnusableCfnType { cfn_type: String },
    /// 番号を使い切った。現実には起きないが、黙って巻き戻すよりは落とす
    Exhausted,
}

impl std::fmt::Display for AllocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AllocError::UnusableCfnType { cfn_type } => {
                write!(f, "CFnリソース型から論理IDの接頭辞を作れない: {cfn_type:?}")
            }
            AllocError::Exhausted => write!(f, "論理IDの連番を使い切った"),
        }
    }
}

impl std::error::Error for AllocError {}

impl Default for LogicalIdAllocator {
    fn default() -> Self {
        Self { next_serial: 1 }
    }
}

impl LogicalIdAllocator {
    /// まっさらな採番器（`next_serial = 1`）。
    pub fn new() -> Self {
        Self::default()
    }

    /// `next_serial` を持たない旧セーブからの移行（docs/17 §9.2）。
    ///
    /// 在る ID の末尾数字の最大値 + 1 から始める。末尾が数字でない ID（`MyBucket` など）は数えない。
    ///
    /// ⚠️ 削除履歴は復元できない——`Queue5` を作って消したセーブからは `5` に戻り、消した ID が
    /// 再利用されうる。呼び出し側は [`LogicalIdAllocator::migration_warning`] を1度だけ表示すること。
    pub fn migrate_from_existing<'a>(existing: impl IntoIterator<Item = &'a LogicalId>) -> Self {
        let highest = existing
            .into_iter()
            .filter_map(|id| trailing_number(id.as_str()))
            .max();
        Self {
            next_serial: highest.map_or(1, |n| n.saturating_add(1)),
        }
    }

    /// セーブから戻す（docs/17 §9.2・docs/20 §1.3）。
    ///
    /// `next_serial` が 0 なら旧セーブとして [`LogicalIdAllocator::migrate_from_existing`] へ落ちる。
    /// この判断はここ1か所——呼び側で分岐すると、保存経路が増えたとき片方だけ移行しない。
    ///
    /// 戻り値の `bool` は移行したか。真のときだけ [`LogicalIdAllocator::migration_warning`] を出す。
    pub fn resume<'a>(
        next_serial: u32,
        existing: impl IntoIterator<Item = &'a LogicalId>,
    ) -> (Self, bool) {
        if next_serial == 0 {
            return (Self::migrate_from_existing(existing), true);
        }
        (Self { next_serial }, false)
    }

    /// 移行時に1度だけ出す注意書き。黙って直さない（docs/17 §7 と同じ規律）。
    pub fn migration_warning() -> &'static str {
        "このセーブは採番の履歴を持たないため、過去に削除したリソースのIDが\
         再利用される可能性があります（以降のセーブでは起きません）"
    }

    /// いま保存すべき値。
    pub fn next_serial(&self) -> u32 {
        self.next_serial
    }

    /// 1ノード分をまとめて割り当てる（docs/17 §9.2）。
    ///
    /// `cfn_types` の順に ID を返す。途中で失敗したら1つも消費しない。
    /// `taken` にはすでに使われている ID 全部（取り込んだテンプレートの ID を含む）を渡す。
    /// ぶつかったら空くまで進め、進めた後の値が `next_serial` になる。
    pub fn allocate(
        &mut self,
        cfn_types: &[&str],
        taken: &BTreeSet<LogicalId>,
    ) -> Result<Vec<LogicalId>, AllocError> {
        // 先に接頭辞をすべて解決する。1つでも作れなければここで返る（消費なし）
        let prefixes: Vec<&str> = cfn_types
            .iter()
            .map(|t| {
                prefix_for(t).ok_or_else(|| AllocError::UnusableCfnType {
                    cfn_type: (*t).to_string(),
                })
            })
            .collect::<Result<_, _>>()?;

        let mut serial = self.next_serial;
        let mut out = Vec::with_capacity(prefixes.len());
        for prefix in prefixes {
            // この呼び出しで出した分も避ける（Listener 2つなど、同じ型を2つ含むノード）
            let id = loop {
                let candidate = LogicalId::parse(&format!("{prefix}{serial}"))
                    .expect("接頭辞は英字始まりの英数字・連番は数字なので必ず通る");
                serial = serial.checked_add(1).ok_or(AllocError::Exhausted)?;
                if !taken.contains(&candidate) && !out.contains(&candidate) {
                    break candidate;
                }
            };
            out.push(id);
        }
        // 全部そろってから確定する
        self.next_serial = serial;
        Ok(out)
    }
}

/// 末尾に続く数字を取り出す（`"Ec2Instance12"` → `Some(12)`）。
fn trailing_number(s: &str) -> Option<u32> {
    let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 {
        return None;
    }
    // 溢れるほど長い数字列は「無い」として扱う——移行の推測でパニックさせない
    s[s.len() - digits..].parse().ok()
}
