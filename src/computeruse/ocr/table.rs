//! 表格组装：多次检测按格子投票取共识、低置信格子用带状复核补票、粘连单位拆分与 Markdown 渲染。
//! 禁止「先切单元格再逐格 OCR」—— 单格送检置信度会掉到 0，必须先整页/整带检测再归格。

use std::collections::BTreeMap;
use std::time::Instant;

use image::RgbImage;

use super::grid;
use super::image_ops;
use super::profile;
use super::types::{Block, Cell, Column, Dropped, Layout, Side, Stats, TableResult, TableRow};
use super::units;

pub use super::units::{consensus, normalize_cell, split_unit, UNIT_ALIASES};

/// 补位（识别模型直读）参数：只服务「格子有墨、整页与带状都没给出文字」的格子。
const INK_MIN_PIXELS: usize = 15;
const INK_MARGIN: i32 = 3;
const RESCUE_PAD: i32 = 2;
const RESCUE_SCALES: [f32; 2] = [1.0, 2.0];
const RESCUE_MIN_SCORE: f32 = 0.15;
const DEFAULT_BAND_SCALE: f64 = 4.0;
const DEFAULT_RESCUE_PITCH: f64 = 12.0;

/// OCR 模型回调：检测与识别由上层注入，几何层本身不依赖任何模型。
pub trait OcrBackend {
    /// 对整页（或裁剪块）做一次检测，返回文本块。
    /// 参数 image：待检测图（整页或裁剪块）；scale：放大倍率（实现方内部按此倍率放大，
    /// 并把框坐标换算回传入图的尺度）；origin：该图左上角在整页里的原点。
    /// 返回坐标已是整页坐标（换算了 scale 与 origin）。
    fn detect(&self, image: &RgbImage, scale: f32, origin: (i32, i32)) -> Vec<Block>;

    /// 只跑识别模型（跳过检测），返回 (文本, 分数)。
    /// 参数 image：待识别区域；scale：放大倍率（实现方内部按此倍率放大）。
    fn recognize(&self, image: &RgbImage, scale: f32) -> (String, f32);
}

/// 整页多倍率检测 → 归格投票。
/// 参数 backend：模型回调；image：整页图；layout：版面；scales：检测倍率；
/// seed：已算好的首档结果（避免重复检测）；返回 (投票表, 检测块总数, 丢弃计数)。
pub fn page_votes(
    backend: &dyn OcrBackend,
    image: &RgbImage,
    layout: &Layout,
    scales: &[f32],
    seed: Option<&[Block]>,
) -> (grid::Votes, usize, Dropped) {
    let mut votes: grid::Votes = BTreeMap::new();
    let mut blocks_total = 0usize;
    let mut dropped = Dropped::default();
    for (index, scale) in scales.iter().enumerate() {
        let blocks: Vec<Block> = match (index, seed) {
            (0, Some(seed)) => seed.to_vec(),
            _ => backend.detect(image, *scale, (0, 0)),
        };
        blocks_total += blocks.len();
        let source = format!("page@{}x", format_g(*scale as f64));
        let part = grid::assign(&blocks, layout, &source, &mut votes);
        dropped.side += part.side;
        dropped.col += part.col;
        dropped.row += part.row;
    }
    (votes, blocks_total, dropped)
}

/// 带状复核：按 profile 的 bands（或每栏对半分）裁剪后放大再检测并投票。
/// 参数 backend：模型回调；image：整页图；layout：版面；返回 (投票表, 检测块总数)。
pub fn band_votes(backend: &dyn OcrBackend, image: &RgbImage, layout: &Layout) -> (grid::Votes, usize) {
    let mut votes: grid::Votes = BTreeMap::new();
    let mut blocks_total = 0usize;
    let scale = if layout.band_scale == 0.0 { DEFAULT_BAND_SCALE } else { layout.band_scale } as f32;
    for area in profile::band_boxes(layout) {
        let rect = (trunc(area.0), trunc(area.1), trunc(area.2), trunc(area.3));
        let crop = match image_ops::crop(image, rect) {
            Some(crop) => crop,
            None => continue,
        };
        if crop.width() < 2 || crop.height() < 2 {
            continue;
        }
        let blocks = backend.detect(&crop, scale, (rect.0, rect.1));
        blocks_total += blocks.len();
        grid::assign(&blocks, layout, "band", &mut votes);
    }
    (votes, blocks_total)
}

/// 按栏顺序拼出全表列名（多层栏时不重名）。
/// 参数 layout：版面；返回列名列表。
pub fn column_names(layout: &Layout) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for side in &layout.sides {
        for column in &side.columns {
            if !names.contains(&column.name) {
                names.push(column.name.clone());
            }
        }
    }
    names
}

/// 按栏、行、列顺序摊平成行记录。
/// 参数 layout：版面；primary：整页投票；fallback：带状投票（只在整页没给出结果时补位）。
/// 返回行记录。
pub fn build_rows(layout: &Layout, primary: &grid::Votes, fallback: &grid::Votes) -> Vec<TableRow> {
    let mut rows: Vec<TableRow> = Vec::new();
    for side in &layout.sides {
        for index in 0..side.rows.len() {
            let mut cells: Vec<Cell> = Vec::new();
            for column in &side.columns {
                let key = (side.name.clone(), index, column.name.clone());
                let (mut text, mut score, mut support, mut total) = consensus_of(primary, &key);
                if text.is_empty() {
                    let picked = consensus_of(fallback, &key);
                    text = picked.0;
                    score = picked.1;
                    support = picked.2;
                    total = picked.3;
                }
                cells.push(Cell {
                    col: column.name.clone(),
                    text,
                    score: units::round_half_even(score as f64, 4) as f32,
                    support,
                    total,
                });
            }
            rows.push(TableRow { index: index + 1, side: side.name.clone(), cells });
        }
    }
    rows
}

/// 取一格的共识（只取文本与分数，忽略来源）。
/// 参数 votes：投票表；key：格子的 (栏, 行, 列)；返回 (文本, 分, 支持数, 总票数)。
fn consensus_of(votes: &grid::Votes, key: &(String, usize, String)) -> (String, f32, usize, usize) {
    let items: Vec<(String, f32)> = votes
        .get(key)
        .map(|list| list.iter().map(|(text, score, _)| (text.clone(), *score)).collect())
        .unwrap_or_default();
    units::consensus(&items)
}

/// 行中线记的是锚列坐标；按本列的仿射反解出本列自己的 y。
/// 参数 side：栏；column_name：列名；row_center：锚列坐标下的行中线；返回本列坐标。
pub fn column_y(side: &Side, column_name: &str, row_center: f64) -> f64 {
    match side.affine.get(column_name) {
        Some(affine) if affine[0] != 0.0 => (row_center - affine[1]) / affine[0],
        _ => row_center,
    }
}

/// 格子矩形：列宽 × 中线上下各 0.8 个容差（容差约半个行距，不会吃到邻行）。
/// 参数 column：列定义；y：行中线（本列坐标）；pitch：行容差；返回矩形。
pub fn cell_rect(column: &Column, y: f64, pitch: f64) -> (i32, i32, i32, i32) {
    (
        trunc(column.left()),
        trunc(y - pitch * 0.8),
        trunc(column.right()),
        trunc(y + pitch * 0.8),
    )
}

/// 格子内部墨迹的外接矩形；墨量不足时返回 None（= 源图这一格本来是空的）。
/// 参数 image：整页图；rect：格子矩形；margin：边缘留白；返回墨迹外接矩形。
pub fn ink_box(image: &RgbImage, rect: (i32, i32, i32, i32), margin: i32) -> Option<(i32, i32, i32, i32)> {
    let gray = image_ops::to_gray(image);
    image_ops::ink_box(&gray, rect, margin, INK_MIN_PIXELS)
}

/// 补位：把墨迹外接框单独喂识别模型（不跑检测），返回格子内容或 None。
/// 参数 backend：模型回调；image：整页图；rect：格子矩形；返回补位内容。
pub fn rescue_cell(backend: &dyn OcrBackend, image: &RgbImage, rect: (i32, i32, i32, i32)) -> Option<Cell> {
    let area = ink_box(image, rect, INK_MARGIN)?;
    let padded = (
        (area.0 - RESCUE_PAD).max(0),
        (area.1 - RESCUE_PAD).max(0),
        area.2 + RESCUE_PAD,
        area.3 + RESCUE_PAD,
    );
    let crop = image_ops::crop(image, padded)?;
    let mut votes: Vec<(String, f32)> = Vec::new();
    for scale in RESCUE_SCALES {
        let (text, score) = backend.recognize(&crop, scale);
        if !text.is_empty() {
            votes.push((text, score));
        }
    }
    if votes.is_empty() {
        return None;
    }
    let (text, score, support, total) = units::consensus(&votes);
    if text.is_empty() || score < RESCUE_MIN_SCORE {
        return None;
    }
    Some(Cell {
        col: String::new(),
        text,
        score: units::round_half_even(score as f64, 4) as f32,
        support,
        total,
    })
}

/// 给「有墨却空着」的格子补位，返回补了多少格。
/// 参数 backend：模型回调；image：整页图；layout：版面；rows：行记录（就地补位）；pitch：行容差。
pub fn rescue_rows(
    backend: &dyn OcrBackend,
    image: &RgbImage,
    layout: &Layout,
    rows: &mut [TableRow],
    pitch: f64,
) -> usize {
    let mut rescued = 0usize;
    for row in rows.iter_mut() {
        let side = match layout.sides.iter().find(|item| item.name == row.side) {
            Some(side) => side,
            None => continue,
        };
        if side.rows.is_empty() {
            continue;
        }
        let center = side.rows[row.index - 1];
        for cell in row.cells.iter_mut() {
            if !cell.text.is_empty() {
                continue;
            }
            let column = match side.columns.iter().find(|item| item.name == cell.col) {
                Some(column) => column,
                None => continue,
            };
            let y = column_y(side, &cell.col, center);
            if let Some(filled) = rescue_cell(backend, image, cell_rect(column, y, pitch)) {
                cell.text = filled.text;
                cell.score = filled.score;
                cell.support = filled.support;
                cell.total = filled.total;
                rescued += 1;
            }
        }
    }
    rescued
}

/// 单位格去误插空格：`mmol/ L` → `mmol/L`；按单位别名白名单判定，不看列名（auto 版面列名是 c1/c2）。
/// 参数 rows：行记录（就地改写）。
pub fn normalize_units(rows: &mut [TableRow]) {
    let mut squeezed: Vec<(String, String)> = Vec::new();
    for (alias, canonical) in UNIT_ALIASES {
        let key = alias.replace(' ', "");
        if !squeezed.iter().any(|(existing, _)| *existing == key) {
            squeezed.push((key, canonical.to_owned()));
        }
    }
    for row in rows.iter_mut() {
        for cell in row.cells.iter_mut() {
            if cell.text.is_empty() {
                continue;
            }
            let key = cell.text.replace(' ', "");
            if let Some((_, canonical)) = squeezed.iter().find(|(existing, _)| *existing == key) {
                cell.text = canonical.clone();
            }
        }
    }
}

/// 把「1.00~1.66mmol/L」这类粘连拆成值与单位，单位填进本行空着的 unit 格。
/// 参数 rows：行记录（就地改写）；names：全表列名（没有 unit 列则什么都不做）。
pub fn relocate_units(rows: &mut [TableRow], names: &[String]) {
    if !names.iter().any(|name| name == "unit") {
        return;
    }
    for row in rows.iter_mut() {
        let unit_index = match row.cells.iter().position(|cell| cell.col == "unit") {
            Some(index) => index,
            None => continue,
        };
        for index in 0..row.cells.len() {
            if index == unit_index || row.cells[index].text.is_empty() {
                continue;
            }
            let (value, unit) = split_unit(&row.cells[index].text);
            if unit.is_empty() || value == row.cells[index].text {
                continue;
            }
            if !row.cells[unit_index].text.is_empty() {
                continue;
            }
            let (score, support, total) = (
                row.cells[index].score,
                row.cells[index].support,
                row.cells[index].total,
            );
            row.cells[index].text = value;
            row.cells[unit_index].text = unit;
            row.cells[unit_index].score = score;
            row.cells[unit_index].support = support;
            row.cells[unit_index].total = total.max(1);
        }
    }
}

/// 渲染成 Markdown 表：首列是栏名+行号，其余列按 profile 的 labels 或列名。
/// 参数 layout：版面；rows：行记录；names：全表列名；返回 Markdown 文本。
pub fn to_markdown(layout: &Layout, rows: &[TableRow], names: &[String]) -> String {
    let mut header: Vec<String> = vec!["行".to_owned()];
    for name in names {
        header.push(layout.labels.get(name).cloned().unwrap_or_else(|| name.clone()));
    }
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("| {} |", header.join(" | ")));
    lines.push(format!("|{}", "---|".repeat(header.len())));
    for row in rows {
        let mut values: BTreeMap<&str, &str> = BTreeMap::new();
        for cell in &row.cells {
            values.insert(&cell.col, &cell.text);
        }
        let body: Vec<String> = names
            .iter()
            .map(|name| values.get(name.as_str()).copied().unwrap_or("").to_owned())
            .collect();
        lines.push(format!("| {}{} | {} |", row.side, row.index, body.join(" | ")));
    }
    lines.join("\n")
}

/// 跑完整管线：整页多倍率检测 → 带状复核 → 归格投票 → 成表 → 空格补位 + Markdown。
/// 参数 backend：模型回调；image：整页图；layout：版面；scales：检测倍率；
/// thorough：是否做带状复核；seed：已算好的首档检测结果（避免重复检测）。
pub fn build(
    backend: &dyn OcrBackend,
    image: &RgbImage,
    layout: &Layout,
    scales: &[f32],
    thorough: bool,
    seed: Option<Vec<Block>>,
) -> TableResult {
    let began = Instant::now();
    let (votes, mut blocks_total, dropped) =
        page_votes(backend, image, layout, scales, seed.as_deref());
    let mut band: grid::Votes = BTreeMap::new();
    if thorough {
        let (band_votes, band_blocks) = band_votes(backend, image, layout);
        band = band_votes;
        blocks_total += band_blocks;
    }
    let names = column_names(layout);
    let mut rows = build_rows(layout, &votes, &band);
    // 顺序不能反：粘连拆单位是「文本归一化」，必须先把整页给出的粘连串拆干净，
    // 否则补位会用一个错的单位（`mmo1/L`）占住空格，反把拆单位的机会堵死。
    relocate_units(&mut rows, &names);
    let pitch = if layout.row_tolerance == 0.0 {
        DEFAULT_RESCUE_PITCH
    } else {
        layout.row_tolerance
    };
    let rescued = rescue_rows(backend, image, layout, &mut rows, pitch);
    normalize_units(&mut rows);
    TableResult {
        profile: layout.name.clone(),
        columns: names.clone(),
        markdown: to_markdown(layout, &rows, &names),
        rows,
        stats: Stats {
            blocks: blocks_total,
            dropped,
            rescued,
            elapsed_ms: began.elapsed().as_millis() as u64,
        },
    }
}

/// Python 的 int()：向零截断（不是四舍五入）。
/// 参数 value：待截断的数；返回整数。
fn trunc(value: f64) -> i32 {
    value.trunc() as i32
}

/// Python 的 %g 格式（6 位有效数字，去掉多余的零），用于拼检测来源标签。
/// 参数 value：待格式化的数；返回格式化文本。
fn format_g(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let magnitude = value.abs();
    if !(1e-4..1e6).contains(&magnitude) {
        let raw = format!("{:.5e}", value);
        let (mantissa, exponent) = raw.split_once('e').unwrap_or((raw.as_str(), "0"));
        let exponent: i32 = exponent.parse().unwrap_or(0);
        let sign = if exponent < 0 { "-" } else { "+" };
        return format!("{}e{}{:02}", trim_zeros(mantissa), sign, exponent.abs());
    }
    let exponent = magnitude.log10().floor() as i32;
    let decimals = (5 - exponent).max(0) as usize;
    trim_zeros(&format!("{:.*}", decimals, value))
}

/// 去掉小数末尾多余的零（整数部分不动）。
/// 参数 text：十进制文本；返回去零后的文本。
fn trim_zeros(text: &str) -> String {
    if !text.contains('.') {
        return text.to_owned();
    }
    let trimmed = text.trim_end_matches('0');
    trimmed.strip_suffix('.').unwrap_or(trimmed).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeBackend {
        blocks: Vec<Block>,
    }

    impl OcrBackend for FakeBackend {
        fn detect(&self, _image: &RgbImage, _scale: f32, _origin: (i32, i32)) -> Vec<Block> {
            self.blocks.clone()
        }

        fn recognize(&self, _image: &RgbImage, _scale: f32) -> (String, f32) {
            ("K".to_owned(), 0.42)
        }
    }

    fn cell(col: &str, text: &str, score: f32, support: usize, total: usize) -> Cell {
        Cell { col: col.into(), text: text.into(), score, support, total }
    }

    fn sample_rows() -> Vec<TableRow> {
        vec![
            TableRow {
                index: 1,
                side: "L".into(),
                cells: vec![
                    cell("code", "GLU", 0.9, 1, 1),
                    cell("res", "1.00~1.66mmol/L", 0.8, 2, 2),
                    cell("unit", "", 0.0, 0, 0),
                ],
            },
            TableRow {
                index: 2,
                side: "L".into(),
                cells: vec![
                    cell("code", "UA", 0.9, 1, 1),
                    cell("res", "313 umol/L", 0.7, 1, 1),
                    cell("unit", "mmol/ L", 0.6, 1, 1),
                ],
            },
        ]
    }

    #[test]
    fn relocate_units_splits_glued_value() {
        let mut rows = sample_rows();
        relocate_units(&mut rows, &["code".into(), "res".into(), "unit".into()]);
        assert_eq!(rows[0].cells[1].text, "1.00~1.66");
        assert_eq!(rows[0].cells[2].text, "mmol/L");
        assert_eq!(rows[0].cells[2].score, 0.8);
        assert_eq!(rows[0].cells[2].support, 2);
        assert_eq!(rows[0].cells[2].total, 2);
        assert_eq!(rows[1].cells[2].text, "mmol/ L");
    }

    #[test]
    fn relocate_units_ignores_layouts_without_unit_column() {
        let mut rows = sample_rows();
        relocate_units(&mut rows, &["code".into(), "res".into()]);
        assert_eq!(rows[0].cells[1].text, "1.00~1.66mmol/L");
    }

    #[test]
    fn normalize_units_uses_alias_whitelist_not_column_name() {
        let mut rows = sample_rows();
        rows[0].cells[2].text = "mmol/ L".into();
        rows[1].cells[2].text = "mmo1/L".into();
        normalize_units(&mut rows);
        assert_eq!(rows[0].cells[2].text, "mmol/L");
        assert_eq!(rows[1].cells[2].text, "mmol/L");
        assert_eq!(rows[1].cells[1].text, "313 umol/L");
    }

    #[test]
    fn to_markdown_renders_labels_and_rows() {
        let mut layout = Layout::default();
        layout.labels.insert("code".into(), "代码".into());
        layout.labels.insert("res".into(), "结果".into());
        layout.labels.insert("unit".into(), "单位".into());
        let mut rows = sample_rows();
        relocate_units(&mut rows, &["code".into(), "res".into(), "unit".into()]);
        let names = vec!["code".to_owned(), "res".to_owned(), "unit".to_owned()];
        let markdown = to_markdown(&layout, &rows, &names);
        let expected = "| 行 | 代码 | 结果 | 单位 |\n\
                        |---|---|---|---|\n\
                        | L1 | GLU | 1.00~1.66 | mmol/L |\n\
                        | L2 | UA | 313 umol/L | mmol/ L |";
        assert_eq!(markdown, expected);
    }

    #[test]
    fn build_collects_votes_and_renders_table() {
        let blocks = vec![
            Block { text: "GLU".into(), score: 0.9, left: 10, right: 40, top: 10, bottom: 24 },
            Block { text: "5.40".into(), score: 0.8, left: 120, right: 160, top: 10, bottom: 24 },
            Block { text: "UA".into(), score: 0.9, left: 10, right: 40, top: 40, bottom: 54 },
            Block { text: "313".into(), score: 0.7, left: 120, right: 160, top: 40, bottom: 54 },
        ];
        let backend = FakeBackend { blocks };
        let mut layout = grid::auto_layout((400, 200));
        grid::derive(&mut layout, &backend.blocks);
        layout.row_tolerance = grid::resolve_tolerance(&layout);
        let image = RgbImage::new(400, 200);
        let result = build(&backend, &image, &layout, &[1.0], false, None);
        assert_eq!(result.profile, "auto");
        assert_eq!(result.columns, vec!["c1".to_owned(), "c2".to_owned()]);
        assert_eq!(result.rows.len(), 2);
        assert_eq!(result.rows[0].cells[0].text, "GLU");
        assert_eq!(result.rows[0].cells[1].text, "5.40");
        assert_eq!(result.rows[1].cells[1].text, "313");
        assert_eq!(result.stats.blocks, 4);
        assert_eq!(result.stats.dropped.side, 0);
        assert!(result.markdown.contains("| S1 | GLU | 5.40 |"));
    }

    #[test]
    fn format_g_matches_python_percent_g() {
        assert_eq!(format_g(1.0), "1");
        assert_eq!(format_g(2.0), "2");
        assert_eq!(format_g(0.5), "0.5");
        assert_eq!(format_g(1.25), "1.25");
        assert_eq!(format_g(12.0), "12");
        assert_eq!(format_g(0.0), "0");
    }
}
