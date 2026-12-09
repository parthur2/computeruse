//! OCR 对外服务：整页文本块与表格抽取的编排入口。
//! 模型推理（引擎）与几何算法（版面/表格）在这里汇合，是 sidecar 唯一要调用的入口。

use image::RgbImage;

use super::backend::EngineBackend;
use super::grid;
use super::image_ops;
use super::pipeline;
use super::profile;
use super::table::{self, OcrBackend};
use super::types::{Block, Layout, TableResult};

/// 整页文本块（默认单倍率检测）。
///
/// 参数：image 为待识别图；scale 为放大倍率；返回整页坐标的文本块。
pub fn text_blocks(image: &RgbImage, scale: f64) -> Result<Vec<Block>, String> {
    pipeline::detect_blocks(image, scale, (0, 0))
}

/// 按版式抽取表格：整页多倍率检测 → 带状复核 → 归格投票 → 成表 → 空格补位。
///
/// 参数：image 为待抽取的图；profile_spec 为版式名（None/空/auto = 自动推导）；
/// scales 为整页检测倍率；thorough 为是否追加带状复核。
pub fn extract_table(
    image: &RgbImage,
    profile_spec: Option<&str>,
    scales: &[f64],
    thorough: bool,
) -> Result<TableResult, String> {
    let layout = load_layout(profile_spec, (image.width(), image.height()))?;
    let scale_list: Vec<f32> = if scales.is_empty() {
        vec![1.0]
    } else {
        scales.iter().map(|value| *value as f32).collect()
    };
    let backend = EngineBackend::new();
    let seed = backend.detect(image, scale_list[0], (0, 0));
    if let Some(message) = backend.take_failure() {
        return Err(message);
    }
    let mut layout = layout;
    grid::derive(&mut layout, &seed);
    layout.row_tolerance = grid::resolve_tolerance(&layout);
    let result = table::build(&backend, image, &layout, &scale_list, thorough, Some(seed));
    if let Some(message) = backend.take_failure() {
        return Err(message);
    }
    Ok(result)
}

/// 载入版式：auto 走自动骨架，其余按名读内置 profile 并按实际图片尺寸缩放。
///
/// 参数：profile_spec 为版式名；size 为实际图片尺寸；返回版面。
pub fn load_layout(profile_spec: Option<&str>, size: (u32, u32)) -> Result<Layout, String> {
    let layout = profile::load(profile_spec)?;
    if layout.auto {
        return Ok(grid::auto_layout(size));
    }
    Ok(profile::scaled(&layout, size))
}

/// 读取图片（本地文件），失败时给出可读原因。
///
/// 参数：path 为图片路径；返回 RGB 图。
pub fn open_image(path: &std::path::Path) -> Result<RgbImage, String> {
    image_ops::load(path)
}
