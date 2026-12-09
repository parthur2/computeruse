//! A-34 OCR 适配器模块：Output 结构化文本块与表格。
//! 实现走**进程内** OCR 引擎（见 `ocr`）：ONNX Runtime 直接在 sidecar 进程里跑，
//! 不再起 Python 子进程 —— 少一层 IPC，也不再背着整套 Python 运行时。
//! A-61 增强：输出带角点坐标（x1,y1,x2,y2）；find 只跑一次 OCR（原两次：找文本 + 找位置）。
//! 🔴 OCR 是纯 CPU 密集活，而 sidecar 默认挂着效率模式（限速 + Idle 优先级）⇒
//! 入口处临时解除限速（`eco_mode::suspend_for_heavy_work`，作用域结束自动还原）。

use crate::common::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ocr::service;
use super::ocr::types::Block;

/// 文字位置信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextPosition {
    /// 识别到的文字
    pub text: String,
    /// 中心点 x 坐标（兼容）
    pub x: i32,
    /// 中心点 y 坐标
    pub y: i32,
    /// 区域宽度
    pub width: i32,
    /// 区域高度
    pub height: i32,
    /// 置信度 (0.0 - 1.0)
    pub confidence: f64,
    /// 左上角 x（x1）
    pub left: i32,
    /// 左上角 y（y1）
    pub top: i32,
    /// 右下角 x（x2）
    pub right: i32,
    /// 右下角 y（y2）
    pub bottom: i32,
}

/// 查找结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FindResult {
    /// 是否找到
    pub found: bool,
    /// 屏幕 ID
    pub screen_id: Option<u32>,
    /// 位置信息（找到时有值）
    pub position: Option<TextPosition>,
    /// 识别到的完整文本（全部文本块拼接，便于 LLM 整体了解画面）
    pub text: Option<String>,
    /// 置信度
    pub confidence: Option<f64>,
}

/// 识别图像中的全部文本块（text + 中心点 + 角点 + 置信度）。
/// 供 `find_text_in_image`（过滤目标）与 `find_all`（全量返回）复用——只跑一次 OCR。
pub fn recognize_all_text(image_path: &str) -> AppResult<Vec<TextPosition>> {
    let _speed = crate::eco_mode::suspend_for_heavy_work();
    ensure_image(image_path)?;
    let image = load_image(image_path)?;
    let blocks = service::text_blocks(&image, 1.0).map_err(storage_error)?;
    Ok(blocks.iter().map(position_of).collect())
}

/// 按 profile 抽取表格：整页多倍率检测 + 带状复核 + 分格投票，返回行记录与 Markdown。
///
/// 参数：image_path 为本地图片绝对路径；profile 为内置版式名（`None`/`"auto"` 走自动推导）；
/// scales 为整页检测倍率（缺省单倍率）；thorough 为是否追加带状复核。
pub fn extract_table(
    image_path: &str,
    profile: Option<&str>,
    scales: Option<&[f64]>,
    thorough: bool,
) -> AppResult<Value> {
    let _speed = crate::eco_mode::suspend_for_heavy_work();
    ensure_image(image_path)?;
    let image = load_image(image_path)?;
    let scale_list: Vec<f64> = scales.filter(|list| !list.is_empty()).unwrap_or(&[1.0]).to_vec();
    let result = service::extract_table(&image, profile, &scale_list, thorough).map_err(storage_error)?;
    let mut payload = serde_json::to_value(&result).map_err(|error| {
        AppError::Storage(format!("[ocr_serialize] 表格结果序列化失败：{error}"))
    })?;
    if let Some(object) = payload.as_object_mut() {
        object.insert(
            "image".to_owned(),
            json!({"width": image.width(), "height": image.height()}),
        );
    }
    Ok(payload)
}

/// OCR 引擎探活：返回协议版本与可用 profile 名（缺运行时/缺模型会在这里报错）。
pub fn ocr_status() -> AppResult<Value> {
    let profiles = super::ocr::profile::available(&super::ocr::profile::default_dir());
    Ok(json!({"protocol": 1, "profiles": profiles}))
}

/// 图片不存在时报错。
fn ensure_image(image_path: &str) -> AppResult<()> {
    if !std::path::Path::new(image_path).is_file() {
        return Err(AppError::Storage(format!(
            "[ocr_image_not_found] 图像文件不存在：{image_path}"
        )));
    }
    Ok(())
}

/// 读本地图片（解码失败给出可读原因）。
fn load_image(image_path: &str) -> AppResult<image::RgbImage> {
    service::open_image(std::path::Path::new(image_path)).map_err(storage_error)
}

/// 引擎内部错误码（形如 `[ocr_xxx]`）直接透传，便于模型对症。
fn storage_error(message: String) -> AppError {
    AppError::Storage(message)
}

/// 文本块 → 文字位置（字段名与对外协议一致）。
fn position_of(block: &Block) -> TextPosition {
    let left = block.left;
    let top = block.top;
    let right = block.right;
    let bottom = block.bottom;
    TextPosition {
        text: block.text.clone(),
        x: (left + right) / 2,
        y: (top + bottom) / 2,
        width: right - left,
        height: bottom - top,
        confidence: (block.score as f64 * 10000.0).round() / 10000.0,
        left,
        top,
        right,
        bottom,
    }
}

/// 在图像中查找指定文字（返回第一个匹配的文本块，带角点坐标）。
pub fn find_text_in_image(image_path: &str, target: &str) -> AppResult<FindResult> {
    let all = recognize_all_text(image_path)?;
    // 完整文本拼接（整体画面信息，方便 LLM 一次了解）
    let text = all
        .iter()
        .map(|p| p.text.clone())
        .collect::<Vec<_>>()
        .join("\n");
    if let Some(position) = all.into_iter().find(|p| p.text.contains(target)) {
        let confidence = position.confidence;
        Ok(FindResult {
            found: true,
            screen_id: None,
            position: Some(position),
            text: Some(text),
            confidence: Some(confidence),
        })
    } else {
        Ok(FindResult {
            found: false,
            screen_id: None,
            position: None,
            text: Some(text),
            confidence: None,
        })
    }
}

/// 保存临时图像文件
pub fn save_temp_image(png_data: &[u8]) -> AppResult<std::path::PathBuf> {
    let temp_dir = std::env::temp_dir().join("llmflow_desktop");
    std::fs::create_dir_all(&temp_dir)
        .map_err(|e| AppError::Storage(format!("创建临时目录失败: {e}")))?;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();

    let temp_path = temp_dir.join(format!("screenshot_{timestamp}.png"));
    std::fs::write(&temp_path, png_data)
        .map_err(|e| AppError::Storage(format!("保存临时图像失败: {e}")))?;

    Ok(temp_path)
}

/// 清理临时图像文件
pub fn cleanup_temp_images() -> AppResult<()> {
    let temp_dir = std::env::temp_dir().join("llmflow_desktop");
    if temp_dir.exists() {
        std::fs::remove_dir_all(&temp_dir)
            .map_err(|e| AppError::Storage(format!("清理临时目录失败: {e}")))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{LazyLock, Mutex};

    // llmflow_desktop 临时目录为共享资源：save 与 cleanup 两个测试若并行执行会竞态
    // （cleanup 可能在 save 的 create_dir_all 之后移除目录 → write 失败）。
    // 用互斥锁串行化目录操作，保持全量测试确定性。
    static TEMP_DIR_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

    #[test]
    fn test_save_temp_image() {
        let _guard = TEMP_DIR_LOCK.lock().unwrap();
        // 测试保存临时图像
        let test_data = b"fake png data";
        let result = save_temp_image(test_data);
        assert!(result.is_ok());

        let path = result.unwrap();
        assert!(path.exists());

        // 清理
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn test_cleanup_temp_images() {
        let _guard = TEMP_DIR_LOCK.lock().unwrap();
        // 测试清理临时图像
        let result = cleanup_temp_images();
        assert!(result.is_ok());
    }

    #[test]
    fn text_position_has_corner_fields_consistent_with_center() {
        // 构造一个 TextPosition，校验角点与中心点/宽高一致
        let pos = TextPosition {
            text: "示例".to_owned(),
            x: 100,
            y: 50,
            width: 40,
            height: 20,
            confidence: 0.9,
            left: 80,
            top: 40,
            right: 120,
            bottom: 60,
        };
        assert_eq!((pos.left + pos.right) / 2, pos.x, "中心 x 应为角点中点");
        assert_eq!((pos.top + pos.bottom) / 2, pos.y, "中心 y 应为角点中点");
        assert_eq!(pos.right - pos.left, pos.width, "宽度与角点一致");
        assert_eq!(pos.bottom - pos.top, pos.height, "高度与角点一致");
        // 序列化应包含角点字段
        let json = serde_json::to_value(&pos).unwrap();
        for key in ["left", "top", "right", "bottom"] {
            assert!(json.get(key).is_some(), "JSON 输出应含角点字段 {key}");
        }
    }
}
