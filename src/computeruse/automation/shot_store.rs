//! 截图的落盘与结果装配。
//!
//! 与 [`super::capture`] 的分工：那边只负责「怎么取到这一帧」，这里负责
//! 「取到之后存到哪、给模型回什么」。分开放是因为两者的变化理由完全不同 ——
//! 取帧跟着窗口类型 / CDP / 显示驱动走，落盘跟着「当前项目在哪、要不要带回 base64」走。
//!
//! ## 落盘位置：`<项目根>/tmp/screenshot/*.jpg`
//!
//! 「项目根」由**宿主**按会话注入（`DesktopRequest.project_root`，模型填的同名键会被
//! 覆盖）：sidecar 是常驻进程，不知道当前会话在说哪个项目 —— 同一个宿主里两个项目
//! 同时跑时，各自的项目根不同，截图不能互相串。
//!
//! ## 为什么默认不回 base64
//!
//! 2026-10-02 事故：三次整屏 base64（514,794 / 527,972 / 545,148 字符）被原样回灌
//! 进对话历史，把 131,072 窗口的请求顶到 1,048,570 token，上游直接
//! `finish_reason=length` + `completion_tokens=0` ⇒ **那一轮一个字的总结都没有产出**。
//!
//! 所以默认只回**路径 + 元信息**（`inline` 缺省 false）；确实要看图时显式
//! `"inline": true`（并优先配 `cap_type=3` 把范围缩到必要的那一小块）。
//!
//! ## 磁盘配额
//!
//! 一次 GUI 取证很容易几十上百张图。不做治理的话 `tmp/screenshot` 会静默涨到几个 GB。
//! 这里按**文件数**淘汰（保留最近 [`MAX_SHOTS`] 张，按修改时间删最旧的）。

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::common::{AppError, AppResult};
use super::super::screen_capture::{self, ScreenshotResult};
use super::types::CapType;

/// `tmp/screenshot` 里最多保留多少张（超出时按修改时间删最旧的）
pub const MAX_SHOTS: usize = 200;

/// 落盘子目录（相对项目根）
pub const SUBDIR: &str = "tmp/screenshot";

/// 取帧结果 → 落盘 → 装配成给模型的 `data` 负载。
pub(super) fn build_result(
    request: &super::DesktopRequest,
    cap_type: CapType,
    shot: &ScreenshotResult,
    root: &Path,
) -> AppResult<Value> {
    let dir = root.join(SUBDIR);
    std::fs::create_dir_all(&dir)
        .map_err(|e| AppError::Storage(format!("[shot_dir_failed] 创建截图目录失败: {e}")))?;

    let file_name = file_name_of(request, cap_type);
    let dest = dir.join(&file_name);
    let jpeg = encode_jpeg(&shot.base64)?;
    std::fs::write(&dest, &jpeg)
        .map_err(|e| AppError::Storage(format!("[shot_write_failed] 写入截图失败: {e}")))?;
    prune(&dir);

    Ok(json!({
        "path": format!("{SUBDIR}/{}", &file_name),
        "absolute_path": dest.to_string_lossy(),
        "file_name": &file_name,
        "format": "jpeg",
        "bytes": jpeg.len(),
        "width": shot.width,
        "height": shot.height,
        "channel": shot.channel,
        "cap_type": cap_type.as_u8(),
        "screen_no": request.screen_no.unwrap_or(0),
        "inline": request.inline.unwrap_or(false),
        "base64": pick_base64(request, shot),
    }))
}

/// PNG base64 → JPEG 字节。
///
/// 为什么要解码重编码：取帧接口统一返回 PNG（无损，`find` 的 OCR 也用它），
/// 而落盘要 JPEG —— 同样一张桌面 UI，PNG 常是 300~800 KB，JPEG q85 只有 60~150 KB。
fn encode_jpeg(png_base64: &str) -> AppResult<Vec<u8>> {
    use base64::Engine;
    let png = base64::engine::general_purpose::STANDARD
        .decode(png_base64)
        .map_err(|e| AppError::Storage(format!("[shot_decode_failed] 解码截图失败: {e}")))?;
    let image = screenshots::image::load_from_memory(&png)
        .map_err(|e| AppError::Storage(format!("[shot_decode_failed] 解图失败: {e}")))?;
    screen_capture::image_to_jpeg_bytes(&image.to_rgba8())
}

/// 落盘根目录：有项目根就用它，**没有就落到系统临时目录**。
///
/// 为什么不直接失败：sidecar 也会被单独调起（CLI 集成测试 / 手工排查），
/// 那时「没有项目」是常态而不是错误，让它炸掉等于把一条可用能力变成硬失败。
/// 为什么不写进程 cwd：sidecar 的 cwd 由宿主决定（`tauri dev` 下是 `src-tauri`），
/// 图会散落到源码目录里，谁也找不到。
pub fn screenshot_root(project_root: Option<&str>) -> PathBuf {
    match project_root.map(str::trim).filter(|s| !s.is_empty()) {
        Some(root) => PathBuf::from(root),
        None => std::env::temp_dir().join("memochat-desktop-shots"),
    }
}

/// 文件名：`cap<方式>_<毫秒时间戳>.jpg`，或模型指定的名字（**只取文件名部分**）。
///
/// 为什么不能用模型给的整个 `path`：目录必须落在宿主注入的项目根里，
/// 否则一句 `"path": "C:\\Windows\\x.jpg"` 就能把图写到项目外任何地方。
fn file_name_of(request: &super::DesktopRequest, cap_type: CapType) -> String {
    let stem = request
        .path
        .as_deref()
        .map(stem_of)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("cap{}_{}", cap_type.as_u8(), millis_stamp()));
    format!("{}.jpg", sanitize_stem(&stem))
}

fn stem_of(raw: &str) -> String {
    let name = Path::new(raw)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    Path::new(&name)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or(name)
}

/// 文件名清洗：只留 `[A-Za-z0-9._-]`（Windows 非法字符与路径分隔符一律换成 `_`）
fn sanitize_stem(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '_' | '-' => c,
            _ => '_',
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', ' ']).to_string();
    if trimmed.is_empty() {
        format!("cap_{}", millis_stamp())
    } else {
        trimmed
    }
}

fn millis_stamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    format!("{millis}")
}

/// `inline` 显式为真时才回灌 base64 —— 这是那条事故的止血阀，别默认打开。
fn pick_base64(request: &super::DesktopRequest, shot: &ScreenshotResult) -> Option<String> {
    if request.inline.unwrap_or(false) {
        Some(shot.base64.clone())
    } else {
        None
    }
}

/// 超配额时删最旧的 —— 只删本目录里的 `.jpg`，绝不递归、不碰别的东西。
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut shots: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("jpg"))
        .filter_map(|p| {
            let mtime = std::fs::metadata(&p).and_then(|m| m.modified()).ok()?;
            Some((mtime, p))
        })
        .collect();
    if shots.len() <= MAX_SHOTS {
        return;
    }
    shots.sort_by(|a, b| a.0.cmp(&b.0));
    let drop_count = shots.len() - MAX_SHOTS;
    for (_, path) in shots.into_iter().take(drop_count) {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_of(json: serde_json::Value) -> super::super::DesktopRequest {
        serde_json::from_value(json).expect("测试用的入参应能解析")
    }

    /// 🔴 安全用例：目录由宿主的项目根决定，**模型说了不算** ——
    /// 哪怕它写 `path: "C:\Windows\evil.jpg"`，落下来也只能是 `evil.jpg`。
    #[test]
    fn only_the_file_name_part_survives() {
        let request = request_of(serde_json::json!({
            "action": "capture", "path": "C:\\Windows\\System32\\evil.jpg"
        }));
        assert_eq!(file_name_of(&request, CapType::Screen), "evil.jpg");

        let request = request_of(serde_json::json!({
            "action": "capture", "path": "../../../../outside/escape.png"
        }));
        assert_eq!(
            file_name_of(&request, CapType::Window),
            "escape.jpg",
            "目录分隔符与上级引用都要被吃掉，扩展名统一 jpg"
        );
    }

    #[test]
    fn illegal_characters_are_replaced_not_dropped() {
        let request = request_of(serde_json::json!({
            "action": "capture", "path": "shot 01/<>:\"|?*.png"
        }));
        let name = file_name_of(&request, CapType::Region);
        assert!(name.ends_with(".jpg"), "扩展名统一为 jpg: {name}");
        assert!(
            !name.contains(['/', '\\', ':', '*', '?', '<', '>', '|']),
            "Windows 非法字符不应残留: {name}"
        );
    }

    #[test]
    fn empty_or_dot_names_fall_back_to_a_generated_stamp() {
        for raw in ["", "   ", ".", "..."] {
            let request = request_of(serde_json::json!({ "action": "capture", "path": raw }));
            let name = file_name_of(&request, CapType::Screen);
            assert!(
                name.starts_with("cap") && name.ends_with(".jpg") && name.len() > 8,
                "空名字应回退到时间戳文件名: {raw:?} => {name}"
            );
        }
    }

    #[test]
    fn without_project_root_the_shots_land_in_the_temp_dir_not_the_source_tree() {
        let fallback = screenshot_root(None);
        assert!(
            fallback.ends_with("memochat-desktop-shots"),
            "无项目根时应落系统临时目录: {}",
            fallback.display()
        );
        let root = screenshot_root(Some("D:\\proj"));
        assert_eq!(root, std::path::PathBuf::from("D:\\proj"));
    }
}
