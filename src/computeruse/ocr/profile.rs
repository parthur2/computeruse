//! 版面 profile：内置 JSON → 归一化版面，并按实际图片尺寸缩放。
//! profile 只声明结构（几栏、栏的 x 范围、可选列名与行容差），列与行的具体几何由检测块推导。

use std::path::{Path, PathBuf};

use super::types::{Column, Layout};

/// 带状复核的缺省放大倍率。
const DEFAULT_BAND_SCALE: f64 = 4.0;

/// 列出内置 profile 名（目录下的 *.json，去掉后缀后排序）。
/// 参数 dir：profile 目录；返回 profile 名列表（目录不存在则为空）。
pub fn available(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return names,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|value| value.to_str()) != Some("json") {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|value| value.to_str()) {
            names.push(stem.to_owned());
        }
    }
    names.sort();
    names
}

/// 把 profile 参数解析成版面：None/空/auto 走自动推导，名字读内置文件。
/// 参数 spec：profile 名（None/空/"auto" = 自动版面）；返回版面。
pub fn load(spec: Option<&str>) -> Result<Layout, String> {
    load_from_dir(spec, &default_dir())
}

/// 从指定目录读 profile 文件并归一化。
/// 参数 spec：profile 名（None/空/"auto" = 自动版面）；dir：profile 目录；返回版面。
pub fn load_from_dir(spec: Option<&str>, dir: &Path) -> Result<Layout, String> {
    let name = spec.unwrap_or("");
    if name.is_empty() || name == "auto" {
        return Ok(Layout { name: "auto".to_owned(), auto: true, ..Layout::default() });
    }
    let path = dir.join(format!("{name}.json"));
    if !path.is_file() {
        let list = available(dir);
        let hint = if list.is_empty() { "无".to_owned() } else { list.join(", ") };
        return Err(format!("未知 profile: {name}（内置：{hint}）"));
    }
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("读取 profile 失败：{}（{error}）", path.display()))?;
    let layout: Layout = serde_json::from_str(&raw)
        .map_err(|error| format!("profile 解析失败：{}（{error}）", path.display()))?;
    normalize(layout, name)
}

/// 补齐缺省键、把几何字段转成 float，并校验栏声明（列与行可以留空由推导补）。
/// 参数 data：解析出的版面；name：profile 名（JSON 里没写名字时用它）；返回归一化版面。
pub fn normalize(mut data: Layout, name: &str) -> Result<Layout, String> {
    if data.name.is_empty() {
        data.name = name.to_owned();
    }
    if data.band_scale == 0.0 {
        data.band_scale = DEFAULT_BAND_SCALE;
    }
    if data.data_y.is_empty() {
        data.data_y = vec![0.0];
    }
    if !data.auto {
        if data.sides.is_empty() {
            return Err("profile 缺少 sides（每栏的 x_range）".to_owned());
        }
        for side in &mut data.sides {
            if side.name.is_empty() {
                side.name = "S".to_owned();
            }
            if side.x_range.is_empty() {
                return Err(format!("profile 的栏 {} 缺少 x_range", side.name));
            }
            side.columns = side
                .columns
                .iter()
                .map(|column| Column { name: column.name.clone(), x: column.x.clone() })
                .collect();
        }
    }
    Ok(data)
}

/// 把参考图几何等比换算到实际图片尺寸（宽高各算一个系数）。
/// 参数 layout：版面；size：实际图片尺寸（宽, 高）；返回换算后的版面。
pub fn scaled(layout: &Layout, size: (u32, u32)) -> Layout {
    let (width, height) = (size.0 as f64, size.1 as f64);
    let reference = layout.reference_size;
    let mut out = layout.clone();
    if reference.width <= 0.0 || reference.height <= 0.0 {
        if out.data_y.is_empty() {
            out.data_y = vec![0.0];
        }
        if out.table_y.is_empty() {
            out.table_y = vec![0.0, height];
        }
        return out;
    }
    let (kx, ky) = (width / reference.width, height / reference.height);
    for side in &mut out.sides {
        side.x_range = side.x_range.iter().map(|value| value * kx).collect();
        side.columns = side
            .columns
            .iter()
            .map(|column| Column {
                name: column.name.clone(),
                x: column.x.iter().map(|value| value * kx).collect(),
            })
            .collect();
        side.rows = side.rows.iter().map(|value| value * ky).collect();
    }
    if out.data_y.is_empty() {
        out.data_y = vec![0.0];
    }
    out.data_y = out.data_y.iter().map(|value| value * ky).collect();
    out.row_tolerance *= ky;
    if out.table_y.is_empty() {
        out.table_y = vec![0.0, reference.height];
    }
    out.table_y = out.table_y.iter().map(|value| value * ky).collect();
    out.bands = out
        .bands
        .iter()
        .map(|band| {
            band.iter()
                .enumerate()
                .map(|(index, value)| if index % 2 == 0 { value * kx } else { value * ky })
                .collect()
        })
        .collect();
    out
}

/// 带状复核的裁剪框：没显式给 bands 时，把每栏按 x 对半切成两条。
/// 参数 layout：版面；返回裁剪框 (x0, y0, x1, y1)。
pub fn band_boxes(layout: &Layout) -> Vec<(f64, f64, f64, f64)> {
    if !layout.bands.is_empty() {
        return layout
            .bands
            .iter()
            .map(|band| {
                (
                    band.first().copied().unwrap_or(0.0),
                    band.get(1).copied().unwrap_or(0.0),
                    band.get(2).copied().unwrap_or(0.0),
                    band.get(3).copied().unwrap_or(0.0),
                )
            })
            .collect();
    }
    let top = layout.table_y.first().copied().unwrap_or(0.0);
    let bottom = layout.table_y.get(1).copied().unwrap_or(0.0);
    let mut boxes: Vec<(f64, f64, f64, f64)> = Vec::new();
    for side in &layout.sides {
        let (left, right) = (side.left(), side.right());
        let middle = (left + right) / 2.0;
        boxes.push((left, top, middle + 10.0, bottom));
        boxes.push((middle - 10.0, top, right, bottom));
    }
    boxes
}

/// 内置 profile 目录：环境变量 → <exeDir>/ocr_profiles。
/// 返回目录路径（上层可改用自己的定位方式，或改用 load_from_dir 传目录）。
pub fn default_dir() -> PathBuf {
    if let Some(path) = std::env::var_os("MEMOC_OCR_PROFILE_DIR") {
        return PathBuf::from(path);
    }
    let mut root = std::env::current_exe().unwrap_or_default();
    root.pop();
    root.join("ocr_profiles")
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::grid;

    fn write_profile(dir: &Path, name: &str, body: &str) {
        std::fs::write(dir.join(format!("{name}.json")), body).expect("写 profile 失败");
    }

    #[test]
    fn auto_spec_returns_auto_layout_skeleton() {
        let layout = load_from_dir(None, Path::new(".")).expect("auto 应可加载");
        assert_eq!(layout.name, "auto");
        assert!(layout.auto);
        assert!(layout.sides.is_empty());
        let layout = load_from_dir(Some("auto"), Path::new(".")).expect("auto 应可加载");
        assert!(layout.auto);
    }

    #[test]
    fn unknown_profile_reports_builtin_names() {
        let error = load_from_dir(Some("nope"), Path::new(".")).unwrap_err();
        assert!(error.contains("未知 profile: nope"), "{error}");
    }

    #[test]
    fn load_and_scale_builtin_profile() {
        let dir = tempfile::tempdir().expect("临时目录");
        write_profile(
            dir.path(),
            "demo",
            r#"{"name":"demo","reference_size":{"width":100,"height":50},
                "data_y":[10],"table_y":[5,50],"band_scale":4,
                "sides":[{"name":"L","x_range":[0,100],
                          "columns":[{"name":"code","x":[0,40]},{"name":"res","x":[40,100]}]}]}"#,
        );
        assert_eq!(available(dir.path()), vec!["demo".to_owned()]);
        let layout = load_from_dir(Some("demo"), dir.path()).expect("profile 应可加载");
        assert_eq!(layout.name, "demo");
        assert_eq!(layout.band_scale, 4.0);
        assert_eq!(layout.data_y, vec![10.0]);
        assert_eq!(layout.sides.len(), 1);
        assert_eq!(layout.sides[0].columns[1].name, "res");
        let scaled = scaled(&layout, (200, 100));
        assert_eq!(scaled.sides[0].x_range, vec![0.0, 200.0]);
        assert_eq!(scaled.sides[0].columns[1].x, vec![80.0, 200.0]);
        assert_eq!(scaled.data_y, vec![20.0]);
        assert_eq!(scaled.table_y, vec![10.0, 100.0]);
    }

    #[test]
    fn band_boxes_use_explicit_bands_then_split_sides() {
        let dir = tempfile::tempdir().expect("临时目录");
        write_profile(
            dir.path(),
            "bands",
            r#"{"reference_size":{"width":100,"height":50},"table_y":[5,50],
                "bands":[[0,5,50,50]],
                "sides":[{"name":"L","x_range":[0,100]}]}"#,
        );
        let layout = load_from_dir(Some("bands"), dir.path()).expect("profile 应可加载");
        assert_eq!(band_boxes(&layout), vec![(0.0, 5.0, 50.0, 50.0)]);
        let auto = grid::auto_layout((400, 200));
        assert_eq!(
            band_boxes(&auto),
            vec![(0.0, 0.0, 210.5, 200.0), (190.5, 0.0, 401.0, 200.0)]
        );
    }

    #[test]
    fn scaled_keeps_geometry_when_reference_size_missing() {
        let layout = Layout::default();
        let out = scaled(&layout, (800, 400));
        assert_eq!(out.reference_size.width, 0.0);
        assert_eq!(out.data_y, vec![0.0]);
        assert_eq!(out.table_y, vec![0.0, 400.0]);
    }

    #[test]
    fn scaled_scales_auto_layout_geometry() {
        let layout = grid::auto_layout((400, 200));
        let out = scaled(&layout, (800, 400));
        assert_eq!(out.sides[0].x_range, vec![0.0, 802.0]);
        assert_eq!(out.data_y, vec![0.0]);
        assert_eq!(out.table_y, vec![0.0, 400.0]);
    }
}
