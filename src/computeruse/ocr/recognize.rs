//! 识别管线：按框裁剪 → 方向分类 → 识别模型 → CTC 解码。
//! 批处理口径与 rapidocr 一致（按宽高比排序、每批 6 张、批内按最大宽高比补齐）。

use image::RgbImage;
use ort::value::Tensor;

use super::engine::{argmax, decode_ctc, Engine, EngineResult, Recognized};
use super::geometry::{self, Point};
use super::image_ops;

/// 识别超参（对齐 rapidocr 的 Rec/Cls 配置）。
#[derive(Clone, Copy, Debug)]
pub struct RecConfig {
    pub cls_thresh: f32,
    pub batch_num: usize,
    pub text_score: f32,
}

impl Default for RecConfig {
    fn default() -> Self {
        Self {
            cls_thresh: 0.9,
            batch_num: 6,
            text_score: 0.5,
        }
    }
}

/// 方向分类与识别的输入高度。
const INPUT_HEIGHT: u32 = 48;

/// 方向分类的输入宽度。
const CLS_WIDTH: u32 = 192;

/// 按检测框裁剪文字行（透视变换，竖长的图转正）。
///
/// 参数：image 为源图；corners 为框的左上、右上、右下、左下四点；返回裁好的图。
pub fn crop_box(image: &RgbImage, corners: &[Point; 4]) -> Option<RgbImage> {
    let width = distance(corners[0], corners[1]).max(distance(corners[2], corners[3]));
    let height = distance(corners[0], corners[3]).max(distance(corners[1], corners[2]));
    let width = width as i64;
    let height = height as i64;
    if width <= 0 || height <= 0 {
        return None;
    }
    let crop = geometry::warp_perspective(image, corners, width as u32, height as u32);
    if height as f64 / width as f64 >= 1.5 {
        Some(geometry::rotate_90_ccw(&crop))
    } else {
        Some(crop)
    }
}

/// 两点距离。
fn distance(first: Point, second: Point) -> f32 {
    (second.x - first.x).hypot(second.y - first.y)
}

/// 方向分类：把倒置的文字行转正。
///
/// 参数：engine 为引擎单例；crops 为裁剪图；config 为识别超参；返回转正后的图。
pub fn orient(engine: &Engine, crops: &[RgbImage], config: &RecConfig) -> EngineResult<Vec<RgbImage>> {
    let mut out = crops.to_vec();
    if crops.is_empty() {
        return Ok(out);
    }
    let mut order: Vec<usize> = (0..crops.len()).collect();
    order.sort_by(|left, right| ratio_of(&crops[*left]).partial_cmp(&ratio_of(&crops[*right])).unwrap_or(std::cmp::Ordering::Equal));
    for chunk in order.chunks(config.batch_num.max(1)) {
        let mut data = Vec::new();
        for index in chunk {
            data.extend(cls_data(&crops[*index]));
        }
        let shape = vec![chunk.len() as i64, 3, INPUT_HEIGHT as i64, CLS_WIDTH as i64];
        let tensor = Tensor::from_array((shape, data))
            .map_err(|error| format!("[ocr_ort_infer] 方向输入构造失败：{error}"))?;
        let labels = engine.classify_angle(tensor)?;
        for (slot, index) in chunk.iter().enumerate() {
            let Some(&(label, score)) = labels.get(slot) else {
                continue;
            };
            if label == 1 && score > config.cls_thresh {
                out[*index] = geometry::rotate_180(&crops[*index]);
            }
        }
    }
    Ok(out)
}

/// 图的宽高比。
fn ratio_of(image: &RgbImage) -> f64 {
    image.width() as f64 / image.height() as f64
}

/// 方向分类的输入数据（3×48×192，右侧补零）。
///
/// 参数：crop 为裁剪图；返回按 CHW 排布的浮点数据。
fn cls_data(crop: &RgbImage) -> Vec<f32> {
    let ratio = ratio_of(crop);
    let wanted = (INPUT_HEIGHT as f64 * ratio).ceil();
    let resized_width = if wanted > CLS_WIDTH as f64 {
        CLS_WIDTH
    } else {
        wanted as u32
    };
    let resized = image_ops::resize_bilinear(crop, resized_width, INPUT_HEIGHT);
    normalized_plane(&resized, CLS_WIDTH)
}

/// 把图转成归一化的 CHW 平面数据（右侧补零）。
///
/// 参数：image 为源图；width 为目标宽度；返回按 CHW 排布的浮点数据。
fn normalized_plane(image: &RgbImage, width: u32) -> Vec<f32> {
    let plane = (INPUT_HEIGHT as usize) * (width as usize);
    let raw = image.as_raw();
    let source_width = image.width() as usize;
    let mut out = vec![0f32; plane * 3];
    for channel in 0..3 {
        for y in 0..INPUT_HEIGHT as usize {
            for x in 0..source_width.min(width as usize) {
                let value = raw[(y * source_width + x) * 3 + channel] as f32 / 255.0;
                out[channel * plane + y * width as usize + x] = (value - 0.5) / 0.5;
            }
        }
    }
    out
}

/// 识别一批文字图（每张图一条结果）。
///
/// 参数：engine 为引擎单例；images 为已转正的文字图；config 为识别超参；返回每张图的文本与置信度。
pub fn recognize_images(
    engine: &Engine,
    images: &[RgbImage],
    config: &RecConfig,
) -> EngineResult<Vec<Recognized>> {
    let mut results = vec![Recognized {
        text: String::new(),
        score: 0.0,
    }; images.len()];
    if images.is_empty() {
        return Ok(results);
    }
    let mut order: Vec<usize> = (0..images.len()).collect();
    order.sort_by(|left, right| ratio_of(&images[*left]).partial_cmp(&ratio_of(&images[*right])).unwrap_or(std::cmp::Ordering::Equal));
    for chunk in order.chunks(config.batch_num.max(1)) {
        let max_ratio = chunk
            .iter()
            .map(|index| ratio_of(&images[*index]))
            .fold(0.0f64, f64::max);
        let batch_width = (INPUT_HEIGHT as f64 * max_ratio) as u32;
        let mut data = Vec::new();
        for index in chunk {
            data.extend(rec_data(&images[*index], batch_width));
        }
        let shape = vec![chunk.len() as i64, 3, INPUT_HEIGHT as i64, batch_width as i64];
        let tensor = Tensor::from_array((shape, data))
            .map_err(|error| format!("[ocr_ort_infer] 识别输入构造失败：{error}"))?;
        let (steps, classes, data) = engine.recognize_raw(tensor)?;
        for (slot, index) in chunk.iter().enumerate() {
            let base = slot * steps * classes;
            let mut indices = Vec::with_capacity(steps);
            let mut scores = Vec::with_capacity(steps);
            for step in 0..steps {
                let row = &data[base + step * classes..base + (step + 1) * classes];
                let (label, score) = argmax(row);
                indices.push(label);
                scores.push(score);
            }
            results[*index] = decode_ctc(&indices, &scores, engine.characters());
        }
    }
    Ok(results)
}

/// 识别模型的输入数据（3×48×W，右侧补零）。
///
/// 参数：image 为文字图；batch_width 为该批的目标宽度；返回按 CHW 排布的浮点数据。
fn rec_data(image: &RgbImage, batch_width: u32) -> Vec<f32> {
    let ratio = ratio_of(image);
    let wanted = (INPUT_HEIGHT as f64 * ratio).ceil();
    let resized_width = if wanted > batch_width as f64 {
        batch_width
    } else {
        wanted as u32
    };
    let resized = image_ops::resize_bilinear(image, resized_width, INPUT_HEIGHT);
    normalized_plane(&resized, batch_width)
}

/// 整图直读识别（补位用：不跑检测，也不做方向校正，只把整张图喂识别模型）。
///
/// 参数：engine 为引擎单例；image 为文字区域图；返回 (文本, 置信度)。
pub fn recognize_whole(engine: &Engine, image: &RgbImage) -> EngineResult<(String, f32)> {
    let config = RecConfig::default();
    let results = recognize_images(engine, std::slice::from_ref(image), &config)?;
    let Some(result) = results.first() else {
        return Ok((String::new(), 0.0));
    };
    Ok((result.text.trim().to_owned(), result.score))
}
