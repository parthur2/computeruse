//! OCR 模块：进程内的文字识别与表格抽取。
//! 检测与识别由 ONNX Runtime 驱动，版面推导与表格组装是纯算法，全链路不依赖外部解释器。

pub mod backend;
pub mod detect;
pub mod engine;
pub mod geometry;
pub mod grid;
pub mod image_ops;
pub mod numeric;
pub mod pipeline;
pub mod profile;
pub mod recognize;
pub mod rows;
pub mod service;
pub mod table;
pub mod types;
pub mod units;
