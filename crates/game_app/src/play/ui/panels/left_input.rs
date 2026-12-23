//! 左パネルの入力を持つ節（ミッション見出し・サンドボックスの地域・サービス一覧。docs/42 §2.7）。
//!
//! 正本にも保存にも走行中のシムにも書かない——時刻スキップは `Option<u32>`、選んだサービスは
//! [`Picked`]、リクエスト元の地域は `Option<String>` で返す。地域を当てるのは
//! `play::project::hud_requests::apply_hud_requests`（`play::project::apply_demand_region` の1本を通る）。
//!
//! `&mut` で受けるのは描き先の `ui` と、絞り込みの文字列（この節自身の見た目の状態）だけ。

use bevy_egui::egui;
use sim_core::{Catalog, Mission, ServiceRef, TickReport};

use crate::play::design::city::CityGraph;
use crate::play::diagnostics::notice::Notice;
use crate::play::simulation::billing;
use crate::play::simulation::run::SimRes;
use crate::play::ui::hud::{curve_peak, curve_rps};
use crate::play::ui::palette;
use crate::play::ui::panels::region_view::region_label;

/// 需要カーブのミニグラフ。「いつ混むか」を設計フェーズから見せる。実行中は現在時刻の縦線つきで、
/// クリックでその時刻まで早送りできる（docs/07 §1）。クリックされた時刻を返す。
///
/// `injected` は盤面に置いた入口の合計（docs/25 §4）、`scale` は⚡ で入れた倍率（docs/66 の決めること9）。
/// どちらも描く絵に入れる——入れないと、打った値と絵が違う。
fn demand_curve(
    ui: &mut egui::Ui,
    m: &sim_core::Mission,
    injected: f64,
    scale: &sim_core::LoadScale,
    current_t: Option<u32>,
) -> Option<u32> {
    // 見出しは名詞1語で、操作の説明はホバーへ。押せるのは実行中だけ
    let head = ui.label("需要");
    if current_t.is_some() {
        head.on_hover_text("押すとその時刻まで進めます");
    }
    // 足していることを言う（docs/25 §4）——黙って上げると、カーブが動いた理由がミッション側に見える
    if injected > 0.0 {
        ui.weak(format!("+ 入口 {injected:.0} rps"));
    }
    // 倍率が入っていることも言う——黙って形が変わると、ミッションの需要そのものが変わったように読める
    if !scale.is_identity() {
        ui.weak(format!("× 倍率こみ（最大 ×{:.1}）", scale.max_factor()));
    }
    let (rect, response) = ui.allocate_exact_size(egui::vec2(292.0, 46.0), egui::Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(28, 32, 28));
    let max_rps = curve_peak(m, injected, scale);
    let n = 48;
    let bw = rect.width() / n as f32;
    for i in 0..n {
        let t = (m.duration_min as u64 * i as u64 / n as u64) as u32;
        let frac = (curve_rps(m, injected, scale, t) / max_rps) as f32;
        let h = frac * (rect.height() - 4.0);
        let x0 = rect.left() + i as f32 * bw;
        let bar = egui::Rect::from_min_max(
            egui::pos2(x0 + 0.5, rect.bottom() - 2.0 - h),
            egui::pos2(x0 + bw - 0.5, rect.bottom() - 2.0),
        );
        let color =
            egui::Color32::from_rgb((90.0 + frac * 150.0) as u8, (190.0 - frac * 80.0) as u8, 60);
        painter.rect_filled(bar, 0.0, color);
    }
    if let Some(ct) = current_t {
        let x = rect.left() + rect.width() * (ct as f32 / m.duration_min.max(1) as f32);
        // 過ぎた時間は暗く落とす——押しても戻らないので、見た目で区別する
        painter.rect_filled(
            egui::Rect::from_min_max(rect.min, egui::pos2(x, rect.bottom())),
            0.0,
            egui::Color32::from_black_alpha(120),
        );
        painter.line_segment(
            [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
            egui::Stroke::new(1.5, egui::Color32::WHITE),
        );
    }
    // クリック位置 → ミッション経過時間。現在時刻より手前は無視する（巻き戻しは未実装）
    let clicked = response.interact_pointer_pos().and_then(|pos| {
        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let t = (frac * m.duration_min as f32).round() as u32;
        (current_t.is_some_and(|ct| t > ct)).then_some(t)
    });
    // 過去側にポインタが在るときだけ理由を出す（常時出すと邪魔になる）
    if let Some(ct) = current_t
        && let Some(pos) = response.hover_pos()
    {
        let frac = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        if (frac * m.duration_min as f32).round() as u32 <= ct {
            // やり直しの案内は書かない（初期構成からやり直す操作は置いていない）
            response
                .clone()
                .on_hover_text("早送りだけできます（巻き戻しは未実装）");
        }
    }
    let fmt = |mins: u32| format!("{:02}:{:02}", (mins / 60) % 24, mins % 60);
    ui.horizontal(|ui| {
        ui.small(fmt(m.start_min));
        ui.add_space(200.0);
        ui.small(fmt(m.start_min + m.duration_min));
    });
    // クリックはドラッグ中も拾うため、押した瞬間だけを採用する
    clicked.filter(|_| response.clicked())
}

/// 累積請求カーブ＋予算ライン＋着地予測（docs/05 §4）。
///
/// 予算を水平線で、着地予測を破線で重ねる。「もう超えた」と「このままだと超える」は対処が違う
/// （撤去と予防）ので、色でも分ける。
///
/// サンドボックスは予算が事実上無限なのでラインを描かず、カーブだけ出す。
fn billing_curve(
    ui: &mut egui::Ui,
    history: &[f32],
    budget: f64,
    projected: f64,
    duration_min: u32,
    sandbox: bool,
) {
    let spent = history.last().copied().unwrap_or(0.0) as f64;
    let state = billing::budget_state(spent, projected, budget);
    let (color, head) = match (sandbox, state) {
        (true, _) => (
            egui::Color32::from_rgb(150, 200, 230),
            format!("cost ${spent:.2}"),
        ),
        (_, billing::BudgetState::Fine) => (
            egui::Color32::from_rgb(80, 190, 100),
            format!("cost ${spent:.2} / ${budget:.2}  (landing ~${projected:.2})"),
        ),
        (_, billing::BudgetState::Projected) => (
            egui::Color32::from_rgb(230, 180, 90),
            format!("cost ${spent:.2} / ${budget:.2}  (heading over: ~${projected:.2})"),
        ),
        (_, billing::BudgetState::Exceeded) => (
            egui::Color32::from_rgb(220, 70, 50),
            format!("cost ${spent:.2} / ${budget:.2}  OVER BUDGET"),
        ),
    };
    ui.colored_label(color, head);

    let (rect, _) = ui.allocate_exact_size(egui::vec2(292.0, 40.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 2.0, egui::Color32::from_rgb(28, 32, 28));
    // 縦の基準は「予算」と「着地予測」の大きい方。予算だけを基準にすると
    // 超過したときにカーブが枠外へ消えて、どれだけ超えたのか分からなくなる
    let top = if sandbox {
        // サンドボックスは予算ラインも予測線も描かないので、実績だけを基準にする
        // （予測値を混ぜると、描いていない線のために縦軸が広がって実績が潰れる）
        spent.max(1e-9)
    } else {
        budget.max(projected).max(spent).max(1e-9)
    };
    let y_of =
        |v: f64| rect.bottom() - 2.0 - (v / top).clamp(0.0, 1.0) as f32 * (rect.height() - 4.0);
    let x_of = |t: usize| {
        rect.left() + rect.width() * (t as f32 / duration_min.max(1) as f32).clamp(0.0, 1.0)
    };

    if !sandbox {
        // 予算ライン（実線）
        let y = y_of(budget);
        painter.line_segment(
            [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
            egui::Stroke::new(1.0, egui::Color32::from_rgb(200, 200, 120)),
        );
        // 着地予測（終端の点まで破線で伸ばす）
        if projected > 0.0 && !history.is_empty() {
            let from = egui::pos2(x_of(history.len() - 1), y_of(spent));
            let to = egui::pos2(x_of(duration_min as usize), y_of(projected));
            let steps = 12;
            for i in (0..steps).step_by(2) {
                let f = |k: i32| {
                    let t = k as f32 / steps as f32;
                    egui::pos2(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
                };
                painter.line_segment([f(i), f(i + 1)], egui::Stroke::new(1.0, color));
            }
        }
    }
    // 累積カーブ
    for (i, w) in history.windows(2).enumerate() {
        painter.line_segment(
            [
                egui::pos2(x_of(i), y_of(w[0] as f64)),
                egui::pos2(x_of(i + 1), y_of(w[1] as f64)),
            ],
            egui::Stroke::new(1.5, color),
        );
    }
}

/// ok=Some(達成可否)で緑/赤、None=未実行の中立（灰色）表示。
pub(crate) fn meter(ui: &mut egui::Ui, text: String, frac: f32, ok: Option<bool>) {
    let color = match ok {
        Some(true) => egui::Color32::from_rgb(80, 190, 100),
        Some(false) => egui::Color32::from_rgb(220, 70, 50),
        None => egui::Color32::from_rgb(110, 115, 110),
    };
    ui.add(
        egui::ProgressBar::new(frac.clamp(0.0, 1.0))
            .fill(color)
            .text(text),
    );
}

/// ミッションの見出し・ゲーム内時計・需要カーブ。返すのは「この時刻まで飛ばしてくれ」だけで、
/// シムには書かない（実処理は `run::tick_sim`）。
pub(crate) fn mission_head(
    ui: &mut egui::Ui,
    m: &Mission,
    injected_rps: f64,
    // ⚡ で入れた倍率（docs/66 の決めること9）——絵に掛ける
    scale: &sim_core::LoadScale,
    last: Option<&TickReport>,
) -> Option<u32> {
    // RON の `title` と `brief` を出す（docs/50 §4.2 判断12）——id で分岐して文言を選ぶと、
    // 足したミッションが黙って空になる
    ui.heading(&m.title);
    ui.label(&m.brief);
    // ゲーム内時計（実行中は大きく表示）
    if let Some(r) = last {
        let wall = m.start_min + r.t_min;
        ui.heading(format!("時刻 {:02}:{:02}", (wall / 60) % 24, wall % 60));
    }
    // クリックされた時刻はスキップ要求としてシムへ渡す（実処理は run::tick_sim）
    let skip_to = demand_curve(ui, m, injected_rps, scale, last.map(|r| r.t_min));
    ui.separator();
    skip_to
}

/// サンドボックスの「リクエスト元」（docs/28 §1.2b）。返すのは選ばれた地域だけ——届け先は3つあり、
/// `play::project::apply_demand_region` の1本を通す（docs/42 §2.6）。
#[allow(clippy::too_many_arguments)] // 画面の状態を数え上げているだけ
pub(crate) fn sandbox_region(
    ui: &mut egui::Ui,
    catalog: &Catalog,
    is_sandbox: bool,
    sandbox_demand: &str,
    sandbox_place: &str,
) -> Option<String> {
    let mut out = None;
    // --- サンドボックス: リージョンを画面から選ぶ ---
    // ミッションは RON で固定だが、サンドボックスは選んだ瞬間に効く（距離と料金係数を触って確かめる）
    if is_sandbox {
        // --- リクエスト元（docs/28 §1.2b）---
        //
        // 地域の切替 UI と混ぜない——地域は「いまどこに居るか」、これは「誰が使いに来るか」。
        // ほぼ変えない設定なので短く畳み、設定名ではなく結果（距離と料金）を出す。
        // 距離はノードの応答時間に直接足される（東京↔バージニアで片道86ms）
        {
            let (from, to) = (sandbox_demand.to_string(), sandbox_place.to_string());
            let dist = catalog.inter_latency(Some(from.as_str()), Some(to.as_str()));
            let factor = catalog.price_factor(Some(to.as_str()));
            let name = |id: &str| {
                catalog
                    .region(id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| id.to_owned())
            };
            // 上の地域セレクトと同じ形（いま選んでいるものが見出しに出る）
            ui.label("リクエスト元");
            let mut demand = from.clone();
            egui::ComboBox::from_id_salt("demand_region")
                .selected_text(region_label(catalog, &from))
                .width(crate::play::ui::panels::region_view::REGION_PICK_WIDTH)
                .show_ui(ui, |ui| {
                    for r in &catalog.regions {
                        ui.selectable_value(
                            &mut demand,
                            r.id.clone(),
                            region_label(catalog, &r.id),
                        );
                    }
                })
                .response
                .on_hover_text(
                    "リクエストの発生元。ここから入口までの距離が\n\
                     レイテンシに乗る（料金には影響しない）\n\
                     ※このゲームで扱えるリージョンのみ",
                );
            // 結果は数字で読ませる。「料金係数」と書く——リージョンごとの倍率で、金額ではない
            ui.weak(format!(
                "→ 配置先：{}　{}　料金係数 ×{factor:.3}",
                name(&to),
                if dist > 0.0 {
                    format!("片道 +{dist:.0}ms")
                } else {
                    "距離なし".into()
                },
            ));
            // v1 の契約を地域を選ぶその場で言う（docs/61 §5.2b）——サンドボックスの VPC は全体で1組なので、
            // 建物が入った地域へ属するように見える（docs/63 §1）。「いまどの地域に在るか」は書かない
            // （新しい導出が要り、`rendering::enclosures` の判断と二重になる）。規則だけを言う
            ui.weak("※ VPC と Subnet は全体で1組です（建物を置いた地域に属します）");
            if demand != from {
                // 届け先は3つ（画面・次のシム・走行中のシム）——ここで代入し直すと、どれかが漏れる
                out = Some(demand);
            }
        }

        // 入り先は落としたマスが決める（docs/36 段4）。左パネルに入り先の欄を置くと二重の入口になる。
        // VPC の外へ置く操作も盤面に在り（docs/36 §3.2）、ゴーストが枠を光らせるので押す前に読める
        ui.separator();
    }

    out
}

/// 操作が断られた理由を左パネルへ出す（docs/24 §7.1・docs/50 §4.2 判断9）。
///
/// 左パネルの上のほう・畳めない場所に置く——畳みの中やスクロールの下に置くと見えなくなる
/// （診断の要約枠と同じくスクロールの外。呼ぶのは `hud::ui`）。
/// 描き方は `notice::show` の1か所（場所ごとに変えると、同じ報せが違って見える）。
pub(crate) fn board_notices<'a>(ui: &mut egui::Ui, notices: impl Iterator<Item = &'a Notice>) {
    let mut any = false;
    for n in notices {
        crate::play::diagnostics::notice::show(ui, n);
        any = true;
    }
    if any {
        ui.separator();
    }
}

/// サービス一覧で選ばれたもの。`Option<ServiceRef>` だと「何も押していない」と
/// 「選択を外した」が同じになるので、3つ目の状態を持つ。
pub(crate) enum Picked {
    /// このフレームは何も押していない
    Unchanged,
    /// 押された結果（`None` は選択を外した）
    Set(Option<ServiceRef>),
}

/// 絞り込みの欄の幅——欄・字「絞り込み」・解除のボタン（×）が左パネルの幅に収まる値
const FILTER_WIDTH: f32 = 180.0;

/// SERVICES——サービス一覧・観測値・請求の要約。
#[allow(clippy::too_many_arguments)] // 同上
pub(crate) fn services(
    ui: &mut egui::Ui,
    m: &Mission,
    city: &CityGraph,
    catalog: &Catalog,
    sim: Option<&SimRes>,
    is_sandbox: bool,
    filter: &mut String,
    armed_now: &Option<ServiceRef>,
) -> Picked {
    let mut armed = Picked::Unchanged;
    // --- SERVICES: Role 別・1サービス1行・絞り込み ---
    //
    // 平らに並べると左パネルが縦に伸び、下の節が画面外へ消える。何を出すかの判断は
    // `palette` の純関数（egui の中に書くと起動しないと確かめられない）
    ui.separator();

    ui.label("サービス");
    ui.horizontal(|ui| {
        ui.weak("絞り込み");
        // 幅を宣言する（docs/26 §6.3）——宣言しないと欄が既定の幅（280）を取り、解除のボタン（×）が
        // 左パネル（320）の外へ押し出されて押せなくなる（`tests/hud_layout.rs` が見る）
        ui.add(egui::TextEdit::singleline(filter).desired_width(FILTER_WIDTH));
        // `×` だけでは何のボタンか分からないので説明を付ける。字は `×`（U+00D7）——`☓ ✕ ✖ ✗` は
        // PixelMplus に無く豆腐になる。記号を足すときは `assets/fonts/` の中身を先に確かめる
        if !filter.is_empty()
            && ui
                .small_button("×")
                .on_hover_text("絞り込みを解除")
                .clicked()
        {
            filter.clear();
        }
    });
    let state = palette::PaletteState {
        armed: armed_now.clone(),
    };
    let groups = palette::build(catalog, state.armed.as_ref(), filter, &|id| m.can_place(id));
    let mut next = None;
    if groups.is_empty() {
        ui.weak("(該当なし)");
    }
    for g in &groups {
        // 1つだけの Role は見出しを出さない（全 Role に付けると見出しの行だけ増える）
        if g.shows_label() {
            ui.weak(g.label);
        }
        for row in &g.services {
            // 字は `palette::ServiceRow::label` が組む（docs/44 §6。ここで組むと判断が描画側に漏れる）
            let head = format!("{}{}", if row.armed { "> " } else { "  " }, row.label());
            let button = egui::Button::new(head).min_size(egui::vec2(290.0, 0.0));
            if ui.add_enabled(row.placeable, button).clicked() {
                next = Some(state.toggle_service(row));
            }
        }
    }
    if let Some(next) = next {
        armed = Picked::Set(next.armed);
    }
    // バリアントを出さない（docs/20 §2）——選んだのはサービスだけで、`variant` は正本からの導出値
    match &armed_now {
        Some(s) => ui.label(format!("選択中: {}", s.service)),
        None => ui.weak("未選択"),
    };
    // 観測値を出してよいかは `SimState` の1本で決める（docs/30 §3.1）——`sim.is_some()` だと、
    // 設定の誤りで tick を1回も回していないのに「可用性100%・p95 0ms」が緑で出る
    let sim_state = sim
        .as_ref()
        .map(|s| s.state())
        .unwrap_or(crate::play::simulation::run::SimState::NotStarted);
    let problems: &[String] = sim
        .as_ref()
        .map(|s| s.config_problems.as_slice())
        .unwrap_or(&[]);
    // サンドボックスで走らせる前は節ごと出さない（docs/61 §6.0）——`sandbox.ron` の `clear` は
    // 意味を持たない。構成エラーのときは出す（走らない理由を消さない。docs/50 §4.4 A-10）
    let show_observed = !is_sandbox || sim_state.has_observations() || !problems.is_empty();
    if show_observed {
        ui.separator();

        // サンドボックスはクリア条件を出さず、観測値だけを並べる。説明はホバーに逃がさない
        // （docs/62 §2.2。egui のツールチップは 0.5 秒待つ）。
        // 見出しの字は番人2本の探索キー——旧い字をコメントに書き写すと、番人が拾って偽の合格になる
        ui.label(if is_sandbox {
            "実測値（達成条件なし）"
        } else {
            "達成条件"
        });
        if let Some(s) = sim.as_ref().filter(|_| sim_state.has_observations()) {
            let sum = s.sim.summary();
            let (avail, p95) = (sum.availability_pct, sum.p95_ms);
            // 文言は `observed` の純関数から取る（docs/30 §2.1）——ここで `format!` を書くと、
            // シムを走らせないと文言を試せない。数字の意味づけもあちらに1か所だけ置く
            let o = crate::play::simulation::observed::Observed::of(&sum, s.last.as_ref());
            if is_sandbox {
                ui.label(crate::play::simulation::observed::availability_only(&o));
            } else {
                meter(
                    ui,
                    crate::play::simulation::observed::availability_line(
                        &o,
                        m.clear.availability_pct,
                    ),
                    (avail / 100.0) as f32,
                    Some(avail >= m.clear.availability_pct),
                );
            }
            // サンドボックスは達成条件を持たないのでメーターにしない（docs/50 §4.4 A-8）
            if is_sandbox {
                ui.label(crate::play::simulation::observed::latency_only(&o));
            } else {
                meter(
                    ui,
                    crate::play::simulation::observed::latency_line(&o, m.clear.p95_ms),
                    (p95 / m.clear.p95_ms).min(1.0) as f32,
                    Some(p95 <= m.clear.p95_ms),
                );
            }
            // 滞留は0なら行ごと出さない
            if let Some(line) = crate::play::simulation::observed::backlog_line(&o) {
                ui.label(line);
            }
            // --- いま気になっている建物（docs/50 §4.2.4 判断11）---
            //
            // 実行中だけ・上位3件（利用者指定。全件を常設すると情報量が増える）。地域で絞らない
            // （跨ぐ総覧が無いのがそもそもの困り方）。詳細は右パネルに残す
            let busy = crate::play::simulation::observed::busiest(
                s.last
                    .as_ref()
                    .map(|r| r.node_stats.as_slice())
                    .unwrap_or(&[]),
                &city.graph,
                3,
            );
            if !busy.is_empty() {
                ui.label("負荷の高い建物");
                for (_, name, detail) in busy {
                    ui.weak(format!("{name}  {detail}"));
                }
                ui.separator();
            }
            // 請求カーブ＋予算ライン＋着地予測（docs/05 §4）
            let projected = billing::projected_total(&sum.cost_breakdown, s.sim.t_min(), m);
            billing_curve(
                ui,
                &s.cost_history,
                m.clear.budget_usd,
                projected,
                m.duration_min,
                is_sandbox,
            );
        } else {
            // なぜ出ないかを言う——「走らせていない」と「設定の誤りで止まっている」を同じ言葉にしない
            let why = sim_state.why_not().unwrap_or("走らせていません");
            // 何の誤りかを左でも言う（docs/50 §4.4 A-10）——上部バーは行数を増やせないので、本文はこちら
            for problem in problems {
                ui.colored_label(
                    egui::Color32::from_rgb(220, 90, 90),
                    format!("構成エラー: {problem}"),
                );
            }
            // 未観測の文言も純関数から（docs/30 §3.1。0 や 100% を出さない形を1か所で守る）。
            // サンドボックスでは出さない——達成条件が無く「〜が必要」は嘘になる
            if !is_sandbox {
                meter(
                    ui,
                    crate::play::simulation::observed::not_observed_line(
                        "可用性:",
                        &format!("{:.1}%以上が必要", m.clear.availability_pct),
                        why,
                    ),
                    0.0,
                    None,
                );
                meter(
                    ui,
                    crate::play::simulation::observed::not_observed_line(
                        "p95:",
                        &format!("{:.0}ms 以下が必要", m.clear.p95_ms),
                        why,
                    ),
                    0.0,
                    None,
                );
            }
            if is_sandbox {
                ui.weak("料金: 実行後に表示");
            } else {
                meter(
                    ui,
                    format!("料金: 予算 ${:.2}（{why}）", m.clear.budget_usd),
                    0.0,
                    None,
                );
            }
        }
    }
    // 課金内訳（明細別・近似は ~ で明示）。docs/05 §4
    if let Some(s) = sim.as_ref().filter(|_| sim_state.has_observations()) {
        let lines = billing::bill_lines(&s.sim.summary().cost_breakdown, catalog);
        if !lines.is_empty() {
            ui.label("料金の内訳");
            crate::play::ui::panels::bill_view::billing_breakdown(ui, &lines);
            ui.separator();
        }
    }
    ui.label(if is_sandbox {
        format!("変更 {} 回（★は付きません）", city.change_count)
    } else {
        format!(
            "変更 {} 回（★3つは {} 回まで）",
            city.change_count, m.par_changes
        )
    });
    ui.separator();
    armed
}
