//! OCR 引擎对外接口：对齐 Python 版 ocr_engine 的 detect / recognize 语义。
//! 表格抽取只经这两个入口拿文本块，检测与识别都在进程内完成，不依赖外部解释器。

use image::imageops::FilterType;
use image::RgbImage;

use super::detect::{self, DetConfig, DetBox};
use super::engine::{engine, Engine, EngineResult};
use super::geometry::Point;
use super::numeric::round_half_even;
use super::recognize::{self, RecConfig};
use super::types::Block;

/// 检测的最小高度：低于它就不跑检测，整图当一块（对齐 rapidocr 的 min_height）。
const MIN_DETECT_HEIGHT: u32 = 30;

/// 检测的最大宽高比：超过它就不跑检测，整图当一块（对齐 width_height_ratio）。
const MAX_DETECT_RATIO: f64 = 8.0;

/// 按倍率重采样图片（对齐 PIL 的 LANCZOS）。
///
/// 参数：image 为源图；scale 为放大倍率（1.0 表示原样）；返回重采样后的图。
pub fn resize_lanczos(image: &RgbImage, scale: f64) -> RgbImage {
    if (scale - 1.0).abs() < 1e-6 {
        return image.clone();
    }
    let width = ((image.width() as f64 * scale).round() as i64).max(1) as u32;
    let height = ((image.height() as f64 * scale).round() as i64).max(1) as u32;
    image::imageops::resize(image, width, height, FilterType::Lanczos3)
}

/// 检测整图文字块，返回原图坐标的文本块。
///
/// 参数：image 为源图；scale 为放大倍率；origin 为该图在整页里的左上角原点。
pub fn detect_blocks(
    image: &RgbImage,
    scale: f64,
    origin: (i32, i32),
) -> EngineResult<Vec<Block>> {
    let engine = engine()?;
    let big = resize_lanczos(image, scale);
    let boxes = detect_boxes(&engine, &big)?;
    let crops = crop_all(&big, &boxes);
    let config = RecConfig::default();
    let oriented = recognize::orient(&engine, &crops, &config)?;
    let texts = recognize::recognize_images(&engine, &oriented, &config)?;
    let mut blocks = Vec::new();
    for (index, box_points) in boxes.iter().enumerate() {
        let Some(result) = texts.get(index) else {
            continue;
        };
        let text = result.text.trim();
        if text.is_empty() || result.score < config.text_score {
            continue;
        }
        blocks.push(to_block(
            &box_points.points,
            text.to_owned(),
            result.score,
            scale,
            origin,
        ));
    }
    Ok(blocks)
}

/// 检测出文本框（整图过小或过扁时直接返回整图一块）。
///
/// 参数：engine 为引擎单例；image 为待检测图；返回框列表。
fn detect_boxes(engine: &Engine, image: &RgbImage) -> EngineResult<Vec<DetBox>> {
    let (width, height) = (image.width(), image.height());
    let too_flat = width as f64 / height as f64 > MAX_DETECT_RATIO;
    if height <= MIN_DETECT_HEIGHT || too_flat {
        return Ok(vec![DetBox {
            points: [
                Point::new(0.0, 0.0),
                Point::new(width as f32, 0.0),
                Point::new(width as f32, height as f32),
                Point::new(0.0, height as f32),
            ],
            score: 1.0,
            pre: [
                Point::new(0.0, 0.0),
                Point::new(width as f32, 0.0),
                Point::new(width as f32, height as f32),
                Point::new(0.0, height as f32),
            ],
            expanded: [
                Point::new(0.0, 0.0),
                Point::new(width as f32, 0.0),
                Point::new(width as f32, height as f32),
                Point::new(0.0, height as f32),
            ],
        }]);
    }
    Ok(detect::detect(engine, image, &DetConfig::default())?.boxes)
}

/// 按框裁剪文字行（裁不出来的框跳过）。
///
/// 参数：image 为源图；boxes 为框列表；返回与 boxes 一一对应的裁剪结果（None 表示跳过）。
fn crop_all(image: &RgbImage, boxes: &[DetBox]) -> Vec<RgbImage> {
    let mut out = Vec::with_capacity(boxes.len());
    for box_points in boxes {
        let crop = recognize::crop_box(image, &box_points.points);
        out.push(crop.unwrap_or_else(|| RgbImage::new(1, 1)));    }
    out
}

/// 把检测框换算成原图坐标的文本块。
///
/// 参数：box_points 为放大图上的四点；text/score 为识别结果；scale 为放大倍率；origin 为原点偏移。
fn to_block(
    box_points: &[Point; 4],
    text: String,
    score: f32,
    scale: f64,
    origin: (i32, i32),
) -> Block {
    let mut xs = Vec::with_capacity(4);
    let mut ys = Vec::with_capacity(4);
    for point in box_points {
        xs.push(point.x as f64 / scale + origin.0 as f64);
        ys.push(point.y as f64 / scale + origin.1 as f64);
    }
    Block {
        text,
        score,
        left: round_half_even(xs.iter().copied().fold(f64::MAX, f64::min)) as i32,
        right: round_half_even(xs.iter().copied().fold(f64::MIN, f64::max)) as i32,
        top: round_half_even(ys.iter().copied().fold(f64::MAX, f64::min)) as i32,
        bottom: round_half_even(ys.iter().copied().fold(f64::MIN, f64::max)) as i32,
    }
}

/// 整图直读识别（补位用：不跑检测，只把整张图喂识别模型）。
///
/// 参数：image 为文字区域图；scale 为放大倍率；返回 (文本, 置信度)。
pub fn recognize_text(image: &RgbImage, scale: f64) -> EngineResult<(String, f32)> {
    let engine = engine()?;
    let big = resize_lanczos(image, scale);
    recognize::recognize_whole(&engine, &big)
}
