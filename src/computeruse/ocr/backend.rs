//! 引擎适配：把进程内的 ONNX 引擎包装成几何层要的模型回调。
//! 几何层只认 OcrBackend，不认任何推理框架，换模型不影响版面与表格逻辑。

use std::cell::RefCell;

use image::RgbImage;

use super::pipeline;
use super::table::OcrBackend;
use super::types::Block;

/// 基于进程内引擎的后端；首次失败的原因会被记下来，由调用方在收尾时取走。
pub struct EngineBackend {
    failure: RefCell<Option<String>>,
}

impl EngineBackend {
    /// 新建后端。
    pub fn new() -> Self {
        Self {
            failure: RefCell::new(None),
        }
    }

    /// 取走记录下来的首个失败原因（成功时为 None）。
    pub fn take_failure(&self) -> Option<String> {
        self.failure.borrow_mut().take()
    }

    /// 记下首个失败原因（后来的失败不覆盖首个，便于定位根因）。
    fn remember(&self, message: String) {
        let mut slot = self.failure.borrow_mut();
        if slot.is_none() {
            *slot = Some(message);
        }
    }
}

impl Default for EngineBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl OcrBackend for EngineBackend {
    /// 做一次检测，返回整页坐标的文本块。
    ///
    /// 参数 image：待检测图（整页或裁剪块）；scale：放大倍率；origin：该图在整页里的原点。
    fn detect(&self, image: &RgbImage, scale: f32, origin: (i32, i32)) -> Vec<Block> {
        match pipeline::detect_blocks(image, scale as f64, origin) {
            Ok(blocks) => blocks,
            Err(message) => {
                self.remember(message);
                Vec::new()
            }
        }
    }

    /// 只跑识别模型（跳过检测），返回 (文本, 分数)。
    ///
    /// 参数 image：待识别区域；scale：放大倍率。
    fn recognize(&self, image: &RgbImage, scale: f32) -> (String, f32) {
        match pipeline::recognize_text(image, scale as f64) {
            Ok(value) => value,
            Err(message) => {
                self.remember(message);
                (String::new(), 0.0)
            }
        }
    }
}
