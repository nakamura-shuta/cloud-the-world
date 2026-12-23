//! 外観は差し替えられる（公式素材の利用条件の保険）。
//!
//! 公式素材の利用条件は、公開（フリー配布含む）の前に公式素材を自作素材へ差し替えることを条件にし、
//! 「スプライトはサービスidキーの差し替え設計。この設計は必ず維持する」と書いている。
//! 撤去が手作業の探索になると消し忘れが公開に乗るので、その1文を機械で守る。
//!
//! 字で確かめても選び方の壊れは分からないので、どれが選ばれるかを実際に引いて見る。
//! 使うのは試験の中で作ったハンドルだけで、公式素材は要らない。

use bevy::prelude::*;
use game_app::play::rendering::buildings::{SpriteAssets, sprite_handle};
use sim_core::ServiceRef;

/// 名前を並べただけの外観表（画像そのものは要らない）。
///
/// `Handle::default()` ではなく別々のハンドルを配る——同じ物だと、どれが選ばれたか見分けられない。
fn assets(names: &[&str]) -> (SpriteAssets, Vec<Handle<Image>>) {
    let mut map = bevy::platform::collections::HashMap::default();
    let mut handles = Vec::new();
    for name in names {
        let h: Handle<Image> = Handle::Uuid(uuid_for(name), std::marker::PhantomData);
        handles.push(h.clone());
        map.insert((*name).to_string(), h);
    }
    (SpriteAssets(map), handles)
}

/// 名前ごとに違う（が、実行のたびに同じ）id を作る。
fn uuid_for(name: &str) -> bevy::asset::uuid::Uuid {
    let mut bytes = [0u8; 16];
    for (i, b) in name.as_bytes().iter().enumerate() {
        bytes[i % 16] ^= *b;
    }
    // 0 だけは避ける（`Handle::default()` と紛れる）
    bytes[15] |= 1;
    bevy::asset::uuid::Uuid::from_bytes(bytes)
}

/// タイプ専用の外観が在ればそれを選ぶ（`ec2` を丸ごと替えずに `ec2_t3.micro` だけ替えられる）。
#[test]
fn a_variant_specific_look_wins_when_it_exists() {
    let (a, h) = assets(&["ec2", "ec2_t3.micro"]);
    let (common, specific) = (&h[0], &h[1]);
    assert_eq!(
        sprite_handle(&a, &ServiceRef::new("ec2", "t3.micro")),
        Some(specific),
        "⚠️ **タイプ専用が在るのに共通を選んだ**"
    );
    assert_ne!(specific, common, "試験の前提が壊れている（同じハンドル）");
}

/// タイプ専用が無ければ共通へ落ちる（タイプを足すたびに絵を用意しなくてよい）。
#[test]
fn the_common_look_is_used_when_there_is_no_variant_specific_one() {
    let (a, h) = assets(&["ec2"]);
    assert_eq!(
        sprite_handle(&a, &ServiceRef::new("ec2", "t3.large")),
        Some(&h[0]),
        "⚠️ **共通の外観へ落ちなかった**"
    );
}

/// どちらも無ければ「絵が無い」と答え、呼び側が汎用描画へ戻れる。
///
/// 撤去可能性の要——`assets/sprites/` を空にしても遊べるので、公式素材を全部消す操作が
/// コードを触らずに成立する。
#[test]
fn removing_every_image_leaves_the_game_playable() {
    let (empty, _) = assets(&[]);
    for service in [
        "ec2",
        "asg",
        "s3",
        "lambda",
        "alb",
        "rds",
        "sqs",
        "cloudfront",
    ] {
        assert_eq!(
            sprite_handle(&empty, &ServiceRef::new(service, "any")),
            None,
            "⚠️ **絵が1つも無いのにハンドルを返した**（{service}）"
        );
    }
}

/// 他のサービスの絵を代わりに出さない——間違った建物が建つ。
#[test]
fn a_missing_look_never_borrows_another_service() {
    let (a, _) = assets(&["ec2", "s3"]);
    assert_eq!(
        sprite_handle(&a, &ServiceRef::new("rds", "db.t3.micro")),
        None,
        "⚠️ **RDS の絵が無いのに他のサービスの絵を返した**"
    );
}

/// 絵が無いときの道が、本番のコードに在る（公式素材の利用条件 の撤去可能性）。
///
/// `sprite_handle` を呼ぶ場所すべてが `None` を扱う——1箇所でも `unwrap()` すると、
/// 素材を消した瞬間に落ちる。
#[test]
fn every_caller_has_a_way_to_draw_without_an_image() {
    let src = crate_src();
    let mut callers = Vec::new();
    for rel in ["play/rendering/buildings.rs", "play/placement/mod.rs"] {
        let text = std::fs::read_to_string(src.join(rel)).expect(rel);
        // コメントは見ない——説明の中の `unwrap` で落とさない
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for (n, line) in code.lines().enumerate() {
            if !line.contains("sprite_handle(") || line.contains("fn sprite_handle") {
                continue;
            }
            callers.push(format!("{rel}:{}", n + 1));
            assert!(
                !line.contains(".unwrap()") && !line.contains(".expect("),
                "⚠️ **{rel}:{} が絵の存在を前提にしている**——\
                 素材を消した瞬間に落ちる（公式素材の利用条件 の撤去可能性）",
                n + 1
            );
        }
    }
    assert!(
        callers.len() >= 3,
        "⚠️ **呼び側が {} 箇所しか見つからない**——走査が壊れている",
        callers.len()
    );
}

/// UI と盤面が、外観のファイル名を名指ししない（公式素材の利用条件 の差し替え設計）。
///
/// `s3.png` のように書くと、消したときにコードが嘘になる。読み込みは `sprites/` を走査する
/// 1か所（`load_sprite_assets`）だけ。地面タイルはサービスの外観ではないので対象外。
#[test]
fn nothing_points_at_a_service_image_by_name() {
    let services = [
        "alb",
        "ec2",
        "asg",
        "fargate",
        "lambda",
        "sqs",
        "s3",
        "cloudfront",
        "rds",
    ];
    let mut offenders = Vec::new();
    for rel in play_sources() {
        let text = std::fs::read_to_string(crate_src().join(&rel)).expect(&rel);
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for (n, line) in code.lines().enumerate() {
            for s in services {
                if line.contains(&format!("{s}.png")) {
                    offenders.push(format!("{rel}:{} {}", n + 1, line.trim()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "⚠️ **サービスの外観をファイル名で名指ししている**——\
         消したときにコードが嘘になる（公式素材の利用条件 の差し替え設計）:\n  {}",
        offenders.join("\n  ")
    );
}

fn crate_src() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// `play/` 配下すべて（一覧を書き写さない）。
fn play_sources() -> Vec<String> {
    fn walk(dir: &std::path::Path, base: &std::path::Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<std::path::PathBuf> =
            entries.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            if p.is_dir() {
                walk(&p, base, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(
                    p.strip_prefix(base)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
    }
    let mut out = Vec::new();
    walk(&crate_src().join("play"), &crate_src(), &mut out);
    assert!(out.len() > 20, "走査が壊れている: {}", out.len());
    out
}
