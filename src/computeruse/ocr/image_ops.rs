//! 图像基础算子：解码、缩放、灰度、暗像素掩码、连通域。
//! 只做表格抽取真正用到的几件事，其余（去阴影/自动对比度）在管线里从未被调用，不移植。

use image::{GrayImage, RgbImage};

/// 解码本地图片（PNG/JPEG）；失败时给出可读原因。
pub fn load(path: &std::path::Path) -> Result<RgbImage, String> {
    image::open(path)
        .map(|value| value.to_rgb8())
        .map_err(|error| format!("图片无法解码：{}（{error}）", path.display()))
}

/// 裁剪矩形（超出边界的部分裁掉）；结果为空时返回 None。
pub fn crop(image: &RgbImage, rect: (i32, i32, i32, i32)) -> Option<RgbImage> {
    let (width, height) = (image.width() as i32, image.height() as i32);
    let left = rect.0.max(0).min(width);
    let top = rect.1.max(0).min(height);
    let right = rect.2.max(0).min(width);
    let bottom = rect.3.max(0).min(height);
    if right <= left || bottom <= top {
        return None;
    }
    let mut buffer = image.clone();
    let cropped = image::imageops::crop_imm(
        &mut buffer,
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    );
    Some(cropped.to_image())
}

/// 双线性缩放（对齐 OpenCV INTER_LINEAR 的半像素中心口径）。
pub fn resize_bilinear(image: &RgbImage, width: u32, height: u32) -> RgbImage {
    if width == 0 || height == 0 {
        return RgbImage::new(0, 0);
    }
    let source = image.as_raw();
    let (src_w, src_h) = (image.width() as f32, image.height() as f32);
    let mut out = vec![0u8; (width as usize) * (height as usize) * 3];
    for y in 0..height {
        let src_y = ((y as f32 + 0.5) * src_h / height as f32 - 0.5).clamp(0.0, src_h - 1.0);
        let y0 = src_y.floor();
        let y1 = (y0 + 1.0).min(src_h - 1.0);
        let wy = src_y - y0;
        for x in 0..width {
            let src_x = ((x as f32 + 0.5) * src_w / width as f32 - 0.5).clamp(0.0, src_w - 1.0);
            let x0 = src_x.floor();
            let x1 = (x0 + 1.0).min(src_w - 1.0);
            let wx = src_x - x0;
            let base = (y as usize) * (width as usize) * 3 + (x as usize) * 3;
            for channel in 0..3 {
                let p00 = source[(y0 as usize * src_w as usize + x0 as usize) * 3 + channel] as f32;
                let p01 = source[(y0 as usize * src_w as usize + x1 as usize) * 3 + channel] as f32;
                let p10 = source[(y1 as usize * src_w as usize + x0 as usize) * 3 + channel] as f32;
                let p11 = source[(y1 as usize * src_w as usize + x1 as usize) * 3 + channel] as f32;
                let top = p00 + (p01 - p00) * wx;
                let bottom = p10 + (p11 - p10) * wx;
                out[base + channel] = (top + (bottom - top) * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbImage::from_raw(width, height, out).unwrap_or_default()
}

/// 灰度（PIL convert("L") 的 ITU-R 601-2 亮度权重）。
pub fn to_gray(image: &RgbImage) -> GrayImage {
    let mut out = vec![0u8; (image.width() as usize) * (image.height() as usize)];
    let raw = image.as_raw();
    for (index, pixel) in out.iter_mut().enumerate() {
        let base = index * 3;
        *pixel = ((raw[base] as f32 * 0.299
            + raw[base + 1] as f32 * 0.587
            + raw[base + 2] as f32 * 0.114)
            .round()
            .clamp(0.0, 255.0)) as u8;
    }
    GrayImage::from_raw(image.width(), image.height(), out).unwrap_or_default()
}

/// 暗像素掩码：亮度低于阈值的像素为真。
pub fn dark_mask(gray: &GrayImage, threshold: u8) -> Vec<bool> {
    gray.as_raw()
        .iter()
        .map(|value| *value < threshold)
        .collect()
}

/// 掩码里墨迹的外接矩形（相对整图坐标）；墨量不足时返回 None。
pub fn ink_box(gray: &GrayImage, rect: (i32, i32, i32, i32), margin: i32, min_pixels: usize) -> Option<(i32, i32, i32, i32)> {
    let (width, height) = (gray.width() as i32, gray.height() as i32);
    let left = (rect.0 + margin).max(0);
    let top = (rect.1 + margin).max(0);
    let right = (rect.2 - margin).min(width);
    let bottom = (rect.3 - margin).min(height);
    if right <= left || bottom <= top {
        return None;
    }
    let mut count = 0usize;
    let mut min_x = right;
    let mut min_y = bottom;
    let mut max_x = left;
    let mut max_y = top;
    for y in top..bottom {
        for x in left..right {
            if gray.get_pixel(x as u32, y as u32)[0] < 140 {
                count += 1;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    if count < min_pixels {
        return None;
    }
    Some((min_x, min_y, max_x + 1, max_y + 1))
}

/// 8 邻接连通域：返回每个连通域的像素点集合（按扫描序）。
pub fn connected_components(mask: &[bool], width: usize, height: usize) -> Vec<Vec<(i32, i32)>> {
    let mut visited = vec![false; mask.len()];
    let mut groups = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || visited[start] {
            continue;
        }
        let mut stack = vec![start];
        let mut group = Vec::new();
        visited[start] = true;
        while let Some(index) = stack.pop() {
            let x = index % width;
            let y = index / width;
            group.push((x as i32, y as i32));
            for dy in -1..=1i32 {
                for dx in -1..=1i32 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx >= width as i32 || ny >= height as i32 {
                        continue;
                    }
                    let next = ny as usize * width + nx as usize;
                    if mask[next] && !visited[next] {
                        visited[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        group.sort_unstable();
        groups.push(group);
    }
    groups
}
