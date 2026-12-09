//! OCR 表格抽取的公共数据结构：版面（Layout）、文本块（Block）、行记录（TableRow）。
//! 与 Python 版 ocr_profile/ocr_grid/ocr_table 的 dict 结构一一对应，字段名保持一致。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 参考图尺寸（profile 里的几何按它等比换算到实际图片）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct ReferenceSize {
    #[serde(default)]
    pub width: f64,
    #[serde(default)]
    pub height: f64,
}

/// 一个文本列：列名 + x 区间（像素）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Column {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x: Vec<f64>,
}

impl Column {
    pub fn left(&self) -> f64 {
        self.x.first().copied().unwrap_or(0.0)
    }

    pub fn right(&self) -> f64 {
        self.x.get(1).copied().unwrap_or(0.0)
    }
}

/// 一栏（表格的左右分栏）：x 范围 + 列 + 行中线 + 每列的 y 仿射。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Side {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub x_range: Vec<f64>,
    #[serde(default)]
    pub columns: Vec<Column>,
    /// 行中线（锚列坐标）。
    #[serde(default, skip_serializing)]
    pub rows: Vec<f64>,
    /// 每列的 y → 锚列坐标仿射（p, q）。
    #[serde(default, skip_serializing)]
    pub affine: BTreeMap<String, [f64; 2]>,
}

impl Side {
    pub fn left(&self) -> f64 {
        self.x_range.first().copied().unwrap_or(0.0)
    }

    pub fn right(&self) -> f64 {
        self.x_range.get(1).copied().unwrap_or(0.0)
    }
}

/// 版面（profile）：栏的划分 + 可选列名/行容差；行列几何由检测块推导。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Layout {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// true = 自动推导版面（无 profile）。
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub reference_size: ReferenceSize,
    /// 行归属容差（像素）；0 = 由推导出的行距中位数折半。
    #[serde(default)]
    pub row_tolerance: f64,
    /// 带状复核的放大倍率。
    #[serde(default)]
    pub band_scale: f64,
    /// 列名 → 表头显示名。
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// 自动切列时按位置套用的列名。
    #[serde(default)]
    pub column_names: Vec<String>,
    /// 数据区起始 y（其上是抬头，不参与成行）。
    #[serde(default)]
    pub data_y: Vec<f64>,
    /// 表格区 y 范围（带状裁剪的默认上下界）。
    #[serde(default)]
    pub table_y: Vec<f64>,
    /// 自动切列时允许用重叠宽度兜底。
    #[serde(default)]
    pub col_fallback_overlap: bool,
    /// 显式带状裁剪框 [x0, y0, x1, y1]。
    #[serde(default)]
    pub bands: Vec<Vec<f64>>,
    #[serde(default)]
    pub sides: Vec<Side>,
}

impl Layout {
    /// 数据区起始 y（取第一个）。
    pub fn data_top(&self) -> f64 {
        self.data_y.first().copied().unwrap_or(0.0)
    }
}

/// 识别出的文本块（检测结果）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Block {
    pub text: String,
    pub score: f32,
    pub left: i32,
    pub right: i32,
    pub top: i32,
    pub bottom: i32,
}

impl Block {
    pub fn center_x(&self) -> f64 {
        (self.left as f64 + self.right as f64) / 2.0
    }

    pub fn center_y(&self) -> f64 {
        (self.top as f64 + self.bottom as f64) / 2.0
    }

    pub fn width(&self) -> f64 {
        (self.right - self.left) as f64
    }

    pub fn height(&self) -> f64 {
        (self.bottom - self.top) as f64
    }
}

/// 表格里的一个格子。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Cell {
    pub col: String,
    pub text: String,
    pub score: f32,
    /// 支持该文本的票数。
    pub support: usize,
    /// 该格子的总票数。
    pub total: usize,
}

/// 一行记录（栏名 + 行号 + 各列内容）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableRow {
    pub index: usize,
    pub side: String,
    pub cells: Vec<Cell>,
}

/// 归属丢弃计数（调试用：漏检还是真空白）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Dropped {
    pub side: usize,
    pub col: usize,
    pub row: usize,
}

/// 抽取统计。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct Stats {
    pub blocks: usize,
    pub dropped: Dropped,
    pub rescued: usize,
    pub elapsed_ms: u64,
}

/// 表格抽取的最终结果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TableResult {
    pub profile: String,
    pub columns: Vec<String>,
    pub rows: Vec<TableRow>,
    pub markdown: String,
    pub stats: Stats,
}
