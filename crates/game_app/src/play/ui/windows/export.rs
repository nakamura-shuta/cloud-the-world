//! テンプレートの書き出し画面（docs/17 §9.4——取り込みと合わせて一往復）。
//!
//! # 何を書き出すのか
//!
//! 書き出すのは正本（`IaCState::document`）であって、盤面ではない。配線は正本に入らない
//! （docs/20 §1.5）ので、画面にもそう書く。盤面が関わるのは検査だけ——`ExportSource::GameState` は
//! `check_integrity` を通し、盤面が指しているリソースが正本に無ければ止める。
//!
//! # 押す前に分かること
//!
//! 押してから「書き出せません」と言わない。止まる条件は [`preflight`] が全部見るので、押す前に
//! 理由が出る。止める判断は core 側の [`preflight`] にあり、[`export_cfn_template`] も同じものを
//! 通る。ここはそれを先に見せるだけ。
//!
//! セーブで省いた値があると書き出さない（docs/17 §6.1・docs/71 R1）——値を保存しない以上、
//! そのまま書くとプロパティの欠けたテンプレートになる。判定は [`blocking_export`] の1本。
//!
//! # 上書きは黙ってしない
//!
//! 保存先に既にファイルが在れば既定では書かない——取り込み元をそのまま保存先に入れると、
//! 元のテンプレートを消す。消してよいと言われたときだけ書く。
//!
//! # 判断はここに書かない
//!
//! 文言と可否は純関数（[`readiness`]・[`default_export_path`]）に寄せてある
//! （egui の中に書くと、ゲームを起動しないと確かめられない）。

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use bevy_egui::egui;

use crate::iac::deploy_export::{self, DeployError, DeployInput, Prepared, Unsupported};
use crate::iac::export::{ExportError, ExportReport, ExportSource, export_cfn_template, preflight};
use crate::iac::import::DroppedSecret;
use crate::play::design::document::IaCState;
use crate::sim_overrides::SimOverrides;
use iac_core::OmittedForSave;

/// どの形式で書き出すか（docs/40 段3）。
///
/// 入口を2本にしない（docs/40 §4.1・docs/20 §1.3）——止まる条件（[`readiness`]）・上書きの許し・
/// 保存先の欄は、形式によらず同じものを通る。形式で変わるのは「何を書くか」と「既定の拡張子」だけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    /// CloudFormation テンプレート（JSON）。取り込みと往復する形式
    #[default]
    CfnJson,
    /// AWS CDK（TypeScript）——往復しない（読み戻せない）
    CdkTypeScript,
    /// デプロイ用の CloudFormation（JSON）（docs/70 段B）——正本の写しへ、作成に要る値をデモ構成の
    /// 規則で補って書く。正本は変えない。補った中身は事前表示と同じ [`deploy_export::prepare`] の結果
    CfnDeployment,
}

impl ExportFormat {
    /// 画面に出す名前（純関数）。
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::CfnJson => "CloudFormation（再取り込み用 JSON）",
            ExportFormat::CdkTypeScript => "CDK（TypeScript）",
            ExportFormat::CfnDeployment => "CloudFormation（デプロイ用 JSON）",
        }
    }

    /// 何のための形式か（純関数）。選ぶ前に読めるように、名前と並べて出す。
    pub fn purpose(self) -> &'static str {
        match self {
            ExportFormat::CfnJson => "設計図をそのまま書きます。このゲームに取り込み直せます",
            ExportFormat::CdkTypeScript => "コードとして渡します。このゲームには直接読み込めません",
            ExportFormat::CfnDeployment => {
                "不足する設定を補ったコピーを作ります。補う内容を確認してください"
            }
        }
    }

    /// 既定の保存先の拡張子（純関数）。
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::CfnJson => "json",
            ExportFormat::CdkTypeScript => "ts",
            ExportFormat::CfnDeployment => "json",
        }
    }

    /// 既定の保存先で、元の名前の後ろに付ける語（純関数）。
    /// デプロイ用は保持用と同じ名前にしない——拡張子が同じなので、上書きで取り違える
    pub fn file_suffix(self) -> &'static str {
        match self {
            ExportFormat::CfnJson | ExportFormat::CdkTypeScript => "export",
            ExportFormat::CfnDeployment => "deploy",
        }
    }
}

/// デプロイ用に補うときだけ借りる盤面（docs/70 段B）。
///
/// `IaCState` に入れない——シム側の上書きを正本の器へ入れると、番人
/// `the_export_never_reads_the_simulation_inputs` の分離が崩れる。上書きは見るだけ（docs/70 §6.3）
#[derive(Clone, Copy)]
pub struct DeployBoard<'a> {
    pub graph: &'a sim_core::Graph,
    pub overrides: &'a SimOverrides,
}

impl DeployBoard<'_> {
    /// 補完の入力を組む（正本・対応表・取り込みの記録・セーブで省いた値は `state` から）
    fn input<'a>(
        &'a self,
        state: &'a IaCState,
        document: &'a iac_core::IaCDocument,
    ) -> DeployInput<'a> {
        DeployInput {
            document,
            bindings: &state.bindings,
            graph: self.graph,
            losses: &state.losses,
            omitted: &state.omitted,
            overrides: self.overrides,
        }
    }
}

/// 補った写しを作る（書かない）。画面の事前表示はこれを見る——
/// 書き出しも同じ [`deploy_export::prepare`] を通るので、見せたものと書くものが食い違わない
pub fn prepare_deployment(
    state: &IaCState,
    board: DeployBoard<'_>,
) -> Option<Result<Prepared, DeployError>> {
    let document = state.document.as_ref()?;
    Some(deploy_export::prepare(&board.input(state, document)))
}

/// 上書きを許すチェックの字。断るときの案内も同じ字で指す
const OVERWRITE: &str = "既存のファイルを上書きする";

/// 保存先の入力と、押された要求。
///
/// 要求を置くだけ——左パネルを描いている最中にファイルを書かない（取り込みと同じ）。
#[derive(Resource, Default)]
pub struct ExportPathInput {
    pub path: String,
    /// 書き出す形式（docs/40 段3）。既定は往復できる CFn
    pub format: ExportFormat,
    /// どの保存先へ、どの形式で上書きすることを許したか。許しは保存先・形式と一組で持つ——
    /// `bool` だと、前の保存先で許したまま道や形式を変えて、許していないファイルを消せてしまう
    pub overwrite_for: Option<(String, ExportFormat)>,
    /// 「書き出す」が押された
    pub requested: bool,
    /// 「元テンプレートを読み直す」が押された（docs/17 §6.1 の復帰の道）。
    /// 止まっているその場から直せるように、書き出しの節に置く
    pub recover_requested: bool,
    /// 保存先を一度でも人が触ったか。触っていなければ取り込み元から埋める
    /// （触った後に上書きすると、打ちかけの文字が消える）
    pub edited: bool,
}

/// いまの保存先と形式について上書きが許されているか（純関数）。画面のチェックもこれを表示するので、
/// 見た目と実際が食い違わない。変えたら許しそのものを捨てるのは [`drop_stale_permission`]。
pub fn overwrite_allowed(input: &ExportPathInput) -> bool {
    match &input.overwrite_for {
        Some((path, format)) => path == input.path.trim() && *format == input.format,
        None => false,
    }
}

/// 保存先か形式が、許したときと変わっていたら許しを捨てる。持ち続けると、元に戻したときに
/// 前のチェックが復活して、本人の覚えのない上書きになる。
fn drop_stale_permission(input: &mut ExportPathInput) {
    if !overwrite_allowed(input) {
        input.overwrite_for = None;
    }
}

/// 拡張子がほかの形式のものなら、いまの形式に合う保存先（純関数）。
/// 知らない拡張子や拡張子なしは、人が決めた名前なので口を出さない。
pub fn path_for_format(path: &str, format: ExportFormat) -> Option<String> {
    let path = Path::new(path.trim());
    let now = path.extension()?.to_str()?;
    let known = [ExportFormat::CfnJson, ExportFormat::CdkTypeScript];
    (now != format.extension() && known.iter().any(|f| f.extension() == now)).then(|| {
        path.with_extension(format.extension())
            .display()
            .to_string()
    })
}

/// 直前の書き出しの結果。画面に出すためだけに持つ。
#[derive(Resource, Default)]
pub struct ExportState(pub Option<Result<ExportOutcome, ExportUiError>>);

/// 書き出せた。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOutcome {
    pub path: String,
    pub bytes: usize,
    /// 何を書いたか（docs/40 段3）——成功の行に形式を出す
    pub format: ExportFormat,
    /// 意図して出さなかったもの（`readOnly`）。0件でも黙って成功にしない
    pub report: ExportReport,
    /// CDK のときだけ在る報告（docs/40 §3.3）——節・総称・`DependsOn`・`readOnly`。
    /// CFn の [`ExportReport`] と混ぜない（CDK は「節ごと出さない」がある）。
    pub cdk: Option<iac_core::cdk::CdkReport>,
    /// デプロイ用のときだけ在る: 補った件数（docs/70 段B）
    pub supplemented: Option<usize>,
}

/// 書き出せなかった理由。人がすべきことが違うので混ぜない。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportUiError {
    /// 保存先が空
    EmptyPath,
    /// まだ何も取り込んでいない（正本が無い）
    NothingToExport,
    /// 正本の側で止まった（秘密の損失・盤面との食い違いなど）
    Blocked(ExportError),
    /// 画面と同じ理由で止まった（[`blocking_export`]・docs/71 R1-4）。見出しは [`ExportBlock::line`] の1本
    Stopped(ExportBlock),
    /// 在るファイルを消すことになる。上書きを許してから押し直す
    WouldOverwrite { path: String },
    /// 書けない（権限が無い・ディレクトリが無い）
    Write { path: String, detail: String },
    /// デプロイ用に補えない（docs/70 §6.3。理由は全部）
    CannotDeploy(Vec<Unsupported>),
    /// デプロイ用を選んだが、補うための盤面を渡されていない
    NoBoardForDeploy,
    /// 元テンプレートを読み直せない（docs/17 §9.6。取り込み元が変わっている・無い）。
    /// 黙って復元しない——中身が違うのに「戻しました」と出すのが最悪の結果
    CannotRecover {
        detail: String,
        problems: Vec<crate::iac::recover::UnusableSource>,
    },
}

impl std::fmt::Display for ExportUiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExportUiError::EmptyPath => write!(f, "保存先を入れてください"),
            ExportUiError::NothingToExport => write!(f, "まだ何も取り込んでいません"),
            ExportUiError::Blocked(e) => write!(f, "{e}"),
            ExportUiError::Stopped(block) => write!(f, "{}", block.line()),
            ExportUiError::WouldOverwrite { path } => write!(
                f,
                "同じ名前のファイルがあります（{path}）。別の名前にするか、「{OVERWRITE}」にチェックしてください"
            ),
            ExportUiError::Write { path, detail } => write!(f, "{path} へ書けません: {detail}"),
            ExportUiError::CannotDeploy(list) => {
                write!(f, "{}", DeployError::Unsupported(list.clone()))
            }
            ExportUiError::NoBoardForDeploy => {
                write!(f, "デプロイ用に補うための盤面がありません")
            }
            ExportUiError::CannotRecover { detail, problems } => {
                write!(f, "{detail}")?;
                for p in problems {
                    write!(f, "\n・{}: {}", p.path, p.advice())?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ExportUiError {}

/// 押す前に分かる状態（純関数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    /// 正本が無い
    Nothing,
    /// 秘密の本文を落としているので書き出せない（docs/17 §6・§7）。
    /// 他と分けてあるのは、人がすべきことが「元を見に行く」で特殊なため
    BlockedBySecrets { losses: Vec<DroppedSecret> },
    /// セーブに入れなかった値がある（docs/17 §6.1・§9.6）。
    ///
    /// 値を保存しない以上、ロード後に元の値は再出力できない——そのまま書き出すとプロパティごと
    /// 欠落したテンプレートが出る。解消の道は v1 では「元テンプレートを読み直す」だけ
    BlockedByOmittedFromSave { omitted: Vec<OmittedForSave> },
    /// それ以外の理由で止まっている（盤面との食い違い・予約キーなど）
    Blocked(ExportError),
    /// 書き出せる。出さないものも押す前に分かる
    Ready {
        resources: usize,
        report: ExportReport,
    },
}

impl Readiness {
    pub fn can_press(&self) -> bool {
        matches!(self, Readiness::Ready { .. })
    }
}

/// テンプレートを組まずに分かる「書き出せない理由」（docs/62 §2.4）。
///
/// 診断（[`crate::play::diagnostics::collect`]）は毎フレーム走るので、[`readiness`] を呼ぶと
/// [`preflight`] が毎フレームテンプレートを丸ごと組む。止める2つは組まずに分かる。
/// 判定の順序と述語はここ1本（呼び手が書き直すと、窓と左パネルが食い違う）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportBlock {
    /// セーブに入れなかった値が在る（docs/17 §6.1）。件数だけ持つ——中身が要る側は
    /// `IaCState` から取る（毎フレーム複製しない）
    Omitted(usize),
    /// 秘密の本文を落としている（docs/17 §6・§7）
    Secrets(usize),
}

impl ExportBlock {
    /// 止まっている理由の見出し。窓も左パネルの診断も同じ字を出す（2か所で綴ると、片方だけ直した日にずれる）。
    pub fn line(&self) -> String {
        match self {
            ExportBlock::Omitted(n) => {
                format!("保存時に省いた値が{n}件あるので書き出せません")
            }
            ExportBlock::Secrets(n) => {
                format!("取り込み時に除外した機密値が{n}件あるので書き出せません")
            }
        }
    }
}

/// 書き出しを止めている理由（安く分かるものだけ）。
///
/// `omitted` を先に見る（人がすべきこと＝元テンプレートを読み直す、が同じで、原因の説明が違う）。
/// 順序をここ以外に書かない。
pub fn blocking_export(state: &IaCState) -> Option<ExportBlock> {
    if iac_core::redact::blocks_export(&state.omitted) {
        return Some(ExportBlock::Omitted(state.omitted.len()));
    }
    if state.losses.blocks_export() {
        return Some(ExportBlock::Secrets(state.losses.secrets_dropped.len()));
    }
    None
}

/// いま書き出せるか。
///
/// 止める規則を書き写さない——判断は core 側の [`preflight`] に1本だけあり、実際の書き出しも
/// 同じものを通る（写すと、押せたまま押した後に失敗する理由が生まれる）。
pub fn readiness(state: &IaCState) -> Readiness {
    let Some(doc) = &state.document else {
        return Readiness::Nothing;
    };
    // 安く分かる理由は先に見る（docs/17 §6.1）。判定と順序は [`blocking_export`] の1本（診断も同じものを読む）
    match blocking_export(state) {
        Some(ExportBlock::Omitted(_)) => {
            return Readiness::BlockedByOmittedFromSave {
                omitted: state.omitted.clone(),
            };
        }
        Some(ExportBlock::Secrets(_)) => {
            return Readiness::BlockedBySecrets {
                losses: state.losses.secrets_dropped.clone(),
            };
        }
        None => {}
    }
    match preflight(doc, ExportSource::GameState(&state.bindings), &state.losses) {
        Ok(report) => Readiness::Ready {
            resources: doc.resources.len(),
            report,
        },
        Err(ExportError::BlockedBySecretLoss { losses }) => Readiness::BlockedBySecrets { losses },
        Err(e) => Readiness::Blocked(e),
    }
}

/// CDK を選んだときの但し書き（docs/40 §4.3.1）。
///
/// 「読み戻せません」で止めない——`CDK → cdk synth → CFn → ゲーム` という正しい入口を塞ぐ。
/// 同時に「TypeScript を直接読める」とも誤解させない。
///
/// 1行の定数にしてある——行継続で折り返すと、`\` を落としたときに空白が字面へ入る（docs/50 §4.1 C-7）。
/// 文書（docs/40 §4.3.1）と同じ字であることは番人が見る。
pub const CDK_IS_NOT_IMPORTABLE: &str = "※ この TypeScript はゲームへ直接取り込めません。\ncdk synth で生成した CloudFormation テンプレートを取り込んでください";

/// CDK で「出さなかったもの」を字にする（純関数・docs/40 §4.2・§3.3）。
///
/// 4種（節・総称・`DependsOn`・`readOnly`）を出す。0件の種類は行を作らない（本物の報告が埋もれる）。
/// `readOnly` は CFn 側と同じ判断（`ledger::is_read_only` の1本）だが、CDK では出すと通らない
/// コードになるので、理由の重みが違う。
pub fn cdk_notes(report: &iac_core::cdk::CdkReport) -> Vec<String> {
    let mut out = Vec::new();
    if !report.skipped_sections.is_empty() {
        out.push(format!(
            "※ {} は出していません（Resources 以外の節）",
            report.skipped_sections.join(" / ")
        ));
    }
    if !report.generic_resources.is_empty() {
        out.push(format!(
            "※ 専用クラスが見つからないため、{}件を汎用の CfnResource で出力しました",
            report.generic_resources.len()
        ));
    }
    if !report.unwritable_depends_on.is_empty() {
        out.push(format!(
            "※ {}件の DependsOn を出せませんでした（指す先が設計図にありません）",
            report.unwritable_depends_on.len()
        ));
    }
    if !report.read_only_omitted.is_empty() {
        out.push(format!(
            "※ readOnly なので{}件は出していません（出すと通らないコードになります）",
            report.read_only_omitted.len()
        ));
    }
    // 循環は印を変えて出す——他は「出さなかった」だが、これは「出したが、そのままでは通らない」
    if !report.cyclic_resources.is_empty() {
        out.push(format!(
            "× {}件が循環参照になっていて、宣言の順に並べられませんでした（そのままでは通りません）",
            report.cyclic_resources.len()
        ));
    }
    out
}

/// 秘密で止まっているときに画面へ出す明細。
///
/// どこの何を失ったかまで出す（件数だけだと、元テンプレートのどこを見に行けばよいか分からない）。
pub fn blocked_lines(losses: &[DroppedSecret]) -> Vec<String> {
    losses
        .iter()
        .map(|d| match &d.path {
            Some(p) => format!("{}.{}{p}", d.logical_id, d.property),
            None => format!("{}.{}", d.logical_id, d.property),
        })
        .collect()
}

/// 取り込み元から保存先の既定を作る（純関数）。
///
/// `-export` などを挟むのは、取り込み元をそのまま指さないため（同じ道だと押した瞬間に元が消える）。
pub fn default_export_path(imported_from: Option<&Path>, format: ExportFormat) -> String {
    let Some(src) = imported_from else {
        return String::new();
    };
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string());
    // 拡張子は形式が決める（docs/40 §4.2）——`.json` に TypeScript を書くと、次に開く道具が全部間違える
    src.with_file_name(format!(
        "{stem}-{}.{}",
        format.file_suffix(),
        format.extension()
    ))
    .to_string_lossy()
    .into_owned()
}

/// 書き出して保存する。IO はここだけ。
///
/// `exists` を引数に取らず自分で見るのは、見てから書くまでの間に割り込まれる余地を減らすため
/// （完全ではないが、単独プレイの道具なのでそこまでは守らない）。
pub fn export_to_path(
    state: &IaCState,
    board: Option<DeployBoard<'_>>,
    path: &str,
    overwrite: bool,
    format: ExportFormat,
) -> Result<ExportOutcome, ExportUiError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(ExportUiError::EmptyPath);
    }
    let Some(doc) = &state.document else {
        return Err(ExportUiError::NothingToExport);
    };
    // 画面が止める理由は、ここでも止める（docs/71 R1-4）——画面だけで止めると、直接呼んだときに
    // プロパティの欠けたテンプレートが書ける。判定と順序は [`blocking_export`] の1本。
    // 秘密の欠落は、下の `preflight` が詳しい理由つきで止めるので任せる
    if let Some(block @ ExportBlock::Omitted(_)) = blocking_export(state) {
        return Err(ExportUiError::Stopped(block));
    }
    // 正本を書き戻す（盤面が関わるのは検査だけ）。形式によらずここを通る（docs/40 §4.1）——
    // CDK でも `preflight` の判断をそのまま使うので、「CFn なら止まるが CDK なら書ける」が起きない。
    // デプロイ用も先に保持用の判断を通し、補ってから同じ `export_cfn_template` で組む（docs/70 §6.3）。
    // 止まったときの理由は保持用と同じ形へ寄せる
    let (exported, supplemented) = match format {
        ExportFormat::CfnDeployment => {
            let board = board.ok_or(ExportUiError::NoBoardForDeploy)?;
            let deployment = deploy_export::export_deployment(&board.input(state, doc)).map_err(
                |e| match e {
                    DeployError::Blocked(e) => ExportUiError::Blocked(e),
                    DeployError::OmittedFromSave(n) => {
                        ExportUiError::Stopped(ExportBlock::Omitted(n))
                    }
                    DeployError::Unsupported(list) => ExportUiError::CannotDeploy(list),
                },
            )?;
            let supplemented = deployment.prepared.supplements.len();
            (deployment.exported, Some(supplemented))
        }
        ExportFormat::CfnJson | ExportFormat::CdkTypeScript => (
            export_cfn_template(doc, ExportSource::GameState(&state.bindings), &state.losses)
                .map_err(ExportUiError::Blocked)?,
            None,
        ),
    };

    let target = PathBuf::from(trimmed);
    // 書く中身だけが形式で変わる（docs/40 段3）
    let (body, cdk) = match format {
        ExportFormat::CfnJson | ExportFormat::CfnDeployment => (exported.json, None),
        ExportFormat::CdkTypeScript => {
            // クラス名は保存先の名前から作る（人が打った道はそのままでは識別子にならない）
            let stem = target
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (code, report) =
                iac_core::cdk::stack_file(doc, &iac_core::cdk::class_name_for(&stem));
            (code, Some(report))
        }
    };
    if target.exists() && !overwrite {
        return Err(ExportUiError::WouldOverwrite {
            path: trimmed.to_string(),
        });
    }
    // 既存ファイルをその場で書き換えない（docs/71 R1-2）——途中で止まっても元のファイルが残る
    crate::persistence::file::write_atomic(&target, body.as_bytes()).map_err(|e| {
        ExportUiError::Write {
            path: trimmed.to_string(),
            detail: e.to_string(),
        }
    })?;
    Ok(ExportOutcome {
        path: trimmed.to_string(),
        bytes: body.len(),
        format,
        report: exported.report,
        cdk,
        supplemented,
    })
}

/// デプロイ用の事前表示（純関数・docs/70 §6.1）——構成名と規則の版・追加する資源・補う値と
/// その出どころ・元の値を採用した箇所・補えない理由を、書き出しと同じ [`prepare_deployment`] の結果から並べる。
///
/// 保持用でも止まる理由（秘密の欠落・セーブで省いた値・食い違い）は、上の [`readiness`] が
/// 既に出しているので、ここでは1行で済ませる
pub fn deploy_preview_lines(prepared: &Result<Prepared, DeployError>) -> Vec<String> {
    use deploy_export::{Item, Origin};
    let mut lines = Vec::new();
    match prepared {
        Ok(p) => {
            lines.push(format!(
                "構成: {}（規則 v{}）。元のテンプレートは変えず、写しに補って書きます",
                deploy_export::PROFILE_NAME,
                deploy_export::RULES_VERSION
            ));
            let origin = |o: Origin| match o {
                Origin::BoardVariant => "盤面のバリアントから",
                Origin::DemoProfile => "デモ構成から",
            };
            let at = |id: &Option<iac_core::cfn::LogicalId>| match id {
                Some(id) => id.to_string(),
                None => "テンプレート".to_string(),
            };
            let resources: Vec<_> = p
                .supplements
                .iter()
                .filter(|s| matches!(s.item, Item::Resource { .. }))
                .collect();
            lines.push(format!("追加する資源 {}件", resources.len()));
            for s in &resources {
                if let Item::Resource { cfn_type } = &s.item {
                    lines.push(format!(
                        "・{}（{cfn_type}・{}）",
                        at(&s.logical_id),
                        origin(s.origin)
                    ));
                }
            }
            let values: Vec<_> = p
                .supplements
                .iter()
                .filter(|s| !matches!(s.item, Item::Resource { .. }))
                .collect();
            lines.push(format!("補う値 {}件", values.len()));
            for s in &values {
                let what = match &s.item {
                    Item::Property { name, value } | Item::Attribute { name, value } => {
                        format!("{}.{name} = {value}", at(&s.logical_id))
                    }
                    Item::Metadata { key } => format!("{}の Metadata に {key}", at(&s.logical_id)),
                    Item::Resource { .. } => continue,
                };
                lines.push(format!("・{what}（{}）", origin(s.origin)));
            }
            if !p.kept.is_empty() {
                lines.push(format!("元の値を採用した箇所 {}件", p.kept.len()));
                for k in &p.kept {
                    lines.push(format!("・{}.{}", k.logical_id, k.property));
                }
            }
        }
        Err(DeployError::Unsupported(list)) => {
            lines.push(format!("デプロイ用に補えません（{}件）", list.len()));
            for u in list {
                lines.push(format!("・{u}"));
            }
            lines.push("現在、補完に対応しているのは ALB・EC2・RDS のみです".to_string());
            // この表示は保持用で止まっていないときだけ出る（`panel`）
            lines.push("ほかの形式なら書き出せます".to_string());
        }
        Err(e) => lines.push(e.to_string()),
    }
    lines
}

/// デプロイ用の事前表示を描く。押せるかを返す（補えないときは押せない）
pub fn deploy_section(ui: &mut egui::Ui, prepared: Option<&Result<Prepared, DeployError>>) -> bool {
    let Some(prepared) = prepared else {
        ui.weak("デプロイ用に補うための盤面がありません。");
        return false;
    };
    let lines = deploy_preview_lines(prepared);
    let ok = prepared.is_ok();
    for (i, line) in lines.iter().enumerate() {
        if i == 0 && !ok {
            ui.colored_label(egui::Color32::from_rgb(220, 150, 90), line);
        } else {
            ui.weak(line);
        }
    }
    ok
}

/// 書き出せるが、そのままでは動かないこと（docs/20 §1.5）。「止まる理由」とは混ぜない
fn activation_section(ui: &mut egui::Ui, report: &ExportReport) {
    if report.blocks_activation() {
        ui.colored_label(
            egui::Color32::from_rgb(220, 170, 90),
            "× このままでは CloudFormation で有効化できません（書き出しはできます）",
        );
        for line in report.activation_warnings() {
            ui.weak(line);
        }
    }
}

/// HUDが書き出しセクションを描くのに要るもの。
#[derive(bevy::ecs::system::SystemParam)]
pub struct ExportUi<'w> {
    pub path: ResMut<'w, ExportPathInput>,
    pub last: Res<'w, ExportState>,
}

/// 書き出すものに DB Subnet Group が入っているか（純関数・docs/52 §3.3）。
///
/// ゲームで作ったものだけを見ない——取り込んだ Group も「異なる AZ の2つ以上」を判定していない。
fn has_subnet_group(state: &IaCState) -> bool {
    state
        .resources()
        .iter()
        .any(|(_, r)| r.cfn_type == "AWS::RDS::DBSubnetGroup")
}

/// 左パネルに畳み込む書き出しセクション。実際に書くのは [`run_export`]。ここは要求を置くだけ。
pub fn panel(
    ui: &mut egui::Ui,
    export: &mut ExportUi,
    state: &IaCState,
    board: Option<DeployBoard<'_>>,
) {
    let just_done = export.last.is_changed();
    let (input, last) = (&mut *export.path, &export.last.0);
    // 人がまだ触っていなければ、取り込み元から埋める
    if !input.edited && input.path.is_empty() {
        input.path = default_export_path(state.last_import_path(), input.format);
    }
    // 見出しの行に「何が起きるか」を並べる（docs/61 §6.0b）。既定は畳む——取り込みと違い、
    // 受け皿を持たない（畳んでも何も落とさない）
    egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id("sec_iac_export"),
        false,
    )
    .show_header(ui, |ui| {
        // 対象を名前に入れる（取り込みの見出しと同じ理由）
        ui.strong("設計図を書き出す");
        ui.weak("CloudFormation か CDK のファイルを書きます（位置や進行は入りません）");
    })
    .body(|ui| {
        let ready = readiness(state);
        match &ready {
            Readiness::Nothing => {
                // 正本がまだ無い（取り込みも配置もしていない）
                ui.weak("テンプレートを取り込むと、それを書き戻せます。");
            }
            Readiness::BlockedBySecrets { losses } => {
                // 見出しは `ExportBlock::line` の1本（ここで綴らない）
                ui.colored_label(
                    egui::Color32::from_rgb(220, 150, 90),
                    ExportBlock::Secrets(losses.len()).line(),
                );
                ui.weak("そのまま書き出すと、元にあったものが欠けたテンプレートになります。");
                for line in blocked_lines(losses) {
                    ui.weak(format!("・{line}"));
                }
                ui.weak(
                    "取り込み時に除外した機密値は、このゲームでは復元できません\n\
                         （元のテンプレートに値があっても、読み直しでは戻りません）。",
                );
            }
            Readiness::BlockedByOmittedFromSave { omitted } => {
                // 見出しは `ExportBlock::line` の1本（ここで綴らない）
                ui.colored_label(
                    egui::Color32::from_rgb(220, 150, 90),
                    ExportBlock::Omitted(omitted.len()).line(),
                );
                ui.weak(
                    "機密値が混ざりうる値は、保存するときに省いています。\n\
                         「元テンプレートを読み直す」で復元を試せます。",
                );
                for o in omitted {
                    ui.weak(match &o.path {
                        Some(p) => format!("・{}.{}{p}", o.logical_id, o.property),
                        None => format!("・{}.{}", o.logical_id, o.property),
                    });
                }
                // 止まっているその場から直せるようにする
                if ui.button("元テンプレートを読み直す").clicked() {
                    input.recover_requested = true;
                }
            }
            Readiness::Blocked(e) => {
                ui.colored_label(egui::Color32::from_rgb(220, 150, 90), e.to_string());
            }
            Readiness::Ready { resources, report } => {
                // 盤面ではなく正本を出すことを画面でも言い切る。2行に分ける（docs/50 §4.1 C-7）
                // ——`\n` を書いた文字列は rustfmt の折り返しで空白が字面に入る
                ui.weak(format!("テンプレート（{resources}件）を書き出します。"));
                ui.weak("建物の配置や、手で引いた線は含みません。");
                // AZ を見ていないことを書き出しの前にも言う（docs/52 §3.3。窓だけだと取り込んだ Group で
                // 一度も出ない）。「2つ以上あるから作れる」とは言わない（判定していない）
                if has_subnet_group(state) {
                    ui.weak(crate::play::placement::place_into_window::AZ_NOT_CHECKED);
                }
                if !report.is_complete() {
                    ui.weak(format!(
                        "readOnly なので{}件は出しません。",
                        report.read_only_omitted.len()
                    ));
                }
                // 補って書くデプロイ用では、補った後の写しについて下で言う
                if input.format != ExportFormat::CfnDeployment {
                    activation_section(ui, report);
                }
            }
        }

        // ボタンを欄と同じ行に置かない——`text_edit_singleline` は幅を宣言しないと利用可能幅を全部取り、
        // 同じ `horizontal` のボタンがパネルの外へ押し出されて押せなくなる。
        // 形式の切り替え（docs/40 段3）は欄より前に置く——後ろだと、道を打ってから形式を変えることになり、
        // 拡張子が合わない保存先が残る
        ui.weak("この操作で AWS にリソースは作成されません。");
        for format in [
            ExportFormat::CfnJson,
            ExportFormat::CdkTypeScript,
            ExportFormat::CfnDeployment,
        ] {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(input.format == format, format.label())
                    .clicked()
                    && input.format != format
                {
                    input.format = format;
                    // 人が触っていない保存先は形式に合わせて作り直す。打ちかけの道は上書きしない（`edited`）
                    if !input.edited {
                        input.path = default_export_path(state.last_import_path(), format);
                    }
                }
                ui.weak(format.purpose());
            });
        }
        // 戻る道まで書く（docs/40 §4.3.1。理由は `CDK_IS_NOT_IMPORTABLE`）
        if input.format == ExportFormat::CdkTypeScript {
            ui.weak(CDK_IS_NOT_IMPORTABLE);
        }
        // 見せたものと書くものを同じにする——書き出しも `prepare` を通る（docs/70 §6.1 の3）。
        // 保持用で止まっているときは、補う前に止まるので出さない
        let deployable = if input.format == ExportFormat::CfnDeployment && ready.can_press() {
            let prepared = board.and_then(|b| prepare_deployment(state, b));
            let ok = deploy_section(ui, prepared.as_ref());
            if let Some(Ok(p)) = &prepared {
                let source = ExportSource::GameState(&state.bindings);
                if let Ok(report) = preflight(&p.document, source, &state.losses) {
                    activation_section(ui, &report);
                }
            }
            ok
        } else {
            input.format != ExportFormat::CfnDeployment
        };
        if ui.text_edit_singleline(&mut input.path).changed() {
            input.edited = true;
        }
        // 打った保存先は勝手に書き換えない。拡張子が合わないことだけを言い、1回で直せるようにする
        if let Some(better) = path_for_format(&input.path, input.format) {
            let name = Path::new(&better)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| better.clone());
            ui.horizontal(|ui| {
                ui.weak(format!(
                    "{} の拡張子は .{} です",
                    input.format.label(),
                    input.format.extension()
                ));
                if ui.button(format!("保存先を {name} に変える")).clicked() {
                    input.path = better;
                    input.edited = true;
                }
            });
        }
        // 保存先と形式を変える欄は、ここまでで全部
        drop_stale_permission(input);
        if ui
            .add_enabled(
                ready.can_press() && deployable,
                egui::Button::new("書き出す"),
            )
            .clicked()
        {
            input.requested = true;
        }
        // 許しは保存先・形式と一組（`overwrite_allowed`）
        let mut allowed = overwrite_allowed(input);
        if ui.checkbox(&mut allowed, OVERWRITE).changed() {
            input.overwrite_for = allowed.then(|| (input.path.trim().to_string(), input.format));
        }

        match last {
            None => {}
            Some(Err(e)) => {
                ui.colored_label(egui::Color32::from_rgb(220, 90, 90), e.to_string());
            }
            Some(Ok(out)) => {
                // 何を書いたかも言う（docs/40 段3。形式を切り替えられるので）
                ui.colored_label(
                    egui::Color32::from_rgb(120, 200, 130),
                    format!(
                        "{} へ {} を書き出しました（{}バイト）",
                        out.path,
                        out.format.label(),
                        out.bytes
                    ),
                );
                // 補った件数と CDK の報告を出す（docs/40 §4.2）——黙って成功にしない
                if let Some(n) = out.supplemented {
                    ui.weak(format!(
                        "デプロイ用に{n}件を補いました（元のテンプレートは変えていません）"
                    ));
                }
                if let Some(cdk) = &out.cdk {
                    for line in cdk_notes(cdk) {
                        ui.weak(line);
                    }
                }
                // 黙って成功にしない（docs/17 §7）——出さなかったものは契約だが、言わないと気付けない
                if !out.report.is_complete() {
                    egui::CollapsingHeader::new(format!(
                        "readOnly なので出さなかった {}件",
                        out.report.read_only_omitted.len()
                    ))
                    .id_salt("sec_export_omitted")
                    .show(ui, |ui| {
                        for o in &out.report.read_only_omitted {
                            ui.label(format!("{}.{}", o.logical_id, o.property));
                        }
                    });
                }
            }
        }
        // 結果はボタンの下に出る。窓の中が長いと隠れて、押しても何も起きないように見える
        if just_done && last.is_some() {
            ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
        }
    });
}

/// ボタンの要求を受けて実際に書き出す。
///
/// `PostUpdate` の egui パス完了後に走る（取り込みと同じ）——そうしないと同じフレームに押した要求を
/// 次のフレームまで拾えない。
pub fn run_export(
    mut input: ResMut<ExportPathInput>,
    state: Res<IaCState>,
    city: Option<Res<crate::play::design::city::CityGraph>>,
    overrides: Option<Res<SimOverrides>>,
    mut last: ResMut<ExportState>,
) {
    if !std::mem::take(&mut input.requested) {
        return;
    }
    // その保存先について許されているかを見る（道を書き換えていれば外れている）
    let overwrite = overwrite_allowed(&input);
    // 盤面を借りるのは補うときだけ（保持用・CDK は読まない）
    let empty = SimOverrides::default();
    let board = city.as_deref().map(|c| DeployBoard {
        graph: &c.graph,
        overrides: overrides.as_deref().unwrap_or(&empty),
    });
    last.0 = Some(export_to_path(
        &state,
        board,
        &input.path,
        overwrite,
        input.format,
    ));
}
