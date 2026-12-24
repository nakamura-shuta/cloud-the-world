//! 設計を書くただ1つのモジュール（docs/59 §7・§16・§18）。
//!
//! `play/project/mod.rs` の外は設計（盤面・正本・シム側の上書き・ミッション）を書かない
//! ——番人 `only_the_project_module_authors_the_document` が見ている。
//!
//! 入口は2種類ある:
//!
//! | [`ProjectCommand`] ＋ [`apply`] | 戻り値の要らない、盤面ごと置き換える操作——`Reset` / `Import` / `Recover` / `Load` |
//! |---|---|
//! | `pub fn` の群（Mutation API） | 結果を返す操作——`apply_place` / `apply_remove` / `apply_move` / `apply_edits` / `apply_network_op` ほか |
//!
//! 2つに分かれているのは、`Place` / `Remove` を変種にすると `apply` に戻り値が要るから（§18.5・§7.1）。
//! Mutation API は素の `&mut` を受ける（呼び手が [`ProjectWrite`] を分解して渡す）。
//!
//! 報せ（`Notices`）は受け取らない——UI 状態である（§15.1）。返すのは結果の型だけで、文言は呼び手が組む。
//!
//! 「設計状態」は4つ:
//!
//! | [`MissionRes`] | ミッション（`default_region` の出どころ・Scenario Context） |
//! |---|---|
//! | [`CityGraph`] | ノード・接続・座標・変更回数・既定リージョン（保存される4つ） |
//! | [`IaCState`] | 正本・対応表・損失・取り込み履歴・採番（docs/59 §4.3 の `IacAttachment`） |
//! | [`SimOverrides`] | 正本を汚さない第3の層（docs/25 §2） |
//!
//! UI 状態は入れない——選択・窓・報せ・掴みかけ・映し方は `play::enter_sandbox` が別に落とす
//! （docs/59 §15.1）。Project Model へダイアログまで入れたら God Object である（§4.2）。
//!
//! Reset は4つとも `insert_resource` で差す——`MissionRes` は `Default` を持てず入場前に無いので、
//! `ResMut` だと初回の入場で落ちる。同じ1点（スケジュール末尾の反映）でまとめて入れ替わるので、
//! 途中まで入れ替わった状態を誰も見ない（一部だけ `ResMut` にすると反映の時点が2つになる）。
//!
//! 使い手の無い変種を先に並べない。docs/59 §7.2 の「何が変わったか」（`ProjectChange`）も、
//! 読む側が居ないので返さない（読み手が要るようになってから足す）。

pub mod edit;
pub mod hud_requests;
pub mod initial;

use bevy::prelude::*;

use crate::content::{CatalogRes, MissionRes};
use crate::iac::import_pipeline::{ImportFlowError, Imported};
use crate::persistence::sandbox::{AppliedAs, ImportedFrom, Restored};
use crate::play::design::city::CityGraph;
use crate::play::design::document::IaCState;
use crate::play::project::initial::InitialDesign;
use crate::sim_overrides::SimOverrides;

/// 設計状態への変更（docs/59 §7.1）。
///
/// 1操作の検証がすべて通ってから確定する——途中まで正本を書き、盤面の更新で失敗する形を許さない。
/// どの変種も失敗しようが無いので、戻り値を持たない。
pub enum ProjectCommand {
    /// 設計を丸ごと初期値へ置き換える（新しい Sandbox / ミッションへ入るとき）。
    ///
    /// 「既定へ戻す」ではなく「渡された値にする」——`Mission` と盤面は既定を持たない
    /// （[`InitialDesign`]）。`Box` なのは `Mission` が大きいから。
    Reset(Box<InitialDesign>),

    /// 取り込みの結果を確定する（置き換え／併合・docs/33）。
    ///
    /// `Result` ごと受ける——失敗も `IaCState::last` に残す。`last` / `last_merge` は本来 UI 状態
    /// だが、いま `IaCState` の中に在るので、ここが書く（§18.4 の但し書き）。
    Import {
        result: Box<Result<Imported, ImportFlowError>>,
        /// どこから取り込んだか。成功したときだけ履歴に積む
        from: Option<ImportedFrom>,
    },

    /// 履歴を辿り直した結果を確定する（docs/17 §6.1・§9.6）。
    ///
    /// 成功だけを受ける——失敗は `ExportState`（UI）へ出て、設計は動かない。
    Recover(Box<Imported>),

    /// セーブから戻した設計を確定する（docs/17 §9.6）。
    ///
    /// 成功だけを受ける——失敗は `SandboxSaveState`（UI）へ出る。
    Load(Box<Restored>),
}

/// 設計を書ける唯一の窓口（docs/59 §18.4）。
///
/// 盤面とミッションが `Option` なのは、入場の Reset が作るので入場の瞬間にはまだ無いから
/// （`ResMut` だと初回の入場で system ごと落ちる）。Reset は `commands` で差し、他の腕は在るものを書く。
///
/// UI 状態を入れない（docs/59 §15.1）——Project Model へ入れたら God Object。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ProjectWrite<'w, 's> {
    pub commands: Commands<'w, 's>,
    /// 入場のときはまだ無い（上の但し書き）
    pub city: Option<ResMut<'w, CityGraph>>,
    /// 設計4状態の1つ。束の外から `ResMut<MissionRes>` を取らない（B0002 の番人は二重借りしか見ない）。
    /// `city` と同じく `Option`（`MissionRes` は `Default` を持てない）。
    pub mission: Option<ResMut<'w, MissionRes>>,
    pub iac: ResMut<'w, IaCState>,
    pub overrides: ResMut<'w, SimOverrides>,
    /// 状態ではなく入力——正本から盤面への射影に要る
    pub catalog: Res<'w, CatalogRes>,
}

/// 設計4状態を読むだけの束（docs/71 R6-1z）——描くだけの system（`ui::hud::ui`）が受ける。
///
/// `ProjectWrite` を受けると、読むだけのフレームでも可変参照を取り出した時点で変更扱いになる
/// （docs/71 R4-0）。書くのは頼みごとを当てる系統（`hud_requests::apply_hud_requests`）だけ
#[derive(bevy::ecs::system::SystemParam)]
pub struct ProjectRead<'w> {
    /// 入場のときはまだ無い（`ProjectWrite::city` と同じ）
    pub city: Option<Res<'w, CityGraph>>,
    /// 読み込んで初めて在る（`ProjectWrite::mission` と同じ）
    pub mission: Option<Res<'w, MissionRes>>,
    pub iac: Res<'w, IaCState>,
    pub overrides: Res<'w, SimOverrides>,
    pub catalog: Res<'w, CatalogRes>,
}

/// 設計全体を置き換える入口（docs/59 §7.1）。他の操作は Mutation API（下の `pub fn` 群）。
///
/// 番人が見るのは「Reset を組み立てる場所が本番で1つ」で、`apply` の呼び出し回数ではない
/// （`tests/architecture/project.rs::only_the_entry_builds_a_reset`）。
pub fn apply(command: ProjectCommand, write: &mut ProjectWrite) {
    // 入場より後の腕は「盤面が在る」ことを前提にしてよい（`ProjectWrite` の注記）。
    // `expect` を腕ごとに書かない——理由が散る。
    macro_rules! design {
        () => {{
            let ProjectWrite {
                city,
                iac,
                overrides,
                catalog,
                ..
            } = write;
            let city = city
                .as_deref_mut()
                .expect("board is missing: writing the design before the entry Reset");
            (city, &mut **iac, &mut **overrides, &catalog.0)
        }};
    }
    match command {
        // `_ =>` で畳まない——変種を足したときに、既定へ倒れるのを許さない
        ProjectCommand::Reset(initial) => apply_reset(*initial, &mut write.commands),
        ProjectCommand::Import { result, from } => {
            let (city, iac, overrides, _) = design!();
            apply_import(iac, city, overrides, *result, from);
        }
        ProjectCommand::Recover(imported) => {
            let (city, iac, _, _) = design!();
            apply_recover(iac, city, *imported);
        }
        ProjectCommand::Load(restored) => {
            // 倍率は資源そのものを差し替える（`apply_reset` と同じ `commands` の道）。
            // `ProjectWrite` へ `ResMut<LoadCurve>` を足さない——`ui::hud::IaCPanels` が可変で持ち、
            // `apply_hud_requests` が `ProjectWrite` と並べて受けるので、起動時に B0002 で落ちる。
            write
                .commands
                .insert_resource(crate::play::design::load::LoadCurve(restored.scale.clone()));
            // 需要も戻す（docs/61 §5.2a）。`None` は「触っていない」ので何もしない
            if let Some(points) = restored.demand.clone()
                && let Some(mission) = write.mission.as_deref_mut()
            {
                apply_demand(&mut mission.0, points);
            }
            let (city, iac, overrides, catalog) = design!();
            apply_load(iac, city, overrides, catalog, *restored);
        }
    }
}

/// [`ProjectCommand::Reset`] の中身（腕から関数へ出してある）。
///
/// 腕の中に直に書くと、番人が「どこまでが Reset か」を字面で切れない（別の腕に同じ字が在れば
/// 通る）。関数にしておけば、番人は `fn apply_reset` の本体だけを見られる。
fn apply_reset(initial: InitialDesign, commands: &mut Commands) {
    let InitialDesign {
        mission,
        city,
        document,
        bindings,
        allocator,
        jobs,
    } = initial;
    commands.insert_resource(MissionRes(mission));
    commands.insert_resource(city);
    // 初期設計が持ってきた3つ以外は既定へ——取り込みの損失・履歴を持ち越すと、盤面は新しいのに
    // 前のテンプレートの表示が居座る。`..default()` で書く（欄が増えた日に落とし忘れない）。
    // `bindings` と `allocator` は初期設計のもの（docs/20 §1.8。既定だと初期ノードが正本と結ばれない）
    commands.insert_resource(IaCState {
        document,
        bindings,
        allocator,
        ..default()
    });
    // ジョブは設計の一部——既定へ落とすと、作者が書いた負荷が入り直しで消える
    commands.insert_resource(crate::play::design::jobs::ProjectJobs(jobs));
    // 倍率は入り直しで落とす——持ち越すと、別のミッションで「なぜか5倍」が起きる
    commands.insert_resource(crate::play::design::load::LoadCurve::default());
    // 上書きも落とす（docs/25 §3）——正本を落として宣言だけ残すと、
    // 新しい盤面の同名リソースに前のテンプレートの宣言が効く
    commands.insert_resource(SimOverrides::default());
}

/// [`ProjectCommand::Import`] の中身（§18.4）——置き換えなら上書きを捨てる／履歴は置き換えの
/// ときだけ畳む／省いた記録は足したときに消さない。
pub fn apply_import(
    iac: &mut IaCState,
    city: &mut CityGraph,
    overrides: &mut SimOverrides,
    result: Result<Imported, ImportFlowError>,
    from: Option<ImportedFrom>,
) {
    let imported = match result {
        Ok(imported) => imported,
        // 盤面も正本もそのまま。読めなかったファイルで前の状態を壊さない
        Err(e) => {
            iac.last = Some(Err(e));
            return;
        }
    };
    // 置き換えなら上書きを捨てる（docs/25 §3。同じ `LogicalId` でも別のリソース）。併合では残す。
    // 見るのは当て方（`merge` が付いたか）で、履歴（`from`）ではない——指紋を読めずに
    // 履歴が残らない回でも、正本は置き換わっている
    if imported.merge.is_none() {
        overrides.clear();
    }
    // 成功したときだけ覚える。読めなかった道を履歴に残さない
    if let Some(entry) = from {
        // 置き換えのときだけそれまでを捨てる（docs/17 §9.6）。省いた記録は、足したときは
        // 消さない——既存の正本の抜けた値は抜けたままで、消すと欠けたテンプレートを書き出せる
        if entry.applied_as == AppliedAs::Replace {
            iac.imported_from.clear();
            iac.omitted.clear();
        }
        iac.imported_from.push(entry);
    }
    let bindings = city.apply_board(imported.board);
    iac.last_merge = imported.merge;
    iac.document = Some(imported.document);
    iac.losses = imported.import;
    iac.bindings = bindings;
    iac.reservations = imported.reservations;
    iac.last = Some(Ok(imported.build));
}

/// [`ProjectCommand::Recover`] の中身。
///
/// 読み直しは上書きも履歴も変えない——同じ履歴を同じ順に辿り直しているだけで、正本は
/// 「別のもの」に差し替わっていない（docs/25 §3 の掃除は置き換え取り込み）。
pub fn apply_recover(iac: &mut IaCState, city: &mut CityGraph, imported: Imported) {
    let bindings = city.apply_board(imported.board);
    iac.document = Some(imported.document);
    iac.losses = imported.import;
    iac.bindings = bindings;
    iac.reservations = imported.reservations;
    iac.last = Some(Ok(imported.build));
    iac.last_merge = None;
    // これが目的——値が手元に戻ったので、省いた記録は消える
    iac.omitted.clear();
}

/// [`ProjectCommand::Load`] の中身。
///
/// 正本から盤面へ射影し直す——セーブは `reserved_concurrency` を持たないので、取り込み・編集と
/// 同じ関数を通す（通さないと予約が戻らず `Unresolved` の報告も消える）。`variant` も同じ
/// （docs/22 §4.2）——セーブの値は正本から導いた写しなので、食い違えば正本を勝たせる。
pub fn apply_load(
    iac: &mut IaCState,
    city: &mut CityGraph,
    overrides: &mut SimOverrides,
    catalog: &sim_core::Catalog,
    restored: Restored,
) {
    *city = restored.city;
    // 上書きは戻したものをそのまま使う（docs/25 §3）——盤面の `variant` と違い、
    // これは導出ではなく人が宣言した意図なので、正本から作り直せない
    *overrides = restored.overrides;
    {
        iac.document = restored.document;
        iac.bindings = restored.bindings;
        iac.losses = restored.losses;
        // 省いた値は戻ってこない（`may-secret`）。在る間は書き出しを止める
        iac.omitted = restored.omitted;
        iac.imported_from = restored.imported_from;
        iac.allocator = restored.allocator;
        // 取り込みの結果は戻さない——前回の「何件置いた」を出しても意味が無い
        iac.last = None;
        iac.last_merge = None;
    }
    iac.reservations = match iac.document.as_ref() {
        Some(document) => crate::iac::projection::apply_document_to_board(
            document,
            catalog,
            &iac.bindings,
            overrides,
            &mut city.graph,
        ),
        None => Default::default(),
    };
}

/// 建物を1つ置く（docs/20 §1.3）。盤面・正本・対応表・採番を一括で確定する（`iac::author::place`）。
///
/// 幾何の門（`placement::placing_clash`）はここに入れない——画面の射影を読むので呼び手に残す。
/// ここに在るのは「無いものへ `Ref` を書かない」という設計の正しさだけ（訊いている間に取り込みで
/// Subnet が入れ替わることがある）。
///
/// `AuthorError` は型のまま返す（文言への変換は UI 側。`String` へ潰すと理由で分岐できない）。
/// 引数は [`Placing`]（何を、どこへ置くか）の束で受ける——`ProjectCommand::Place` を作るなら
/// その payload になる（§18.5）。
pub struct Placing<'a> {
    pub service: sim_core::ServiceRef,
    pub cell: (i32, i32),
    pub region: Option<String>,
    /// 人が選んだ置き先（docs/33 段3・docs/52 §3.2）。`Nowhere` なら何も書かない
    pub into: crate::iac::author::Into<'a>,
    /// 人が決めた名前。空なら自動採番
    pub name: &'a iac_core::ChosenName,
}

pub fn apply_place(
    city: &mut CityGraph,
    iac: &mut IaCState,
    placing: Placing<'_>,
) -> Result<(), crate::iac::author::AuthorError> {
    let Placing {
        service,
        cell,
        region,
        into,
        name,
    } = placing;
    // 無いものへ `Ref` を書かない（`placement::place_into_window::expire` が拾い切れない形）。
    // `Into` は単一の Subnet だけではない（docs/52）ので、Subnet を指す枝だけを検める
    let into = match into {
        crate::iac::author::Into::Subnet(id)
            if iac.resources().get(id).map(|r| r.cfn_type.as_str()) != Some("AWS::EC2::Subnet") =>
        {
            crate::iac::author::Into::Nowhere
        }
        other => other,
    };
    crate::iac::author::place(
        city,
        &mut iac.document,
        &mut iac.bindings,
        &mut iac.allocator,
        service,
        cell,
        region,
        into,
        name,
    )
    .map(|_placed| ())
}

/// 建物を1つ撤去する。
///
/// 撤去はシムの上書きも消す（docs/25 §3）——`author::remove` が引数で要求する。
/// 返すのは消した論理IDで、呼び手が報せに使う。
pub fn apply_remove(
    city: &mut CityGraph,
    iac: &mut IaCState,
    overrides: &mut SimOverrides,
    node: sim_core::NodeId,
) -> Option<iac_core::cfn::LogicalId> {
    crate::iac::author::remove(city, &mut iac.document, &mut iac.bindings, overrides, node)
}

/// 建物を別のマスへ動かす（docs/59 §18.6）。
///
/// `pos` は保存対象（`SavedNode.cell`）なので、これは設計の変更である。
/// 確認が要る移動では、答えが出るまで呼ばない——仮位置は
/// [`BoardProjection::pending_move`](crate::play::rendering::board_view::BoardProjection::pending_move)
/// が見せ方として持つ。
///
/// 変更回数には数えない（docs/07 §5）——「何が在るか」は変わっていない。
pub fn apply_move(city: &mut CityGraph, node: sim_core::NodeId, cell: (i32, i32)) {
    // `pos` の書き込みで `Changed` が立ち、`rendering::buildings::refresh_node_appearance` /
    // `rendering::traffic::rebuild_edges` が追従する
    city.pos.insert(node, cell);
}

/// Security Group をどうするか（2026-08-28・利用者指定）。空配列を「保持」と読まない——型で分ける
/// （空の `Replace` は「全部外す」）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityGroupUpdate<'a> {
    /// 既にある SG をそのまま残す（同じ VPC の中で動かすとき）
    Preserve,
    /// 選ばれたもので置き換える（別の VPC へ移すとき）
    Replace(&'a [iac_core::cfn::LogicalId]),
}

/// 複数 Subnet の型を、掴んだまま別の Subnet へ移す（docs/62）。
///
/// - 新規配置と書き込みを共有しない（利用者指定）——`iac::author` の `place_properties` は
///   `Properties` 全体を作るので、既存に当てると兄弟（`AssignPublicIp` など）が消える。
///   経路（`container_path`）を辿り、`Subnets` だけ差し替える。
/// - 失敗したら正本も座標も変えない（片方だけ動くと食い違ったまま残る）。
/// - 別の VPC へは SG を持ち越さない（SG は VPC に属する）。[`SecurityGroupUpdate::Preserve`] なら断る。
pub fn apply_multi_subnet_move(
    city: &mut CityGraph,
    iac: &mut IaCState,
    id: &iac_core::cfn::LogicalId,
    node: sim_core::NodeId,
    cell: (i32, i32),
    subnets: &[iac_core::cfn::LogicalId],
    security_groups: SecurityGroupUpdate<'_>,
) -> Result<(), MultiSubnetMoveError> {
    use iac_core::cfn::CfnValue;
    if subnets.is_empty() {
        return Err(MultiSubnetMoveError::NoSubnet);
    }
    let document = iac
        .document
        .as_ref()
        .ok_or(MultiSubnetMoveError::NoDocument)?;
    let res = document
        .resources
        .get(id)
        .ok_or_else(|| MultiSubnetMoveError::Gone(id.clone()))?;
    let Some(iac_core::subnet_move::ManySubnets::Nested {
        container_path,
        subnets_property,
        security_groups_property,
        ..
    }) = iac_core::subnet_move::many_subnets(&res.cfn_type)
    else {
        return Err(MultiSubnetMoveError::NotNested);
    };

    // 行き先の Subnet が全部同じ VPC か——混ぜると実物では作れない
    let mut vpcs = subnets
        .iter()
        .map(|s| iac_core::vpc_reach::vpc_of(&document.resources, s));
    let first = vpcs
        .next()
        .expect("空でないことは上で見た")
        .map_err(|_| MultiSubnetMoveError::UnknownVpc)?;
    for other in vpcs {
        if other.map_err(|_| MultiSubnetMoveError::UnknownVpc)? != first {
            return Err(MultiSubnetMoveError::SubnetsSpanVpcs);
        }
    }

    // 別の VPC へ移すのに SG を持ち越そうとしたら断る
    let from = iac_core::vpc_reach::vpc_of(&document.resources, id).ok();
    let crossing = from.as_ref().is_some_and(|f| *f != first);
    if crossing && security_groups == SecurityGroupUpdate::Preserve {
        return Err(MultiSubnetMoveError::SecurityGroupsWouldCrossVpcs);
    }

    // ここまで何も書いていない——断るなら盤面も正本も無傷である
    let document = iac.document.as_mut().expect("上で在ることを見た");
    let res = document.resources.get_mut(id).expect("上で在ることを見た");
    let bag = res.properties.get_or_insert_with(Default::default);
    // 経路を辿る——無ければ作るが、在れば中身を残す
    let mut here = bag;
    for key in container_path {
        let slot = here
            .entry((*key).to_string())
            .or_insert_with(|| CfnValue::Map(Default::default()));
        let CfnValue::Map(inner) = slot else {
            // 入れ子でないものを踏み潰さない——人が書いた値かもしれない
            return Err(MultiSubnetMoveError::NotNested);
        };
        here = inner;
    }
    here.insert(
        subnets_property.to_string(),
        CfnValue::List(refs_of(subnets)?),
    );
    if let SecurityGroupUpdate::Replace(sgs) = security_groups {
        here.insert(
            security_groups_property.to_string(),
            CfnValue::List(refs_of(sgs)?),
        );
    }
    // 正本が変わってから座標——上のどこで断っても座標は動いていない
    city.pos.insert(node, cell);
    Ok(())
}

/// 論理IDの並びを `Ref` の配列にする。
fn refs_of(
    ids: &[iac_core::cfn::LogicalId],
) -> Result<Vec<iac_core::cfn::CfnValue>, MultiSubnetMoveError> {
    ids.iter()
        .map(|i| {
            iac_core::cfn::CfnValue::reference(i.as_str())
                .map_err(|_| MultiSubnetMoveError::Gone(i.clone()))
        })
        .collect()
}

/// 盤面に出ないリソースを1件だけ消す（docs/64 段A）。
///
/// `DBSubnetGroup` はノードに結ばない（複数の RDS が共有する・docs/52 §3.1）ので、参照が全部消えた
/// Group を消す手段がここしか無い。
///
/// 断る対象を型で持つ（呼び手の作法に頼らない）:
///
/// | VPC / Subnet | [docs/63](../../../../../docs/63-authoring-enclosures.md) の固定契約——消す道を持たせない |
/// |---|---|
/// | ノードに結ばれた論理ID | 建物の撤去が既に在る——2つの道で消せると、片方だけが `bindings` を掃除する |
///
/// 指名した1件だけ——連鎖削除も参照の掃除もしない（[docs/37 §2.3](../../../../../docs/history/37-owning-network-resources.md)。
/// 指名していないものが黙って消えるのは最悪の形）。宙に浮いた参照は書き出し前検査が報告する。
/// 断るときは正本を触らない。
pub fn apply_remove_resource(
    iac: &mut IaCState,
    id: &iac_core::cfn::LogicalId,
) -> Result<(), RemoveResourceError> {
    let Some(document) = iac.document.as_ref() else {
        return Err(RemoveResourceError::NoDocument);
    };
    let Some(res) = document.resources.get(id) else {
        return Err(RemoveResourceError::Gone(id.clone()));
    };
    // 囲いは docs/63 の契約——型で断る
    if iac_core::enclosure::is_enclosure_type(&res.cfn_type) {
        return Err(RemoveResourceError::IsEnclosure(id.clone()));
    }
    // 建物は既存の撤去が消す——対応表を掃除できるのはあちらだけである
    if let Some(node) = iac.bindings.owner_of(id) {
        return Err(RemoveResourceError::BoundToNode {
            id: id.clone(),
            node,
        });
    }
    // ここまで何も書いていない——断るなら正本は無傷である
    let document = iac.document.as_mut().expect("上で在ることを見た");
    document.resources.remove(id);
    Ok(())
}

/// 欠けた既定ネットワークを戻す（docs/63 §2）。
///
/// 何を足すかは [`crate::iac::author::plan_restore`] が全部決める（純関数）。ここは計画を一括で
/// 当てるだけ（利用者指定）——計画は欠けたものしか返さないので、`insert` は必ず成功し、既存は
/// 値が違っても上書きしない（利用者指定）。
///
/// 正本が無ければ（取り込みで置き換わった盤面）、種まきと同じ [`iac_core::ImportSource::InGame`] で作る。
pub fn apply_restore_default_network(iac: &mut IaCState) -> Result<usize, RestoreError> {
    use crate::iac::author::{RestorePlan, plan_restore};

    let plan = match iac.document.as_ref() {
        Some(doc) => plan_restore(&doc.resources),
        // 正本が無い＝1つも在らない——計画は「全部欠けている」になる
        None => plan_restore(&iac_core::IaCProperties::new()),
    };
    let missing = match plan {
        RestorePlan::AlreadyComplete => return Err(RestoreError::AlreadyComplete),
        RestorePlan::Conflict(why) => return Err(RestoreError::Conflict(why)),
        RestorePlan::Restorable(missing) => missing,
    };
    // ここから書く——断るなら正本は無傷である
    let doc = iac
        .document
        .get_or_insert_with(|| iac_core::IaCDocument::new(iac_core::ImportSource::InGame));
    let n = missing.len();
    for (id, res) in missing {
        // 計画が「欠けている」と言ったものだけ——重複しない
        doc.resources
            .insert(id, res)
            .expect("計画が欠けているものだけを返す");
    }
    debug_assert_eq!(
        plan_restore(&iac.document.as_ref().expect("上で作った").resources),
        crate::iac::author::RestorePlan::AlreadyComplete,
        "restore was not atomic: something is still missing after applying the plan"
    );
    Ok(n)
}

/// 復元できない理由（docs/63 §2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RestoreError {
    /// 既に9つとも在る——押しても何も起きない（失敗ではない）
    AlreadyComplete,
    /// 競合——全体を変更していない
    Conflict(crate::iac::author::RestoreConflict),
}

impl std::fmt::Display for RestoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyComplete => write!(f, "不足しているネットワーク部品はありません"),
            Self::Conflict(why) => write!(f, "{why}"),
        }
    }
}

/// 消せない理由（docs/64 段A）——「消せません」だけにしない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveResourceError {
    NoDocument,
    Gone(iac_core::cfn::LogicalId),
    /// VPC / Subnet——docs/63 の固定ネットワーク契約
    IsEnclosure(iac_core::cfn::LogicalId),
    /// 盤面の建物——撤去で消す
    BoundToNode {
        id: iac_core::cfn::LogicalId,
        node: sim_core::NodeId,
    },
}

impl std::fmt::Display for RemoveResourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDocument => write!(f, "設計図がありません"),
            Self::Gone(id) => write!(f, "{id} が設計図にありません"),
            Self::IsEnclosure(id) => write!(
                f,
                "{id} は VPC / Subnet なので、ここからは消せません（足りないものは「不足しているネットワーク部品を追加」で戻せます）"
            ),
            Self::BoundToNode { id, .. } => {
                write!(f, "{id} は盤面の建物です。建物を撤去してください")
            }
        }
    }
}

/// [`apply_multi_subnet_move`] が断る理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultiSubnetMoveError {
    NoDocument,
    NoSubnet,
    Gone(iac_core::cfn::LogicalId),
    NotNested,
    UnknownVpc,
    SubnetsSpanVpcs,
    SecurityGroupsWouldCrossVpcs,
}

impl std::fmt::Display for MultiSubnetMoveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoDocument => write!(f, "設計図がありません"),
            Self::NoSubnet => write!(f, "Subnet を1つ以上選んでください"),
            Self::Gone(id) => write!(f, "{id} が設計図にありません"),
            Self::NotNested => write!(f, "この種類は入れ子で Subnet を持ちません"),
            Self::UnknownVpc => write!(f, "選んだ Subnet の VPC を辿れません"),
            Self::SubnetsSpanVpcs => write!(f, "違う VPC の Subnet は混ぜられません"),
            Self::SecurityGroupsWouldCrossVpcs => write!(
                f,
                "別の VPC へ移すので、移動先の Security Group を選び直してください"
            ),
        }
    }
}

/// 型（variant）を変えてよいか（docs/07 §5・docs/71 R2-4）。
///
/// ミッションでは [`sim_core::Mission::can_tune`]（`placeable` と `editable_variants`）に従う。
/// サンドボックスは常に変えてよい——作者の制約は無い。
///
/// 画面と変更処理の両方がこの1つを見る——画面だけで止めると、別の入口から通る。
#[derive(Clone, Copy, Debug)]
pub enum TuneRule<'a> {
    /// 何でも変えてよい（サンドボックス）
    Free,
    /// このミッションが許すものだけ
    Mission(&'a sim_core::Mission),
}

impl<'a> TuneRule<'a> {
    pub fn of(source: crate::content::PlaySource, mission: &'a sim_core::Mission) -> Self {
        if source.is_sandbox() {
            TuneRule::Free
        } else {
            TuneRule::Mission(mission)
        }
    }

    pub fn allows(&self, service: &str) -> bool {
        match self {
            TuneRule::Free => true,
            TuneRule::Mission(m) => m.can_tune(service),
        }
    }

    /// 変えられないなら、その理由（画面と報せにそのまま出す）
    pub fn refusal(&self, service: &str) -> Option<String> {
        (!self.allows(service))
            .then(|| format!("このミッションでは {service} の型を変えられません"))
    }
}

/// 正本のリソースが、どのサービスの建物になるか（型の規則を引くため）
fn service_of(
    document: &iac_core::IaCDocument,
    logical_id: &iac_core::LogicalId,
) -> Option<&'static str> {
    let resource = document.resources.get(logical_id)?;
    iac_core::relation::primary_service_of(iac_core::plan::PROVIDER, &resource.cfn_type)
}

/// このリソース型のこのプロパティを編集すると型が変わりうるなら、断る理由（[`TuneRule`]）。
///
/// 画面（編集欄を出すか）と変更処理（[`apply_edits`]）が同じこれを見る。
/// 型に関係しないプロパティは `None`（一律に禁止しない）。
pub fn edit_refusal(rule: TuneRule<'_>, cfn_type: &str, property: &str) -> Option<String> {
    let service = iac_core::relation::primary_service_of(iac_core::plan::PROVIDER, cfn_type)?;
    if !crate::play::project::edit::changes_the_board(service, property) {
        return None;
    }
    rule.refusal(service)
}

fn refuse_edit(
    document: &iac_core::IaCDocument,
    rule: TuneRule<'_>,
    action: &crate::play::project::edit::EditAction,
) -> Option<String> {
    use crate::play::project::edit::EditAction;
    let (EditAction::Commit {
        logical_id,
        property,
        ..
    }
    | EditAction::Clear {
        logical_id,
        property,
        ..
    }) = action;
    let resource = document.resources.get(logical_id)?;
    edit_refusal(rule, &resource.cfn_type, property)
}

/// 各建物のいまのタイプ（variant）。[`count_type_changes`] と組で使う。
fn types_of(city: &CityGraph) -> std::collections::HashMap<sim_core::NodeId, String> {
    city.graph
        .nodes()
        .iter()
        .map(|n| (n.id, n.service.variant.clone()))
        .collect()
}

/// タイプが変わった建物の数だけ、変更回数を増やす（docs/07 §5「インスタンスタイプ変更」・docs/71 R2-3）。
///
/// タイプを変える入口は2つ（正本の編集 [`apply_edits`] とシム側の上書き [`apply_sim_override`]）あり、
/// どちらも盤面の variant を導き直す。同じ値の書き直しなど、タイプが変わらなければ数えない
/// （docs/07 §5「冪等な操作は数えない」）。前後どちらかにしか無い建物はここでは数えない。
fn count_type_changes(
    city: &mut CityGraph,
    before: &std::collections::HashMap<sim_core::NodeId, String>,
) {
    let changed = city
        .graph
        .nodes()
        .iter()
        .filter(|n| before.get(&n.id).is_some_and(|v| *v != n.service.variant))
        .count();
    city.change_count += changed as u32;
}

/// [`apply_edits`] の結果。正本が無ければ `None`（当てる先が無い）。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AppliedEdits {
    /// 断った編集の理由（[`TuneRule`]）。断った編集は正本に当てていない
    pub refused: Vec<String>,
}

/// 決まった編集を決まった順に全部正本へ当て、盤面へ射影し直す（docs/59 §18.7）。
///
/// 射影は丸ごと当て直す（docs/22 §4.2）——「絵が変わる編集か」のような分岐にぶら下げると、
/// 決め手のプロパティを1つ取りこぼしただけで建物が追随しない。射影できなかった値の報告は
/// 捨てない（呼び手が画面へ出す）。
pub fn apply_edits(
    city: &mut CityGraph,
    iac: &mut IaCState,
    overrides: &SimOverrides,
    catalog: &sim_core::Catalog,
    rule: TuneRule<'_>,
    edits: impl IntoIterator<Item = crate::play::project::edit::EditAction>,
) -> Option<AppliedEdits> {
    // 正本が無ければ当てる先が無い（`None`）
    let document = iac.document.as_mut()?;
    let mut refused = Vec::new();
    for action in edits {
        // 型を変える編集は、許されていなければ正本へ当てない（docs/71 R2-4）
        if let Some(why) = refuse_edit(document, rule, &action) {
            refused.push(why);
            continue;
        }
        crate::play::project::edit::apply_action(document, action);
    }
    let before = types_of(city);
    // 正本 → 盤面（docs/19 §7・docs/22 §4.2 の射影）
    iac.reservations = crate::iac::projection::apply_document_to_board(
        document,
        catalog,
        &iac.bindings,
        overrides,
        &mut city.graph,
    );
    count_type_changes(city, &before);
    Some(AppliedEdits { refused })
}

/// シムだけの明示入力を盤面へ置く（docs/25 §3）。CFn に「需要」は無いので射影を通さない。
pub fn apply_traffic(
    city: &mut CityGraph,
    node: sim_core::NodeId,
    traffic: Option<sim_core::TrafficSource>,
) {
    city.graph.set_traffic(node, traffic);
}

/// モデルへ流すトークン量を置く（docs/60）。付けると外すを1本で受ける。
pub fn apply_tokens(
    city: &mut CityGraph,
    node: sim_core::NodeId,
    tokens: Option<sim_core::TokenUsage>,
) {
    city.graph.set_tokens(node, tokens);
}

/// シム側の上書きを当てられなかった理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverrideError {
    /// 宣言そのものを断った（[`TuneRule`]）。上書きも盤面も変えていない
    Refused(String),
    /// 宣言は変わったが、盤面が追随できなかった
    Reproject(crate::iac::sim_override::ChangeError),
}

impl std::fmt::Display for OverrideError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OverrideError::Refused(why) => write!(f, "{why}"),
            OverrideError::Reproject(e) => write!(f, "{e}"),
        }
    }
}

/// シムの上書きを1件当て、盤面へ射影し直す（docs/25 §3）。
///
/// 上書き・盤面・対応表・報告を1本で触る——ばらばらだと、上書きだけ入って盤面が追随しない。
/// 盤面を直に触る近道を作らない（docs/22 §4.2。正本を通らない盤面の書き換えになる）。
/// 降ろした建物の選択の掃除は呼び手（UI 状態・§15.1）。
pub fn apply_sim_override(
    city: &mut CityGraph,
    iac: &mut IaCState,
    overrides: &mut SimOverrides,
    catalog: &sim_core::Catalog,
    rule: TuneRule<'_>,
    change: crate::iac::sim_override::Change,
) -> Option<Result<crate::iac::sim_override::Reprojected, OverrideError>> {
    // 欄ごとに借りを割る——`document.clone()` は深い複製で、大きいテンプレートでは画面が止まる。
    // 正本は読むだけ・対応表は書くだけなので、分解すれば写さずに済む。
    let IaCState {
        document,
        bindings,
        reservations,
        ..
    } = iac;
    // `None` は「当てる先が無い」（失敗ではない）。呼び手が確かめていても、ここでも塞ぐ
    let document = document.as_ref()?;
    // 型の宣言は、許されていなければ受け取らない（docs/71 R2-4）。
    // 解除は通す——作者の決めた導出へ戻すだけで、戻す道を塞がない
    if let crate::iac::sim_override::Change::Set { logical_id, .. } = &change
        && let Some(why) = service_of(document, logical_id).and_then(|s| rule.refusal(s))
    {
        return Some(Err(OverrideError::Refused(why)));
    }
    let before = types_of(city);
    let done = match crate::iac::sim_override::apply_change(
        change,
        overrides,
        city,
        document,
        bindings,
        catalog,
        crate::iac::build::Layout {
            width: crate::play::design::city::GRID_W,
            height: crate::play::design::city::GRID_H,
        },
    ) {
        Ok(done) => done,
        // 宣言そのものは残っている——盤面が追随できなかったことだけを言う
        Err(e) => return Some(Err(OverrideError::Reproject(e))),
    };
    // 報告は捨てない——射影できなかった値は画面へ出す
    *reservations = done.reservations.clone();
    count_type_changes(city, &before);
    Some(Ok(done))
}

/// 2つの建物を繋ぐ（docs/59 §18.8）。既に繋がっていれば何もしない（変更回数も増やさない）。
/// 繋がったら `true`（呼び手が走行中のシムへ渡す）。
///
/// 配線は正本に入らない（docs/20 §1.5）ので、触るのは盤面だけ。
pub fn apply_connect(
    city: &mut CityGraph,
    from: sim_core::NodeId,
    to: sim_core::NodeId,
    catalog: &sim_core::Catalog,
) -> bool {
    city.connect(from, to, catalog)
}

/// 繋がりを切る。既に消えている辺（撤去と競合した等）では `false`——呼び手は選択だけ落とす。
pub fn apply_disconnect(
    city: &mut CityGraph,
    from: sim_core::NodeId,
    to: sim_core::NodeId,
) -> bool {
    city.disconnect(from, to)
}

/// 門を反転する。`gate_open` は保存され、`change_count` も進む——設計変更である。
/// シムへの反映は呼び手が対で行う（`sync_sim_graph`。片方だけだと盤面とシムがずれる）。
pub fn apply_toggle_gate(city: &mut CityGraph, id: sim_core::NodeId) {
    city.toggle_gate(id);
}

/// ネットワーク操作を正本へ確定する（docs/59 §18.8）。
///
/// 押した時点でもう一度確かめる（訊いている間に取り込み直されていることがある）。判定は落とす
/// ときと同じ `iac_core::network_ops` の1本。正本が無ければ `None`（当てる先が無い。失敗ではない）。
pub fn apply_network_op(
    iac: &mut IaCState,
    op: &iac_core::network_ops::NetworkOp,
) -> Option<Result<NetworkApplied, NetworkOpError>> {
    // 欄ごとに借りを割る——正本と採番は同じ `IaCState` の中である
    let IaCState {
        document,
        allocator,
        ..
    } = iac;
    let document = document.as_mut()?;
    let fresh = match iac_core::network_ops::plan(&document.resources, op) {
        Ok(fresh) => fresh,
        Err(e) => return Some(Err(NetworkOpError::Stale(e))),
    };
    match crate::iac::author::apply_network(document, allocator, &fresh) {
        Ok(made) => Some(Ok(NetworkApplied {
            made,
            deletes: fresh.deletes,
        })),
        Err(e) => Some(Err(NetworkOpError::Write(e))),
    }
}

/// ネットワーク操作の結果——呼び手が報せの文言に使う。
pub struct NetworkApplied {
    /// 作った論理ID（空なら消しただけ）
    pub made: Vec<iac_core::cfn::LogicalId>,
    /// 消した論理ID
    pub deletes: Vec<iac_core::cfn::LogicalId>,
}

/// ネットワーク操作が通らなかった理由（型のまま返す・§18.5 の規律）。
pub enum NetworkOpError {
    /// 訊いている間に正本が変わった——もう成り立たない
    Stale(iac_core::network_ops::OpError),
    /// 正本へ書けなかった
    Write(crate::iac::author::AuthorError),
}

/// リクエスト元の地域を当てる（docs/42 §2.6）。届け先は3つあり、1つでも欠けると画面と実際がずれる:
///
/// | 届け先 | 欠けると |
/// |---|---|
/// | `SandboxSetup::demand_region` | 次に開いたとき選び直しになる（画面の状態） |
/// | `Mission::demand_region` | 次に始めるシムが古い地域で走る |
/// | 走行中の `Simulation` | いま走っているシムに反映されない（生成時に `Mission` を clone して持つ） |
///
/// 入口を1本にして、どれかだけ更新する経路を作らない。
pub fn apply_demand_region(
    region: String,
    sandbox: &mut crate::play::SandboxSetup,
    mission: &mut sim_core::Mission,
    sim: Option<&mut crate::play::simulation::run::SimRes>,
) {
    sandbox.demand_region = region.clone();
    mission.demand_region = Some(region.clone());
    if let Some(s) = sim {
        s.sim.set_demand_region(Some(region));
    }
}

/// シナリオの需要カーブを当てる（docs/61 §5.2a）。正本は `Mission::demand` の1つ（第二の器を
/// 作らない。シムは `mission.demand_at(t)` を読む）。
///
/// 走行中には当てない——`Simulation` は生成時に `Mission` を clone して持ち、地域と違って
/// `set_demand` も無いので届ける道が無い。窓の側（`ui::windows::load`）で設計中だけ触らせる。
pub fn apply_demand(mission: &mut sim_core::Mission, points: Vec<sim_core::mission::DemandPoint>) {
    mission.demand = points;
}

// `apply_multi_subnet_move` は正本と座標を同時に触るので、ここで直に確かめるほうが読める。
#[cfg(test)]
mod multi_subnet_move_tests {
    use super::*;
    use iac_core::cfn::{CfnValue, LogicalId, PropertyBag};
    use iac_core::{IaCDocument, IaCProperties, IaCResource};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn res(cfn_type: &str, props: Vec<(&str, CfnValue)>) -> IaCResource {
        let mut r = IaCResource::new(cfn_type);
        let mut bag = PropertyBag::new();
        for (k, v) in props {
            bag.insert(k.to_string(), v);
        }
        r.properties = Some(bag);
        r
    }

    fn refs(ids: &[&str]) -> CfnValue {
        CfnValue::List(
            ids.iter()
                .map(|i| CfnValue::reference(i).unwrap())
                .collect(),
        )
    }

    /// VPC 2つ・各2 Subnet・各1 SG。`Fn1`（Lambda）は VpcA 側に居る。
    ///
    /// `AssignPublicIp` を入れてある——兄弟が消えないことを見るため。
    fn two_vpcs() -> IaCState {
        let mut p = IaCProperties::new();
        for (vpc, subnets, sg) in [("VpcA", ["A1", "A2"], "SgA"), ("VpcB", ["B1", "B2"], "SgB")] {
            p.insert(id(vpc), res("AWS::EC2::VPC", vec![])).unwrap();
            for s in subnets {
                p.insert(
                    id(s),
                    res(
                        "AWS::EC2::Subnet",
                        vec![("VpcId", CfnValue::reference(vpc).unwrap())],
                    ),
                )
                .unwrap();
            }
            p.insert(
                id(sg),
                res(
                    "AWS::EC2::SecurityGroup",
                    vec![("VpcId", CfnValue::reference(vpc).unwrap())],
                ),
            )
            .unwrap();
        }
        let mut inner = PropertyBag::new();
        inner.insert("SubnetIds".into(), refs(&["A1"]));
        inner.insert("SecurityGroupIds".into(), refs(&["SgA"]));
        // 兄弟——消えてはいけない
        inner.insert("AssignPublicIp".into(), CfnValue::Str("ENABLED".into()));
        p.insert(
            id("Fn1"),
            res(
                "AWS::Lambda::Function",
                vec![("VpcConfig", CfnValue::Map(inner))],
            ),
        )
        .unwrap();
        let mut document = IaCDocument::new(iac_core::ImportSource::InGame);
        document.resources = p;
        IaCState {
            document: Some(document),
            ..Default::default()
        }
    }

    fn nested_of(iac: &IaCState) -> PropertyBag {
        let CfnValue::Map(inner) = iac
            .resources()
            .get(&id("Fn1"))
            .unwrap()
            .props()
            .unwrap()
            .get("VpcConfig")
            .unwrap()
        else {
            panic!("入れ子でない")
        };
        inner.clone()
    }

    fn a_node() -> (CityGraph, sim_core::NodeId) {
        let mut city = CityGraph::default();
        let node = sim_core::NodeId(1);
        city.pos.insert(node, (5, 5));
        (city, node)
    }

    /// 同じ VPC の中で動かしても、既存 SG と `AssignPublicIp` は残る。
    #[test]
    fn moving_inside_one_vpc_keeps_the_security_groups_and_the_siblings() {
        let mut iac = two_vpcs();
        let (mut city, node) = a_node();
        apply_multi_subnet_move(
            &mut city,
            &mut iac,
            &id("Fn1"),
            node,
            (9, 9),
            &[id("A2")],
            SecurityGroupUpdate::Preserve,
        )
        .expect("同じ VPC の中なら移せる");
        let inner = nested_of(&iac);
        assert_eq!(
            inner.get("SubnetIds"),
            Some(&refs(&["A2"])),
            "Subnet が差し替わっていない"
        );
        assert_eq!(
            inner.get("SecurityGroupIds"),
            Some(&refs(&["SgA"])),
            "⚠️ **既存の Security Group が消えた**"
        );
        assert_eq!(
            inner.get("AssignPublicIp"),
            Some(&CfnValue::Str("ENABLED".into())),
            "⚠️ **兄弟のプロパティが消えた**——新規配置の書き込みを流用している"
        );
        assert_eq!(city.pos.get(&node), Some(&(9, 9)), "座標が動いていない");
    }

    /// 別の VPC へ移すときは、移動先の SG へ置き換える。
    #[test]
    fn moving_across_vpcs_replaces_the_security_groups() {
        let mut iac = two_vpcs();
        let (mut city, node) = a_node();
        apply_multi_subnet_move(
            &mut city,
            &mut iac,
            &id("Fn1"),
            node,
            (9, 9),
            &[id("B1")],
            SecurityGroupUpdate::Replace(&[id("SgB")]),
        )
        .expect("移動先の SG を選べば移せる");
        let inner = nested_of(&iac);
        assert_eq!(inner.get("SubnetIds"), Some(&refs(&["B1"])));
        assert_eq!(inner.get("SecurityGroupIds"), Some(&refs(&["SgB"])));
        assert_eq!(
            inner.get("AssignPublicIp"),
            Some(&CfnValue::Str("ENABLED".into())),
            "⚠️ **VPC を跨いでも兄弟は残る**"
        );
    }

    /// 別の VPC へ古い SG を持ち越そうとしたら断る——AWS 上で不正になる。
    #[test]
    fn keeping_the_old_security_groups_across_vpcs_is_refused() {
        let mut iac = two_vpcs();
        let (mut city, node) = a_node();
        let before = nested_of(&iac);
        assert_eq!(
            apply_multi_subnet_move(
                &mut city,
                &mut iac,
                &id("Fn1"),
                node,
                (9, 9),
                &[id("B1")],
                SecurityGroupUpdate::Preserve,
            ),
            Err(MultiSubnetMoveError::SecurityGroupsWouldCrossVpcs)
        );
        assert_eq!(nested_of(&iac), before, "⚠️ **断ったのに正本が変わった**");
        assert_eq!(
            city.pos.get(&node),
            Some(&(5, 5)),
            "⚠️ **断ったのに座標が動いた**"
        );
    }

    /// 違う VPC の Subnet を混ぜたら断る——実物では作れない。
    #[test]
    fn mixing_subnets_from_two_vpcs_is_refused() {
        let mut iac = two_vpcs();
        let (mut city, node) = a_node();
        assert_eq!(
            apply_multi_subnet_move(
                &mut city,
                &mut iac,
                &id("Fn1"),
                node,
                (9, 9),
                &[id("A1"), id("B1")],
                SecurityGroupUpdate::Replace(&[id("SgA")]),
            ),
            Err(MultiSubnetMoveError::SubnetsSpanVpcs)
        );
        assert_eq!(
            city.pos.get(&node),
            Some(&(5, 5)),
            "⚠️ **断ったのに座標が動いた**"
        );
    }

    /// 失敗したら正本も座標も動かない（`NoSubnet` の道でも同じ）。
    #[test]
    fn a_refused_move_changes_neither_the_document_nor_the_cell() {
        let mut iac = two_vpcs();
        let (mut city, node) = a_node();
        let before = nested_of(&iac);
        assert_eq!(
            apply_multi_subnet_move(
                &mut city,
                &mut iac,
                &id("Fn1"),
                node,
                (9, 9),
                &[],
                SecurityGroupUpdate::Preserve,
            ),
            Err(MultiSubnetMoveError::NoSubnet)
        );
        assert_eq!(nested_of(&iac), before, "⚠️ **正本が変わった**");
        assert_eq!(city.pos.get(&node), Some(&(5, 5)), "⚠️ **座標が動いた**");
    }

    // =========================================================================
    // 盤面に出ないリソースを消す（docs/64 段A）。陰性対照は「断ること」側
    // =========================================================================

    /// 孤立した Group を持つ正本（`bind_db` が RDS を結ぶかを決める）。
    fn with_group(bind_db: bool) -> IaCState {
        let mut p = IaCProperties::new();
        p.insert(id("Vpc"), res("AWS::EC2::VPC", vec![])).unwrap();
        p.insert(
            id("Sub"),
            res(
                "AWS::EC2::Subnet",
                vec![("VpcId", CfnValue::reference("Vpc").unwrap())],
            ),
        )
        .unwrap();
        p.insert(
            id("SharedDbSubnets"),
            res("AWS::RDS::DBSubnetGroup", vec![]),
        )
        .unwrap();
        p.insert(id("Db1"), res("AWS::RDS::DBInstance", vec![]))
            .unwrap();
        let mut iac = IaCState::default();
        let mut doc = IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        doc.resources = p;
        iac.document = Some(doc);
        if bind_db {
            iac.bindings
                .bind(sim_core::NodeId(1), vec![id("Db1")])
                .unwrap();
        }
        iac
    }

    /// 孤立した Group を消せること（docs/64 段A の本命）。
    #[test]
    fn an_orphan_group_can_be_removed() {
        let mut iac = with_group(false);
        assert_eq!(
            apply_remove_resource(&mut iac, &id("SharedDbSubnets")),
            Ok(())
        );
        assert!(
            iac.resources().get(&id("SharedDbSubnets")).is_none(),
            "⚠️ **消えていない**"
        );
        // 指名した1件だけ——連鎖していない
        for kept in ["Vpc", "Sub", "Db1"] {
            assert!(
                iac.resources().get(&id(kept)).is_some(),
                "⚠️ **{kept} まで消えた**——連鎖削除している"
            );
        }
    }

    /// VPC / Subnet はこの入口で消せない（docs/63 の固定契約・受入条件5）。
    #[test]
    fn the_fixed_network_cannot_be_removed_through_this_entry() {
        for enclosure in ["Vpc", "Sub"] {
            let mut iac = with_group(false);
            let err = apply_remove_resource(&mut iac, &id(enclosure)).unwrap_err();
            assert!(
                matches!(err, RemoveResourceError::IsEnclosure(_)),
                "⚠️ **{enclosure} を囲いとして断っていない**: {err:?}"
            );
            // 断ったなら正本は無傷
            assert!(
                iac.resources().get(&id(enclosure)).is_some(),
                "⚠️ **断ったのに消えている**"
            );
        }
    }

    /// ノードに結ばれた論理IDも消せない（受入条件5b）。
    ///
    /// 2つの道で消せると、片方だけが `bindings` を掃除して対応表が正本とずれる。
    #[test]
    fn a_resource_bound_to_a_node_is_left_to_the_building_removal() {
        let mut iac = with_group(true);
        let err = apply_remove_resource(&mut iac, &id("Db1")).unwrap_err();
        assert!(
            matches!(err, RemoveResourceError::BoundToNode { .. }),
            "⚠️ **結ばれた建物を断っていない**: {err:?}"
        );
        assert!(
            iac.resources().get(&id("Db1")).is_some(),
            "⚠️ **断ったのに消えている**"
        );
    }

    /// 無いものを消そうとしたら、理由を返す（黙って成功しない）。
    #[test]
    fn removing_something_that_is_not_there_says_so() {
        let mut iac = with_group(false);
        assert_eq!(
            apply_remove_resource(&mut iac, &id("Nope")),
            Err(RemoveResourceError::Gone(id("Nope")))
        );
    }

    /// 理由が字になること——「消せません」だけにしない。
    #[test]
    fn every_refusal_says_what_to_do_instead() {
        let mut iac = with_group(true);
        let enclosure = apply_remove_resource(&mut iac, &id("Vpc"))
            .unwrap_err()
            .to_string();
        assert!(
            enclosure.contains("「不足しているネットワーク部品を追加」で戻せます"),
            "⚠️ **囲いの断り文に、戻す道が出ていない**: {enclosure}"
        );
        let bound = apply_remove_resource(&mut iac, &id("Db1"))
            .unwrap_err()
            .to_string();
        assert!(
            bound.contains("撤去"),
            "⚠️ **建物の断り文に、消す道が出ていない**: {bound}"
        );
    }
}

#[cfg(test)]
mod restore_default_network_tests {
    use super::*;
    use crate::iac::author::{RestoreConflict, sandbox_network};
    use iac_core::cfn::LogicalId;

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn with(doc: Option<iac_core::IaCDocument>) -> IaCState {
        IaCState {
            document: doc,
            ..Default::default()
        }
    }

    /// 正本が1つも無いところへ、一式が戻ること（取り込みで消えた形）。
    #[test]
    fn a_board_without_any_document_gets_the_whole_set() {
        let mut iac = with(None);
        let n = apply_restore_default_network(&mut iac).expect("戻せるはず");
        assert_eq!(n, sandbox_network().resources.len());
        // 戻した後は「既に正常」——もう一度押しても何も起きない
        assert_eq!(
            apply_restore_default_network(&mut iac),
            Err(RestoreError::AlreadyComplete)
        );
    }

    /// 欠けたものだけが増える——既存には指一本触れない。
    #[test]
    fn only_the_missing_ones_are_added_and_nothing_else_changes() {
        let mut doc = sandbox_network();
        doc.resources.remove(&id("SandboxPrivateSubnet"));
        // 人が書き換えた値——上書きされないことを見る
        let vpc = doc.resources.get_mut(&id("SandboxVpc")).expect("VPC");
        vpc.properties.get_or_insert_with(Default::default).insert(
            "CidrBlock".into(),
            iac_core::cfn::CfnValue::Str("192.168.0.0/16".into()),
        );
        let before = doc.resources.len();
        let mut iac = with(Some(doc));

        assert_eq!(apply_restore_default_network(&mut iac), Ok(1));
        assert_eq!(
            iac.resources().len(),
            before + 1,
            "⚠️ **1つだけ増えていない**"
        );
        let after = iac.resources().get(&id("SandboxVpc")).expect("VPC");
        let cidr = format!("{:?}", after.properties.as_ref().expect("Properties"));
        assert!(
            cidr.contains("192.168.0.0/16"),
            "⛔ **人が書き換えた値を上書きした**: {cidr}"
        );
    }

    /// 独自 VPC が在るなら、1つも足さない（全体を変更しない）。
    #[test]
    fn a_foreign_vpc_leaves_the_document_untouched() {
        let mut doc = iac_core::IaCDocument::new(iac_core::ImportSource::CfnTemplate);
        doc.resources
            .insert(id("MyOwnVpc"), iac_core::IaCResource::new("AWS::EC2::VPC"))
            .unwrap();
        let mut iac = with(Some(doc));

        let err = apply_restore_default_network(&mut iac).unwrap_err();
        assert!(matches!(
            err,
            RestoreError::Conflict(RestoreConflict::ForeignVpc(_))
        ));
        assert_eq!(
            iac.resources().len(),
            1,
            "⚠️ **断ったのに何かを足した**——**全体を変更しない契約**である"
        );
    }

    /// 型が食い違うなら、1つも足さない（途中まで追加しない）。
    #[test]
    fn a_type_mismatch_adds_nothing_at_all() {
        let mut doc = sandbox_network();
        // たくさん欠けている状態にしてから、1つだけ型を壊す
        for gone in ["SandboxPrivateSubnet", "SandboxInternetGateway"] {
            doc.resources.remove(&id(gone));
        }
        doc.resources.remove(&id("SandboxPublicRouteTable"));
        doc.resources
            .insert(
                id("SandboxPublicRouteTable"),
                iac_core::IaCResource::new("AWS::S3::Bucket"),
            )
            .unwrap();
        let before = doc.resources.len();
        let mut iac = with(Some(doc));

        let err = apply_restore_default_network(&mut iac).unwrap_err();
        assert!(matches!(
            err,
            RestoreError::Conflict(RestoreConflict::TypeMismatch { .. })
        ));
        assert_eq!(
            iac.resources().len(),
            before,
            "⛔ **断ったのに途中まで足した**——**一括適用の契約が破れている**"
        );
    }

    /// 正本を作るときの出どころ——種まきと同じ `InGame`。
    ///
    /// `CfnTemplate` にすると「取り込んだ字面を保つ」と言えなくなる（`iac::author::sandbox_network` と同じ理由）。
    #[test]
    fn a_created_document_says_it_came_from_the_game() {
        let mut iac = with(None);
        apply_restore_default_network(&mut iac).expect("戻せるはず");
        assert_eq!(
            iac.document.as_ref().expect("作られたはず").source,
            iac_core::ImportSource::InGame
        );
    }
}

/// インスタンスタイプの変更を変更回数に数える（docs/71 R2-3・docs/07 §5）。
#[cfg(test)]
mod type_change_count_tests {
    use super::*;
    use crate::iac::sim_override::Change;
    use crate::play::project::edit::{Committed, EditAction};
    use iac_core::cfn::{CfnValue, LogicalId};

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    /// 1台の EC2（`t3.micro`）を取り込んだ盤面と正本
    fn one_server() -> (CityGraph, IaCState, sim_core::Catalog) {
        let catalog = sim_core::Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            r#"{"Resources":{"Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}}}"#,
            &catalog,
            crate::iac::build::Layout {
                width: crate::play::design::city::GRID_W,
                height: crate::play::design::city::GRID_H,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &SimOverrides::default(),
        )
        .expect("取り込める");
        let mut city = CityGraph::default();
        let bindings = city.apply_board(out.board);
        let iac = IaCState {
            document: Some(out.document),
            bindings,
            ..Default::default()
        };
        (city, iac, catalog)
    }

    fn variant_of(city: &CityGraph, iac: &IaCState, logical: &str) -> String {
        let node = iac.bindings.owner_of(&id(logical)).expect("盤面に在る");
        city.graph
            .node(node)
            .expect("ノード")
            .service
            .variant
            .clone()
    }

    fn set_type(to: &str) -> EditAction {
        EditAction::Commit {
            logical_id: id("Web1"),
            property: "InstanceType",
            committed: Committed::Set(CfnValue::Str(to.into())),
            replan: true,
        }
    }

    /// 画面の編集（`apply_edits`）でも、並行実行の予約が盤面へ届く——
    /// 取り込み・読み込みと同じ射影を通る（docs/71 R3-2・`apply_load` の試験と対）
    #[test]
    fn an_edited_reservation_reaches_the_board_through_the_same_projection() {
        let catalog = sim_core::Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            r#"{"Resources":{"Fn1":{"Type":"AWS::Lambda::Function","Properties":{
                "MemorySize":128,"Handler":"index.handler","Role":"arn:aws:iam::1:role/r",
                "Runtime":"python3.12"}}}}"#,
            &catalog,
            crate::iac::build::Layout {
                width: crate::play::design::city::GRID_W,
                height: crate::play::design::city::GRID_H,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &SimOverrides::default(),
        )
        .expect("取り込める");
        let mut city = CityGraph::default();
        let bindings = city.apply_board(out.board);
        let mut iac = IaCState {
            document: Some(out.document),
            bindings,
            ..Default::default()
        };
        let lambda = iac.bindings.owner_of(&id("Fn1")).expect("盤面に在る");

        let applied = apply_edits(
            &mut city,
            &mut iac,
            &SimOverrides::default(),
            &catalog,
            TuneRule::Free,
            [EditAction::Commit {
                logical_id: id("Fn1"),
                property: "ReservedConcurrentExecutions",
                committed: Committed::Set(CfnValue::num("9").unwrap()),
                replan: false,
            }],
        );
        assert!(applied.is_some());
        assert_eq!(
            city.graph
                .node(lambda)
                .expect("ノード")
                .reserved_concurrency,
            Some(9),
            "編集した予約が盤面へ届いていない（画面の確定が射影を通っていない）"
        );
    }

    #[test]
    fn changing_the_instance_type_in_the_template_counts_once() {
        let (mut city, mut iac, catalog) = one_server();
        let overrides = SimOverrides::default();
        assert_eq!(city.change_count, 0);

        assert!(
            apply_edits(
                &mut city,
                &mut iac,
                &overrides,
                &catalog,
                TuneRule::Free,
                [set_type("m5.large")]
            )
            .is_some()
        );
        assert_eq!(
            variant_of(&city, &iac, "Web1"),
            "m5.large",
            "前提: 盤面のタイプが変わる"
        );
        assert_eq!(city.change_count, 1, "タイプを変えたのに変更回数が増えない");

        // 同じ値を書き直しても、タイプは変わらないので数えない
        assert!(
            apply_edits(
                &mut city,
                &mut iac,
                &overrides,
                &catalog,
                TuneRule::Free,
                [set_type("m5.large")]
            )
            .is_some()
        );
        assert_eq!(city.change_count, 1, "タイプが変わらない編集を数えた");
    }

    #[test]
    fn declaring_and_dropping_a_sim_override_each_count_once() {
        let (mut city, mut iac, catalog) = one_server();
        let mut overrides = SimOverrides::default();

        let set = Change::Set {
            logical_id: id("Web1"),
            variant: "c5.large".into(),
        };
        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            TuneRule::Free,
            set,
        );
        assert!(matches!(out, Some(Ok(_))), "上書きできない: {out:?}");
        assert_eq!(
            variant_of(&city, &iac, "Web1"),
            "c5.large",
            "前提: 盤面のタイプが変わる"
        );
        assert_eq!(city.change_count, 1, "上書きでタイプを変えたのに数えない");

        let clear = Change::Clear {
            logical_id: id("Web1"),
        };
        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            TuneRule::Free,
            clear,
        );
        assert!(matches!(out, Some(Ok(_))), "外せない: {out:?}");
        assert_eq!(
            variant_of(&city, &iac, "Web1"),
            "t3.micro",
            "前提: 導出へ戻る"
        );
        assert_eq!(
            city.change_count, 2,
            "上書きを外してタイプが戻ったのに数えない"
        );
    }

    /// 操作から採点まで——M3（CloudFront を tuned へ・par 1）を、本番と同じ入口で解く。
    ///
    /// `sim_core` の `mission03_variant_upgrade_clears` は変更回数 `1` を直接渡している（F9）。
    /// ここでは本番の入口で変え、`simulation::run` と同じく `city.change_count` で採点する。
    mod mission03 {
        use super::*;
        use crate::play::PlaySource;
        use crate::play::project::initial::InitialDesign;

        const M3: &str = include_str!("../../../../../assets/missions/mission03.ron");

        struct Played {
            city: CityGraph,
            iac: IaCState,
            overrides: SimOverrides,
            catalog: sim_core::Catalog,
            mission: sim_core::Mission,
        }

        fn enter() -> Played {
            let catalog = sim_core::Catalog::slice_default();
            let mission = sim_core::Mission::from_ron(M3).expect("M3 を読める");
            let design = InitialDesign::build(mission.clone(), &catalog, PlaySource::Mission);
            Played {
                city: design.city,
                iac: IaCState {
                    document: design.document,
                    bindings: design.bindings,
                    ..Default::default()
                },
                overrides: SimOverrides::default(),
                catalog,
                mission,
            }
        }

        fn cloudfront(p: &Played) -> LogicalId {
            let node = p
                .city
                .graph
                .nodes_of_service("cloudfront")
                .next()
                .expect("前提: CloudFront が在る");
            p.iac.bindings.resources_of(node)[0].clone()
        }

        fn change(p: &mut Played, change: Change) {
            let out = apply_sim_override(
                &mut p.city,
                &mut p.iac,
                &mut p.overrides,
                &p.catalog,
                TuneRule::Mission(&p.mission),
                change,
            );
            assert!(matches!(out, Some(Ok(_))), "変えられない: {out:?}");
        }

        /// `simulation::run` の `start_sim` → `tick_sim` と同じ材料で最後まで回し、同じく採点する
        fn play_to_end(p: &Played) -> sim_core::Evaluation {
            let plan = sim_core::SimulationPlan::new(
                p.mission.clone(),
                p.catalog.clone(),
                p.city.graph.clone(),
                sim_core::sim::SimInputs {
                    jobs: Vec::new(),
                    scale: crate::play::design::load::effective(&Default::default(), false),
                },
            );
            let mut sim = plan.start();
            while !sim.is_finished() {
                sim.tick();
            }
            sim_core::evaluate(
                &sim.summary(),
                &p.mission.clear,
                p.mission.par_changes,
                p.city.change_count,
            )
        }

        #[test]
        fn tuning_cloudfront_once_clears_with_three_stars() {
            let mut p = enter();
            let cf = cloudfront(&p);
            change(
                &mut p,
                Change::Set {
                    logical_id: cf,
                    variant: "tuned".into(),
                },
            );
            assert_eq!(p.city.change_count, 1, "1回の変更が数えられていない");
            let ev = play_to_end(&p);
            assert!(ev.cleared, "前提: tuned で解ける");
            assert_eq!(ev.stars, 3);
        }

        #[test]
        fn going_back_and_forth_costs_stars() {
            let mut p = enter();
            let cf = cloudfront(&p);
            for c in [
                Change::Set {
                    logical_id: cf.clone(),
                    variant: "tuned".into(),
                },
                Change::Clear {
                    logical_id: cf.clone(),
                },
                Change::Set {
                    logical_id: cf,
                    variant: "tuned".into(),
                },
            ] {
                change(&mut p, c);
            }
            assert_eq!(p.city.change_count, 3);
            let ev = play_to_end(&p);
            assert!(ev.cleared, "前提: 最後は tuned なので解ける");
            assert!(
                ev.stars < 3,
                "往復して par（1）の3倍変えたのに★3 のまま——変更回数が採点に届いていない"
            );
        }
    }
}

/// ミッションでは、型を変えられるものを `can_tune` で絞る（docs/71 R2-4）。
#[cfg(test)]
mod tune_rule_tests {
    use super::*;
    use crate::content::PlaySource;
    use crate::iac::sim_override::Change;
    use crate::play::project::edit::{Committed, EditAction};
    use crate::play::project::initial::InitialDesign;
    use iac_core::cfn::{CfnValue, LogicalId};

    const M3: &str = include_str!("../../../../../assets/missions/mission03.ron");

    fn id(s: &str) -> LogicalId {
        LogicalId::parse(s).unwrap()
    }

    fn m3() -> sim_core::Mission {
        sim_core::Mission::from_ron(M3).expect("M3 を読める")
    }

    /// M3 に入った直後（CloudFront と S3）
    fn enter_m3() -> (CityGraph, IaCState, SimOverrides, sim_core::Catalog) {
        let catalog = sim_core::Catalog::slice_default();
        let design = InitialDesign::build(m3(), &catalog, PlaySource::Mission);
        let iac = IaCState {
            document: design.document,
            bindings: design.bindings,
            ..Default::default()
        };
        (design.city, iac, SimOverrides::default(), catalog)
    }

    fn node_of(city: &CityGraph, service: &str) -> sim_core::NodeId {
        city.graph
            .nodes_of_service(service)
            .next()
            .unwrap_or_else(|| panic!("前提: {service} が在る"))
    }

    fn variant(city: &CityGraph, node: sim_core::NodeId) -> String {
        city.graph
            .node(node)
            .expect("ノード")
            .service
            .variant
            .clone()
    }

    /// そのサービスのカタログ上の型（S3 は1つしか無い——宣言そのものを断るかを見る）
    fn a_variant(catalog: &sim_core::Catalog, service: &str) -> String {
        catalog
            .service(service)
            .expect("カタログに在る")
            .variants
            .first()
            .unwrap_or_else(|| panic!("前提: {service} に型が在る"))
            .id
            .clone()
    }

    #[test]
    fn m3_lets_cloudfront_be_tuned_but_refuses_s3() {
        let (mut city, mut iac, mut overrides, catalog) = enter_m3();
        let mission = m3();
        let rule = TuneRule::of(PlaySource::Mission, &mission);
        let (cf, s3) = (node_of(&city, "cloudfront"), node_of(&city, "s3"));
        let (cf_id, s3_id) = (
            iac.bindings.resources_of(cf)[0].clone(),
            iac.bindings.resources_of(s3)[0].clone(),
        );

        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            rule,
            Change::Set {
                logical_id: cf_id,
                variant: "tuned".into(),
            },
        );
        assert!(
            matches!(out, Some(Ok(_))),
            "CloudFront を変えられない: {out:?}"
        );
        assert_eq!(variant(&city, cf), "tuned");
        assert_eq!(city.change_count, 1);

        let s3_before = variant(&city, s3);
        let wanted = a_variant(&catalog, "s3");
        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            rule,
            Change::Set {
                logical_id: s3_id.clone(),
                variant: wanted,
            },
        );
        assert!(
            matches!(out, Some(Err(OverrideError::Refused(_)))),
            "M3 で S3 の型を変えられた: {out:?}"
        );
        assert_eq!(
            variant(&city, s3),
            s3_before,
            "断ったのに盤面の型が変わった"
        );
        assert_eq!(overrides.variant_of(&s3_id), None, "断ったのに宣言が残った");
        assert_eq!(city.change_count, 1, "断った操作を数えた");
    }

    /// 戻す道は塞がない——解除は作者の決めた導出へ戻すだけなので、ミッションでも通す
    #[test]
    fn dropping_an_override_is_allowed_even_where_tuning_is_not() {
        let (mut city, mut iac, mut overrides, catalog) = enter_m3();
        let mission = m3();
        let s3 = node_of(&city, "s3");
        let s3_id = iac.bindings.resources_of(s3)[0].clone();
        let derived = variant(&city, s3);
        let wanted = a_variant(&catalog, "s3");
        // 何かの経路で宣言が残っている（サンドボックスの規則で置く）
        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            TuneRule::Free,
            Change::Set {
                logical_id: s3_id.clone(),
                variant: wanted,
            },
        );
        assert!(matches!(out, Some(Ok(_))), "前提: 置ける: {out:?}");
        assert!(overrides.variant_of(&s3_id).is_some(), "前提: 宣言が在る");

        let out = apply_sim_override(
            &mut city,
            &mut iac,
            &mut overrides,
            &catalog,
            TuneRule::of(PlaySource::Mission, &mission),
            Change::Clear {
                logical_id: s3_id.clone(),
            },
        );
        assert!(
            matches!(out, Some(Ok(_))),
            "ミッションで上書きを外せない: {out:?}"
        );
        assert_eq!(overrides.variant_of(&s3_id), None, "宣言が残っている");
        assert_eq!(variant(&city, s3), derived, "導出へ戻っていない");
    }

    /// 1台の EC2（`t3.micro`）を取り込んだ盤面と正本
    fn one_server() -> (CityGraph, IaCState, sim_core::Catalog) {
        let catalog = sim_core::Catalog::slice_default();
        let out = crate::iac::import_pipeline::import_template(
            r#"{"Resources":{"Web1":{"Type":"AWS::EC2::Instance","Properties":{"InstanceType":"t3.micro"}}}}"#,
            &catalog,
            crate::iac::build::Layout {
                width: crate::play::design::city::GRID_W,
                height: crate::play::design::city::GRID_H,
            },
            None,
            crate::iac::import_pipeline::Existing::Replace,
            &SimOverrides::default(),
        )
        .expect("取り込める");
        let mut city = CityGraph::default();
        let bindings = city.apply_board(out.board);
        let iac = IaCState {
            document: Some(out.document),
            bindings,
            ..Default::default()
        };
        (city, iac, catalog)
    }

    fn property(iac: &IaCState, name: &str) -> Option<CfnValue> {
        iac.document
            .as_ref()?
            .resources
            .get(&id("Web1"))?
            .properties
            .as_ref()?
            .get(name)
            .cloned()
    }

    fn commit(property: &'static str, to: &str) -> EditAction {
        EditAction::Commit {
            logical_id: id("Web1"),
            property,
            committed: Committed::Set(CfnValue::Str(to.into())),
            replan: crate::play::project::edit::changes_the_board("ec2", property),
        }
    }

    /// 型を決めるプロパティだけを止める——ほかの編集まで一律に禁止しない
    #[test]
    fn a_mission_refuses_the_instance_type_but_not_other_properties() {
        let (mut city, mut iac, catalog) = one_server();
        // M3 は CloudFront しか変えられない（EC2 は不可）
        let mission = m3();
        assert!(!mission.can_tune("ec2"), "前提: M3 では EC2 を変えられない");
        let rule = TuneRule::of(PlaySource::Mission, &mission);
        assert!(
            !crate::play::project::edit::changes_the_board("ec2", "KeyName"),
            "前提: KeyName は型を決めない"
        );

        let done = apply_edits(
            &mut city,
            &mut iac,
            &SimOverrides::default(),
            &catalog,
            rule,
            [
                commit("InstanceType", "m5.large"),
                commit("KeyName", "my-key"),
            ],
        )
        .expect("正本が在る");

        assert_eq!(
            property(&iac, "InstanceType"),
            Some(CfnValue::Str("t3.micro".into())),
            "M3 で EC2 の型を変えられた"
        );
        assert_eq!(city.change_count, 0, "断った編集を数えた");
        assert_eq!(
            done.refused.len(),
            1,
            "断った理由が返らない: {:?}",
            done.refused
        );
        assert_eq!(
            property(&iac, "KeyName"),
            Some(CfnValue::Str("my-key".into())),
            "型に関係しない編集まで止めた"
        );
    }

    /// サンドボックスは作者の制約を持たない——M3 の定義で入っても、何でも変えられる
    #[test]
    fn the_sandbox_can_tune_anything() {
        let mission = m3();
        let rule = TuneRule::of(PlaySource::Sandbox, &mission);
        for service in ["ec2", "s3", "cloudfront", "rds"] {
            assert!(
                rule.allows(service),
                "サンドボックスで {service} を変えられない"
            );
        }

        let (mut city, mut iac, catalog) = one_server();
        let done = apply_edits(
            &mut city,
            &mut iac,
            &SimOverrides::default(),
            &catalog,
            rule,
            [commit("InstanceType", "m5.large")],
        )
        .expect("正本が在る");
        assert!(done.refused.is_empty());
        assert_eq!(
            property(&iac, "InstanceType"),
            Some(CfnValue::Str("m5.large".into()))
        );
    }

    /// 画面も同じ判定を見る——型を決める行と SIMULATION の欄だけが止まる
    #[test]
    fn the_screen_sees_the_same_refusals() {
        let mission = m3();
        let in_mission = TuneRule::of(PlaySource::Mission, &mission);
        let in_sandbox = TuneRule::of(PlaySource::Sandbox, &mission);

        // プロパティの欄（`panels::property_edit::iac_property_row` が見る）
        assert!(edit_refusal(in_mission, "AWS::EC2::Instance", "InstanceType").is_some());
        assert_eq!(
            edit_refusal(in_mission, "AWS::EC2::Instance", "KeyName"),
            None
        );
        assert_eq!(
            edit_refusal(in_sandbox, "AWS::EC2::Instance", "InstanceType"),
            None
        );

        // SIMULATION CAPACITY（`ui::sim_section::capacity_section` が見る）
        let (city, iac, overrides, catalog) = enter_m3();
        let view = |service: &str, rule| {
            let node = node_of(&city, service);
            crate::play::ui::sim_section::capacity_view(
                iac.document.as_ref(),
                &iac.bindings.resources_of(node)[0],
                &overrides,
                &catalog,
                rule,
            )
        };
        assert_eq!(
            view("cloudfront", in_mission).refused,
            None,
            "CloudFront は変えられる"
        );
        assert!(
            view("s3", in_mission).refused.is_some(),
            "M3 の S3 を指名させている"
        );
        assert_eq!(
            view("s3", in_sandbox).refused,
            None,
            "サンドボックスで止めている"
        );
    }
}
