//! 行检测：列内先聚成行线，再把每列按 y 方向仿射换算到锚列坐标，最后合并成全栏行中线。
//! 扫描/拍照件在 y 方向有透视压缩（同一行在不同 x 上的行距不同），逐列归一才是正确做法。

use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::types::Block;

const MATCH_ROUNDS: usize = 3;
const MERGE_RATIO: f64 = 0.5;
const WINDOW_RATIO: f64 = 0.5;
const PENALTY_RATIO: f64 = 0.5;
const SAMPLE_WINDOW: f64 = 8.0;
const DEFAULT_PITCH: f64 = 24.0;

/// 同一列内聚成的一条行线：线中心 y + 参与聚线的文本块。
#[derive(Debug, Clone, Default)]
pub struct Line {
    pub y: f64,
    pub blocks: Vec<Block>,
}

/// 取文本块的 y 中心。
/// 参数 block：文本块；返回 y 中心（像素）。
pub fn center_y(block: &Block) -> f64 {
    (block.top as f64 + block.bottom as f64) / 2.0
}

/// 同一列内的文本块按 y 聚成行线，返回升序列表。
/// 参数 blocks：该列的文本块；window：成线窗宽（None = 取块高中位数，下限 8px）。
pub fn lines(blocks: &[Block], window: Option<f64>) -> Vec<Line> {
    let mut ordered: Vec<Block> = blocks.to_vec();
    ordered.sort_by(|left, right| compare(center_y(left), center_y(right)));
    if ordered.is_empty() {
        return Vec::new();
    }
    let window = window.unwrap_or_else(|| median_height(&ordered));
    let mut groups: Vec<Vec<Block>> = Vec::new();
    let mut current: Vec<Block> = vec![ordered[0].clone()];
    for block in &ordered[1..] {
        if center_y(block) - center_y(&current[0]) <= window {
            current.push(block.clone());
        } else {
            groups.push(current);
            current = vec![block.clone()];
        }
    }
    groups.push(current);
    groups
        .into_iter()
        .map(|group| {
            let sum: f64 = group.iter().map(center_y).sum();
            Line { y: sum / group.len() as f64, blocks: group }
        })
        .collect()
}

/// 块高中的位数（偶数个取上中位），作为默认成线窗宽。
/// 参数 ordered：已按 y 排序的块；返回窗宽（像素）。
fn median_height(ordered: &[Block]) -> f64 {
    let mut heights: Vec<i32> = ordered.iter().map(|block| block.bottom - block.top).collect();
    heights.sort_unstable();
    (heights[heights.len() / 2] as f64).max(8.0)
}

/// 按仿射把列内 y 换算到锚列坐标。
/// 参数 affine：该列的 (p, q)（None = 无仿射，原样返回）；y：列内坐标。
pub fn apply(affine: Option<&[f64; 2]>, y: f64) -> f64 {
    match affine {
        Some(values) => values[0] * y + values[1],
        None => y,
    }
}

/// 相邻值之间的间距列表。
/// 参数 values：升序值序列；返回相邻差值。
pub fn gaps_of(values: &[f64]) -> Vec<f64> {
    values.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

/// 估计全表行距：用极小窗宽成线（只会切开不会并行），再取较大一半间距的中位数。
/// 参数 groups：[(列名, 该列文本块)]；fallback：无有效间距时的行距。
pub fn estimate_pitch(groups: &[(String, Vec<Block>)], fallback: f64) -> f64 {
    let mut gaps: Vec<f64> = Vec::new();
    for (_, blocks) in groups {
        let ys: Vec<f64> = lines(blocks, Some(SAMPLE_WINDOW)).iter().map(|line| line.y).collect();
        gaps.extend(gaps_of(&ys));
    }
    let mut sorted: Vec<f64> = gaps.into_iter().filter(|gap| *gap > 1.0).collect();
    sorted.sort_by(|left, right| compare(*left, *right));
    if sorted.is_empty() {
        return fallback;
    }
    let upper = &sorted[sorted.len() / 2..];
    upper[upper.len() / 2].max(6.0)
}

/// 最小二乘拟合 y_锚 = p * y_列 + q；点不足或 x 无差异时退化为平移。
/// 参数 pairs：(列内 y, 锚列 y) 配对序列；返回 (p, q)。
pub fn fit_affine(pairs: &[(f64, f64)]) -> (f64, f64) {
    if pairs.len() >= 2 {
        let mean_x: f64 = pairs.iter().map(|pair| pair.0).sum::<f64>() / pairs.len() as f64;
        let mean_y: f64 = pairs.iter().map(|pair| pair.1).sum::<f64>() / pairs.len() as f64;
        let spread: f64 = pairs.iter().map(|pair| (pair.0 - mean_x).powi(2)).sum::<f64>();
        if spread > 1e-9 {
            let numerator: f64 = pairs
                .iter()
                .map(|pair| (pair.0 - mean_x) * (pair.1 - mean_y))
                .sum::<f64>();
            let slope = numerator / spread;
            return (slope, mean_y - slope * mean_x);
        }
    }
    if !pairs.is_empty() {
        let mut offsets: Vec<f64> = pairs.iter().map(|pair| pair.1 - pair.0).collect();
        offsets.sort_by(|left, right| compare(*left, *right));
        return (1.0, offsets[offsets.len() / 2]);
    }
    (1.0, 0.0)
}

/// 给仿射一个初值：斜率取两列行距之比，截距取最近点偏移的中位数。
/// 参数 anchors：锚列行中线；values：本列行中线；返回 (p, q)。
pub fn initial_affine(anchors: &[f64], values: &[f64]) -> (f64, f64) {
    let mut anchor_gaps = gaps_of(anchors);
    anchor_gaps.sort_by(|left, right| compare(*left, *right));
    let mut value_gaps = gaps_of(values);
    value_gaps.sort_by(|left, right| compare(*left, *right));
    let mut slope = 1.0;
    if !anchor_gaps.is_empty() && !value_gaps.is_empty() && value_gaps[value_gaps.len() / 2] > 1.0 {
        slope = anchor_gaps[anchor_gaps.len() / 2] / value_gaps[value_gaps.len() / 2];
        slope = slope.min(1.25).max(0.8);
    }
    let mut offsets: Vec<f64> = Vec::new();
    for value in values {
        let projected = slope * value;
        let nearest = anchors
            .iter()
            .copied()
            .min_by(|left, right| compare((left - projected).abs(), (right - projected).abs()));
        if let Some(item) = nearest {
            offsets.push(item - projected);
        }
    }
    offsets.sort_by(|left, right| compare(*left, *right));
    let intercept = if offsets.is_empty() { 0.0 } else { offsets[offsets.len() / 2] };
    (slope, intercept)
}

/// 单调对齐两条升序序列，允许任一侧漏项。
/// 参数 anchors / values：两条升序序列；penalty：漏一项的代价（匹配距离小于两倍代价才配对）。
/// 返回 [(锚下标, 值下标)]。
pub fn align(anchors: &[f64], values: &[f64], penalty: f64) -> Vec<(usize, usize)> {
    let (count_a, count_v) = (anchors.len(), values.len());
    let mut cost = vec![vec![f64::INFINITY; count_v + 1]; count_a + 1];
    let mut step = vec![vec![0u8; count_v + 1]; count_a + 1];
    cost[0][0] = 0.0;
    for j in 0..=count_a {
        for i in 0..=count_v {
            let base = cost[j][i];
            if base.is_infinite() {
                continue;
            }
            if j < count_a && base + penalty < cost[j + 1][i] {
                cost[j + 1][i] = base + penalty;
                step[j + 1][i] = 1;
            }
            if i < count_v && base + penalty < cost[j][i + 1] {
                cost[j][i + 1] = base + penalty;
                step[j][i + 1] = 2;
            }
            if j < count_a && i < count_v {
                let distance = base + (anchors[j] - values[i]).abs();
                if distance < cost[j + 1][i + 1] {
                    cost[j + 1][i + 1] = distance;
                    step[j + 1][i + 1] = 3;
                }
            }
        }
    }
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    let (mut j, mut i) = (count_a, count_v);
    while j > 0 || i > 0 {
        match step[j][i] {
            3 => {
                pairs.push((j - 1, i - 1));
                j -= 1;
                i -= 1;
            }
            1 => j -= 1,
            2 => i -= 1,
            _ => break,
        }
    }
    pairs.reverse();
    pairs
}

/// 把一列的行线换算到锚列坐标：先给稳健初值，再用对齐结果反复重拟合仿射。
/// 参数 anchors / values：两列行中线；penalty：漏项代价；返回 (p, q)。
pub fn normalize(anchors: &[f64], values: &[f64], penalty: f64) -> (f64, f64) {
    if anchors.is_empty() || values.is_empty() {
        return (1.0, 0.0);
    }
    let mut affine = initial_affine(anchors, values);
    for _ in 0..MATCH_ROUNDS {
        let mapped: Vec<f64> = values
            .iter()
            .map(|value| apply(Some(&[affine.0, affine.1]), *value))
            .collect();
        let pairs = align(anchors, &mapped, penalty);
        if pairs.len() < 2 {
            break;
        }
        let samples: Vec<(f64, f64)> =
            pairs.iter().map(|(j, i)| (values[*i], anchors[*j])).collect();
        affine = fit_affine(&samples);
    }
    affine
}

/// 把各列换算后的行中线合并成全栏行中线：相邻不足一个窗宽视为同一行。
/// 参数 values：所有换算后的行中线；window：合并窗宽；返回合并后的行中线。
pub fn merge(values: &[f64], window: f64) -> Vec<f64> {
    let mut ordered: Vec<f64> = values.to_vec();
    ordered.sort_by(|left, right| compare(*left, *right));
    if ordered.is_empty() {
        return Vec::new();
    }
    let mut rows: Vec<f64> = Vec::new();
    let mut current: Vec<f64> = vec![ordered[0]];
    for value in &ordered[1..] {
        if *value - current[0] <= window {
            current.push(*value);
        } else {
            rows.push(mean(&current));
            current = vec![*value];
        }
    }
    rows.push(mean(&current));
    rows
}

/// 解出全栏行中线与每列的 y→锚列坐标仿射。
/// 参数 groups：[(列名, 该列文本块)]；pitch：已知行距（None = 自动估计）。
/// 返回：(行中线列表, {列名: (p, q)})。
pub fn solve(groups: &[(String, Vec<Block>)], pitch: Option<f64>) -> (Vec<f64>, BTreeMap<String, [f64; 2]>) {
    let step = match pitch {
        Some(value) if value != 0.0 => value,
        _ => estimate_pitch(groups, DEFAULT_PITCH),
    };
    let mut listed: Vec<(String, Vec<Line>)> = Vec::new();
    for (name, blocks) in groups {
        let items = lines(blocks, Some(step * WINDOW_RATIO));
        if !items.is_empty() {
            listed.push((name.clone(), items));
        }
    }
    if listed.is_empty() {
        return (Vec::new(), BTreeMap::new());
    }
    let mut anchor = 0usize;
    for (index, (_, items)) in listed.iter().enumerate() {
        if items.len() > listed[anchor].1.len() {
            anchor = index;
        }
    }
    let (anchor_name, anchor_items) = &listed[anchor];
    let anchors: Vec<f64> = anchor_items.iter().map(|line| line.y).collect();
    let penalty = step * PENALTY_RATIO;
    let mut affines: BTreeMap<String, [f64; 2]> = BTreeMap::new();
    affines.insert(anchor_name.clone(), [1.0, 0.0]);
    let mut merged: Vec<f64> = anchors.clone();
    for (name, items) in &listed {
        if name == anchor_name {
            continue;
        }
        let values: Vec<f64> = items.iter().map(|line| line.y).collect();
        let affine = normalize(&anchors, &values, penalty);
        affines.insert(name.clone(), [affine.0, affine.1]);
        merged.extend(
            items
                .iter()
                .map(|line| apply(Some(&[affine.0, affine.1]), line.y)),
        );
    }
    (merge(&merged, step * MERGE_RATIO), affines)
}

/// 序列均值（Python 的 sum/len，左到右累加）。
/// 参数 values：数值序列；返回均值。
fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// 浮点比较（NaN 视为相等，保持稳定排序的确定性）。
/// 参数 left / right：待比较的两个值；返回比较结果。
pub(crate) fn compare(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(centers: &[f64]) -> Vec<Block> {
        centers
            .iter()
            .map(|center| Block {
                text: "x".into(),
                score: 1.0,
                left: 0,
                right: 10,
                top: (center - 12.0) as i32,
                bottom: (center + 12.0) as i32,
            })
            .collect()
    }

    fn base_centers() -> Vec<f64> {
        (0..13).map(|index| 70.0 + 26.0 * index as f64).collect()
    }

    fn squashed_centers() -> Vec<f64> {
        (0..13).map(|index| 70.0 + 25.0 * index as f64).collect()
    }

    #[test]
    fn lines_groups_by_window() {
        let groups = lines(&column(&[70.0, 72.0, 120.0]), None);
        assert_eq!(groups.len(), 2);
        assert!((groups[0].y - 71.0).abs() < 1e-9);
        assert_eq!(groups[0].blocks.len(), 2);
        assert!((groups[1].y - 120.0).abs() < 1e-9);
    }

    #[test]
    fn fit_affine_matches_python() {
        let fitted = fit_affine(&[(1.0, 1.0), (2.0, 2.2), (3.0, 3.1)]);
        assert!((fitted.0 - 1.05).abs() < 1e-9);
        assert!(fitted.1.abs() < 1e-9);
        assert_eq!(fit_affine(&[(1.0, 5.0)]), (1.0, 4.0));
        assert_eq!(fit_affine(&[]), (1.0, 0.0));
    }

    #[test]
    fn initial_affine_matches_python() {
        let affine = initial_affine(&[70.0, 96.0, 122.0], &[70.0, 94.7, 119.4]);
        assert!((affine.0 - 1.0526315789473684).abs() < 1e-12);
        assert!((affine.1 - -3.6842105263157805).abs() < 1e-12);
    }

    #[test]
    fn align_allows_missing_items() {
        assert_eq!(
            align(&[70.0, 96.0, 122.0], &[70.0, 94.7, 119.4], 13.0),
            vec![(0, 0), (1, 1), (2, 2)]
        );
        assert_eq!(align(&[70.0, 96.0, 122.0], &[70.0, 200.0], 13.0), vec![(0, 0)]);
    }

    #[test]
    fn merge_matches_python() {
        assert_eq!(merge(&[10.0, 10.5, 30.0, 30.2, 50.0], 5.0), vec![10.25, 30.1, 50.0]);
    }

    #[test]
    fn estimate_pitch_matches_python() {
        let groups = vec![
            ("a".to_owned(), column(&base_centers())),
            ("b".to_owned(), column(&squashed_centers())),
        ];
        assert!((estimate_pitch(&groups, 24.0) - 26.0).abs() < 1e-9);
        assert_eq!(estimate_pitch(&[("a".to_owned(), Vec::new())], 24.0), 24.0);
    }

    #[test]
    fn solve_handles_different_pitches() {
        let groups = vec![
            ("a".to_owned(), column(&base_centers())),
            ("b".to_owned(), column(&squashed_centers())),
        ];
        let (rows, affines) = solve(&groups, Some(26.0));
        assert_eq!(rows.len(), 13);
        assert!((rows[0] - 70.0).abs() < 1e-6);
        assert!((rows[12] - 382.0).abs() < 1e-6);
        let affine = affines.get("b").copied().expect("b 列应有仿射");
        let worst = squashed_centers()
            .iter()
            .map(|y| {
                let mapped = apply(Some(&affine), *y);
                rows.iter().map(|row| (mapped - row).abs()).fold(f64::INFINITY, f64::min)
            })
            .fold(0.0, f64::max);
        assert!(worst <= 4.0, "压缩列仿射归一后最大偏差 {worst} 超过 4px");
    }

    #[test]
    fn solve_survives_missing_first_row() {
        let base = base_centers();
        let groups = vec![
            ("a".to_owned(), column(&base)),
            ("b".to_owned(), column(&base[1..])),
        ];
        let (rows, _) = solve(&groups, Some(26.0));
        assert_eq!(rows.len(), 13);
        assert!((rows[0] - 70.0).abs() < 1e-6);
    }
}
