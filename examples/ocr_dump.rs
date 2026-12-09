//! OCR 抽样输出工具（换模型 / 换引擎后对拍、排查用）。
//!
//! 用法（先备好运行时与模型，见 MEMOC_ORT_DLL / MEMOC_ORT_MODELS）：
//!   cargo run --release --example ocr_dump -- table  <图片> [profile]
//!   cargo run --release --example ocr_dump -- blocks <图片>
//!   cargo run --release --example ocr_dump -- det    <图片>
//!   cargo run --release --example ocr_dump -- crops  <图片> <裁剪输出目录>
//!
//! 输出：一行 JSON（`<TAG> {json}`），可直接与基线 JSON 逐格对拍。

use cu::computeruse::ocr::detect::{self, DetConfig};
use cu::computeruse::ocr::engine;
use cu::computeruse::ocr::service;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("用法：ocr_dump <table|blocks|det|crops> <图片> [profile|输出目录]");
        std::process::exit(2);
    }
    let mode = args[1].clone();
    let path = args[2].clone();
    let image = match service::open_image(std::path::Path::new(&path)) {
        Ok(image) => image,
        Err(error) => {
            eprintln!("打开图片失败：{error}");
            std::process::exit(1);
        }
    };
    let payload = match mode.as_str() {
        "table" => table_payload(&image, args.get(3).map(String::as_str)),
        "blocks" => blocks_payload(&image),
        "det" => det_payload(&image),
        "crops" => crops_payload(&image, args.get(3).map(String::as_str)),
        other => {
            eprintln!("未知模式：{other}");
            std::process::exit(2);
        }
    };
    println!(
        "{} {}",
        mode.to_uppercase(),
        serde_json::to_string(&payload).expect("序列化失败")
    );
}

/// 表格抽取结果（含 image 尺寸）。
fn table_payload(
    image: &image::RgbImage,
    profile: Option<&str>,
) -> serde_json::Value {
    let result = service::extract_table(image, profile, &[1.0], true).expect("表格抽取失败");
    let mut payload = serde_json::to_value(&result).expect("序列化失败");
    if let Some(object) = payload.as_object_mut() {
        object.insert(
            "image".to_owned(),
            serde_json::json!({"width": image.width(), "height": image.height()}),
        );
    }
    payload
}

/// 全部文本块。
fn blocks_payload(image: &image::RgbImage) -> serde_json::Value {
    let blocks = service::text_blocks(image, 1.0).expect("检测失败");
    let payload: Vec<serde_json::Value> = blocks
        .iter()
        .map(|block| {
            serde_json::json!({
                "text": block.text,
                "score": block.score,
                "left": block.left,
                "right": block.right,
                "top": block.top,
                "bottom": block.bottom,
            })
        })
        .collect();
    serde_json::json!({
        "image": {"width": image.width(), "height": image.height()},
        "count": payload.len(),
        "blocks": payload,
    })
}

/// 检测框（四点 / 膨胀前 / 外扩后）。
fn det_payload(image: &image::RgbImage) -> serde_json::Value {
    let engine = engine::engine().expect("加载引擎失败");
    let result = detect::detect(&engine, image, &DetConfig::default()).expect("检测失败");
    let payload: Vec<serde_json::Value> = result
        .boxes
        .iter()
        .map(|item| {
            serde_json::json!({
                "score": item.score,
                "points": points_of(&item.points),
                "pre": points_of(&item.pre),
                "expanded": points_of(&item.expanded),
            })
        })
        .collect();
    serde_json::json!({ "count": payload.len(), "boxes": payload })
}

/// 检测框裁剪落盘（逐张 PNG）。
fn crops_payload(image: &image::RgbImage, out_dir: Option<&str>) -> serde_json::Value {
    let dir = out_dir.unwrap_or("ocr_crops");
    let engine = engine::engine().expect("加载引擎失败");
    let result = detect::detect(&engine, image, &DetConfig::default()).expect("检测失败");
    std::fs::create_dir_all(dir).expect("建目录失败");
    for (index, item) in result.boxes.iter().enumerate() {
        let crop = cu::computeruse::ocr::recognize::crop_box(image, &item.points).expect("裁剪失败");
        crop.save(format!("{dir}/{index:02}.png")).expect("保存失败");
    }
    serde_json::json!({ "count": result.boxes.len(), "dir": dir })
}

/// 四个角点转 JSON 数组。
fn points_of(points: &[cu::computeruse::ocr::geometry::Point; 4]) -> serde_json::Value {
    serde_json::json!(points
        .iter()
        .map(|point| [point.x, point.y])
        .collect::<Vec<_>>())
}
