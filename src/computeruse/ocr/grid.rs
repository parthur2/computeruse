//! 文本块 → 网格归属，以及版面几何的自动推导。
//! 列优先用 profile 显式边界（固定版式表单的常规做法），缺省时按 x 覆盖率切分；
//! 行中线由 rows 逐列归一后合并得出，归属时用同一仿射把块 y 换算到锚列坐标。

use std::collections::BTreeMap;

use super::rows;
use super::types::{Block, Column, Dropped, Layout, ReferenceSize, Side};

/// 投票表：(栏名, 行下标, 列名) → [(文本, 分数, 来源)]。
pub type Votes = BTreeMap<(String, usize, String), Vec<(String, f32, String)>>;

/// 取文本块在 x 或 y 方向的中心。
/// 参数 block：文本块；axis："x" 取 x 中心，"y" 取 y 中心。
pub fn center(block: &Block, axis: &str) -> f64 {
    if axis == "x" {
        block.center_x()
    } else {
        rows::center_y(block)
    }
}

/// 按块左边界落进哪个栏的 x_range 定侧。
/// 参数 sides：全部栏；block：文本块；返回栏名（None = 不属于任何栏）。
pub fn side_of(sides: &[Side], block: &Block) -> Option<String> {
    let left = block.left as f64;
    for side in sides {
        if side.left() <= left && left < side.right() {
            return Some(side.name.clone());
        }
    }
    None
}

/// 块的横向宽度至少一半落在本列内才算本列内容。
/// 参数 column：列定义；block：文本块；返回是否算本列内容。
pub fn fits_column(column: &Column, block: &Block) -> bool {
    let overlap = column.right().min(block.right as f64) - column.left().max(block.left as f64);
    let span = 1.0f64.max((block.right - block.left) as f64);
    overlap / span >= 0.5
}

/// 块的 x 中心落在哪一列，返回列定义。
/// 参数 columns：列定义；block：文本块；overlap_fallback：允许按重叠宽度兜底。
pub fn col_of<'a>(columns: &'a [Column], block: &Block, overlap_fallback: bool) -> Option<&'a Column> {
    let x_center = center(block, "x");
    for column in columns {
        if column.left() <= x_center && x_center <= column.right() {
            return if fits_column(column, block) { Some(column) } else { None };
        }
    }
    if !overlap_fallback {
        return None;
    }
    let mut best: Option<&Column> = None;
    let mut best_width = 0.0f64;
    for column in columns {
        let overlap = column.right().min(block.right as f64) - column.left().max(block.left as f64);
        if overlap > best_width {
            best = Some(column);
            best_width = overlap;
        }
    }
    let span = 1.0f64.max((block.right - block.left) as f64);
    match best {
        Some(column) if best_width / span >= 0.5 => Some(column),
        _ => None,
    }
}

/// y 离哪一行最近（超出 tolerance 视为不在表内）。
/// 参数 rows：行中线；y：块的锚列坐标；tolerance：行容差；返回行下标。
pub fn row_of(rows: &[f64], y: f64, tolerance: f64) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut best_distance = 1e18f64;
    for (index, center) in rows.iter().enumerate() {
        let distance = (y - center).abs();
        if distance < best_distance {
            best = Some(index);
            best_distance = distance;
        }
    }
    match best {
        Some(index) if best_distance <= tolerance => Some(index),
        _ => None,
    }
}

/// 把一批文本块并入 votes[(side,row,col)]。
/// 参数 blocks：文本块；layout：版面；source：来源标签；votes：投票表（就地累加）。
/// 返回各类丢弃计数（调试用：漏检还是真空白）。
pub fn assign(blocks: &[Block], layout: &Layout, source: &str, votes: &mut Votes) -> Dropped {
    let mut dropped = Dropped::default();
    let fallback = layout.col_fallback_overlap;
    for block in blocks {
        let side_name = match side_of(&layout.sides, block) {
            Some(name) => name,
            None => {
                dropped.side += 1;
                continue;
            }
        };
        let side = match layout.sides.iter().find(|item| item.name == side_name) {
            Some(side) => side,
            None => {
                dropped.side += 1;
                continue;
            }
        };
        let column = match col_of(&side.columns, block, fallback) {
            Some(column) => column,
            None => {
                dropped.col += 1;
                continue;
            }
        };
        let affine = side.affine.get(&column.name).copied();
        let y = rows::apply(affine.as_ref(), center(block, "y"));
        match row_of(&side.rows, y, layout.row_tolerance) {
            Some(row) => {
                votes
                    .entry((side_name.clone(), row, column.name.clone()))
                    .or_default()
                    .push((block.text.clone(), block.score, source.to_owned()));
            }
            None => dropped.row += 1,
        }
    }
    dropped
}

/// 用 x 覆盖率切列：被少量「跨列粘连框」桥接的间隙不并列，纯空隙才算分列。
/// 参数 blocks：文本块；gap_max：允许合并的间隙（像素）；返回列的 x 区间。
pub fn column_spans(blocks: &[Block], gap_max: i32) -> Vec<[i32; 2]> {
    if blocks.is_empty() {
        return Vec::new();
    }
    let width = blocks.iter().map(|block| block.right).max().unwrap_or(0) + 1;
    let mut cover = vec![0i32; (width + 1) as usize];
    for block in blocks {
        for x in block.left.max(0)..block.right.min(width) {
            cover[x as usize] += 1;
        }
    }
    let peak = cover.iter().copied().max().unwrap_or(0);
    let threshold = 1.max(super::units::round_half_even(peak as f64 * 0.4, 0) as i32);
    let mut spans: Vec<[i32; 2]> = Vec::new();
    let mut start: Option<i32> = None;
    for x in 0..=width {
        let solid = cover[x as usize] > threshold;
        match (solid, start) {
            (true, None) => start = Some(x),
            (false, Some(begin)) => {
                spans.push([begin, x - 1]);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        spans.push([begin, width]);
    }
    let mut merged: Vec<[i32; 2]> = Vec::new();
    for span in spans {
        let gap = merged.last().map(|last| span[0] - last[1]);
        match gap {
            Some(value) if value <= gap_max => {
                if let Some(last) = merged.last_mut() {
                    last[1] = span[1];
                }
            }
            _ => merged.push(span),
        }
    }
    merged.into_iter().filter(|span| span[1] - span[0] >= 3).collect()
}

/// 给切出来的列起名：profile 给了 column_names 就按位置套，否则 c1..cN。
/// 参数 spans：切出的列区间；labels：按位置套用的列名；返回列定义。
pub fn name_columns(spans: &[[i32; 2]], labels: &[String]) -> Vec<Column> {
    spans
        .iter()
        .enumerate()
        .map(|(index, span)| Column {
            name: labels
                .get(index)
                .cloned()
                .unwrap_or_else(|| format!("c{}", index + 1)),
            x: vec![span[0] as f64 - 2.0, span[1] as f64 + 2.0],
        })
        .collect()
}

/// 取属于某栏且位于数据区（data_y 之下）的文本块。
/// 参数 side：栏；blocks：全部文本块；top：数据区起始 y；返回该栏的文本块。
pub fn side_blocks(side: &Side, blocks: &[Block], top: f64) -> Vec<Block> {
    blocks
        .iter()
        .filter(|block| {
            let left = block.left as f64;
            side.left() <= left && left < side.right() && center(block, "y") >= top
        })
        .cloned()
        .collect()
}

/// 把一栏的文本块按列分组，供 rows 逐列成线。
/// 参数 side：栏；members：该栏的文本块；fallback：允许按重叠宽度兜底。
/// 返回 [(列名, 该列文本块)]。
pub fn column_groups(side: &Side, members: &[Block], fallback: bool) -> Vec<(String, Vec<Block>)> {
    let mut groups: BTreeMap<String, Vec<Block>> = BTreeMap::new();
    for column in &side.columns {
        groups.entry(column.name.clone()).or_default();
    }
    for block in members {
        if let Some(column) = col_of(&side.columns, block, fallback) {
            groups.entry(column.name.clone()).or_default().push(block.clone());
        }
    }
    side.columns
        .iter()
        .map(|column| (column.name.clone(), groups.get(&column.name).cloned().unwrap_or_default()))
        .collect()
}

/// 用检测块补全版面：每栏缺 columns 就切列，缺 rows 就逐列归一再合并。
/// 参数 layout：版面（就地补全）；blocks：检测块。
pub fn derive(layout: &mut Layout, blocks: &[Block]) {
    let top = layout.data_top();
    let fallback = layout.col_fallback_overlap;
    for side in &mut layout.sides {
        let members = side_blocks(side, blocks, top);
        if members.is_empty() {
            continue;
        }
        if side.columns.is_empty() {
            side.columns = name_columns(&column_spans(&members, 2), &layout.column_names);
        }
        if side.rows.is_empty() {
            let groups = column_groups(side, &members, fallback);
            let (rows, affines) = rows::solve(&groups, None);
            side.rows = rows;
            side.affine = affines;
        }
    }
}

/// 无 profile 时的空版面骨架：单栏覆盖全图，列/行由 derive 从检测块推导。
/// 参数 size：图片尺寸（宽, 高）；返回版面骨架。
pub fn auto_layout(size: (u32, u32)) -> Layout {
    Layout {
        name: "auto".to_owned(),
        auto: true,
        reference_size: ReferenceSize { width: size.0 as f64, height: size.1 as f64 },
        row_tolerance: 0.0,
        data_y: vec![0.0],
        col_fallback_overlap: true,
        table_y: vec![0.0, size.1 as f64],
        sides: vec![Side {
            name: "S".to_owned(),
            x_range: vec![0.0, size.0 as f64 + 1.0],
            columns: Vec::new(),
            rows: Vec::new(),
            affine: BTreeMap::new(),
        }],
        ..Layout::default()
    }
}

/// 行容差缺省为行距的一半（推导出来的行距不一定均匀，取中位间距）。
/// 参数 layout：版面；返回行容差（像素）。
pub fn resolve_tolerance(layout: &Layout) -> f64 {
    if layout.row_tolerance > 0.0 {
        return layout.row_tolerance;
    }
    let mut pitches: Vec<f64> = Vec::new();
    for side in &layout.sides {
        for index in 0..side.rows.len().saturating_sub(1) {
            pitches.push(side.rows[index + 1] - side.rows[index]);
        }
    }
    pitches.sort_by(|left, right| rows::compare(*left, *right));
    if pitches.is_empty() {
        return 12.0;
    }
    (pitches[pitches.len() / 2] * 0.45).max(6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(text: &str, left: i32, right: i32, top: i32, bottom: i32) -> Block {
        Block { text: text.into(), score: 1.0, left, right, top, bottom }
    }

    fn small_table() -> Vec<Block> {
        vec![
            block("A", 10, 40, 10, 24),
            block("B", 120, 160, 10, 24),
            block("C", 10, 40, 40, 54),
            block("D", 120, 160, 40, 54),
        ]
    }

    #[test]
    fn glue_block_is_not_assigned_to_narrow_column() {
        let unit = Column { name: "unit".into(), x: vec![511.0, 586.0] };
        let meth = Column { name: "meth".into(), x: vec![586.0, 668.0] };
        let glue = block("1.00~1.66 mmol/L 酶法", 470, 668, 100, 116);
        assert!(!fits_column(&unit, &glue));
        assert!(!fits_column(&meth, &glue));
        assert!(col_of(&[unit, meth], &glue, false).is_none());
    }

    #[test]
    fn column_spans_cuts_small_table() {
        assert_eq!(column_spans(&small_table(), 2), vec![[10, 39], [120, 159]]);
        assert!(column_spans(&small_table()[..2], 2).is_empty());
    }

    #[test]
    fn name_columns_uses_labels_or_c_names() {
        let spans = column_spans(&small_table(), 2);
        let labeled = name_columns(&spans, &["code".into(), "res".into()]);
        assert_eq!(labeled[0].name, "code");
        assert_eq!(labeled[0].x, vec![8.0, 41.0]);
        assert_eq!(labeled[1].name, "res");
        assert_eq!(labeled[1].x, vec![118.0, 161.0]);
        let defaults = name_columns(&spans, &[]);
        assert_eq!(defaults[0].name, "c1");
        assert_eq!(defaults[1].name, "c2");
    }

    #[test]
    fn derive_fills_columns_and_rows() {
        let mut layout = auto_layout((400, 200));
        derive(&mut layout, &small_table());
        let side = &layout.sides[0];
        assert_eq!(side.columns.len(), 2);
        assert_eq!(side.columns[0].name, "c1");
        assert_eq!(side.rows, vec![17.0, 47.0]);
        assert_eq!(side.affine.get("c1").copied(), Some([1.0, 0.0]));
        assert_eq!(side.affine.get("c2").copied(), Some([1.0, 0.0]));
        assert!((resolve_tolerance(&layout) - 13.5).abs() < 1e-9);
    }

    #[test]
    fn assign_votes_and_counts_drops() {
        let mut layout = auto_layout((400, 200));
        derive(&mut layout, &small_table());
        layout.row_tolerance = resolve_tolerance(&layout);
        let mut votes: Votes = BTreeMap::new();
        let dropped = assign(&small_table(), &layout, "page@1x", &mut votes);
        assert_eq!(dropped.side, 0);
        assert_eq!(dropped.col, 0);
        assert_eq!(dropped.row, 0);
        assert_eq!(votes.len(), 4);
        let key = ("S".to_owned(), 0usize, "c1".to_owned());
        assert_eq!(votes.get(&key).map(|list| list.len()), Some(1));
        assert_eq!(votes.get(&key).map(|list| list[0].2.clone()), Some("page@1x".into()));
    }

    #[test]
    fn row_of_respects_tolerance() {
        let lines = vec![17.0, 47.0];
        assert_eq!(row_of(&lines, 18.0, 5.0), Some(0));
        assert_eq!(row_of(&lines, 30.0, 5.0), None);
    }

    #[test]
    fn resolve_tolerance_keeps_explicit_value() {
        let mut layout = auto_layout((400, 200));
        layout.row_tolerance = 9.0;
        assert_eq!(resolve_tolerance(&layout), 9.0);
    }
}
