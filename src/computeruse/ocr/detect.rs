//! 检测管线：缩放预处理 → DB 后处理 → 文本框。
//! 参数口径对齐 rapidocr 的 Det 配置（thresh 0.3 / box_thresh 0.5 / unclip 1.6 / 膨胀开）。

use image::RgbImage;
use ort::value::Tensor;

use super::engine::{Engine, EngineResult};
use super::geometry::{self, Point};
use super::image_ops;
use super::numeric::{round_half_even, truncate};

/// 检测超参（对齐 rapidocr 的 Det 配置）。
#[derive(Clone, Copy, Debug)]
pub struct DetConfig {
    pub limit_side_len: u32,
    pub limit_type_max: bool,
    pub thresh: f32,
    pub box_thresh: f32,
    pub max_candidates: usize,
    pub unclip_ratio: f32,
    pub use_dilation: bool,
}

impl Default for DetConfig {
    fn default() -> Self {
        Self {
            limit_side_len: 736,
            limit_type_max: false,
            thresh: 0.3,
            box_thresh: 0.5,
            max_candidates: 1000,
            unclip_ratio: 1.6,
            use_dilation: true,
        }
    }
}

/// 一个检测框（原图坐标，四角 + 置信度）。
#[derive(Clone, Copy, Debug)]
pub struct DetBox {
    pub points: [Point; 4],
    pub score: f32,
    /// 反裁剪前的最小外接矩形（缩放图坐标），用于排查框位置差异。
    pub pre: [Point; 4],
    /// 反裁剪后的外扩矩形（缩放图坐标），用于排查框位置差异。
    pub expanded: [Point; 4],
}

/// 检测模型的一次结果：文本框与其对应文本。
pub struct DetResult {
    pub boxes: Vec<DetBox>,
}

/// 把源图缩放到检测模型要求的尺寸（短边不小于 limit_side_len，长宽取 32 的倍数）。
///
/// 参数：image 为源图；config 为检测超参；返回 (缩放后的图, 宽, 高)。
pub fn resize_for_det(image: &RgbImage, config: &DetConfig) -> (RgbImage, u32, u32) {
    let width = image.width() as f64;
    let height = image.height() as f64;
    let limit = config.limit_side_len as f64;
    let ratio = if config.limit_type_max {
        if width.max(height) > limit {
            if height > width {
                limit / height
            } else {
                limit / width
            }
        } else {
            1.0
        }
    } else if width.min(height) < limit {
        if height < width {
            limit / height
        } else {
            limit / width
        }
    } else {
        1.0
    };
    let new_width = round_to_32(truncate(width * ratio));
    let new_height = round_to_32(truncate(height * ratio));
    let resized = image_ops::resize_bilinear(image, new_width as u32, new_height as u32);
    (resized, new_width as u32, new_height as u32)
}

/// 取 32 的倍数（对齐 int(round(x / 32) * 32)）。
fn round_to_32(value: i64) -> i64 {
    let scaled = round_half_even(value as f64 / 32.0) * 32.0;
    (scaled as i64).max(32)
}

/// 把 RGB 图转成检测模型的输入张量数据（1×3×H×W，已归一化）。
///
/// 参数：image 为 RGB 图；返回按 CHW 排布的浮点数据。
pub fn to_tensor_data(image: &RgbImage) -> Vec<f32> {
    const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
    const STD: [f32; 3] = [0.229, 0.224, 0.225];
    let (width, height) = (image.width() as usize, image.height() as usize);
    let plane = width * height;
    let raw = image.as_raw();
    let mut out = vec![0f32; plane * 3];
    for index in 0..plane {
        for channel in 0..3 {
            let value = raw[index * 3 + channel] as f32 / 255.0;
            out[channel * plane + index] = (value - MEAN[channel]) / STD[channel];
        }
    }
    out
}

/// 跑一次检测，返回原图坐标下的文本框。
///
/// 参数：engine 为引擎单例；image 为 RGB 源图；config 为检测超参。
pub fn detect(engine: &Engine, image: &RgbImage, config: &DetConfig) -> EngineResult<DetResult> {
    let (resized, width, height) = resize_for_det(image, config);
    let data = to_tensor_data(&resized);
    let tensor = Tensor::from_array((vec![1i64, 3, height as i64, width as i64], data))
        .map_err(|error| format!("[ocr_ort_infer] 检测输入构造失败：{error}"))?;
    let prob = engine.detect_prob(tensor)?;
    let boxes = postprocess(
        &prob,
        width as usize,
        height as usize,
        image.width(),
        image.height(),
        config,
    );
    Ok(DetResult { boxes })
}

/// DB 后处理：二值化 → 膨胀 → 连通域 → 最小外接矩形 → 打分 → 反裁剪 → 映射回原图。
///
/// 参数：prob 为概率图；width/height 为其尺寸；src_width/src_height 为原图尺寸；config 为检测超参。
pub fn postprocess(
    prob: &[f32],
    width: usize,
    height: usize,
    src_width: u32,
    src_height: u32,
    config: &DetConfig,
) -> Vec<DetBox> {
    let mut mask: Vec<bool> = prob.iter().map(|value| *value > config.thresh).collect();
    if config.use_dilation {
        mask = geometry::dilate_2x2(&mask, width, height);
    }
    let components = image_ops::connected_components(&mask, width, height);
    let mut boxes = Vec::new();
    for component in components.iter().take(config.max_candidates) {
        let points: Vec<Point> = component
            .iter()
            .map(|(x, y)| Point::new(*x as f32, *y as f32))
            .collect();
        let Some(rect) = geometry::min_area_rect(&points) else {
            continue;
        };
        if rect.short_side() < 3.0 {
            continue;
        }
        let corners = geometry::order_clockwise(&rect.corners);
        let score = geometry::polygon_mean(prob, width, height, &corners);
        if config.box_thresh > score {
            continue;
        }
        let pre = corners;
        let Some(expanded) = unclip(&corners, config.unclip_ratio) else {
            continue;
        };
        let width_side = (expanded[1].x - expanded[0].x).hypot(expanded[1].y - expanded[0].y);
        let height_side = (expanded[3].x - expanded[0].x).hypot(expanded[3].y - expanded[0].y);
        if width_side.min(height_side) < 5.0 {
            continue;
        }
        let scaled = scale_back(&expanded, width, height, src_width, src_height);
        let clipped = clip_to_image(scaled, src_width, src_height);
        let span_x = (clipped[1].x - clipped[0].x).hypot(clipped[1].y - clipped[0].y);
        let span_y = (clipped[3].x - clipped[0].x).hypot(clipped[3].y - clipped[0].y);
        if truncate(span_x as f64) <= 3 || truncate(span_y as f64) <= 3 {
            continue;
        }
        boxes.push(DetBox {
            points: clipped,
            score,
            pre,
            expanded,
        });
    }
    sort_boxes(&mut boxes);
    boxes
}

/// 反裁剪：把矩形按 unclip_ratio 向外扩张（等价 pyclipper 的 round join 偏移）。
///
/// 参数：corners 为矩形的左上、右上、右下、左下四点；ratio 为扩张比例；返回扩张后的四点。
fn unclip(corners: &[Point; 4], ratio: f32) -> Option<[Point; 4]> {
    let polygon: Vec<Point> = corners.to_vec();
    let area = polygon_area(&polygon);
    let perimeter = polygon_length(&polygon);
    if perimeter < 1e-6 {
        return None;
    }
    let distance = round_half_even((area * ratio / perimeter) as f64) as f32;
    let axis_x = Point::new(corners[1].x - corners[0].x, corners[1].y - corners[0].y);
    let axis_y = Point::new(corners[3].x - corners[0].x, corners[3].y - corners[0].y);
    let len_x = (axis_x.x * axis_x.x + axis_x.y * axis_x.y).sqrt();
    let len_y = (axis_y.x * axis_y.x + axis_y.y * axis_y.y).sqrt();
    if len_x < 1e-6 || len_y < 1e-6 {
        return None;
    }
    let unit_x = Point::new(axis_x.x / len_x, axis_x.y / len_x);
    let unit_y = Point::new(axis_y.x / len_y, axis_y.y / len_y);
    Some([
        offset(corners[0], unit_x, unit_y, -distance, -distance),
        offset(corners[1], unit_x, unit_y, distance, -distance),
        offset(corners[2], unit_x, unit_y, distance, distance),
        offset(corners[3], unit_x, unit_y, -distance, distance),
    ])
}

/// 沿两个轴向把点平移。
fn offset(point: Point, unit_x: Point, unit_y: Point, dx: f32, dy: f32) -> Point {
    Point::new(
        point.x + unit_x.x * dx + unit_y.x * dy,
        point.y + unit_x.y * dx + unit_y.y * dy,
    )
}

/// 多边形面积（鞋带公式的绝对值）。
fn polygon_area(polygon: &[Point]) -> f32 {
    let mut total = 0.0f32;
    for index in 0..polygon.len() {
        let current = polygon[index];
        let next = polygon[(index + 1) % polygon.len()];
        total += current.x * next.y - next.x * current.y;
    }
    (total / 2.0).abs()
}

/// 多边形周长。
fn polygon_length(polygon: &[Point]) -> f32 {
    let mut total = 0.0f32;
    for index in 0..polygon.len() {
        let current = polygon[index];
        let next = polygon[(index + 1) % polygon.len()];
        total += (next.x - current.x).hypot(next.y - current.y);
    }
    total
}

/// 把检测图坐标映射回原图并取整。
///
/// 参数：corners 为缩放图上的四点；width/height 为缩放图尺寸；src_width/src_height 为原图尺寸。
fn scale_back(
    corners: &[Point; 4],
    width: usize,
    height: usize,
    src_width: u32,
    src_height: u32,
) -> [Point; 4] {
    let mut out = [Point::new(0.0, 0.0); 4];
    for index in 0..4 {
        let x = corners[index].x / width as f32 * src_width as f32;
        let y = corners[index].y / height as f32 * src_height as f32;
        out[index] = Point::new(
            round_half_even(x as f64) as f32,
            round_half_even(y as f64) as f32,
        );
    }
    out
}

/// 把框裁进原图范围（对齐 clip_det_res）。
///
/// 参数：corners 为四点；src_width/src_height 为原图尺寸；返回裁剪后的四点。
fn clip_to_image(corners: [Point; 4], src_width: u32, src_height: u32) -> [Point; 4] {
    let mut out = corners;
    for point in out.iter_mut() {
        point.x = point.x.max(0.0).min(src_width as f32 - 1.0);
        point.y = point.y.max(0.0).min(src_height as f32 - 1.0);
    }
    out
}

/// 文本框排序（对齐 sorted_boxes：先按左上角 y、再按 x 排，再做一趟相邻交换）。
///
/// 参数：boxes 为待排序的框列表（原地修改）。
pub fn sort_boxes(boxes: &mut [DetBox]) {
    boxes.sort_by(|left, right| {
        let first = (left.points[0].y, left.points[0].x);
        let second = (right.points[0].y, right.points[0].x);
        first.partial_cmp(&second).unwrap_or(std::cmp::Ordering::Equal)
    });
    for index in 0..boxes.len().saturating_sub(1) {
        let next_y = boxes[index + 1].points[0].y;
        let current_y = boxes[index].points[0].y;
        if (next_y - current_y).abs() < 10.0 && boxes[index + 1].points[0].x < boxes[index].points[0].x {
            boxes.swap(index, index + 1);
        }
    }
}
