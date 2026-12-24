//! 取り込みの筋道——JSON1本から盤面まで（docs/17 §9.1）。
//!
//! 読む（`import`）→ 計画（`plan_import`）→ 盤面（`build`）を1本に繋ぐだけの層。
//! Bevy を使わないので、画面を起動せずに「テンプレートを1つ食わせたら盤面がどうなるか」を試せる。
//!
//! [`Existing::Replace`] は空の盤面へ組み上げ、[`Existing::MergeInto`] は既存の正本と盤面へ足す
//! （`LogicalId` がぶつかったら止める・docs/17 §9.5）。
//!
//! 返すのは「今回のぶん」ではなく足した後の全体である。とくに `import`（失った秘密）は
//! 既存のぶんと足してある——呼び側に任せると、秘密を含む A の損失が、安全な B を足した瞬間に
//! 消えて書き出しが通ってしまう。

use iac_core::{IaCDocument, PlanError, plan_import};
use sim_core::catalog::Catalog;

use super::build::{BuildError, BuildReport, Layout, WiringPolicy, build_board};
use crate::board::Board;
use iac_core::{MergeError, MergeReport, merge_documents};

use super::import::{ImportError, ImportReport, import_cfn_template};
use crate::sim_overrides::SimOverrides;

/// 取り込み1回ぶんの結果。盤面へ当てる前の姿——
/// 途中で失敗したら呼び側の状態には何も起こらない。
#[derive(Debug, Clone)]
pub struct Imported {
    pub document: IaCDocument,
    pub board: Board,
    pub build: BuildReport,
    /// 既存の正本へ足したときの結果。置き換えなら `None`
    pub merge: Option<MergeReport>,
    /// 秘密を落としたかどうか。これが在る間は書き出しを止める（docs/17 §7）ので、
    /// 盤面と一緒に持ち歩く
    pub import: ImportReport,
    /// シムへ射影できなかった設定（docs/19 §7）。落とすと「設定したのに効かない」が
    /// 画面へ届かないので、盤面と一緒に運ぶ
    pub reservations: crate::iac::projection::ReservationReport,
}

/// どの段で止まったか。段ごとに人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportFlowError {
    /// ファイルを読めない。`kind` で直し方が分かれる（場所の間違い・権限）
    Read {
        path: String,
        kind: std::io::ErrorKind,
    },
    /// テンプレートとして読めない
    Parse(ImportError),
    /// 計画を作れない。カタログのプロバイダ違いなど
    Plan(PlanError),
    /// 盤面を組めない。盤面に入りきらないなど
    Build(BuildError),
    /// 既存の正本へ足せない（docs/17 §9.5）。論理 ID の衝突など
    Merge(MergeError),
}

impl std::fmt::Display for ImportFlowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportFlowError::Read { path, kind } => {
                use std::io::ErrorKind;
                let what = match kind {
                    ErrorKind::NotFound => {
                        "ファイルが見つかりません。場所とファイル名を確認してください"
                    }
                    ErrorKind::PermissionDenied => {
                        "ファイルを開く許可がありません。ファイルの権限を確認してください"
                    }
                    ErrorKind::InvalidData => {
                        "文字のファイルとして読めません。CloudFormation のテンプレート（JSON）か確認してください"
                    }
                    ErrorKind::IsADirectory => {
                        "フォルダです。中のテンプレート（JSON）のファイルを選んでください"
                    }
                    _ => "ファイルを読めません",
                };
                write!(f, "{what}（{path}）")
            }
            // 理由の側が何を直すかを言う（`ImportError` の Display）
            ImportFlowError::Parse(e) => write!(f, "{e}"),
            ImportFlowError::Plan(e) => write!(f, "計画を作れません: {e}"),
            ImportFlowError::Build(e) => write!(f, "盤面を組めません: {e}"),
            ImportFlowError::Merge(e) => write!(f, "既存の構成へ足せません: {e}"),
        }
    }
}

impl std::error::Error for ImportFlowError {}

/// 既存の構成をどうするか（docs/17 §9.5）。
///
/// 既定を決めない——置き換えは盤面を消す操作なので、呼び側が毎回どちらかを選ぶ。
#[derive(Debug, Clone, Copy)]
pub enum Existing<'a> {
    /// 捨てて置き換える
    Replace,
    /// 足す。論理 ID がぶつかったら止まる
    MergeInto {
        document: &'a IaCDocument,
        board: &'a Board,
        /// これまでに失った秘密。足し忘れると書き出しの止めが外れる
        losses: &'a ImportReport,
    },
}

/// テンプレート（JSON 文字列）から盤面まで。純関数。
///
/// `overrides` はシムの能力上書き（docs/25 §3）。取り込みの配置は [`build_board`] が決めるので、
/// 渡さないと、上書きで置けるようになったリソースが盤面に出ない（docs/25 §7）。
pub fn import_template(
    json: &str,
    catalog: &Catalog,
    layout: Layout,
    default_region: Option<&str>,
    existing: Existing,
    overrides: &SimOverrides,
) -> Result<Imported, ImportFlowError> {
    let read = import_cfn_template(json).map_err(ImportFlowError::Parse)?;
    // 先に正本を作る——足せないと分かった時点で、盤面には何も起きていない
    let (document, merge, into, losses) = match existing {
        Existing::Replace => (read.document, None, Board::default(), read.report),
        Existing::MergeInto {
            document,
            board,
            losses,
        } => {
            let (merged, report) =
                merge_documents(document, &read.document).map_err(ImportFlowError::Merge)?;
            // これまでの損失に足す。上書きすると、既存の秘密の損失が消えて書き出しが通ってしまう
            (
                merged,
                Some(report),
                board.clone(),
                losses.merged_with(&read.report),
            )
        }
    };
    // 計画は併合後の正本ぜんぶに対して作る（参照を辿る配線が、
    // 既存と新規をまたぐ経路を見つけられるように）
    let plan = plan_import(&document.resources, catalog).map_err(ImportFlowError::Plan)?;
    let built = build_board(
        &plan,
        &document,
        &into,
        layout,
        WiringPolicy {
            catalog,
            default_region,
        },
        overrides,
    )
    .map_err(ImportFlowError::Build)?;

    Ok(Imported {
        document,
        board: built.board,
        build: built.report,
        merge,
        import: losses,
        reservations: built.reservations,
    })
}

/// ファイルから。読むところだけが IO で、あとは [`import_template`]。
pub fn import_file(
    path: &std::path::Path,
    catalog: &Catalog,
    layout: Layout,
    default_region: Option<&str>,
    existing: Existing,
    overrides: &SimOverrides,
) -> Result<Imported, ImportFlowError> {
    let json = std::fs::read_to_string(path).map_err(|e| ImportFlowError::Read {
        path: path.display().to_string(),
        kind: e.kind(),
    })?;
    import_template(&json, catalog, layout, default_region, existing, overrides)
}
