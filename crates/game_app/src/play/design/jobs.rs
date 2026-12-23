//! 時刻駆動のジョブの正本（[docs/66](../../../../../docs/history/66-load-and-capacity.md) §5 の決めること3）。
//!
//! 器を3つに分けてある——1つの型に RON の定義と実行時のジョブを兼ねさせると、添字という
//! 意味が実行時まで漏れ、盤面を触ると別の建物を指す。
//!
//! | [`sim_core::JobSpec`] | RON 用。`target` は `initial.nodes` の添字 |
//! |---|---|
//! | [`sim_core::ResolvedJob`] | 実行用。`target` は `NodeId` |
//! | [`ProjectJob`] | 正本。`target` は `LogicalId`（盤面を触ってもずれない） |
//!
//! ```text
//! ProjectJob(LogicalId) → NodeBindings::owner_of() → ResolvedJob(NodeId) → SimulationPlan
//!                                  └ 見つからない → そのジョブだけ除外 ＋ 診断
//! ```
//!
//! 添字から `LogicalId` へ解くのは、ミッションを読んだ1度だけ。`MissionRes` も保存された
//! ミッションも書き換えない（正本はこちらへ移る）。
//!
//! `sim_core` は `LogicalId` を知らない（層の向きは `iac_core → sim_core` の1方向・docs/18 §2）
//! ので、解決は `game_app` の仕事。

use bevy::prelude::Resource;
use iac_core::{LogicalId, NodeBindings};
use sim_core::{ResolvedJob, Schedule, Workload};

/// 正本のジョブ。宛先は `LogicalId`（添字でも `NodeId` でもない）。
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectJob {
    pub id: String,
    /// 負荷を注入する先。
    pub target: LogicalId,
    pub schedule: Schedule,
    pub rate_per_min: f64,
    pub workload: Option<Workload>,
}

/// いまの盤面のジョブ。
///
/// [`crate::play::TransientUiReset`] には入れない（画面の一時状態ではなく設計の一部）。
/// 入り直しでは [`crate::play::project::initial::InitialDesign`] が丸ごと入れ替える。
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct ProjectJobs(pub Vec<ProjectJob>);

/// ミッションの添字を `LogicalId` へ解く（読み込みのときだけ）。
///
/// `Mission::jobs_by_index` が返す `NodeId` を `bindings` で写す。結ばれていないノードのジョブは
/// 正本に居ないので落とし、落ちたぶんは戻り値の2番目で報せる（黙って消さない）。
pub fn from_mission(
    mission: &sim_core::Mission,
    bindings: &NodeBindings,
) -> (Vec<ProjectJob>, Vec<String>) {
    let mut out = Vec::new();
    let mut lost = Vec::new();
    for j in mission.jobs_by_index() {
        match bindings.resources_of(j.target).first() {
            Some(logical) => out.push(ProjectJob {
                id: j.id,
                target: logical.clone(),
                schedule: j.schedule,
                rate_per_min: j.rate_per_min,
                workload: j.workload,
            }),
            None => lost.push(j.id),
        }
    }
    (out, lost)
}

/// 走行の直前に、いまの盤面の `NodeId` へ解く（純関数）。
///
/// 見つからないジョブは別のノードへ向けず、除外して2番目で返す（呼び側が診断
/// `JobTargetMissing` にする）。毎回引き直す——`NodeId` を覚えておくと、撤去と配置で別の建物を指す。
pub fn resolve(jobs: &[ProjectJob], bindings: &NodeBindings) -> (Vec<ResolvedJob>, Vec<LogicalId>) {
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for j in jobs {
        match bindings.owner_of(&j.target) {
            Some(node) => out.push(ResolvedJob {
                id: j.id.clone(),
                target: node,
                schedule: j.schedule,
                rate_per_min: j.rate_per_min,
                workload: j.workload,
            }),
            None => missing.push(j.target.clone()),
        }
    }
    (out, missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sim_core::NodeId;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn job(target: &str) -> ProjectJob {
        ProjectJob {
            id: "batch".into(),
            target: id(target),
            schedule: Schedule::Window {
                from_min: 0,
                to_min: 5,
            },
            rate_per_min: 60.0,
            workload: None,
        }
    }

    #[test]
    fn a_job_points_at_whatever_node_owns_its_resource_now() {
        let mut b = NodeBindings::default();
        b.bind(NodeId(7), vec![id("Instance1")]).unwrap();
        let (out, missing) = resolve(&[job("Instance1")], &b);
        assert!(missing.is_empty());
        // 添字の 0 ではなく、いまの持ち主の `NodeId`
        assert_eq!(out[0].target, NodeId(7));
    }

    #[test]
    fn a_job_whose_target_is_gone_is_dropped_and_reported() {
        // 黙って別のノードへ向けない——除外して報せる
        let (out, missing) = resolve(&[job("Instance1")], &NodeBindings::default());
        assert!(out.is_empty(), "宛先が無いジョブは走らせない");
        assert_eq!(missing, vec![id("Instance1")]);
    }

    #[test]
    fn the_others_still_run_when_one_target_is_gone() {
        let mut b = NodeBindings::default();
        b.bind(NodeId(1), vec![id("Instance1")]).unwrap();
        let (out, missing) = resolve(&[job("Instance1"), job("Gone1")], &b);
        assert_eq!(out.len(), 1, "残りは走ること");
        assert_eq!(missing, vec![id("Gone1")]);
    }
}
