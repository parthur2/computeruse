//! `uia.rs` 拆出的两段 Windows-only 实现：UI 树结果构造 + 窗口截图 OCR 取词。
//!
//! 逻辑与拆分前逐字一致；因 `uia.rs` 文件体积余量很小，搬出的辅助函数放在这里。

use super::*;

/// 构造 Windows 平台的 UI 树结果（原 `get_ui_tree` 的 `#[cfg(windows)]` 分支体）。
#[cfg(target_os = "windows")]
pub(super) fn build_ui_tree_result(
    hwnd: Option<u64>,
    keyword: Option<&str>,
    max_depth: Option<usize>,
    max_nodes: usize,
    ocr_enabled: bool,
) -> AppResult<UiTreeResult> {
    let hwnd = resolve_hwnd(hwnd, keyword)?;
    let (window_title, tree) = windows_impl::build_tree(hwnd, max_depth, max_nodes)?;
    // 统计元素总数 + 最大深度
    let mut element_count = 0usize;
    let mut max_reached = 0usize;
    let mut flat: HashMap<String, UiElement> = HashMap::new();
    count_and_flatten(&tree, 1, &mut element_count, &mut max_reached, &mut flat);
    // 写入会话缓存（供 element_id 反查）
    let mut store = snapshot_store()
        .lock()
        .map_err(|_| AppError::Storage("UI 树缓存锁获取失败".to_owned()))?;
    *store = Some(UiTreeSnapshot {
        elements: flat,
        window_hwnd: hwnd,
    });
    drop(store);

    // A-63：窗口屏幕原点 + OCR 文本区域合并（OCR 失败降级为空，不影响主流程）
    let (window_x, window_y) = windows_impl::window_origin(hwnd);
    let (screenshot_path, text_overlays) = if ocr_enabled {
        ocr_text_overlays(hwnd, window_x, window_y)
    } else {
        (None, Vec::new())
    };

    // 结构化文字汇总（先算再 move：tree 后面要整个搬进结果里）
    let window_text = collect_window_text(&tree, 8000);

    Ok(UiTreeResult {
        window_hwnd: hwnd,
        window_title,
        element_count,
        max_depth: max_reached,
        tree,
        window_x,
        window_y,
        screenshot_path,
        text_overlays,
        text: window_text,
    })
}

/// 读元素的**实际文字内容**：TextPattern（正文）→ ValuePattern（输入框当前值）。
///
/// 🔴 为什么不能只靠 `CurrentName`：那是**可访问名**（控件标签）—— 记事本编辑区的
///    name 是「文本编辑器」，里面打的字一个字都读不到。TextPattern 才是正文。
#[cfg(target_os = "windows")]
pub(super) fn element_text(
    element: &windows::Win32::UI::Accessibility::IUIAutomationElement,
) -> String {
    use windows::Win32::UI::Accessibility::{
        IUIAutomationTextPattern, IUIAutomationValuePattern, UIA_TextPatternId, UIA_ValuePatternId,
    };
    const MAX_CHARS: usize = 200;

    if let Ok(pattern) = unsafe {
        element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
    } {
        if let Ok(range) = unsafe { pattern.DocumentRange() } {
            if let Ok(text) = unsafe { range.GetText(-1) } {
                let value = text.to_string();
                if !value.trim().is_empty() {
                    return value.chars().take(MAX_CHARS).collect();
                }
            }
        }
    }
    if let Ok(pattern) = unsafe {
        element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
    } {
        if let Ok(value) = unsafe { pattern.CurrentValue() } {
            let text = value.to_string();
            if !text.trim().is_empty() {
                return text.chars().take(MAX_CHARS).collect();
            }
        }
    }
    String::new()
}

/// 截取窗口并 OCR 识别文本区域，坐标转屏幕绝对坐标。
/// 任何失败均降级：截图失败返回 (None, [])，OCR 失败仅保留截图。
/// 降级均打日志留痕，便于区分"窗口无文字"与"OCR 引擎故障"（A-63 错误机制完善）。
#[cfg(target_os = "windows")]
pub(super) fn ocr_text_overlays(
    hwnd: u64,
    win_x: i32,
    win_y: i32,
) -> (Option<String>, Vec<TextPosition>) {
    use base64::Engine;
    // 走统一取帧路由：Chromium/WebView2 走 CDP，原生 Win32 走 PrintWindow
    // （直接调 `capture_window` 会绕过 CDP 分支，Chromium 上只会拿到背景层）
    let shot = match crate::computeruse::screen_capture::capture_for_window(hwnd) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("[uia] ui_tree OCR 降级：窗口截图失败（hwnd={hwnd:#x}）: {e}");
            return (None, Vec::new());
        }
    };
    let base64_png = shot.base64;
    // base64 → 原始 PNG bytes → 临时文件（OCR 只吃文件路径）
    let png_data = match base64::engine::general_purpose::STANDARD.decode(&base64_png) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[uia] ui_tree OCR 降级：base64 解码截图失败: {e}");
            return (None, Vec::new());
        }
    };
    // A-63：截图落盘 data/capture/，工具结果只返回路径，避免超大 base64 撑爆 LLM 上下文
    let saved_path = save_window_shot(&png_data);
    let Some(blocks) = ocr_recognize(&png_data) else {
        return (saved_path, Vec::new());
    };
    // capture_window 返回窗口内相对坐标 → 加窗口屏幕原点转绝对坐标（与 UIA rect 一致）
    let overlays = blocks
        .into_iter()
        .map(|mut p| {
            p.left += win_x;
            p.right += win_x;
            p.top += win_y;
            p.bottom += win_y;
            p.x += win_x;
            p.y += win_y;
            p
        })
        .collect();
    (saved_path, overlays)
}

/// `ocr_recognize` 的识别段：临时图片落盘 → OCR → 清理；任何失败返回 `None`。
#[cfg(target_os = "windows")]
fn ocr_recognize(png_data: &[u8]) -> Option<Vec<TextPosition>> {
    let tmp = match crate::computeruse::ocr_adapter::save_temp_image(png_data) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("[uia] ui_tree OCR 降级：临时图片保存失败: {e}");
            return None;
        }
    };
    let blocks = match crate::computeruse::ocr_adapter::recognize_all_text(&tmp.to_string_lossy()) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[uia] ui_tree OCR 降级：OCR 识别失败: {e}");
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
    };
    let _ = std::fs::remove_file(&tmp);
    Some(blocks)
}
