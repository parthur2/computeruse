//! 几何算子：凸包、最小外接矩形、多边形填充均值、透视变换、旋转变换。
//! 全部对齐 OpenCV 的行为口径 —— 检测框差一个像素就会传导到识别质量。

use image::RgbImage;

/// 二维点（浮点，像素坐标）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    /// 构造点。
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// 两点的叉积（>0 表示左转）。
pub fn cross(origin: Point, first: Point, second: Point) -> f32 {
    (first.x - origin.x) * (second.y - origin.y) - (first.y - origin.y) * (second.x - origin.x)
}

/// 凸包（Andrew 单调链）；点数少于 3 时原样返回。
///
/// 参数：points 为待求凸包的点集（允许乱序与重复）。
pub fn convex_hull(points: &[Point]) -> Vec<Point> {
    let mut sorted = points.to_vec();
    sorted.sort_by(|left, right| {
        left.x
            .partial_cmp(&right.x)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(left.y.partial_cmp(&right.y).unwrap_or(std::cmp::Ordering::Equal))
    });
    sorted.dedup_by(|left, right| left.x == right.x && left.y == right.y);
    if sorted.len() < 3 {
        return sorted;
    }
    let mut lower = build_half(&sorted);
    let mut upper = build_half(&sorted.iter().rev().copied().collect::<Vec<Point>>());
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// 单调链的一侧（保留左转点；共线点也保留 —— 候选朝向多一个，最小外接矩形才不会被漏掉）。
fn build_half(points: &[Point]) -> Vec<Point> {
    let mut half: Vec<Point> = Vec::with_capacity(points.len());
    for point in points {
        while half.len() >= 2 && cross(half[half.len() - 2], half[half.len() - 1], *point) < 0.0 {
            half.pop();
        }
        half.push(*point);
    }
    half
}

/// 沿给定方向的外接矩形（面积 + 四角）。
///
/// 参数：hull 为凸包点；direction 为该方向的单位向量。
fn oriented_box(hull: &[Point], direction: Point) -> (f32, [Point; 4]) {
    let across = Point::new(-direction.y, direction.x);
    let mut along_min = f32::MAX;
    let mut along_max = f32::MIN;
    let mut across_min = f32::MAX;
    let mut across_max = f32::MIN;
    for point in hull {
        let along = point.x * direction.x + point.y * direction.y;
        let side = point.x * across.x + point.y * across.y;
        along_min = along_min.min(along);
        along_max = along_max.max(along);
        across_min = across_min.min(side);
        across_max = across_max.max(side);
    }
    let corners = [
        combine(along_min, across_min, direction, across),
        combine(along_max, across_min, direction, across),
        combine(along_max, across_max, direction, across),
        combine(along_min, across_max, direction, across),
    ];
    ((along_max - along_min) * (across_max - across_min), corners)
}

/// 由两个正交基与投影坐标还原点。
fn combine(along: f32, across: f32, direction: Point, other: Point) -> Point {
    Point::new(
        along * direction.x + across * other.x,
        along * direction.y + across * other.y,
    )
}

/// 最小面积外接矩形（等价 OpenCV minAreaRect 的旋转卡壳）。
///
/// 参数：points 为点集；返回矩形四角与边长（顺序未归一，用 order_clockwise 归一）。
pub fn min_area_rect(points: &[Point]) -> Option<Rect> {
    let hull = convex_hull(points);
    if hull.len() < 2 {
        return None;
    }
    if hull.len() == 2 {
        return segment_box(hull[0], hull[1]);
    }
    let mut best: Option<(f32, [Point; 4])> = None;
    for index in 0..hull.len() {
        let start = hull[index];
        let end = hull[(index + 1) % hull.len()];
        let delta = Point::new(end.x - start.x, end.y - start.y);
        let length = (delta.x * delta.x + delta.y * delta.y).sqrt();
        if length < 1e-6 {
            continue;
        }
        let direction = Point::new(delta.x / length, delta.y / length);
        let (area, corners) = oriented_box(&hull, direction);
        let better = match &best {
            Some((value, _)) => area < *value,
            None => true,
        };
        if better {
            best = Some((area, corners));
        }
    }
    best.map(|(_, corners)| {
        let width = (corners[1].x - corners[0].x).hypot(corners[1].y - corners[0].y);
        let height = (corners[3].x - corners[0].x).hypot(corners[3].y - corners[0].y);
        Rect {
            corners,
            width,
            height,
        }
    })
}

/// 矩形（四角 + 边长）。
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub corners: [Point; 4],
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// 短边长度（OpenCV get_mini_boxes 的 sside）。
    pub fn short_side(&self) -> f32 {
        self.width.min(self.height)
    }
}

/// 两点构成的退化矩形（线段）。
fn segment_box(first: Point, second: Point) -> Option<Rect> {
    let delta = Point::new(second.x - first.x, second.y - first.y);
    let length = (delta.x * delta.x + delta.y * delta.y).sqrt();
    if length < 1e-6 {
        return None;
    }
    let direction = Point::new(delta.x / length, delta.y / length);
    let across = Point::new(-direction.y, direction.x);
    let corners = [
        combine(0.0, 0.0, direction, across),
        combine(length, 0.0, direction, across),
        combine(length, 0.0, direction, across),
        combine(0.0, 0.0, direction, across),
    ];
    Some(Rect {
        corners,
        width: length,
        height: 0.0,
    })
}

/// 按「左上、右上、右下、左下」重排四点（对齐 order_points_clockwise）。
///
/// 参数：points 为四个角点（顺序任意）。
pub fn order_clockwise(points: &[Point]) -> [Point; 4] {
    let mut sorted = points.to_vec();
    sorted.sort_by(|left, right| {
        left.x
            .partial_cmp(&right.x)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut left = [sorted[0], sorted[1]];
    let mut right = [sorted[2], sorted[3]];
    left.sort_by(|first, second| {
        first
            .y
            .partial_cmp(&second.y)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    right.sort_by(|first, second| {
        first
            .y
            .partial_cmp(&second.y)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    [left[0], right[0], right[1], left[1]]
}

/// 2×2 结构元膨胀（对齐 cv2.dilate + np.array([[1,1],[1,1]])）。
///
/// 参数：mask 为布尔掩码；width/height 为其尺寸。
pub fn dilate_2x2(mask: &[bool], width: usize, height: usize) -> Vec<bool> {
    let mut out = vec![false; mask.len()];
    for y in 0..height {
        for x in 0..width {
            let mut value = mask[y * width + x];
            if y > 0 {
                value |= mask[(y - 1) * width + x];
            }
            if x > 0 {
                value |= mask[y * width + x - 1];
            }
            if y > 0 && x > 0 {
                value |= mask[(y - 1) * width + x - 1];
            }
            out[y * width + x] = value;
        }
    }
    out
}

/// 多边形内概率均值（对齐 cv2.fillPoly + cv2.mean 的 box_score_fast）。
///
/// 参数：prob 为概率图（行优先）；width/height 为其尺寸；polygon 为多边形顶点。
pub fn polygon_mean(prob: &[f32], width: usize, height: usize, polygon: &[Point]) -> f32 {
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut min_y = f32::MAX;
    let mut max_y = f32::MIN;
    for point in polygon {
        min_x = min_x.min(point.x);
        max_x = max_x.max(point.x);
        min_y = min_y.min(point.y);
        max_y = max_y.max(point.y);
    }
    let x_min = min_x.floor().max(0.0).min(width as f32 - 1.0) as usize;
    let x_max = max_x.ceil().max(0.0).min(width as f32 - 1.0) as usize;
    let y_min = min_y.floor().max(0.0).min(height as f32 - 1.0) as usize;
    let y_max = max_y.ceil().max(0.0).min(height as f32 - 1.0) as usize;
    let local: Vec<Point> = polygon
        .iter()
        .map(|point| Point::new(point.x - x_min as f32, point.y - y_min as f32))
        .collect();
    let mut total = 0.0f64;
    let mut count = 0u64;
    for y in y_min..=y_max {
        for x in x_min..=x_max {
            if !inside_polygon(&local, x as f32 - x_min as f32 + 0.5, y as f32 - y_min as f32 + 0.5) {
                continue;
            }
            total += prob[y * width + x] as f64;
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        (total / count as f64) as f32
    }
}

/// 点是否在多边形内（奇偶规则，边界算在内）。
///
/// 参数：polygon 为多边形顶点；x/y 为待判定点。
pub fn inside_polygon(polygon: &[Point], x: f32, y: f32) -> bool {
    let mut inside = false;
    let count = polygon.len();
    if count < 3 {
        return false;
    }
    let mut previous = polygon[count - 1];
    for current in polygon.iter() {
        if is_on_segment(previous, *current, x, y) {
            return true;
        }
        let straddles = (previous.y > y) != (current.y > y);
        if straddles {
            let edge_x = (current.x - previous.x) * (y - previous.y) / (current.y - previous.y)
                + previous.x;
            if x < edge_x {
                inside = !inside;
            }
        }
        previous = *current;
    }
    inside
}

/// 点是否落在线段上。
fn is_on_segment(start: Point, end: Point, x: f32, y: f32) -> bool {
    let area = (end.x - start.x) * (y - start.y) - (end.y - start.y) * (x - start.x);
    if area.abs() > 1e-4 {
        return false;
    }
    x >= start.x.min(end.x) - 1e-4
        && x <= start.x.max(end.x) + 1e-4
        && y >= start.y.min(end.y) - 1e-4
        && y <= start.y.max(end.y) + 1e-4
}

/// 三次插值权重（Keys 核，a = -0.75，与 OpenCV 的 INTER_CUBIC 同族）。
///
/// 参数：fraction 为采样点的小数部分；返回四个抽头（x0-1 / x0 / x0+1 / x0+2）的权重。
/// 四个权重之和恒为 1 —— 写错会让整幅图反相，识别直接读错。
fn cubic_weights(fraction: f32) -> [f32; 4] {
    let a = -0.75f32;
    let inverse = 1.0 - fraction;
    [
        a * fraction * inverse * inverse,
        1.0 - (a + 3.0) * fraction * fraction + (a + 2.0) * fraction * fraction * fraction,
        -a * fraction + (2.0 * a + 3.0) * fraction * fraction
            - (a + 2.0) * fraction * fraction * fraction,
        a * fraction * fraction * inverse,
    ]
}

/// 透视变换裁剪（对齐 cv2.warpPerspective + INTER_CUBIC + BORDER_REPLICATE）。
///
/// 参数：src 为源图；quad 为源图四点（左上、右上、右下、左下）；out_width/out_height 为输出尺寸。
pub fn warp_perspective(
    src: &RgbImage,
    quad: &[Point; 4],
    out_width: u32,
    out_height: u32,
) -> RgbImage {
    let destination = [
        Point::new(0.0, 0.0),
        Point::new(out_width as f32, 0.0),
        Point::new(out_width as f32, out_height as f32),
        Point::new(0.0, out_height as f32),
    ];
    let matrix = solve_homography(destination, *quad);
    let mut out = vec![0u8; (out_width as usize) * (out_height as usize) * 3];
    let (src_w, src_h) = (src.width() as i32, src.height() as i32);
    let raw = src.as_raw();
    for y in 0..out_height as i32 {
        for x in 0..out_width as i32 {
            let point = project(&matrix, x as f32 + 0.5, y as f32 + 0.5);
            let color = sample_cubic(raw, src_w, src_h, point.x - 0.5, point.y - 0.5);
            let base = (y as usize) * (out_width as usize) * 3 + (x as usize) * 3;
            out[base] = color[0];
            out[base + 1] = color[1];
            out[base + 2] = color[2];
        }
    }
    RgbImage::from_raw(out_width, out_height, out).unwrap_or_default()
}

/// 由四点对应关系解出 3×3 单应矩阵（高斯消元）。
///
/// 参数：source 为源四点；target 为目标四点；返回行主序的 9 个元素。
fn solve_homography(source: [Point; 4], target: [Point; 4]) -> [f32; 9] {
    let mut rows: Vec<[f64; 9]> = Vec::with_capacity(8);
    for index in 0..4 {
        let (sx, sy) = (source[index].x as f64, source[index].y as f64);
        let (tx, ty) = (target[index].x as f64, target[index].y as f64);
        let mut first = [0.0f64; 9];
        first[0] = sx;
        first[1] = sy;
        first[2] = 1.0;
        first[6] = -sx * tx;
        first[7] = -sy * tx;
        first[8] = tx;
        let mut second = [0.0f64; 9];
        second[3] = sx;
        second[4] = sy;
        second[5] = 1.0;
        second[6] = -sx * ty;
        second[7] = -sy * ty;
        second[8] = ty;
        rows.push(first);
        rows.push(second);
    }
    let solution = solve_linear(&mut rows);
    [
        solution[0] as f32,
        solution[1] as f32,
        solution[2] as f32,
        solution[3] as f32,
        solution[4] as f32,
        solution[5] as f32,
        solution[6] as f32,
        solution[7] as f32,
        1.0,
    ]
}

/// 高斯消元解 8 元一次方程组（增广矩阵就地求解）。
fn solve_linear(rows: &mut [[f64; 9]]) -> [f64; 8] {
    let size = rows.len();
    for pivot in 0..size {
        let mut best = pivot;
        for row in (pivot + 1)..size {
            if rows[row][pivot].abs() > rows[best][pivot].abs() {
                best = row;
            }
        }
        rows.swap(pivot, best);
        let head = rows[pivot][pivot];
        if head.abs() < 1e-12 {
            continue;
        }
        for column in pivot..=size {
            rows[pivot][column] /= head;
        }
        for row in 0..size {
            if row == pivot {
                continue;
            }
            let factor = rows[row][pivot];
            if factor.abs() < 1e-12 {
                continue;
            }
            for column in pivot..=size {
                rows[row][column] -= factor * rows[pivot][column];
            }
        }
    }
    let mut out = [0.0f64; 8];
    for index in 0..8 {
        out[index] = rows[index][size];
    }
    out
}

/// 用单应矩阵把像素坐标映射到源图坐标。
fn project(matrix: &[f32; 9], x: f32, y: f32) -> Point {
    let w = matrix[6] * x + matrix[7] * y + matrix[8];
    if w.abs() < 1e-12 {
        return Point::new(0.0, 0.0);
    }
    Point::new(
        (matrix[0] * x + matrix[1] * y + matrix[2]) / w,
        (matrix[3] * x + matrix[4] * y + matrix[5]) / w,
    )
}

/// 双三次采样一个像素（越界按边缘复制）。
///
/// 参数：raw 为源图像素数据；width/height 为源图尺寸；x/y 为采样坐标。
fn sample_cubic(raw: &[u8], width: i32, height: i32, x: f32, y: f32) -> [u8; 3] {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let weights_x = cubic_weights(x - x0 as f32);
    let weights_y = cubic_weights(y - y0 as f32);
    let mut color = [0.0f32; 3];
    for row in 0..4 {
        let sample_y = (y0 - 1 + row as i32).clamp(0, height - 1);
        for column in 0..4 {
            let sample_x = (x0 - 1 + column as i32).clamp(0, width - 1);
            let weight = weights_x[column] * weights_y[row];
            let base = (sample_y as usize * width as usize + sample_x as usize) * 3;
            for channel in 0..3 {
                color[channel] += weight * raw[base + channel] as f32;
            }
        }
    }
    [
        color[0].round().clamp(0.0, 255.0) as u8,
        color[1].round().clamp(0.0, 255.0) as u8,
        color[2].round().clamp(0.0, 255.0) as u8,
    ]
}

/// 逆时针旋转 90°（对齐 np.rot90）。
///
/// 参数：image 为源图。
pub fn rotate_90_ccw(image: &RgbImage) -> RgbImage {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut out = vec![0u8; width * height * 3];
    let raw = image.as_raw();
    for y in 0..height {
        for x in 0..width {
            let base = (y * width + x) * 3;
            let target_x = y;
            let target_y = width - 1 - x;
            let target = (target_y * height + target_x) * 3;
            out[target] = raw[base];
            out[target + 1] = raw[base + 1];
            out[target + 2] = raw[base + 2];
        }
    }
    RgbImage::from_raw(height as u32, width as u32, out).unwrap_or_default()
}

/// 旋转 180°（对齐 cv2.ROTATE_180）。
///
/// 参数：image 为源图。
pub fn rotate_180(image: &RgbImage) -> RgbImage {
    let (width, height) = (image.width() as usize, image.height() as usize);
    let mut out = vec![0u8; width * height * 3];
    let raw = image.as_raw();
    for y in 0..height {
        for x in 0..width {
            let base = (y * width + x) * 3;
            let target = ((height - 1 - y) * width + (width - 1 - x)) * 3;
            out[target] = raw[base];
            out[target + 1] = raw[base + 1];
            out[target + 2] = raw[base + 2];
        }
    }
    RgbImage::from_raw(image.width(), image.height(), out).unwrap_or_default()
}
