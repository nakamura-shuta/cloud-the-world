//! HUD の頼みごとを設計へ当てる（docs/71 R6-1）。
//!
//! `ui::hud::ui` は画面を描き、押された操作をここ（[`HudRequests`]）へ積むだけにする。
//! 設計（盤面・正本・シム側の上書き・ミッション）を書くのは、`ui::hud::ui` の直後に走る
//! [`apply_hud_requests`] だけである。
//!
//! 欄の並びが当てる順である——`Vec` に押した順で積まない。押した順で当てると、
//! 同じフレームに決まった操作どうしの順が、描いた順（パネルの並び）で変わる。
//! 欄を足すときは、当てる順のとおりの位置へ足し、[`apply_hud_requests`] も同じ順で当てる。
//!
//! 当てた結果は次のフレームから画面に映る（docs/71 S6）。

use bevy::prelude::*;

use sim_core::NodeId;

use crate::play::SandboxSetup;
use crate::play::design::city::sync_sim_graph;
use crate::play::input::wiring::SelectedEdge;
use crate::play::project::ProjectWrite;
use crate::play::simulation::run::SimRes;

/// このフレームに HUD で決まった操作。欄の並びが当てる順。
#[derive(Resource, Debug, Default)]
pub struct HudRequests {
    /// 左パネルで選んだ、需要の出どころの地域（サンドボックスだけ）。
    /// 名前に `demand_region` を含めない——書き手を絞る番人
    /// `only_the_project_writes_the_demand_region` は、その名への代入を「地域を書いた」と読む
    pub picked_origin: Option<String>,
    /// 線のインスペクタで「線を切る」を押した線。選択ではなく線そのものを積む——
    /// 同じフレームに「選択を外す」も押されうるので、当てるときに選択から読むと何も切れない
    pub cut_edge: Option<(NodeId, NodeId)>,
    /// 建物のインスペクタで門を開け閉めした建物
    pub toggle_gate: Option<NodeId>,
    /// ネットワークの操作の確認窓の答え（`Waiting` は積まない）
    pub network_answer: Option<crate::play::ui::windows::network_op::Answer>,
    /// 既定ネットワークへ戻す確認窓の答え（`Waiting` は積まない）
    pub restore_network_answer: Option<crate::play::ui::windows::restore_network::Answer>,
    /// 正本のリソースを消す確認窓の答え（`Waiting` は積まない）
    pub remove_resource_answer: Option<crate::play::ui::windows::remove_resource::Answer>,
    /// インスペクタで確定した欄の編集（決まった順）
    pub edits: Vec<crate::play::project::edit::EditAction>,
    /// Subnet の移動の確認窓の答え（`Waiting` は積まない）。移せたときは、その編集を
    /// [`Self::edits`] の後ろへ足してから1度に当てる
    pub subnet_answer: Option<crate::play::placement::subnet_move_window::Answer>,
    /// インスペクタで「取り外す」を押した建物。編集の後に当てる——同じフレームに
    /// 決まった編集は、まだリソースが在った時点の確定なので、先に正本へ届ける
    pub demolish: Option<NodeId>,
    /// 撤去の確認窓の答え（`Waiting` は積まない）
    pub remove_answer: Option<crate::play::ui::windows::confirm::Answer>,
    /// 負荷の窓で「まとめて適用」した中身（検証を通ったものだけ）。入口・倍率・需要は
    /// 全部当てるか何も当てないか——1つの頼みとして積み、1度に当てる
    pub load: Option<crate::play::design::load::Settled>,
    /// インスペクタの SIMULATION の節で決めた操作（決まった順）
    pub sim_edits: Vec<crate::play::ui::sim_section::SimEdit>,
    /// 上の帯で押した整列の操作（docs/72 §11）。最後に当てる——同じフレームの撤去や移動が済んだ
    /// 盤面を並べる
    pub arrange: Option<crate::play::placement::arrange::Arrange>,
}

#[allow(clippy::too_many_arguments)] // Bevyのシステム引数はDIの列挙であり分割する意味がない
/// HUD の頼みごとを、欄の順に当てる。何も無いフレームでは設計を可変で取り出さない
/// （docs/71 R4-1——取り出すだけで変更扱いになる）。
pub fn apply_hud_requests(
    mut requests: ResMut<HudRequests>,
    mut write: ProjectWrite,
    mut sandbox: ResMut<SandboxSetup>,
    mut sim: Option<ResMut<SimRes>>,
    mut selected_edge: ResMut<SelectedEdge>,
    mut selected_node: ResMut<crate::play::placement::SelectedNode>,
    mut screen: crate::play::rendering::board_view::ScreenState,
    mut iac: crate::play::ui::hud::IaCPanels,
    source: Res<crate::play::PlaySource>,
) {
    if let Some(region) = requests.picked_origin.take()
        && let Some(mission) = write.mission.as_mut()
    {
        crate::play::project::apply_demand_region(
            region,
            &mut sandbox,
            &mut mission.0,
            sim.as_deref_mut(),
        );
    }
    if let Some((from, to)) = requests.cut_edge.take()
        && let Some(city) = write.city.as_mut()
    {
        // 切れても切れなくても選択は外す（`input::wiring::cut_selected` と同じ）
        selected_edge.0 = None;
        if crate::play::project::apply_disconnect(city, from, to) {
            sync_sim_graph(city, sim.as_deref_mut());
        }
    }
    if let Some(id) = requests.toggle_gate.take()
        && let Some(city) = write.city.as_mut()
    {
        crate::play::project::apply_toggle_gate(city, id);
        sync_sim_graph(city, sim.as_deref_mut());
    }
    if let Some(answer) = requests.network_answer.take() {
        crate::play::ui::windows::network_op::settle(
            answer,
            &mut screen.dialog,
            &mut iac.pending_network,
            &mut write.iac,
            &mut iac.notices,
        );
    }
    if let Some(answer) = requests.restore_network_answer.take() {
        let design = &mut write.iac;
        match answer {
            crate::play::ui::windows::restore_network::Answer::Yes => {
                crate::play::ui::windows::restore_network::close(
                    &mut screen.dialog,
                    &mut iac.restore_network,
                );
                // 押した時点でもう一度計画する——訊いている間に盤面が変わりうる
                // （`placement::subnet_move_window` と同じ規律）。一括適用は API の側が守る。
                match crate::play::project::apply_restore_default_network(design) {
                    Ok(n) => iac.notices.post(
                        crate::play::diagnostics::notice::Topic::Board,
                        crate::play::diagnostics::notice::NoticeStyle::Success,
                        format!("既定ネットワークを {n} 件戻しました"),
                    ),
                    // 断られたことを黙らせない——理由には次の手が入っている
                    Err(why) => iac.notices.post(
                        crate::play::diagnostics::notice::Topic::Board,
                        crate::play::diagnostics::notice::NoticeStyle::Failure,
                        why.to_string(),
                    ),
                }
            }
            crate::play::ui::windows::restore_network::Answer::No => {
                crate::play::ui::windows::restore_network::close(
                    &mut screen.dialog,
                    &mut iac.restore_network,
                );
            }
            crate::play::ui::windows::restore_network::Answer::Waiting => {}
        }
    }
    if let Some(answer) = requests.remove_resource_answer.take() {
        let design = &mut write.iac;
        match answer {
            crate::play::ui::windows::remove_resource::Answer::Yes => {
                if let Some(p) = iac.remove_resource.0.take() {
                    crate::play::ui::windows::remove_resource::close(
                        &mut screen.dialog,
                        &mut iac.remove_resource,
                    );
                    // 断るのは Mutation API——囲いも、結ばれた建物も型で拒む
                    match crate::play::project::apply_remove_resource(design, &p.id) {
                        Ok(()) => iac.notices.post(
                            crate::play::diagnostics::notice::Topic::Board,
                            crate::play::diagnostics::notice::NoticeStyle::Success,
                            format!("{} を消しました", p.id.as_str()),
                        ),
                        // 断られたことを黙らせない——理由には次の手が入っている
                        Err(why) => iac.notices.post(
                            crate::play::diagnostics::notice::Topic::Board,
                            crate::play::diagnostics::notice::NoticeStyle::Failure,
                            why.to_string(),
                        ),
                    }
                }
            }
            crate::play::ui::windows::remove_resource::Answer::No => {
                crate::play::ui::windows::remove_resource::close(
                    &mut screen.dialog,
                    &mut iac.remove_resource,
                );
            }
            crate::play::ui::windows::remove_resource::Answer::Waiting => {}
        }
    }
    let mut edits = std::mem::take(&mut requests.edits);
    if let Some(answer) = requests.subnet_answer.take()
        && let Some(city) = write.city.as_mut()
        && let Some(action) = crate::play::placement::subnet_move_window::settle(
            answer,
            &mut screen.dialog,
            &mut iac.pending_move,
            city,
            write.iac.resources(),
            &mut iac.notices,
        )
    {
        edits.push(action);
    }
    if !edits.is_empty()
        && let Some(city) = write.city.as_mut()
        && let Some(mission) = write.mission.as_ref()
    {
        // 開いている欄はここで閉じない——確定した欄は `edit::respond` が自分で閉じる。
        // ここで閉じると、別の欄へ移ったフレームに、移った先の欄まで閉じる（docs/71 S6 の残り）
        let applied = crate::play::project::apply_edits(
            city,
            &mut write.iac,
            &write.overrides,
            &write.catalog.0,
            crate::play::project::TuneRule::of(*source, &mission.0),
            edits.drain(..),
        );
        if let Some(applied) = applied {
            for why in applied.refused {
                iac.notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    why,
                );
            }
            sync_sim_graph(city, sim.as_deref_mut());
        }
    }
    if let Some(node) = requests.demolish.take()
        && let Some(city) = write.city.as_mut()
    {
        crate::play::ui::windows::confirm::request_removal(
            node,
            city,
            &mut write.iac,
            &mut write.overrides,
            &mut screen.pending_remove,
            &mut screen.dialog,
        );
    }
    if let Some(answer) = requests.remove_answer.take()
        && let Some(city) = write.city.as_mut()
    {
        crate::play::ui::windows::confirm::settle_remove(
            answer,
            &mut screen.dialog,
            &mut screen.pending_remove,
            city,
            &mut write.iac,
            &mut write.overrides,
            &mut selected_node,
            &mut iac.notices,
        );
    }
    if let Some(settled) = requests.load.take()
        && let Some(city) = write.city.as_mut()
    {
        for (node, traffic) in settled.entries {
            crate::play::project::apply_traffic(city, node, traffic);
        }
        iac.curve.0 = settled.scale;
        // `None` は「触っていない」（ミッション・走行中）ので何もしない
        if let Some(points) = settled.demand
            && let Some(mission) = write.mission.as_mut()
        {
            crate::play::project::apply_demand(&mut mission.0, points);
        }
        screen.dialog.close();
    }
    if !requests.sim_edits.is_empty()
        && let Some(city) = write.city.as_mut()
        && let Some(mission) = write.mission.as_ref()
    {
        use crate::iac::sim_override::Change;
        use crate::play::ui::sim_section::SimEdit;
        for edit in requests.sim_edits.drain(..) {
            // 入口とトークン量は CFn に書く欄が無く導出と競合しないので、盤面へそのまま置く。
            // 型の上書きは正本が動いたのと同じ扱いで、射影1本（`apply_sim_override`）を通す
            let change = match edit {
                SimEdit::SetTraffic { node, traffic } => {
                    crate::play::project::apply_traffic(city, node, traffic);
                    continue;
                }
                SimEdit::SetTokens { node, tokens } => {
                    crate::play::project::apply_tokens(city, node, tokens);
                    continue;
                }
                SimEdit::SetVariant {
                    logical_id,
                    variant,
                } => Change::Set {
                    logical_id,
                    variant,
                },
                SimEdit::ClearVariant { logical_id } => Change::Clear { logical_id },
            };
            let outcome = crate::play::project::apply_sim_override(
                city,
                &mut write.iac,
                &mut write.overrides,
                &write.catalog.0,
                crate::play::project::TuneRule::of(*source, &mission.0),
                change,
            );
            match outcome {
                None => {}
                Some(Ok(done)) => {
                    // 上書きで出した建物を降ろしたら、その選択も外す
                    if let Some((node, _)) = done.withdrawn
                        && selected_node.0 == Some(node)
                    {
                        selected_node.0 = None;
                    }
                }
                Some(Err(e)) => iac.notices.post(
                    crate::play::diagnostics::notice::Topic::Board,
                    crate::play::diagnostics::notice::NoticeStyle::Failure,
                    e.to_string(),
                ),
            }
        }
        sync_sim_graph(city, sim.as_deref_mut());
    }
    if let Some(asked) = requests.arrange.take()
        && let Some(city) = write.city.as_mut()
    {
        crate::play::placement::arrange::settle(
            asked,
            city,
            &write.iac,
            &mut screen.projection,
            &write.catalog.0,
            &mut iac.notices,
        );
    }
}
