//! サービスプロパティ台帳（docs/15・開発計画 Dα1-1 a0）の構造契約。
//!
//! 台帳は `assets/property-ledger.tsv`。CFn Registry のスキーマから機械生成した骨に、
//! 人が判断（state / sim_effect / note）を書き足して育てる。
//!
//! 固定するのは「台帳が台帳として成立しているか」と、機械的に守れる書き方の規則
//! （➖には理由が必須・状態は4値のみ）。判断の中身の正しさはレビューの仕事。
//! ゲーム層に置くのは `assets/` の整合性検査がここにあるため（`provenance.rs` と同じ）。

use std::collections::{BTreeMap, BTreeSet};

const LEDGER: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/property-ledger.tsv"
));

const EXPECTED_COLUMNS: &[&str] = &[
    "service",
    "cfn_resource",
    "cfn_property",
    "type",
    "flags",
    "sensitivity",
    "state",
    "sim_effect",
    "cdk_prop",
    "cli_flag",
    "note",
];

struct Row<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Row<'a> {
    fn get(&self, key: &str) -> &'a str {
        self.0.get(key).copied().unwrap_or("")
    }
    fn flags(&self) -> Vec<&'a str> {
        self.get("flags")
            .split('|')
            .filter(|s| !s.is_empty())
            .collect()
    }
    /// エラーメッセージ用の識別子。
    fn id(&self) -> String {
        format!(
            "{}/{}::{}",
            self.get("service"),
            self.get("cfn_resource"),
            self.get("cfn_property")
        )
    }
}

fn rows() -> Vec<Row<'static>> {
    let lines: Vec<&str> = LEDGER
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let header: Vec<&str> = lines[0].split('\t').collect();
    assert_eq!(header, EXPECTED_COLUMNS, "列の構成が変わっている");
    lines[1..]
        .iter()
        .map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            assert_eq!(
                cells.len(),
                header.len(),
                "セル数が列数と合わない行がある: {line}"
            );
            Row(header.iter().copied().zip(cells).collect())
        })
        .collect()
}

#[test]
fn the_ledger_parses_and_is_not_empty() {
    let rows = rows();
    assert!(
        rows.len() > 300,
        "9サービス分の全プロパティが載っている想定（実際: {}行）",
        rows.len()
    );
}

/// 取得の記録が冒頭にあること（利用者指定の監査要件 2026-07-30）。
/// 取得日時・取得方法・リソース型ごとの SHA-256 が無いと「いつの仕様か」が追えない。
#[test]
fn the_ledger_records_where_the_spec_came_from() {
    assert!(
        LEDGER.contains("fetched_at_utc="),
        "取得日時が記録されていること"
    );
    assert!(
        LEDGER.contains("describe-type"),
        "取得方法（公式の読み取り専用API）が記録されていること"
    );
    assert!(
        LEDGER.contains("amazonaws.com"),
        "取得元がAWS公式ドメインであることが記録されていること"
    );
    let hashes = LEDGER.matches("sha256=").count();
    assert!(
        hashes >= 13,
        "リソース型ごとに SHA-256 があること（13型以上・実際: {hashes}）"
    );
}

/// カタログに在るサービスは、必ず台帳にも在る（`catalog → 台帳` は厳格）。
/// 逆向き（`台帳 → catalog`）は [`NOT_IN_CATALOG`] に挙げたものだけ許す。
/// ここがずれると「ゲームに無いサービスの台帳」や「台帳の無いサービス」が生まれる。
#[test]
fn every_catalog_service_is_covered_and_nothing_extra() {
    let catalog = sim_core::Catalog::slice_default();
    let known: BTreeSet<&str> = catalog.services.iter().map(|d| d.id.as_str()).collect();
    let listed: BTreeSet<&str> = rows().iter().map(|r| r.get("service")).collect();

    // こちらは緩めない——カタログに在るのに台帳が無いと、置けるのに設定が1つも出せない
    for s in &known {
        assert!(listed.contains(s), "{s}: カタログに在るが台帳に無い");
    }
    for s in &listed {
        assert!(
            known.contains(s) || NOT_IN_CATALOG.contains(s),
            "{s}: 台帳に在るがカタログに無い（意図したものなら NOT_IN_CATALOG へ理由つきで足す）"
        );
    }
    // 例外が古くなっていないか——上の `or` は「例外に挙がっている」ことしか見ないので、
    // カタログへ足した後も例外表に残ったまま通る（`elasticache` で実際に起きた）。
    // `NO_PRIMARY_RESOURCE`（`iac_core/tests/relation.rs`）と同じ形で塞ぐ。
    for s in NOT_IN_CATALOG {
        assert!(
            listed.contains(s),
            "{s}: NOT_IN_CATALOG に挙げているが、台帳に居ない（消し忘れ）"
        );
        assert!(
            !known.contains(s),
            "{s}: NOT_IN_CATALOG に挙げているのに、カタログに居る（足したときに外し忘れ）"
        );
    }
}

/// カタログに無くてよい台帳のサービス（docs/28）。
///
/// 一覧にしてあるのは、緩めるためではなく例外を数えられるようにするため
/// （名前を明示するので、`vpc` を `vcp` と書いたら落ちる）。
///
/// | サービス | なぜカタログに無いか |
/// |---|---|
/// | `vpc` | VPC・Subnet は建物ではなく「囲い」（docs/28 §2.1）。カタログのサービスはパレットに出す建物なので、囲いはそこに載らない。RouteTable・IGW も同様に「関係」であって置くものではない |
/// | `iam` | 建物にならない（docs/55 §3）——1リソース1ノードの縛りに、共有される Role が入らない（`NodeBindings::bind` が `ResourceAlreadyBound` で断る）。`sim_core::Role` のどれでもないので、カタログに入れると嘘の容量と嘘の単価を書くことになる。`vpc` と同じく「関係・設定」の側 |
///
/// `NatGateway` は建物として描く（docs/28 §2.3.1）が、v1では作れないのでパレットに出さない。
/// カタログへ足したら、この例外から外すこと（残った例外は上の検査が捕まえる）。
const NOT_IN_CATALOG: &[&str] = &["vpc", "iam"];

/// 1サービス=1リソースではないことが台帳に表れている（alb は3リソース型）。
/// 1対1だと思って作ると、TargetGroup のヘルスチェックのような「alb の設定なのに
/// 別リソースに在るプロパティ」が丸ごと抜ける。
#[test]
fn a_service_may_map_to_several_cfn_resources() {
    let rows = rows();
    let mut per_service: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for r in &rows {
        per_service
            .entry(r.get("service"))
            .or_default()
            .insert(r.get("cfn_resource"));
    }
    assert!(
        per_service["alb"].len() >= 3,
        "albはLoadBalancer/TargetGroup/Listenerに跨る（実際: {:?}）",
        per_service["alb"]
    );
    assert!(
        per_service["asg"].len() >= 2,
        "asgはAutoScalingGroupとLaunchTemplateに跨る"
    );
    assert!(
        per_service["fargate"].len() >= 2,
        "fargateはTaskDefinitionとServiceに跨る"
    );
}

/// 状態は4値のみ。書き間違いや独自の記号が混ざると集計できなくなる。
/// 📥（取り込みのみ）は往復契約（docs/17 §2）の状態。
#[test]
fn states_use_only_the_four_defined_values() {
    for r in rows() {
        let state = r.get("state");
        assert!(
            state.is_empty() || matches!(state, "✅" | "📦" | "📥" | "➖"),
            "{}: 未定義の状態 {state:?}（✅モデル化 / 📦保持のみ / 📥取り込みのみ / ➖持たない のみ）",
            r.id()
        );
        let effect = r.get("sim_effect");
        assert!(
            effect.is_empty() || matches!(effect, "✅" | "🔨" | "➖"),
            "{}: 未定義のシム効果 {effect:?}（✅効いている / 🔨未実装 / ➖効かない のみ）",
            r.id()
        );
    }
}

/// ヘッダ（再生成の正本）が4状態の契約を説明していること。
///
/// データ行の状態だけを固定すると、ヘッダと説明文の旧契約が残っても気付けない。
/// ヘッダは `tools/ledger_header.txt` から毎回コピーされるので、ここで TSV とツールの両方に効く。
#[test]
fn the_generated_header_explains_all_four_states() {
    const HEADER_SRC: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/ledger_header.txt"
    ));
    let tsv_header: String = LEDGER
        .lines()
        .take_while(|l| l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for (name, text) in [
        ("ledger_header.txt", HEADER_SRC),
        ("TSVのヘッダ", &tsv_header),
    ] {
        for state in ["✅", "📦", "📥", "➖"] {
            assert!(
                text.contains(state),
                "{name}: 状態 {state} の説明が無い（4状態すべてを書くこと）"
            );
        }
        assert!(
            text.contains("readOnly") && text.contains("📥"),
            "{name}: readOnly が📥になることが書かれていない"
        );
        assert!(
            text.contains("deprecated は自動で決めない"),
            "{name}: deprecated を自動判定しないことが書かれていない"
        );
    }
}

/// 旧契約の文言が正本に残っていないこと。
///
/// 「3状態」「readOnly / deprecated は自動で➖」はもう事実ではない。
/// 経緯としての言及は残してよいので、現在の仕様として言い切っている形だけを禁止する。
#[test]
fn no_source_of_truth_still_claims_the_old_three_state_contract() {
    // 開発計画（公開しない文書）は外した——公開側に無いので埋め込めない（2026-12-23・GitHub 公開の準備）
    const SOURCES: [(&str, &str); 4] = [
        (
            "docs/15",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/15-property-ledger.md"
            )),
        ),
        (
            "docs/14",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/14-feature-backlog.md"
            )),
        ),
        (
            "tools/ledger_header.txt",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../tools/ledger_header.txt"
            )),
        ),
        ("assets/property-ledger.tsv", LEDGER),
    ];
    // 言い切りの形だけを禁じる（経緯の記述は残す）
    const STALE: [&str; 5] = [
        "台帳の3状態",
        "状態は3値",
        "3状態へ割り振る",
        "台帳の3状態=",
        "readOnly / deprecated は判断ではなく事実",
    ];
    for (name, text) in SOURCES {
        for phrase in STALE {
            assert!(
                !text.contains(phrase),
                "{name}: 旧契約の言い切り {phrase:?} が残っている（📥を足して4状態になった）"
            );
        }
    }
}

// ---- 秘密の感度（docs/17 §6.1）----
//
// 「秘密のプロパティ」と「秘密が混ざりうるプロパティ」は別物。
// 前者だけを見ていると、`UserData` や Lambda の環境変数から秘密が漏れる。

#[test]
fn sensitivity_uses_only_the_defined_values() {
    // 空欄を許さない——空欄だと「通常」と「未レビュー」が区別できず、まだ見ていないものが
    // 「安全」に見える。未判断は pending と書く
    for r in rows() {
        let s = r.get("sensitivity");
        assert!(
            matches!(
                s,
                "normal" | "may-secret" | "has-sensitive-child" | "secret" | "pending"
            ),
            "{}: 未定義の感度 {s:?}（normal / may-secret / has-sensitive-child / secret / pending のみ・空欄は不可）",
            r.id()
        );
    }
}

#[test]
fn the_state_and_the_sensitivity_are_judged_together() {
    // どちらか片方だけ進んだ状態を許すと、片方を見て「済んだ」と誤解する。
    // `readOnly` 行は state が機械的に📥になるので、人が判断する行だけを見る
    for r in rows() {
        if r.flags().contains(&"readOnly") {
            continue;
        }
        assert_eq!(
            r.get("state").is_empty(),
            r.get("sensitivity") == "pending",
            "{}: 状態と感度の判断がずれている（state={:?} / sensitivity={:?}）——\
             片方だけ進めない",
            r.id(),
            r.get("state"),
            r.get("sensitivity")
        );
    }
}

#[test]
fn a_secret_payload_is_never_held_and_a_may_secret_is_always_held() {
    // docs/17 §6.1 の表そのもの。状態と感度が食い違うと安全側の判断が崩れる——
    // secret を📦にすれば秘密を保存してしまうし、may-secret を➖にすれば往復が壊れる
    for r in rows() {
        match r.get("sensitivity") {
            "secret" => assert_eq!(
                r.get("state"),
                "➖",
                "{}: 秘密の本文は➖（持たない）でなければならない",
                r.id()
            ),
            // 感度は状態と独立の軸——✅へモデル化しても「秘密が入りうる」事実は消えない。
            // 禁じるのは➖だけ（保持しないと往復が壊れる）
            "may-secret" => assert_ne!(
                r.get("state"),
                "➖",
                "{}: 秘密が混ざりうる項目を➖にすると往復が壊れる（保持してマスクする）",
                r.id()
            ),
            // 行は保持し、子だけ扱う——行ごと落とすとルーティング設定や
            // S3参照まで消える（ALBのActions・LambdaのCode）
            "has-sensitive-child" => {
                assert_ne!(
                    r.get("state"),
                    "➖",
                    "{}: 子に感度があっても行は保持する（扱うのは子だけ）",
                    r.id()
                );
                assert!(
                    r.get("note").contains("の子:"),
                    "{}: has-sensitive-child なのに、どの子をどう扱うかがnoteに出ていない",
                    r.id()
                );
            }
            _ => {}
        }
    }
}

#[test]
fn every_excluded_property_is_marked_as_a_secret_payload() {
    // 逆向きの検査——➖にできるのは秘密の本文だけ（docs/15）。
    // 感度列と突き合わせて、「理由を note に書いただけ」の➖を防ぐ
    for r in rows() {
        if r.get("state") == "➖" {
            assert_eq!(
                r.get("sensitivity"),
                "secret",
                "{}: ➖にするなら sensitivity=secret も付けること（安全上の理由に限る）",
                r.id()
            );
        }
    }
}

/// CloudFront固有の意味を固定する（docs/15 cloudfront節）。
///
/// 「なぜそう決めたか」が消えると次に触る人が理由なく戻すので、理由が効いている行だけを固定する。
#[test]
fn the_cloudfront_judgements_that_carry_a_reason_stay_put() {
    let rows = rows();
    let find = |prop: &str| {
        rows.iter()
            .find(|r| r.get("service") == "cloudfront" && r.get("cfn_property") == prop)
            .unwrap_or_else(|| panic!("cloudfront/{prop} が台帳に無い"))
    };

    // TTLとキャッシュキーが原因側＝✅。hit率は結果なので、原因側を持たないと
    // 「なぜhit率が上がるのか」を見せられない
    for prop in [
        "CachePolicyConfig.MinTTL",
        "CachePolicyConfig.DefaultTTL",
        "CachePolicyConfig.MaxTTL",
        "CachePolicyConfig.ParametersInCacheKeyAndForwardedToOrigin",
    ] {
        assert_eq!(
            find(prop).get("state"),
            "✅",
            "{prop}: TTLとキャッシュキーはhit率を決める原因側なので✅"
        );
    }
    // 親は器（子を展開したので、親自身に判断は無い）
    assert_eq!(
        find("CachePolicyConfig").get("state"),
        "📦",
        "CachePolicyConfig: 子を展開したので親は器"
    );

    // 実物の挙動に効くものに ➖ を付けない（docs/15 の定義）。
    // 地理制限は許可/拒否でリクエスト結果が変わり、Enabled は配信可否が変わる
    for prop in ["Restrictions", "Enabled"] {
        let r = find(&format!("DistributionConfig.{prop}"));
        assert_eq!(
            r.get("sim_effect"),
            "🔨",
            "DistributionConfig.{prop}: 実物の挙動に効くので ➖ ではなく 🔨"
        );
    }
}

#[test]
fn the_known_secret_bodies_nested_inside_a_row_are_marked() {
    // 陽性対照。ALB の OIDC 認証アクションは `ClientSecret` を本文として持つ。行（Actions）を
    // may-secret にするだけでは既知の秘密本文を保持してしまう——「そこに在る」と分かっている
    // ものは、その子だけを破棄する。
    //
    // スキーマ全走査（Secret|Password|Credential|PrivateKey|Passphrase）で本文だったのは
    // この2件だけ。ECS の `RepositoryCredentials.CredentialsParameter` と RDS の
    // `MasterUserSecret.SecretArn` は参照（ARN）なので対象外
    let rows = rows();
    for prop in ["DefaultActions", "Actions"] {
        let r = rows
            .iter()
            .find(|r| r.get("service") == "alb" && r.get("cfn_property") == prop)
            .unwrap_or_else(|| panic!("alb/{prop} が台帳に無い"));
        assert_eq!(
            r.get("sensitivity"),
            "has-sensitive-child",
            "alb/{prop}: OIDCのClientSecretを含むので has-sensitive-child"
        );
        assert!(
            r.get("note")
                .contains("AuthenticateOidcConfig.ClientSecret"),
            "alb/{prop}: 捨てる子のパスがnoteに出ていない"
        );
    }
}

#[test]
fn the_free_text_properties_that_can_hide_a_secret_are_marked() {
    // 陽性対照。感度表が空になっても上の3本は通るので、秘密が混ざりうると分かっている
    // 項目が実際に印されていることを固定する。走査で検出する方式は採らない（docs/17 §6.1）
    // ので、この一覧が唯一の防御線
    let rows = rows();
    let marked = |svc: &str, prop: &str| {
        rows.iter().any(|r| {
            r.get("service") == svc
                && r.get("cfn_property") == prop
                && r.get("sensitivity") == "may-secret"
        })
    };
    for (svc, prop) in [
        ("ec2", "UserData"),
        ("asg", "LaunchTemplateData"),
        ("fargate", "ContainerDefinitions"),
        // Lambdaの環境変数はキーも値も任意なので行単位で may-secret
        ("lambda", "Environment"),
    ] {
        assert!(
            marked(svc, prop),
            "{svc}/{prop} に may-secret が付いていない"
        );
    }
    // Lambda の `Code` は親ごとにしない——`S3Bucket`/`S3Key`/`ImageUri` はただの参照で、
    // マスク・セーブ除外すると往復が壊れる。秘密が入りうるのは `ZipFile` だけ
    let code = rows
        .iter()
        .find(|r| r.get("service") == "lambda" && r.get("cfn_property") == "Code")
        .expect("lambda/Code");
    assert_eq!(
        code.get("sensitivity"),
        "has-sensitive-child",
        "lambda/Code は親ごとではなく子（ZipFile）単位"
    );
    assert!(
        code.get("note").contains("may-secretの子: .ZipFile"),
        "lambda/Code: ZipFile だけを扱うことがnoteに出ていない（実際: {})",
        code.get("note")
    );
    // 陰性対照——参照は normal のまま。ここが may-secret になると往復が壊れる
    for (svc, prop) in [
        ("lambda", "KmsKeyArn"),
        ("lambda", "Role"),
        ("lambda", "Layers"),
        ("ec2", "LaunchTemplate"),
    ] {
        let r = rows
            .iter()
            .find(|r| r.get("service") == svc && r.get("cfn_property") == prop)
            .unwrap_or_else(|| panic!("{svc}/{prop} が台帳に無い"));
        assert_eq!(
            r.get("sensitivity"),
            "normal",
            "{svc}/{prop} は**参照**なので normal のまま（マスクすると往復が壊れる）"
        );
    }
    // 参照は may-secret にしない——EC2 の `LaunchTemplate` は名前・ID・バージョンの参照で、
    // 秘密が入りうるのは参照先の `LaunchTemplateData` の側

    // 秘密の本文も同じく陽性対照
    for (svc, prop) in [
        ("rds", "MasterUserPassword"),
        ("rds", "TdeCredentialPassword"),
    ] {
        assert!(
            rows.iter().any(|r| r.get("service") == svc
                && r.get("cfn_property") == prop
                && r.get("sensitivity") == "secret"),
            "{svc}/{prop} に secret が付いていない"
        );
    }
}

/// ➖（持たない）には理由が必須（docs/15）。
///
/// 理由の無い➖を許すと「量が多いから落とした」が混ざり、全プロパティ対応の方針が崩れる。
#[test]
fn every_excluded_property_has_a_reason() {
    for r in rows() {
        if r.get("state") == "➖" {
            assert!(
                !r.get("note").trim().is_empty(),
                "{}: ➖にするなら理由をnoteへ書くこと",
                r.id()
            );
        }
    }
}

/// `readOnly` だけが機械的に決まること（docs/17 §2）。
///
/// 設定できない出力値なので判断の対象ではない——生成時に📥が入る。`deprecated` は自動で
/// 決めない: 非推奨でも設定はでき、テンプレートに書いてあれば往復させる必要がある
/// （`TdeCredentialPassword` は非推奨かつ秘密の本文で、➖の理由は別）。
#[test]
fn only_read_only_rows_are_decided_mechanically() {
    for r in rows() {
        let flags = r.flags();
        if flags.contains(&"readOnly") {
            assert_eq!(
                r.get("state"),
                "📥",
                "{}: readOnly は自動で📥（取り込むが書き出さない）になる想定",
                r.id()
            );
        }
        if flags.contains(&"deprecated") && !flags.contains(&"readOnly") {
            assert_ne!(
                r.get("state"),
                "📥",
                "{}: deprecated は設定できるので📥ではない（判断して📦か➖）",
                r.id()
            );
        }
    }
}

/// 状態が✅（モデル化）なら、シム効果の欄も埋まっている必要がある。
/// 未記入だと✅と🔨（未実装）の区別が付かず、実装の抜けが仕様に見える。
#[test]
fn a_modelled_property_declares_its_sim_effect() {
    for r in rows() {
        if r.get("state") == "✅" {
            assert!(
                !r.get("sim_effect").is_empty(),
                "{}: ✅にするならシム効果（✅/🔨/➖）を書くこと",
                r.id()
            );
        }
    }
}

/// 名指しした型だけ1段展開されている（docs/15 の例外）。
/// 配列要素より下は再帰展開しない、という決めごとも合わせて確認する。
///
/// - `CachePolicyConfig`: TTL を親行に埋もれさせない（6項目の親1行に✅と付けると実態より強く見える）。
/// - `InferenceProfileModelSource`（docs/60）: `ModelSource.CopyFrom` の ARN が Bedrock の中身
///   そのもので、親1行だと「どのモデルを呼ぶか」が落ちる。`oneOf` は枝が1つのときだけ展開する
///   （2つ以上はどの枝かが値を見ないと決まらない）。
#[test]
fn only_the_declared_nested_types_are_expanded() {
    let rows = rows();
    let expanded: Vec<String> = rows
        .iter()
        .filter(|r| r.get("cfn_property").contains('.'))
        .map(|r| r.id())
        .collect();
    assert!(
        !expanded.is_empty(),
        "CloudFrontのDistributionConfigは展開する"
    );
    // `(型を含む文字列, 展開してよい経路)` で名指しする——
    // `_ =>` 相当の緩い条件にしない（新しい展開が黙って通る）
    const ALLOWED: [(&str, &str); 3] = [
        ("CloudFront", "DistributionConfig."),
        ("CloudFront", "CachePolicyConfig."),
        ("Bedrock", "ModelSource."),
    ];
    for id in &expanded {
        assert!(
            ALLOWED
                .iter()
                .any(|(res, path)| id.contains(res) && id.contains(path)),
            "{id}: 展開してよいのは {ALLOWED:?} だけ"
        );
    }
    // TTLが行として立っていること（展開の目的そのもの）
    for ttl in ["MinTTL", "DefaultTTL", "MaxTTL"] {
        assert!(
            rows.iter()
                .any(|r| r.get("cfn_property") == format!("CachePolicyConfig.{ttl}")),
            "CachePolicyConfig.{ttl} が行として立っていない（TTLが親に埋もれている）"
        );
    }
    // 2段以上（`A.B.C`）は作らない
    for r in &rows {
        assert!(
            r.get("cfn_property").matches('.').count() <= 1,
            "{}: 再帰展開はしない（1段まで）",
            r.id()
        );
    }
}

/// ネスト行のフラグは親から継がない（回帰テスト）。
///
/// 親のパスで判定すると、CloudFront の `DistributionConfig` 配下がすべて親の
/// `required|deprecated` を継いで自動除外され、実質的な設定が丸ごと台帳から落ちる。
#[test]
fn nested_rows_do_not_inherit_the_parents_flags() {
    let nested: Vec<_> = rows()
        .into_iter()
        .filter(|r| r.get("cfn_property").contains('.'))
        .collect();
    assert!(!nested.is_empty(), "前提: 展開された行がある");

    let excluded = nested.iter().filter(|r| r.get("state") == "➖").count();
    assert!(
        excluded * 2 < nested.len(),
        "ネスト行の過半が自動除外されているのは親のフラグを継いでいる兆候（{excluded}/{}）",
        nested.len()
    );
    // 親の事実はnoteへ回す（判断の材料としては要るので捨てない）
    assert!(
        nested.iter().any(|r| r.get("note").contains("親=")),
        "親の状態はnoteに記録すること"
    );
}

/// 対象境界が台帳に書かれていること。
///
/// 「含める型」だけでは「全件台帳」を名乗れない——関連型を調べた上で外したのか、
/// 見落としたのかが区別できない。対象外の型と理由が台帳に載っている必要がある。
#[test]
fn the_ledger_records_which_related_types_were_excluded() {
    assert!(
        LEDGER.contains("対象外にした関連型"),
        "対象外リストの節があること"
    );
    // 実際に効く型が対象外として明記されているか（漏れの検知に使った例）
    for t in [
        "AWS::EC2::Volume",
        "AWS::SQS::QueuePolicy",
        "AWS::RDS::DBParameterGroup",
    ] {
        assert!(LEDGER.contains(t), "{t}: 対象外なら理由付きで記録すること");
    }
}

/// 判断が必要な型が対象に入っていること——docs/15 で「持つ」と決めた項目の置き場所
/// （`Lambda::Alias` のプロビジョニング済み並行数・`CloudFront::CachePolicy` の TTL など）は必ず含める。
#[test]
fn resource_types_holding_key_properties_are_in_scope() {
    let resources: BTreeSet<&str> = rows().iter().map(|r| r.get("cfn_resource")).collect();
    for (t, why) in [
        (
            "AWS::Lambda::Alias",
            "プロビジョニング済み並行数はFunctionではなくここ",
        ),
        (
            "AWS::CloudFront::CachePolicy",
            "TTLはDistributionではなくここ",
        ),
        ("AWS::AutoScaling::ScalingPolicy", "スケーリング方針"),
        ("AWS::ElasticLoadBalancingV2::TargetGroup", "ヘルスチェック"),
    ] {
        assert!(
            resources.contains(t),
            "{t} が対象に無い（{why}）——ここが漏れると該当プロパティが台帳から落ちる"
        );
    }
}

/// ➖にするのは「秘密の本文」だけ。
///
/// 識別子・ARN・参照（`KmsKeyId` / `DomainAuthSecretArn` / `MasterUserSecret`）は秘密そのもの
/// ではないので📦にする（保持する・UI ではマスクする・値を解決しない・外部へ送らない）。
/// 迷うものは全部📦になる。
#[test]
fn manual_exclusions_are_only_secret_payloads() {
    // 識別子・参照は保持する側に居ること
    for name in [
        "KmsKeyId",
        "PerformanceInsightsKMSKeyId",
        "AutomaticBackupReplicationKmsKeyId",
        "DomainAuthSecretArn",
        "MasterUserSecret",
        "MasterUsername",
        "ManageMasterUserPassword",
    ] {
        let row = rows()
            .into_iter()
            .find(|r| r.get("service") == "rds" && r.get("cfn_property") == name)
            .unwrap_or_else(|| panic!("{name} が台帳に無い"));
        assert_ne!(
            row.get("state"),
            "➖",
            "{name}: 識別子・参照・フラグは秘密の本文ではないので📦"
        );
    }
    // 秘密の本文は持たない側
    let pw = rows()
        .into_iter()
        .find(|r| r.get("service") == "rds" && r.get("cfn_property") == "MasterUserPassword")
        .expect("MasterUserPassword が台帳に無い");
    assert_eq!(pw.get("state"), "➖", "パスワード本文は持たない");
}

/// 判断済みのサービスに判断待ちが残っていないこと。
/// 「途中まで埋めた」状態でレビューへ回すと、抜けなのか意図的な空欄なのか分からない。
#[test]
fn services_that_have_been_judged_are_complete() {
    // 判断が入っているサービス = 1件でも state が付いている（自動📥以外）
    let rows = rows();
    let mut judged: BTreeSet<&str> = BTreeSet::new();
    for r in &rows {
        // 自動は readOnly だけ（deprecated は自動ではない）
        let auto = r.flags().contains(&"readOnly");
        if !auto && !r.get("state").is_empty() {
            judged.insert(r.get("service"));
        }
    }
    for svc in judged {
        let todo: Vec<String> = rows
            .iter()
            .filter(|r| r.get("service") == svc && r.get("state").is_empty())
            .map(|r| r.id())
            .collect();
        assert!(
            todo.is_empty(),
            "{svc}: 判断に着手済みなのに空欄が残っている（{}件）: {:?}",
            todo.len(),
            &todo[..todo.len().min(5)]
        );
    }
}

/// サービス別の内訳は docs/15 にだけ置くこと（docs/14 に戻ってこないこと）。
///
/// 内訳の照合は `the_design_doc_states_the_same_counts_as_the_ledger`（docs/15）が見る。
/// docs/14 に同じ表が戻ると、照合されない古い数が生まれる——検査ごと消さずに残す。
#[test]
fn the_service_breakdown_lives_only_in_the_design_doc() {
    const DOC: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/14-feature-backlog.md"
    ));
    let rows = rows();
    let in_ledger: BTreeSet<&str> = rows.iter().map(|r| r.get("service")).collect();
    for line in DOC.lines().filter(|l| l.starts_with('|')) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 4 {
            continue;
        }
        // `| <service> | <n> | …` の形＝内訳表が戻ってきた合図
        assert!(
            !(in_ledger.contains(cells[1]) && cells[2].parse::<usize>().is_ok()),
            "docs/14 にサービス別の内訳表が戻っている（{:?}）——\n             内訳の置き場は docs/15 の1箇所だけ。2箇所に置くと片方が古くなる。\n             どうしても docs/14 に置くなら、台帳と突き合わせる検査もここへ戻すこと",
            cells[1]
        );
    }
}

/// 現在地の記述が台帳と食い違わないこと。
///
/// 見出しの内訳とは別に、目次・進捗欄・対応リソース表といった「現在地を語る箇所」も見る。
/// 履歴として明記した記述は別。見るのは総行数と判断の完了状態という、数え方が1つの事実だけ。
#[test]
fn the_docs_do_not_state_a_stale_total_or_progress() {
    // 開発計画（公開しない文書）は外した——公開側に無いので埋め込めない（2026-12-23・GitHub 公開の準備）
    const DOCS: [(&str, &str); 4] = [
        (
            "docs/14",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/14-feature-backlog.md"
            )),
        ),
        (
            "docs/15",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/15-property-ledger.md"
            )),
        ),
        (
            "docs/16",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/16-resource-model.md"
            )),
        ),
        (
            "docs/17",
            include_str!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../docs/history/17-roundtrip-contract.md"
            )),
        ),
    ];
    let rows = rows();
    let total = rows.len();
    let pending = rows.iter().filter(|r| r.get("state").is_empty()).count();
    assert_eq!(pending, 0, "台帳に判断待ちが残っている（A未完了）");

    // 総行数を語っている箇所は、実数と一致していなければならない。
    // 「N行 / 19リソース型」という言い回しを拾う
    let re_marker = "行 / 19リソース型";
    for (name, text) in DOCS {
        for line in text.lines() {
            let Some(pos) = line.find(re_marker) else {
                continue;
            };
            let head: String = line[..pos]
                .chars()
                .rev()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            let stated: usize = head.chars().rev().collect::<String>().parse().unwrap_or(0);
            // 履歴として明記してある行は除く
            if line.contains("当時") || line.contains("履歴") {
                continue;
            }
            assert_eq!(
                stated, total,
                "{name}: 総行数が古い（{stated} と書いてあるが実際は {total}）: {line}"
            );
        }
    }

    // 「残り5サービス」「判断待ち」を現在形で書いていないこと
    for (name, text) in DOCS {
        for stale in ["残り5サービス", "残り114行", "は判断待ち）"] {
            assert!(
                !text.contains(stale),
                "{name}: 旧い現在地 {stale:?} が残っている（A は完了済み）"
            );
        }
    }
}

#[test]
fn the_design_doc_states_the_same_counts_as_the_ledger() {
    const DOC: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/15-property-ledger.md"
    ));
    let rows = rows();
    // 見出しが内訳の唯一の置き場（`### <service> — <n>行（✅a / 📦b / 📥c / ➖d）`）。
    // 「文書のどこかに数字があればOK」だと、古い数字が別の場所に残っていても通る。
    let mut documented: BTreeMap<String, (usize, usize, usize, usize, usize)> = BTreeMap::new();
    // 「サービス別の判断」節の中だけを見る。文書全体の `###` を拾うと、
    // 設計節の小見出し（`### バースト型（t3）は…`）まで解析対象になって落ちる
    let section = DOC
        .split_once("## サービス別の判断")
        .map(|(_, rest)| rest)
        .unwrap_or(DOC);
    let section = section
        .split_once("\n## ")
        .map(|(head, _)| head)
        .unwrap_or(section);
    for line in section.lines().filter(|l| l.starts_with("### ")) {
        let Some((svc, rest)) = line.trim_start_matches("### ").split_once(" — ") else {
            continue;
        };
        let nums: Vec<usize> = rest
            .split(|c: char| !c.is_ascii_digit())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse().ok())
            .collect();
        assert_eq!(
            nums.len(),
            5,
            "{svc}: 見出しは `<n>行（✅a / 📦b / 📥c / ➖d）` の形にすること（実際: {line}）"
        );
        documented.insert(
            svc.to_string(),
            (nums[0], nums[1], nums[2], nums[3], nums[4]),
        );
    }
    assert!(!documented.is_empty(), "サービス別の見出しが1つも無い");

    // 台帳に在るサービスは、全部この節に見出しを持つこと——「書いてあることが正しいか」
    // だけを見ると、サービスが丸ごと欠けていても緑で通る（書き忘れを捕まえない）。
    let in_ledger: BTreeSet<String> = rows.iter().map(|r| r.get("service").to_string()).collect();
    let missing: Vec<&String> = in_ledger
        .iter()
        .filter(|svc| !documented.contains_key(*svc))
        .collect();
    assert!(
        missing.is_empty(),
        "台帳に在るのに docs/15「サービス別の判断」に節が無い: {missing:?}\n\
         ⚠️ 節を書かないと、そのサービスは**内訳を1件も照合されない**"
    );
    // 逆も見る——台帳から消えたサービスの節が残っていると、「まだ在る」と読めるうえに
    // 下の照合が0件で通る
    let stale: Vec<&String> = documented
        .keys()
        .filter(|svc| !in_ledger.contains(*svc))
        .collect();
    assert!(
        stale.is_empty(),
        "台帳に無いサービスの節が残っている: {stale:?}"
    );

    for (svc, (total, ok, keep, import_only, drop)) in &documented {
        let mine: Vec<&Row> = rows.iter().filter(|r| r.get("service") == svc).collect();
        let count = |state: &str| mine.iter().filter(|r| r.get("state") == state).count();
        assert_eq!(mine.len(), *total, "{svc}: 見出しの行数が台帳と違う");
        assert_eq!(count("✅"), *ok, "{svc}: 見出しの✅の数が台帳と違う");
        assert_eq!(count("📦"), *keep, "{svc}: 見出しの📦の数が台帳と違う");
        assert_eq!(
            count("📥"),
            *import_only,
            "{svc}: 見出しの📥の数が台帳と違う"
        );
        assert_eq!(count("➖"), *drop, "{svc}: 見出しの➖の数が台帳と違う");
        // 内訳の合計が行数と合うこと（どれかの状態が抜けても気付けるように）
        assert_eq!(
            ok + keep + import_only + drop,
            *total,
            "{svc}: 内訳の合計が行数と合わない（判断待ちが残っているか、状態が増えた）"
        );
    }
}

/// 手動➖は全サービス通して秘密の本文だけであること。
/// サービスが増えても基準が緩まないよう、台帳全体で確認する。
#[test]
fn across_all_services_only_secret_payloads_are_excluded_by_hand() {
    let manual: Vec<String> = rows()
        .into_iter()
        .filter(|r| {
            // 「出力値」は📥、「非推奨」は➖の理由にならないので、除外は要らない
            r.get("state") == "➖"
        })
        .map(|r| r.id())
        .collect();
    for id in &manual {
        // 名前を並べるのは「秘密の本文」だけ——増やすときは、
        // それが「本文」であって「参照」でないことを確かめてから足す。
        // `KmsKeyId` は鍵の参照なので📦、`AuthToken` は Redis AUTH の本文なので➖
        assert!(
            id.ends_with("MasterUserPassword")
                || id.ends_with("TdeCredentialPassword")
                // ElastiCache（docs/46 段2）
                || id.ends_with("AuthToken"),
            "{id}: ➖は秘密の本文だけのはず（識別子・参照は📦・出力値は📥）"
        );
    }
}

/// docs/15 に列挙した✅の例が、台帳の✅と食い違わないこと。
///
/// 見出しの数とは別に、本文の列挙も古くなりうる。バッククォートで囲まれたプロパティ名を拾い、
/// ✅の例として書かれているのに台帳では✅でないものを検出する。
#[test]
fn the_design_doc_does_not_list_a_property_as_modelled_when_it_is_not() {
    const DOC: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/15-property-ledger.md"
    ));
    // 台帳での状態を引く（同名が複数サービスに在りうるので「どこかで✅」を許す）
    let rows = rows();
    let modelled: BTreeSet<&str> = rows
        .iter()
        .filter(|r| r.get("state") == "✅")
        .map(|r| r.get("cfn_property"))
        .collect();
    let known: BTreeSet<&str> = rows.iter().map(|r| r.get("cfn_property")).collect();

    // 「✅ モデル化」で始まる表の行だけを見る
    for line in DOC.lines().filter(|l| l.starts_with("| ✅ モデル化")) {
        for token in line.split('`').skip(1).step_by(2) {
            // `Domain*` のようなワイルドカードや説明語は台帳に無いので飛ばす
            if !known.contains(token) {
                continue;
            }
            assert!(
                modelled.contains(token),
                "docs/15 が {token} を✅の例に挙げているが、台帳では✅ではない"
            );
        }
    }
}

/// 判断ソース（`tools/judgements/`）と台帳TSVが一致していること。
///
/// 台帳には段が2つある: 判断 → TSV → Rust。`python3 tools/property_defs.py --check` が
/// 見るのは後ろの段だけなので、判断を直して TSV を再生成し忘れると緑のまま通る
/// （docs/15 の「台帳の正本も同じコミットで直す」規約を番人で守る）。
///
/// このテストだけ外部プロセスを起こす——判断ソースは Python のコードで Rust からは読めず、
/// パーサを書き起こすと「判断の読み方」が2つになってまたずれる。照合は
/// `tools/judgement_check.py` に置き、キーの解決は生成器と同じ `judgements::key_for` を呼ぶ。
/// `python3` が起動できないときも落とす（黙ってスキップすると番人が消えたのと同じ）。
#[test]
fn the_ledger_matches_the_judgement_sources() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリのルートを解決できない");
    let out = std::process::Command::new("python3")
        .arg(repo.join("tools/judgement_check.py"))
        .arg(repo.join("assets/property-ledger.tsv"))
        .output()
        .expect(
            "python3 を起動できない——判断ソースは tools/judgements/ のPythonコードで、\
             これが走らないと「判断とTSVがずれていない」ことを誰も確かめていない",
        );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    print!("{stdout}");
    assert!(
        out.status.success(),
        "判断ソース（tools/judgements/）と assets/property-ledger.tsv がずれている。\n\
         **判断が正本**なので、TSVを手で直さず再生成すること:\n\
         \x20  python3 tools/property_ledger.py <schema_dir> assets/property-ledger.tsv\n\
         \x20  python3 tools/property_defs.py assets/property-ledger.tsv crates/iac_core/src/ledger_generated.rs\n\
         --- judgement_check.py ({}) ---\n{stdout}{stderr}",
        out.status
    );
}

/// 番人自身の照合規則が緩んでいないこと。
///
/// 上のテストは番人を緩めても緑のまま通る（部分一致にする・「ちょうど1行」を「1行以上」に
/// する等はデータ側から見えない）。`tools/test_judgement_check.py` が壊れた入力を与えて
/// 落とすことを確かめる。ここから走らせるのは、手で走らせる検査は走らなくなるため。
#[test]
fn the_judgement_check_still_rejects_what_it_should() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリのルートを解決できない");
    let out = std::process::Command::new("python3")
        .arg(repo.join("tools/test_judgement_check.py"))
        .output()
        .expect("python3 を起動できない——番人の照合規則を誰も確かめていない状態になる");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    print!("{stdout}");
    assert!(
        out.status.success(),
        "tools/judgement_check.py の照合規則が緩んでいる（{}）\n{stdout}{stderr}",
        out.status
    );
}

/// 進捗が見えること。判断待ちの行数を出しておくと、
/// a0がどこまで進んだかがテスト出力から分かる（失敗はさせない）。
#[test]
fn report_how_many_rows_still_need_a_judgement() {
    let rows = rows();
    let todo = rows.iter().filter(|r| r.get("state").is_empty()).count();
    println!(
        "台帳: 全{}行 / 判断済み {} / 判断待ち {}",
        rows.len(),
        rows.len() - todo,
        todo
    );
    assert!(todo <= rows.len());
}

/// docs/22 §2 の「現在」列が台帳と一致すること（§3.1 の「台帳から機械的に埋める」規約を番人で守る）。
///
/// ずれ方は3通り（分類だけ直す／台帳だけ直す／両方直したが表の値が古い）。ここが見るのは3つ目。
///
/// 拾うのは `| \`Function.Timeout\` | 📦🔨 |` の形。
/// `Alias/Version.Xxx` と書いた行は両方のリソース型を突き合わせる。
#[test]
fn the_lambda_inventory_shows_the_current_ledger_values() {
    const DOC: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/history/22-lambda-effects-inventory.md"
    ));
    let rows = rows();
    // `Function.MemorySize` のようなキーで引けるようにする
    let mut by_key: BTreeMap<String, String> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.get("service") == "lambda") {
        let short = r.get("cfn_resource").rsplit("::").next().unwrap_or("");
        by_key.insert(
            format!("{short}.{}", r.get("cfn_property")),
            format!("{}{}", r.get("state"), r.get("sim_effect")),
        );
    }
    assert!(!by_key.is_empty(), "台帳に lambda の行が無い");

    // §2 だけを見る——§3 は履歴（修正前→修正後）なので現値ではない
    let start = DOC.find("## 2. 分類").expect("§2 が無い");
    let end = DOC.find("## 3. 見つかった").expect("§3 が無い");
    let section = &DOC[start..end];

    let mut checked = 0usize;
    for line in section.lines().filter(|l| l.starts_with("| `")) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 3 {
            continue;
        }
        let key = cells[1].trim_matches('`');
        let shown = cells[2];
        // 台帳の値だけを拾う（説明の行は飛ばす）
        if !shown.chars().all(|c| "✅📦📥➖🔨・".contains(c)) || shown.is_empty() {
            continue;
        }
        let want = if let Some(base) = key.strip_prefix("Alias/Version.") {
            let mut both: BTreeSet<String> = BTreeSet::new();
            for res in ["Alias", "Version"] {
                let k = format!("{res}.{base}");
                both.insert(
                    by_key
                        .get(&k)
                        .unwrap_or_else(|| panic!("台帳に {k} が無い"))
                        .clone(),
                );
            }
            both.into_iter().collect::<Vec<_>>().join("・")
        } else {
            by_key
                .get(key)
                .unwrap_or_else(|| panic!("docs/22 §2 の {key} が台帳に無い"))
                .clone()
        };
        assert_eq!(
            shown, want,
            "docs/22 §2 の {key} が古い（表: {shown} / 台帳: {want}）——\n             §3.1 のとおり台帳から埋め直すこと"
        );
        checked += 1;
    }
    // 行が消えても通るのを防ぐ——`>=` だと数行減っても気付けない。いまの表の行数を固定する
    // （項目を増減したらこの数も一緒に直す）
    const EXPECTED_ROWS: usize = 25;
    assert_eq!(
        checked, EXPECTED_ROWS,
        "§2 の表行が {checked}行（期待 {EXPECTED_ROWS}行）——\n         項目を増減したなら、この期待値も同じコミットで直すこと"
    );
}
