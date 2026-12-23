//! 正本（取り込んだ・ゲーム内で書いた IaC）と、盤面との対応表。設計4状態の1つ（docs/71 R7-5）。

use bevy::prelude::*;
use iac_core::{IaCDocument, NodeBindings};

use crate::iac::build::BuildReport;
use crate::iac::import::ImportReport;
use crate::iac::import_pipeline::ImportFlowError;

/// 取り込んだIaCの正本と、盤面との対応表（docs/18 §3.4）。
///
/// `CityGraph` に持たせない——盤面は IaC 側の正本を持たない。ここが唯一の置き場。
#[derive(Resource, Default)]
pub struct IaCState {
    /// まだ何も取り込んでいなければ `None`
    pub document: Option<IaCDocument>,
    pub bindings: NodeBindings,
    /// 秘密を落としたか。在る間は書き出しを止める（docs/17 §7）
    pub losses: ImportReport,
    /// 直前の取り込みの結果。画面に出すためだけに持つ
    pub last: Option<Result<BuildReport, ImportFlowError>>,
    /// 直前の取り込みで正本へ足した結果。置き換えなら `None`
    pub last_merge: Option<iac_core::MergeReport>,
    /// どこから取り込んだか（順序つき・docs/17 §9.6）。
    ///
    /// 書き出しの保存先の既定に使うほか、セーブから戻すときの復帰の道でもある——
    /// A→B→C と足した正本は、Aだけ読み直しても戻らない。
    pub imported_from: Vec<crate::persistence::sandbox::ImportedFrom>,
    /// セーブに入れなかった値（`may-secret`）。在る間は書き出しを止める（§6.1）。
    /// 取り込んだ直後は空で、セーブから戻したときだけ入る
    pub omitted: Vec<iac_core::OmittedForSave>,
    /// シムへ射影できなかった設定（docs/19 §7）。
    ///
    /// 参照式や範囲外の値は、正本としては保持したままシムには効かない。
    /// 黙って未予約へ倒すと「設定したのに効かない」が原因不明になるので、
    /// 理由つきでここに残して画面へ出す（取り込みの `omitted` と同じ考え方）
    pub reservations: crate::iac::projection::ReservationReport,
    /// 論理IDの採番（docs/17 §9.2・docs/20 §1.3）。`next_serial` だけがセーブに入る。
    /// 削除したIDを再利用しない。触るのは `iac::author`（配置の入口1本）だけ
    pub allocator: iac_core::LogicalIdAllocator,
}

impl IaCState {
    /// 最後に取り込んだファイルの道。書き出しの保存先の既定に使う。
    pub fn last_import_path(&self) -> Option<&std::path::Path> {
        self.imported_from
            .last()
            .map(|f| std::path::Path::new(&f.path))
    }

    /// 取り込んだ正本。まだ何も取り込んでいなければ空——画面はそのとき「定義だけを並べる」
    /// 経路へ落ちる（docs/18 §5.5）。`Option` を呼び側に配らない——配ると「取り込んでいない
    /// ときは何も出さない」分岐が呼び側ごとに増え、定義だけでも見せることが守れなくなる。
    pub fn resources(&self) -> &iac_core::IaCProperties {
        static EMPTY: std::sync::OnceLock<iac_core::IaCProperties> = std::sync::OnceLock::new();
        self.document.as_ref().map_or_else(
            || EMPTY.get_or_init(iac_core::IaCProperties::new),
            |d| &d.resources,
        )
    }

    /// このノードが所有する主リソース（docs/17 §9-1）。通常は0か1個。
    pub fn resources_of(&self, node: sim_core::NodeId) -> &[iac_core::LogicalId] {
        self.bindings.resources_of(node)
    }

    /// 選択ノードのインスペクタが読むもの。本番（`ui::panels::inspector`）と試験がここを共有する
    /// ——別々に組み立てると、本番の結線を壊しても試験が落ちない。
    pub fn view_for(&self, node: sim_core::NodeId) -> NodeIaCView<'_> {
        let props = self.resources();
        let bound = self.resources_of(node);
        NodeIaCView {
            props,
            bound,
            // 必須の警告を出すかどうかは出どころで決まる（docs/18 §5.7）。
            // ゲーム内で置いた正本は必須が未設定なのが設計どおり（docs/20 §1.2）
            source: self.document.as_ref().map(|d| &d.source),
            // S3の公開状態はこのバケットの実値から導く（docs/18 §5.6）。
            // 渡さないと `PublicAccess::Unknown` のままになる
            bucket: bound
                .iter()
                .filter_map(|logical| props.get(logical))
                .find(|res| res.cfn_type == "AWS::S3::Bucket")
                .and_then(|res| res.props()),
        }
    }
}

/// 選択ノード1つぶんの、インスペクタが読むIaC情報。
///
/// 1つにまとめて、本番と試験が同じ組み立てを通る（[`IaCState::view_for`]）。
#[derive(Debug, Clone, Copy)]
pub struct NodeIaCView<'a> {
    /// 正本ぜんぶ（関連リソースを参照から辿るのに要る）
    pub props: &'a iac_core::IaCProperties,
    /// このノードが所有する主リソース
    pub bound: &'a [iac_core::LogicalId],
    /// 正本の出どころ。まだ何も無ければ `None`
    pub source: Option<&'a iac_core::ImportSource>,
    /// このノードがS3バケットなら、その実プロパティ
    pub bucket: Option<&'a iac_core::cfn::PropertyBag>,
}
