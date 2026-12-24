//! NETWORK 節（この建物が属する VPC・Subnet と、関連するネットワーク部品。docs/42 §2.14）。
//!
//! 正本は書かない——操作は [`NetworkOp`](iac_core::network_ops::NetworkOp) の意図の箱へ積むだけ。
//! すべての作成・関連付け・削除は確認窓を通り（docs/37 §2.2）、答えを当てるのは
//! `play::project::hud_requests::apply_hud_requests`。

use bevy_egui::egui;

use crate::play::ui::inspector::DetailSection;

/// NETWORK: 接続の数と向き。
pub(crate) fn detail_network(
    ui: &mut egui::Ui,
    inc: usize,
    out: usize,
    // この建物が属するネットワーク（docs/34 段3）
    net: crate::play::ui::network_panel::NetworkView,
    // 押された操作を返すだけ（docs/37 §4.3）。正本へ当てるのは `author::apply_network` の1本で、
    // 呼ぶのは確認窓の適用だけ
    op: &mut Option<iac_core::network_ops::NetworkOp>,
    // 操作を出してよい場か——ミッション（正本が無い）と実行中は出さない
    can_edit: bool,
) {
    use crate::play::ui::network_panel::Outbound;
    use iac_core::network_ops::NetworkOp;
    egui::CollapsingHeader::new(DetailSection::Network.label())
        .id_salt("sec_network")
        .show(ui, |ui| {
            if inc == 0 && out == 0 {
                ui.weak("線につながっていません");
            }
            // SG はここに出さない（docs/34 段3）——付いている SG は建物自身の設定なので
            // SECURITY 節が持つ。混ぜると「同じ VPC に在るだけ」と区別が付かない
            match &net.vpc {
                crate::play::ui::network_panel::Belonging::In(vpc) => {
                    ui.separator();
                    ui.label(format!("属する VPC: {}", vpc.as_str()));
                    // 名前ではなく経路で決めた答え（docs/35 §6.2）——`Public` という名前でも、
                    // `0.0.0.0/0` → IGW が無ければ外へは出られない
                    match &net.outbound {
                        Outbound::Yes(igw) => {
                            ui.label(format!("外向き: あり（{} 経由）", igw.as_str()));
                        }
                        Outbound::No => {
                            ui.weak("外向き: なし");
                        }
                        // Subnet が追えないときは何も言わない（「なし」は嘘になる）
                        Outbound::Unknown => {}
                    }
                    // 盤面が答えられない指定先を字で補う（docs/62）——複数の Subnet を指す型は
                    // VPC 直下に描かれ、`NetworkConfiguration` は台帳で 📦 なので、ほかに確かめる道が無い。
                    // 枠が答えているものは繰り返さない（単一の `SubnetId` では空。`network_of` が決める）
                    if !net.across_subnets.is_empty() {
                        // 全部並べる——畳むと、畳まれたほうを確かめる道が無くなる。
                        // 折り返す（下の部品と同じ理由）
                        ui.horizontal_wrapped(|ui| {
                            ui.label(format!(
                                "使う Subnet: {}",
                                net.across_subnets
                                    .iter()
                                    .map(|s| s.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        });
                    }
                    if net.parts.is_empty() {
                        // 空を隠さない——出し忘れか本当に無いのかが読めなくなる
                        ui.weak("（ネットワーク部品なし）");
                    } else {
                        for p in &net.parts {
                            // 折り返す——`horizontal` だと長い論理IDでボタンがパネルの外へ押し出され、
                            // 押せなくなる
                            ui.horizontal_wrapped(|ui| {
                                // 消すのも確認窓を通る（docs/37 §4.3）。ボタンを先に置く
                                // ——名前の長さで位置が動かない
                                if can_edit && ui.small_button("消す").clicked() {
                                    *op = Some(NetworkOp::Delete {
                                        id: p.logical_id.clone(),
                                    });
                                }
                                // 名前と種類だけ（中身は Properties で見る）
                                ui.weak(format!("{}: {}", p.kind, p.logical_id.as_str()));
                            });
                        }
                    }
                    // --- 操作（docs/37 §2.1・関係を1本ずつ）---
                    //
                    // 複合操作を作らない——実 AWS のコンソールと同じ粒度を1つずつ踏む
                    // （1発の魔法にすると、実物で同じ操作ができなくなる）
                    if can_edit {
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Route Table を作る").clicked() {
                                *op = Some(NetworkOp::CreateRouteTable { vpc: vpc.clone() });
                            }
                            if ui.button("Internet Gateway を付ける").clicked() {
                                *op = Some(NetworkOp::AttachInternetGateway { vpc: vpc.clone() });
                            }
                        });
                        // 行き先も関連付け先も、この VPC の正本に在る部品から選ぶ（`net.parts` の1本）
                        let tables: Vec<&crate::play::ui::network_panel::NetworkPart> = net
                            .parts
                            .iter()
                            .filter(|p| p.kind == "RouteTable")
                            .collect();
                        let gateways: Vec<&crate::play::ui::network_panel::NetworkPart> = net
                            .parts
                            .iter()
                            .filter(|p| p.kind == "InternetGateway")
                            .collect();
                        for t in &tables {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak(format!("{}:", t.logical_id.as_str()));
                                for g in &gateways {
                                    if ui
                                        .small_button(format!(
                                            "0.0.0.0/0 → {}",
                                            g.logical_id.as_str()
                                        ))
                                        .clicked()
                                    {
                                        *op = Some(NetworkOp::AddRoute {
                                            table: t.logical_id.clone(),
                                            // 提示した値を人が押して確定する（docs/33 §0）
                                            destination: iac_core::vpc_reach::ANYWHERE_IPV4
                                                .to_string(),
                                            gateway: g.logical_id.clone(),
                                        });
                                    }
                                }
                                // その建物の Subnet を、この RouteTable へ関連付ける
                                if let Some(subnet) = &net.subnet
                                    && ui
                                        .small_button(format!("{} を関連付ける", subnet.as_str()))
                                        .clicked()
                                {
                                    *op = Some(NetworkOp::Associate {
                                        subnet: subnet.clone(),
                                        table: t.logical_id.clone(),
                                    });
                                }
                            });
                        }
                    }
                }
                // 「属していない」を「追えない」と言わない（docs/36 §3.2）——VPC の外の EC2 や S3 は
                // 属していないのが正常で、「追えません」だとこちらの失敗に読める
                crate::play::ui::network_panel::Belonging::Nowhere => {
                    ui.separator();
                    ui.weak("属する VPC: なし");
                }
                // 追えないことは理由まで正直に出す（`NotReachable::message`）——推測で VPC を書かない
                crate::play::ui::network_panel::Belonging::Unreadable(why) => {
                    ui.separator();
                    ui.weak(format!("属する VPC: 不明（{why}）"));
                }
            }
        });
}
