//! テンプレートの取り込み画面（docs/17 §9.1 のUI結線）。
//!
//! # 何を出すか
//!
//! 黙って成功にしない（docs/17 §7）。取り込みは必ず何かを落とすか、置けないものを残す——
//! それが見えないまま「取り込めました」と出すのが最悪の結果になる。結果は区分に分けて出す:
//!
//! | | |
//! |---|---|
//! | 置いた | 盤面に出たノード |
//! | 置かなかった | 部品（正常）・未対応・カタログに無いタイプ…理由ごとに |
//! | 引いた線／引けなかった線 | 参照から辿った経路（docs/17 §9.3）と、その理由 |
//! | 失ったもの | 秘密の本文。在る間は書き出しを止める |
//!
//! # サンドボックス限定
//!
//! 取り込みは盤面を置き換える（`iac::import_pipeline` の理由）。ミッションで走らせると
//! 作者が組んだ初期構成が消えるので、サンドボックスに限る。
//!
//! # 判断はここに書かない
//!
//! 文言の組み立ては純関数 [`summarize`] に寄せてある（egui の中に書くと、起動しないと確かめられない）。

use bevy::prelude::*;
use bevy_egui::egui;

use crate::content::{CatalogRes, PlaySource};
use crate::iac::build::{BuildReport, Layout, UnwiredReason};
use crate::iac::import::ImportReport;
use crate::iac::import_pipeline::{Existing, import_file};
use crate::play::design::city::{GRID_H, GRID_W};
use crate::play::design::document::IaCState;
use crate::play::ui::windows::confirm::{ReplaceBoard, ReplaceGuard};
use crate::play::ui::windows::save::SandboxSaveState;
use crate::play::{BoardReplaced, Phase};

/// いま受け皿を出しているか（＝取り込み節を開いているか）。
///
/// # なぜ座標で判定しないか
///
/// winit の macOS 実装（`window_delegate.rs`）はファイルのドラッグ中に `HoveredFile` /
/// `DroppedFile` / `HoveredFileCancelled`（bevy 側では `HoveredFileCanceled`。綴りが違うので
/// 直さないこと）しか出さず、カーソル位置を更新しない。`FileDragAndDrop` 自体も座標を持たない。
/// 読める「落とした位置」はドラッグ開始前の古い位置なので、矩形で判定すると全ドロップが黙って拒否される。
///
/// 受け皿は的の表示であって関所にはできない。関所は「節を開いていること」——人が取り込む意思を
/// 示した状態に限る。画面も「ここへ落とす」とは言わない。
#[derive(Resource, Default)]
pub struct DropAccepting(pub bool);

/// ファイルを掴んで画面の上に来ているか。受け皿を光らせるためだけに持つ。
///
/// `Update` で追い、egui のパス（`PostUpdate` の `EndPass`）で読むので同じフレームで反映される
/// ——`run_import` はその後なので、そこで追うと1フレーム遅れる。
#[derive(Resource, Default)]
pub struct FileHovering(pub bool);

/// ドラッグ中かどうかを追う。`Update`（egui のパスより前）に置く。
pub fn track_file_hover(
    mut hovering: ResMut<FileHovering>,
    mut messages: MessageReader<FileDragAndDrop>,
) {
    for event in messages.read() {
        hovering.0 = match event {
            FileDragAndDrop::HoveredFile { .. } => true,
            // 落とした・外へ出た——どちらも掴んでいない状態へ戻す
            FileDragAndDrop::DroppedFile { .. } | FileDragAndDrop::HoveredFileCanceled { .. } => {
                false
            }
        };
    }
}

/// 受け皿の見た目。判断を egui の中に書かないので、ここで決める。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneLook {
    /// 普段。枠は控えめ
    Idle,
    /// ファイルを掴んでいる。手を離せば取り込むと分かる強調
    Inviting,
}

/// いまの受け皿の見た目（純関数）。掴んでいる間だけ強調する——常に光らせると「いつでも受ける」
/// ように見えて、節を畳んでいるときとの区別が付かない。
pub fn zone_look(hovering: bool) -> ZoneLook {
    if hovering {
        ZoneLook::Inviting
    } else {
        ZoneLook::Idle
    }
}

/// 落とされたファイルを受けてよいか（純関数）。
///
/// 座標は見ない（[`DropAccepting`] の理由）。見るのは、節を開いていることとサンドボックスの
/// 設計フェーズであること。畳んでいる間に受けると、取り込みが盤面を置き換えるので黙って盤面が消える。
pub fn drop_is_accepted(accepting: bool, in_sandbox_design: bool) -> bool {
    accepting && in_sandbox_design
}

/// 画面に入れたパスと、押された要求。
///
/// 要求を同じ器に入れてあるのは、パネルが `&mut` で触れるのがこれ1つだから——
/// 描画の最中に設計を書き換えないための分離（[`run_import`] を見よ）。
#[derive(Resource, Default)]
pub struct ImportPathInput {
    /// 入力欄の中身
    pub path: String,
    /// 既存の構成へ足すか（docs/17 §9.5）。既定は置き換え——足すほうが安全に見えて、
    /// 実は論理IDの衝突で止まる。足したい人が選ぶ
    pub merge: bool,
    /// 押された・落とされたという要求。`run_import` が取り出して消す
    pub requested: Option<std::path::PathBuf>,
}

/// 結果を人の言葉にする（純関数）。
///
/// 返すのは `(見出し, 明細)` の並び。空の区分は出さない——「引けなかった線: 0件」を毎回出すと、
/// 本当に出たときに埋もれる。
pub fn summarize(
    report: &BuildReport,
    losses: &ImportReport,
    merge: Option<&iac_core::MergeReport>,
) -> Vec<(String, Vec<String>)> {
    let mut out = Vec::new();

    // 足したのか置き換えたのかを最初に言う。「すでに在った」を出さないと、同じファイルを2度
    // 落としたときに何も起きていないように見える
    if let Some(merge) = merge {
        if !merge.added.is_empty() {
            out.push((
                format!("設計図へ足した {}件", merge.added.len()),
                merge.added.iter().map(|id| id.to_string()).collect(),
            ));
        }
        if !merge.identical.is_empty() {
            out.push((
                format!("設計図に同じものがあった {}件", merge.identical.len()),
                merge.identical.iter().map(|id| id.to_string()).collect(),
            ));
        }
    }

    if !report.placed.is_empty() {
        out.push((
            format!("盤面に置いた {}件", report.placed.len()),
            report
                .placed
                .iter()
                .map(|(node, id)| format!("{id} → 建物 {}番", node.0))
                .collect(),
        ));
    }
    if !report.already_placed.is_empty() {
        out.push((
            format!("すでに盤面に居た {}件", report.already_placed.len()),
            report
                .already_placed
                .iter()
                .map(|(node, id)| format!("{id} → 建物 {}番", node.0))
                .collect(),
        ));
    }
    if !report.not_placed.is_empty() {
        // 理由まで出す。名前だけだと、部品なので正常なのか、未対応で落ちた（カタログか値を直す）のかが
        // 区別できない
        out.push((
            format!(
                "盤面に出なかった {}件（値は保持しています）",
                report.not_placed.len()
            ),
            report.not_placed.iter().map(not_placed_line).collect(),
        ));
    }
    if !report.wired.is_empty() {
        out.push((
            format!("参照から辿って引いた線 {}本", report.wired.len()),
            report
                .wired
                .iter()
                .map(|e| {
                    let via = if e.path.via.is_empty() {
                        "直接".to_string()
                    } else {
                        e.path
                            .via
                            .iter()
                            .map(|v| v.to_string())
                            .collect::<Vec<_>>()
                            .join(" → ")
                    };
                    format!("{} → {}（{via}）", e.path.from, e.path.to)
                })
                .collect(),
        ));
    }
    if !report.not_wired.is_empty() {
        out.push((
            format!("引けなかった線 {}本", report.not_wired.len()),
            report
                .not_wired
                .iter()
                .map(|u| {
                    let hint = match &u.reason {
                        UnwiredReason::EndpointNotOnBoard { .. } => "",
                        // 直せる余地を書く。「跨ぎます」だけでは次の手が分からない
                        UnwiredReason::CrossRegion { .. } => "／引っ越しを戻すとつながります",
                    };
                    format!("{} → {}: {}{hint}", u.path.from, u.path.to, u.reason)
                })
                .collect(),
        ));
    }
    // 減った線も言う（docs/56 §4.3）——増えた線だけ出すと、取り込みは「足すだけ」に見え、
    // 正本から消したぶんが静かに消える
    if !report.unwired_stale.is_empty() {
        out.push((
            format!(
                "設計図から消えたので外した線 {}本",
                report.unwired_stale.len()
            ),
            report
                .unwired_stale
                .iter()
                // 手で引いた線はここに来ない——そう書かないと「自分が引いた線も消えるのか」と読まれる
                .map(|e| format!("{}（設計図の参照から引いた線）", e.label()))
                .collect(),
        ));
    }
    if !report.unexpected_targets.is_empty() {
        out.push((
            format!(
                "経路の規則と違うものを指していた参照 {}件",
                report.unexpected_targets.len()
            ),
            report
                .unexpected_targets
                .iter()
                .map(|u| {
                    format!(
                        "{}.{} → {}（{} のはず）",
                        u.from, u.property_path, u.actual_cfn_type, u.expected_cfn_type
                    )
                })
                .collect(),
        ));
    }
    // `Protocol` で落ちた購読（docs/57 §4.1）。上の枠と分ける——直し方が違う（指し先を変える／
    // `Protocol` を変える）
    if !report.mismatched_protocols.is_empty() {
        out.push((
            // 見出しは中立にする——「食い違う」は3つの理由のうち1つだけで、`NotOnTheBoard`（盤面の外）と
            // `Unreadable`（読めない）は誤りではない。理由は各行が言う（`ProtocolProblem` の3分岐）
            format!(
                "線にできなかった購読 {}件（設計図には残ります）",
                report.mismatched_protocols.len()
            ),
            report
                .mismatched_protocols
                .iter()
                .map(|m| {
                    let why = match &m.problem {
                        iac_core::ProtocolProblem::DoesNotMatchTarget {
                            protocol,
                            expects_cfn_type,
                            actual_cfn_type,
                        } => format!(
                            "Protocol: {protocol} は {expects_cfn_type} を指すはずが {actual_cfn_type} でした"
                        ),
                        iac_core::ProtocolProblem::NotOnTheBoard { protocol } => {
                            format!("Protocol: {protocol} は盤面で受けられません（設計図には残ります）")
                        }
                        iac_core::ProtocolProblem::Unreadable => {
                            "Protocol が参照なので照合できません".to_string()
                        }
                    };
                    format!("{}.{} → {}（{why}）", m.holder, m.property_path, m.to)
                })
                .collect(),
        ));
    }
    if !losses.secrets_dropped.is_empty() {
        out.push((
            format!(
                "× 機密値を{}件除外しました（書き出せなくなります）",
                losses.secrets_dropped.len()
            ),
            losses
                .secrets_dropped
                .iter()
                .map(|d| match &d.path {
                    Some(p) => format!("{}.{}{p}", d.logical_id, d.property),
                    None => format!("{}.{}", d.logical_id, d.property),
                })
                .collect(),
        ));
    }
    out
}

/// 置かなかった1件の明細（記録は過去形・診断は現在形。docs/24 §2）。
///
/// # なぜ理由を落とす行があるのか（docs/24 段3）
///
/// バリアントが決まらないぶん（`InstanceType: p4d.24xlarge` など）は、いまも成り立っている状態
/// なので[診断](crate::play::diagnostics)が言う。ここでも字面を出すと、同じ現在形の文が2つの器から
/// 出る（二重表示・docs/24 §2）。
///
/// 行ごとは落とさない——「盤面に出なかった」は取り込みが何をしたかの記録なので、件数と名前は残す。
/// 盤面に出ないのが正常な理由（部品・未対応の型）は診断に移していないので、理由ごとここに残す。
fn not_placed_line(u: &crate::iac::build::UnplacedResource) -> String {
    if crate::iac::projection::is_variant_undecidable(&u.reason) {
        format!("{}（予測との相違は診断に出ています）", u.logical_id)
    } else {
        format!("{}: {}", u.logical_id, u.reason)
    }
}

/// HUD が取り込みセクションを描くのに要るもの。
///
/// 束にしてあるのは、Bevy のシステム引数は16までで、1つずつ足すとすぐ超えるから。
/// 意味のうえでも「取り込みの画面状態」でひとまとまり。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ImportUi<'w> {
    pub path: ResMut<'w, ImportPathInput>,
    pub accepting: ResMut<'w, DropAccepting>,
    pub hovering: Res<'w, FileHovering>,
}

/// ファイルの窓に置く取り込みセクション（docs/17 §9.4）。
///
/// 実際に取り込むのは [`run_import`]。ここは要求を置くだけ。
pub fn panel(ui: &mut egui::Ui, import: &mut ImportUi, state: &IaCState) {
    let (path_input, accepting, hovering) =
        (&mut *import.path, &mut *import.accepting, import.hovering.0);
    // 畳んでいる間は受けない（前フレームの印が残ると、閉じた後も見えない場所で受け続ける）
    accepting.0 = false;
    // 見出しの行に「何が起きるか」を並べ、保存・読み込みと対等に並べる（docs/61 §6.0b）。
    // 旧い見出しの字をここに書き写さない。
    // 既定で開く（docs/50 §4.4 C-3）——受け皿がこの節の中に在るので、畳んでいるとドロップを受けない
    egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id("sec_iac_import"),
        true,
    )
    .show_header(ui, |ui| {
        // 対象を名前に入れる（2026-09-08 利用者選択）——「読み込み」と「取り込む」は日本語でほぼ同義で、
        // 同じ窓に並ぶ
        ui.strong("設計図を取り込む");
        ui.weak("CloudFormation のテンプレートを読みます（盤面は作り直されます）");
    })
    .body(|ui| {
        // 受け皿を描く。的の表示であって関所ではない——この節が開いている間は、ウィンドウのどこへ
        // 落としても取り込む（`DropAccepting` の理由）
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 44.0), egui::Sense::hover());
        let (stroke, fill, text) = match zone_look(hovering) {
            ZoneLook::Idle => (
                egui::Color32::from_gray(110),
                egui::Color32::TRANSPARENT,
                egui::Color32::from_gray(160),
            ),
            // 掴んでいる間だけ光らせる
            ZoneLook::Inviting => (
                egui::Color32::from_rgb(120, 200, 130),
                egui::Color32::from_rgba_unmultiplied(120, 200, 130, 28),
                egui::Color32::from_rgb(150, 220, 160),
            ),
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        ui.painter().rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(if hovering { 2.0 } else { 1.0 }, stroke),
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            if hovering {
                "離すと取り込みます"
            } else {
                // 「ここへ落とす」とは言わない（`DropAccepting` の理由）。「その場で取り込む」と言う
                // ——落とした後に押すボタンがあると読まれないように。`CFn` は内部語なので綴らない
                "CloudFormation のテンプレート（JSON）を落とすと、その場で取り込みます"
            },
            egui::FontId::proportional(12.0),
            text,
        );
        // この節を開いている間だけ受ける
        accepting.0 = true;

        // どちらになるかを先に言う——押してから盤面が消えるのが一番悪い
        ui.checkbox(&mut path_input.merge, "いまの構成へ足す（置き換えない）");
        ui.weak(if path_input.merge {
            "※ いまの盤面に足します。論理IDがぶつかると止まります"
        } else {
            "※ 盤面は置き換わります"
        });
        // パスの入口は畳む（docs/61 §6.0b）——主の道はドロップで、開いたままだと成功の直後に
        // やり残しがあるように読める。節ごとは消さない（docs/14 §2.10）
        egui::CollapsingHeader::new("ファイルの場所を打って取り込む")
            .id_salt("sec_iac_import_by_path")
            .default_open(false)
            .show(ui, |ui| {
                // ボタンを欄と同じ行に置かない——`text_edit_singleline` は幅を宣言しないと利用可能幅を
                // 全部取り、同じ `horizontal` のボタンがパネルの外へ押し出される。幅を計算して分け合う形
                // にもしない（余白と字幅で変わる）。行を分ければ計算が要らない
                ui.text_edit_singleline(&mut path_input.path);
                // 押せるが無反応にしない（docs/14 §2.10）——空欄なら押せなくして理由を出す
                let ready = !path_input.path.trim().is_empty();
                if ui
                    .add_enabled(ready, egui::Button::new("取り込む"))
                    .clicked()
                {
                    path_input.requested = Some(std::path::PathBuf::from(path_input.path.trim()));
                }
                if !ready {
                    ui.weak("※ ファイルの場所を入力");
                }
            });

        match &state.last {
            None => {
                ui.weak("（まだ取り込んでいません）");
            }
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::from_rgb(220, 90, 90), e.to_string());
                // 失敗すると盤面を作り直さない（`run_import`）——壊したかもしれない、と思わせない
                ui.label("盤面は変更されていません。");
            }
            Some(Ok(report)) => {
                // 終わったことを言う（明細だけだと、あと一手要るのかが読めない）。判断は `summarize` に置き、
                // ここは1行添えるだけ
                ui.colored_label(
                    egui::Color32::from_rgb(120, 200, 130),
                    format!("取り込みました（盤面へ {}件）", report.placed.len()),
                );
                let sections = summarize(report, &state.losses, state.last_merge.as_ref());
                if sections.is_empty() {
                    ui.weak("リソースがありませんでした。");
                }
                for (head, lines) in sections {
                    // 見出しで区別する——行数を塩にすると、行数が同じ節どうしが同じ ID になり egui が
                    // 「First/Second use of widget ID」を出す。見出しが互いに違うことは `tests/iac_flow.rs` が固定する
                    egui::CollapsingHeader::new(&head)
                        .id_salt(&head)
                        .show(ui, |ui| {
                            for line in lines {
                                ui.label(line);
                            }
                        });
                }
            }
        }
    });
}

/// ドロップとボタンの要求を受けて実際に取り込む。
///
/// 描画（[`panel`]）から分けてあるのは、描いている最中に設計を書き換えないため。
#[allow(clippy::too_many_arguments)] // Bevyのシステム引数はDIの列挙
pub fn run_import(
    source: Res<PlaySource>,
    phase: Res<State<Phase>>,
    catalog: Res<CatalogRes>,
    // 設計を書くのは Command だけ（docs/59 §18.4）——`CityGraph` / `IaCState` / `SimOverrides` を直に受けない
    mut write: crate::play::project::ProjectWrite,
    mut path_input: ResMut<ImportPathInput>,
    mut dropped: MessageReader<FileDragAndDrop>,
    accepting: Res<DropAccepting>,
    mut replaced: BoardReplaced,
    // 受けなかったドロップを黙って捨てない（docs/50 §4.4 C-3）
    mut notices: ResMut<crate::play::diagnostics::notice::Notices>,
    save: Res<SandboxSaveState>,
    mut guard: ReplaceGuard,
) {
    // サンドボックスの設計フェーズだけ——ミッションで走らせると作者の初期構成が消える
    let in_sandbox_design = source.is_sandbox() && *phase.get() == Phase::Design;
    // 落とされたファイルは必ず読み切る（読まないとイベントが溜まる）。要求にするのは節を開いているときだけ
    let accept = drop_is_accepted(accepting.0, in_sandbox_design);
    let mut requested = path_input.requested.take();
    let confirmed = match guard.take_confirmed(|what| matches!(what, ReplaceBoard::Import(_))) {
        Some(ReplaceBoard::Import(path)) => {
            requested = Some(path);
            true
        }
        _ => false,
    };
    let mut refused = 0usize;
    for event in dropped.read() {
        if let FileDragAndDrop::DroppedFile { path_buf, .. } = event {
            if accept {
                requested = Some(path_buf.clone());
            } else {
                refused += 1;
            }
        }
    }
    // 受けなかったドロップを黙って捨てない（docs/50 §4.4 C-3）。報せは盤面のそばへ出す——ドロップは
    // 画面のどこへでもできる。`Topic::Board` とは分ける——同じ `Topic` は直近1件しか残らないので、
    // 建てながら落とすと互いを消し合う
    if refused > 0 {
        notices.post(
            crate::play::diagnostics::notice::Topic::Drop,
            crate::play::diagnostics::notice::NoticeStyle::Failure,
            if in_sandbox_design {
                "まだ取り込んでいません。「ファイル」で「設計図を取り込む」を開き、もう一度ファイルをドロップしてください"
            } else {
                "取り込めませんでした（サンドボックスの設計中だけ受けます）"
            },
        );
    }
    if !in_sandbox_design {
        return;
    }
    let Some(path) = requested else { return };
    let layout = Layout {
        width: GRID_W,
        height: GRID_H,
    };
    // 足すのは正本が在るときだけ（無ければ置き換えと同じ）。読むのは自由で、書くのが Command 経由
    let city = write
        .city
        .as_deref()
        .expect("取り込みは入場より後（盤面が在る）");
    let state = &*write.iac;
    let board = crate::board::Board {
        graph: city.graph.clone(),
        positions: city.pos.iter().map(|(k, v)| (*k, *v)).collect(),
        bindings: state.bindings.clone(),
    };
    let merging = path_input.merge && state.document.is_some();
    let existing = match (path_input.merge, state.document.as_ref()) {
        (true, Some(document)) => Existing::MergeInto {
            document,
            board: &board,
            losses: &state.losses,
        },
        _ => Existing::Replace,
    };
    let result = import_file(
        &path,
        &catalog.0,
        layout,
        city.default_region.as_deref(),
        existing,
        // 上書きも配置の判断に効く（docs/25 §2）——渡さないと、上書きで置けるようになったリソースが
        // 取り込み直後に盤面へ出ない
        &write.overrides,
    );
    // 足す取り込みは、いまの盤面を残すので訊かない
    if result.is_ok()
        && !merging
        && !confirmed
        && guard.asks(save.unsaved, ReplaceBoard::Import(path.clone()))
    {
        return;
    }
    // 中身の指紋も残す（docs/17 §9.6）——セーブから戻すとき、元ファイルが変わっていたら黙って復元しないため
    let entry = std::fs::read(&path)
        .ok()
        .map(|bytes| crate::persistence::sandbox::ImportedFrom {
            path: path.display().to_string(),
            sha256: crate::persistence::sandbox::digest_of(&bytes),
            applied_as: if merging {
                crate::persistence::sandbox::AppliedAs::Merge
            } else {
                crate::persistence::sandbox::AppliedAs::Replace
            },
        });
    // 設計は Command が確定する（docs/59 §18.4）。選択の掃除は呼び手に残す（UI 状態は Command に入れない・§15.1）。
    // 盤面を置き換えると `NodeId` は0から振り直されるので、選択を持ち越すと別の建物を指す
    let succeeded = result.is_ok();
    crate::play::project::apply(
        crate::play::project::ProjectCommand::Import {
            result: Box::new(result),
            from: entry,
        },
        &mut write,
    );
    if succeeded {
        replaced.clear();
    }
}

/// 元テンプレートを読み直して、省いた値を取り戻す（docs/17 §6.1・§9.6）。
///
/// 履歴ぜんぶを順に、記録された当て方のまま辿り直す——いまの正本は A→B→C と足した結果なので、
/// A だけ読み直しても戻らない。取り込み元が変わっていたら黙って復元しない（`recover` の理由）。
#[allow(clippy::too_many_arguments)] // BevyのシステムはDIの列挙
pub fn run_recover(
    source: Res<PlaySource>,
    phase: Res<State<Phase>>,
    catalog: Res<CatalogRes>,
    mut input: ResMut<crate::play::ui::windows::export::ExportPathInput>,
    // 設計を書くのは Command だけ（docs/59 §18.4）
    mut write: crate::play::project::ProjectWrite,
    mut last: ResMut<crate::play::ui::windows::export::ExportState>,
    mut replaced: BoardReplaced,
    save: Res<SandboxSaveState>,
    mut guard: ReplaceGuard,
) {
    let confirmed = guard
        .take_confirmed(|what| matches!(what, ReplaceBoard::Recover))
        .is_some();
    if !std::mem::take(&mut input.recover_requested) && !confirmed {
        return;
    }
    // 取り込みと同じ場所でだけ（盤面を作り直すので）
    if !source.is_sandbox() || *phase.get() != Phase::Design {
        return;
    }
    let layout = Layout {
        width: GRID_W,
        height: GRID_H,
    };
    let history = write.iac.imported_from.clone();
    let default_region = write
        .city
        .as_deref()
        .expect("読み直しは入場より後（盤面が在る）")
        .default_region
        .clone();
    let recovered = crate::iac::recover::recover_from_sources(
        &history,
        &catalog.0,
        layout,
        default_region.as_deref(),
        // 読み直しは上書きを消さない——同じ履歴を辿り直しているだけで、正本は別のものに差し替わっていない
        // （docs/25 §3 の掃除は置き換え取り込み）
        &write.overrides,
    );
    if recovered.is_ok() && !confirmed && guard.asks(save.unsaved, ReplaceBoard::Recover) {
        return;
    }
    match recovered {
        Ok(imported) => {
            // 設計は Command が確定する（docs/59 §18.4）。選択と書き出しの結果は UI 状態なので呼び手に残す（§15.1）
            crate::play::project::apply(
                crate::play::project::ProjectCommand::Recover(Box::new(imported)),
                &mut write,
            );
            replaced.clear();
            last.0 = None;
        }
        // 盤面も正本もそのまま。読めなかったファイルで前の状態を壊さない
        Err(e) => {
            last.0 = Some(Err(
                crate::play::ui::windows::export::ExportUiError::CannotRecover {
                    detail: e.to_string(),
                    problems: match &e {
                        crate::iac::recover::RecoverError::SourcesUnusable { problems } => {
                            problems.clone()
                        }
                        _ => Vec::new(),
                    },
                },
            ));
        }
    }
}
