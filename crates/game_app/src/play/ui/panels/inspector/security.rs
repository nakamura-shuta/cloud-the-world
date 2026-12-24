//! SECURITY 節（門＝Security Group の開閉と、その説明。docs/42 §2.14）。
//!
//! 門は反転しない——押されたことを `bool` で返し、反転と `sync_sim_graph` の対は
//! `play::project::hud_requests::apply_hud_requests` が当てる。

use bevy_egui::egui;

use crate::play::ui::inspector::{self, DetailSection};

/// SECURITY: サービスの安全モデルによって出すものが違う。押されたら true（S3 は押せない）。
pub(crate) fn detail_security(
    ui: &mut egui::Ui,
    service: &str,
    gate_open: bool,
    editable: bool,
    bucket: Option<&iac_core::cfn::PropertyBag>,
    // この建物自身が参照する Security Group だけ（docs/34 段3）——VPC 内の全 SG ではない
    security_groups: &[crate::play::ui::network_panel::NetworkPart],
) -> bool {
    let mut toggled = false;
    egui::CollapsingHeader::new(DetailSection::Security.label())
        .id_salt("sec_security")
        .show(ui, |ui| {
            // 取り込んだ正本の SG を先に出す——下の門はシムの遊び用の抽象（開閉するだけ）で、
            // 正本の SG とは別物。混ぜると「この SG を閉じた」と誤読される
            if !security_groups.is_empty() {
                for sg in security_groups {
                    ui.weak(format!("{}: {}", sg.kind, sg.logical_id.as_str()));
                }
                ui.separator();
            }
            security_model_ui(ui, service, gate_open, editable, bucket, &mut toggled);
        });
    toggled
}

/// 安全モデルごとの表示（サービスによって出すものが違う）。
fn security_model_ui(
    ui: &mut egui::Ui,
    service: &str,
    gate_open: bool,
    editable: bool,
    bucket: Option<&iac_core::cfn::PropertyBag>,
    toggled: &mut bool,
) {
    #[allow(clippy::let_unit_value)]
    let _ = match inspector::security_model(service) {
        inspector::SecurityModel::SecurityGroupGate => {
            // 「門」という言葉は残す——盤面の赤いバー（`rendering::buildings::gate_visual`）や
            // 警報の「門が閉じています」（`play::simulation::alarm`）とつながる
            ui.label(if gate_open {
                "門（ゲーム内の通信許可）: 開いている"
            } else {
                "門（ゲーム内の通信許可）: 閉じている"
            });
            // 押すと何が起きるかを状態で字を変えて書く（「開け閉め」では押した先が分からない）
            let action = if gate_open {
                "門を閉じる"
            } else {
                "門を開ける"
            };
            if editable && ui.button(action).clicked() {
                *toggled = true;
            }
            // 取り込んだ Security Group を変えたと思わせない（上に名前が並ぶ）
            ui.weak("門の開閉は予測にだけ反映します。Security Group の設定は変わりません");
        }
        inspector::SecurityModel::PublicAccessBlock => {
            // 4値が正本で、これは導出（docs/18 §5.1）。直接トグルさせると、書き出しが元の4値と食い違う
            let state = inspector::public_access(bucket);
            let says = match state {
                inspector::PublicAccess::AllOn => "4項目すべて有効",
                inspector::PublicAccess::SomeOff => "一部または全部が無効",
                inspector::PublicAccess::NotSet => "設定なし",
                inspector::PublicAccess::Incomplete => "書いていない項目があります",
                inspector::PublicAccess::Expression => "式のため判定できません",
            };
            let line = format!("公開ブロック設定: {says}");
            if state == inspector::PublicAccess::SomeOff {
                ui.colored_label(egui::Color32::from_rgb(230, 180, 90), line);
            } else {
                ui.label(line);
            }
            // バケットポリシーやアカウント側の設定も関わるので、ここから「公開されている」とは言わない
            ui.weak("この設計図だけでは、外部からアクセスできるかは判定できません");
            ui.weak("「プロパティ」で「パブリックアクセスの遮断」を確認してください");
        }
    };
}
