//! IaC の読み書き。game 層に置くが、UI に依存しない純モジュール。
//!
//! `iac_core` は JSON を知らない（docs/18 §2）。テンプレートの読み書きはここで行い、
//! [`iac_core::CfnValue`] へ変換する。
//!
//! Bevy・egui・`play` を読まない（層の向きは docs/03 §5）——UI から分離しておかないと、
//! 往復の中身を試すのにゲームを起動する羽目になる。

pub mod author;
pub mod build;
pub mod deploy_export;
pub mod export;
pub mod import;
pub mod import_pipeline;
pub mod projection;
pub mod recover;
pub mod sim_override;
