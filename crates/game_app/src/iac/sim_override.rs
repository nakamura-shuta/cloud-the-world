//! シムの上書きを変える1本（docs/25 §2 決定A・§7）。
//!
//! 付ける／外すはどちらも「シムの値の決まり方が変わった」という同じ出来事で、別々に書くと
//! 片方だけ盤面へ届かない（`apply_reserved_concurrency` の3入口で繰り返し踏んだ形）。
//! だから [`apply_change`] の1本だけが `SimOverrides` を書き換え、そのまま射影と配置まで面倒を見る。
//!
//! | # | 何を | なぜその順か |
//! |---|---|---|
//! | ① 降ろす | 導けなくなったリソースの盤面ノードと対応表を外す | 外さないと ② が「主リソースでないものが結ばれている」で止まる |
//! | ② 当て直す | [`apply_document_to_board`] で全ノードへ射影 | 盤面の型が古いままだと、次の併合取り込みが `ExistingBindingDiffersFromPlan` で止まる（docs/25 §8） |
//! | ③ 建てる | 置けるようになったなら[取り込みと同じ配置経路](build_board)で置く | ②の後でないと、既存ノードの型と計画が食い違ったまま入口の検査に掛かる |
//!
//! ①は撤去ではない（2026-08-06 利用者指定・docs/25 §8.5）——消えるのは盤面の側だけで、
//! `IaCDocument` のリソースは残る（撤去は [`crate::iac::author::remove`]）。`p4d.24xlarge` は
//! また上書きを付ければ戻ってくる。ノードが降りると `Node.traffic` も一緒に消える（意図的）。
//!
//! 降ろすのは「いま変えたリソース」だけ。全ノードを走って `Unplaced` を降ろしてはいけない
//! ——正本を編集して導けなくなった建物は盤面に残すと決めてある（docs/22 §4.2。
//! `InstanceType: x9.enormous` で建物が黙って消えるほうが害が大きい）。

use iac_core::cfn::LogicalId;
use iac_core::{IaCDocument, NodeBindings, PlanError, plan_import};
use sim_core::NodeId;
use sim_core::catalog::Catalog;

use crate::board::Board;
use crate::board::ops::BoardWrite;
use crate::iac::build::{BuildError, Layout, WiringPolicy, build_board};
use crate::iac::projection::{
    EffectivePlacement, ReservationReport, apply_document_to_board, effective_variant,
};
use crate::sim_overrides::SimOverrides;

/// 上書きに何をするか。設定と解除を同じ入口で受けるための型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// カタログの variant を指名する
    Set {
        logical_id: LogicalId,
        variant: String,
    },
    /// 宣言をやめて導出へ戻す
    Clear { logical_id: LogicalId },
}

impl Change {
    pub fn logical_id(&self) -> &LogicalId {
        match self {
            Change::Set { logical_id, .. } | Change::Clear { logical_id } => logical_id,
        }
    }
}

/// 上書きを変えた結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reprojected {
    /// 作り直した射影の報告。呼び側は `IaCState::reservations` へ入れ直す
    pub reservations: ReservationReport,
    /// 上書きで盤面に出た建物
    pub placed: Option<(NodeId, LogicalId)>,
    /// 上書きをやめたので盤面から降りた建物（正本のリソースは残っている）
    pub withdrawn: Option<(NodeId, LogicalId)>,
}

/// 盤面を作り直せなかった理由。上書きそのものは既に変わっている——
/// 宣言は残し、盤面が追随できなかったことだけを言う。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeError {
    Plan(PlanError),
    Build(BuildError),
}

impl std::fmt::Display for ChangeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ChangeError::Plan(e) => write!(f, "計画を作れません: {e}"),
            ChangeError::Build(e) => write!(f, "盤面へ建てられません: {e}"),
        }
    }
}

impl std::error::Error for ChangeError {}

/// 上書きを変えて、盤面を作り直す（このモジュールの唯一の入口）。
///
/// `bindings` は `IaCState::bindings`、`document` は正本。正本は `&` で受ける——
/// 上書きは正本を1文字も動かさない（docs/25 §2）ので、受け取らなければ書きようも無い。
#[allow(clippy::too_many_arguments)] // 盤面・正本・対応表・上書きを一括で確定する。束ねると入口が増える
pub fn apply_change(
    change: Change,
    overrides: &mut SimOverrides,
    city: &mut impl BoardWrite,
    document: &IaCDocument,
    bindings: &mut NodeBindings,
    catalog: &Catalog,
    layout: Layout,
) -> Result<Reprojected, ChangeError> {
    let logical_id = change.logical_id().clone();
    match &change {
        Change::Set { variant, .. } => overrides.set_variant(logical_id.clone(), variant.clone()),
        Change::Clear { .. } => {
            overrides.clear_variant(&logical_id);
        }
    }
    let plan = plan_import(&document.resources, catalog).map_err(ChangeError::Plan)?;
    // 実効の配置は [`effective_variant`] の1本（docs/25 §2）——
    // ここで「カタログに在るか」を引き直すと、判断が増える
    let placeable = plan.get(&logical_id).is_some_and(|entry| {
        matches!(
            effective_variant(entry, overrides, catalog).placement,
            EffectivePlacement::Placeable { .. }
        )
    });

    // --- ① 導けなくなったなら盤面から降ろす（docs/25 §8.5）---
    let mut withdrawn = None;
    if !placeable && let Some(node) = bindings.owner_of(&logical_id) {
        // 対応表から先に外す——残すと、次の保存が `BindingToMissingNode` で拒まれ、
        // その回の作業が丸ごと消える
        bindings.unbind(node);
        // `NodeId` のまま消す——座標へ戻すと、帯へ射影された Global が引けず降ろせない
        city.remove_node(node);
        withdrawn = Some((node, logical_id.clone()));
    }

    // --- ② 既存ノードへ当て直す（射影1本・docs/25 §2）---
    let mut reservations =
        apply_document_to_board(document, catalog, bindings, overrides, city.graph_mut());

    // --- ③ 置けるようになったなら建てる（取り込みの配置経路を再利用・docs/25 §7）---
    let mut placed = None;
    if placeable && bindings.owner_of(&logical_id).is_none() {
        let default_region = city.default_region();
        let into = Board {
            graph: city.graph().clone(),
            positions: city.positions().into_iter().collect(),
            bindings: bindings.clone(),
        };
        let built = build_board(
            &plan,
            document,
            &into,
            layout,
            WiringPolicy {
                catalog,
                default_region: default_region.as_deref(),
            },
            overrides,
        )
        .map_err(ChangeError::Build)?;
        // 報告は組み上げ後のものを採る——`build_board` は置いた後の盤面に対して
        // 射影の報告を作り直すので、②のぶんは含まれている
        reservations = built.reservations;
        placed = built
            .report
            .placed
            .iter()
            .find(|(_, id)| id == &logical_id)
            .cloned();
        *bindings = city.apply_board(built.board);
    }

    Ok(Reprojected {
        reservations,
        placed,
        withdrawn,
    })
}
