//! AI生成画像（assets/sprites/raw/）をゲーム用スプライトへ変換するツール。
//! マゼンタ背景のキー抜き → 内容トリム → ニアレストネイバー縮小 → 規定キャンバスへ配置。
//! 使い方: `cargo run -p sprite_prep`（raw/ にあるファイルだけを処理する）

use image::{Rgba, RgbaImage, imageops};
use std::path::Path;

/// (ファイル名, 出力W, 出力H, 種別)
const SPECS: &[(&str, u32, u32, Kind)] = &[
    ("tile_light", 64, 32, Kind::Tile),
    ("tile_dark", 64, 32, Kind::Tile),
    ("alb", 64, 48, Kind::Building),
    ("ec2", 64, 96, Kind::Building),
    ("rds", 64, 80, Kind::Building),
    ("s3", 64, 64, Kind::Building),
    ("cloudfront", 64, 48, Kind::Building),
    ("sqs", 64, 32, Kind::Building),
    ("lambda", 48, 48, Kind::Building),
    ("asg", 64, 96, Kind::Building),
    ("fargate", 64, 72, Kind::Building),
    ("construction", 64, 96, Kind::Building),
    ("dot_person", 16, 16, Kind::Dot),
    ("dot_car", 16, 16, Kind::Dot),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// 正方形テクスチャ→菱形マスク
    Tile,
    /// キー抜き→トリム→底辺中央合わせ
    Building,
    /// キー抜き→トリム→中央合わせ
    Dot,
}

fn main() {
    let raw_dir = Path::new("assets/sprites/raw");
    let out_dir = Path::new("assets/sprites");
    let mut processed = 0;
    for (name, w, h, kind) in SPECS {
        let src = raw_dir.join(format!("{name}.png"));
        if !src.exists() {
            continue;
        }
        let img = match image::open(&src) {
            Ok(i) => i.to_rgba8(),
            Err(e) => {
                eprintln!("SKIP {name}: 読み込み失敗 {e}");
                continue;
            }
        };
        let out = match kind {
            Kind::Tile => process_tile(&img, *w, *h),
            Kind::Building => process_object(&img, *w, *h, true),
            Kind::Dot => process_object(&img, *w, *h, false),
        };
        let dst = out_dir.join(format!("{name}.png"));
        out.save(&dst).expect("save png");
        println!(
            "OK {name}: {}x{} -> {}x{} ({})",
            img.width(),
            img.height(),
            w,
            h,
            dst.display()
        );
        processed += 1;
    }
    // 追加規約: "<service>_<variant>.png"（例: ec2_t3.small.png）はそのサービスの寸法で変換する
    // （バリアント専用外観。ゲーム側は専用画像があれば共通画像より優先して使う）
    let variant_dims: &[(&str, u32, u32)] = &[("alb_", 64, 48), ("ec2_", 64, 96), ("rds_", 64, 80)];
    if let Ok(entries) = std::fs::read_dir(raw_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("png") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if SPECS.iter().any(|(n, ..)| *n == stem) {
                continue;
            }
            let Some((_, w, h)) = variant_dims.iter().find(|(p, ..)| stem.starts_with(p)) else {
                continue;
            };
            let Ok(img) = image::open(&path).map(|i| i.to_rgba8()) else {
                eprintln!("SKIP {stem}: 読み込み失敗");
                continue;
            };
            let out = process_object(&img, *w, *h, true);
            let dst = out_dir.join(format!("{stem}.png"));
            out.save(&dst).expect("save png");
            println!("OK {stem} (variant): -> {}x{} ({})", w, h, dst.display());
            processed += 1;
        }
    }
    if processed == 0 {
        println!(
            "assets/sprites/raw/ に処理対象がありません（README.mdのファイル名で配置してください）"
        );
    }
}

/// マゼンタ(#FF00FF近傍)を透過にする。
fn key_magenta(img: &mut RgbaImage) {
    for p in img.pixels_mut() {
        let [r, g, b, _] = p.0;
        let magenta_like =
            r >= 160 && b >= 160 && (r as i16 - g as i16) > 70 && (b as i16 - g as i16) > 70;
        if magenta_like {
            *p = Rgba([0, 0, 0, 0]);
        }
    }
}

/// 不透明ピクセルの外接矩形。
fn content_bbox(img: &RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (u32::MAX, u32::MAX, 0u32, 0u32);
    for (x, y, p) in img.enumerate_pixels() {
        if p.0[3] > 8 {
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    (min_x != u32::MAX).then_some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

fn process_object(src: &RgbaImage, out_w: u32, out_h: u32, bottom_align: bool) -> RgbaImage {
    let mut img = src.clone();
    key_magenta(&mut img);
    let (bx, by, bw, bh) = content_bbox(&img).unwrap_or((0, 0, img.width(), img.height()));
    let cropped = imageops::crop_imm(&img, bx, by, bw, bh).to_image();
    // アスペクト維持で出力枠に収める（ドット絵の輪郭維持のためニアレストネイバー）
    let scale = (out_w as f64 / bw as f64).min(out_h as f64 / bh as f64);
    let (sw, sh) = (
        ((bw as f64 * scale).round() as u32).max(1),
        ((bh as f64 * scale).round() as u32).max(1),
    );
    let resized = imageops::resize(&cropped, sw, sh, imageops::FilterType::Nearest);
    let mut canvas = RgbaImage::from_pixel(out_w, out_h, Rgba([0, 0, 0, 0]));
    let x = (out_w - sw) / 2;
    let y = if bottom_align {
        out_h - sh
    } else {
        (out_h - sh) / 2
    };
    imageops::overlay(&mut canvas, &resized, x as i64, y as i64);
    canvas
}

/// 正方形テクスチャを2:1菱形タイルにする。
fn process_tile(src: &RgbaImage, out_w: u32, out_h: u32) -> RgbaImage {
    let resized = imageops::resize(src, out_w, out_h, imageops::FilterType::Nearest);
    let mut canvas = RgbaImage::from_pixel(out_w, out_h, Rgba([0, 0, 0, 0]));
    for (x, y, p) in resized.enumerate_pixels() {
        let dx = (x as f32 + 0.5) / (out_w as f32 / 2.0) - 1.0;
        let dy = (y as f32 + 0.5) / (out_h as f32 / 2.0) - 1.0;
        if dx.abs() + dy.abs() <= 1.0 {
            canvas.put_pixel(x, y, *p);
        }
    }
    canvas
}
