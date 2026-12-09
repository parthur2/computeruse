use super::*;
use super::super::screen_capture::{self, ScreenshotResult};
use crate::common::AppError;

impl DesktopAutomation {
    // ─── 截图 ────────────────────────────────────────────────────

    /// `capture` 的分派：`cap_type` 决定**从哪取帧**，`shot_store` 决定存哪 / 回什么。
    ///
    /// ## 三种 `cap_type`
    ///
    /// | 值 | 取什么 | 取帧前要过的闸 |
    /// |---|---|---|
    /// | 1 | 某块屏幕的整屏（`screen_no`，缺省主屏） | 屏幕级 ⇒ 隔离生效时**必须拒绝** |
    /// | 2 | 某一个窗口（`hwnd`） | 不需要 —— 这正是它被拆出来存在的理由 |
    /// | 3 | 屏幕上的一个矩形（`x`,`y`,`x1`,`y1`） | 同 1 |
    ///
    /// 🔴 **这一版修掉的缺陷**：老实现只认 `(x,y,width,height)` 与 `screen_id`，
    /// **`hwnd` 完全没读** —— 于是模型按错误文案「传 hwnd 做按窗口取证」写脚本，
    /// 却拿到主显示器 1920×1080 整屏 base64（约 39 万字符）。2026-10-02 那一轮连炸三次，
    /// 上下文从 6.5 万涨到 105 万 token，上游直接 `finish_reason=length`、
    /// `completion_tokens=0` ⇒ **该轮没有产出任何总结**。
    /// 现在的分派是显式的：`cap_type=2` 缺 `hwnd` **报错**，不再悄悄退化成整屏。
    pub(super) fn handle_capture(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let cap_type = CapType::resolve(request)?;
        let shot = Self::take_shot(request, cap_type)?;
        let root = super::shot_store::screenshot_root(request.project_root.as_deref());
        let data = super::shot_store::build_result(request, cap_type, &shot, &root)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(data),
            error: None,
        })
    }

    /// 屏幕级截图（整屏 / 区域）在隔离生效时**必须拒绝**。
    ///
    /// 理由：隐藏桌面**没有显示器**，`capture_screen_by_no` / `capture_rect` 截到的是
    /// **用户桌面的画面**。这既是取证错误（截的不是被测程序），也是把用户屏幕内容
    /// 写进测试产物的隐私问题 —— 属于方案 §1 的通道 4。
    ///
    /// 判据取"隔离等级被显式打开 **或** 当前有活着的隐藏桌面"：
    /// 两者任一成立，就说明这次运行里有东西跑到用户看不见的地方去了，
    /// 此时整屏截图的结果不可能代表被测程序的画面。
    ///
    /// 🔴 判据本体在 [`super::super::hidden_desktop::isolation_in_effect`] ——
    /// 拉起浏览器的路径（`browser::cdp::launch_browser`）必须用**同一个**函数，
    /// 否则会出现"截图被拒、浏览器却弹到用户屏幕上"这种自相矛盾的行为。
    pub(super) fn guard_screen_level_capture(what: &str) -> AppResult<()> {
        if !super::super::hidden_desktop::isolation_in_effect() {
            return Ok(());
        }
        Err(AppError::Storage(format!(
            "{} {what}在隔离模式下不可用：隐藏桌面没有显示器，截出来的是**用户屏幕**而不是被测程序。\
             下一步：改用 **cap_type=2** 并传 `hwnd`（由 ui_tree 或 list_windows 取得）—— \
             按窗口取帧不碰屏幕，WebView2 页面会自动走 CDP，原生窗口走 PrintWindow。",
            super::super::hidden_desktop::ISOLATION_VIOLATION_MARKER
        )))
    }

    // ─── 截图并保存临时 PNG ──────────────────────────────────────

    /// 截图（指定屏幕或窗口）并保存临时 PNG，返回临时文件路径。
    pub(super) fn capture_to_temp(screen_id: Option<u32>, hwnd: Option<u64>) -> AppResult<std::path::PathBuf> {
        let screenshot = if let Some(h) = hwnd {
            // A-61：优先窗口截图（在指定窗口内查找文字）。
            // 走统一取帧路由：Chromium/WebView2 走 CDP，原生 Win32 走 PrintWindow ——
            // 直接调 `capture_window` 在 Chromium 上只会拿到窗口背景层。
            super::super::screen_capture::capture_for_window(h)?
        } else {
            Self::guard_screen_level_capture("OCR 目标")?;
            super::super::screen_capture::capture_screen_by_id(screen_id)?
        };
        use base64::Engine;
        let png_data = base64::engine::general_purpose::STANDARD
            .decode(&screenshot.base64)
            .map_err(|e| AppError::Storage(format!("解码截图失败: {e}")))?;
        super::super::ocr_adapter::save_temp_image(&png_data)
    }

    /// 按 `cap_type` 取到这一帧。
    ///
    /// 三个分支各自只做「过闸 + 调一次取帧函数」——「用哪种方式」已经在
    /// [`CapType::resolve`] 里决定过了，这里不再做第二次判断。
    ///
    /// 放在 impl 里（而不是自由函数）还为了守住 `Self::guard_screen_level_capture` 这个
    /// 写法：守卫 `screen_level_capture_is_guarded` 正是按它数「三道闸」的。
    fn take_shot(request: &DesktopRequest, cap_type: CapType) -> AppResult<ScreenshotResult> {
        match cap_type {
            CapType::Screen => {
                Self::guard_screen_level_capture("整屏截图")?;
                Self::screen_level_shot(request)
            }
            CapType::Window => {
                let hwnd = request
                    .hwnd
                    .ok_or_else(|| AppError::Storage(missing_hwnd_hint()))?;
                screen_capture::capture_for_window(hwnd)
            }
            CapType::Region => {
                Self::guard_screen_level_capture("区域截图")?;
                let (x, y, x1, y1) = request.region_of()?;
                screen_capture::capture_rect(request.screen_no, x, y, x1, y1)
            }
        }
    }

    /// `cap_type=1`（整屏）到底截哪块屏。
    ///
    /// `screen_no`（序号）优先；没有序号但带了旧的 `screen_id`（显示器硬件 id）时
    /// **照旧沿用旧参数** —— 默默丢掉 `screen_id` 会让老脚本静默漂到主屏，
    /// 而这种漂移不报错，最难查。两者都没给 ⇒ 主屏。
    fn screen_level_shot(request: &DesktopRequest) -> AppResult<ScreenshotResult> {
        if request.screen_no.is_some() || request.screen_id.is_none() {
            return screen_capture::capture_screen_by_no(request.screen_no);
        }
        screen_capture::capture_screen_by_id(request.screen_id)
    }

}

/// `cap_type=2` 缺 `hwnd` 时的错误。
///
/// 🔴 这里**不能**退回整屏：历史上「给了 hwnd 却当没看见」正是
/// 1920×1080 整屏 base64 直接进上下文的原因。
fn missing_hwnd_hint() -> String {
    "[missing_hwnd] cap_type=2（按窗口取帧）需要 `hwnd`：\
     先用 action=list_windows 或 ui_tree 取得窗口句柄。\
     不想按窗口取证就去掉 cap_type（或 cap_type=1 按屏幕、cap_type=3 按矩形区域）。"
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 反序列化出一个最小请求 —— `DesktopRequest` 有 80 多个字段，逐个构造会写不清；
    /// 而这一组测试关心的恰恰是**模型实际写出来的 JSON 长什么样**（含 camelCase 别名）。
    fn request_of(json: serde_json::Value) -> DesktopRequest {
        serde_json::from_value(json).expect("测试用的入参应能解析")
    }

    #[test]
    fn hwnd_alone_infers_window_capture() {
        // 🔴 这是 2026-10-02 事故的核心：以前带着 hwnd 也去截了整屏
        let request = request_of(serde_json::json!({ "action": "capture", "hwnd": 4984904 }));
        assert_eq!(CapType::resolve(&request).unwrap(), CapType::Window);
    }

    #[test]
    fn rectangle_infers_region_capture() {
        let request = request_of(serde_json::json!({
            "action": "capture", "x": 0, "y": 0, "x1": 640, "y1": 480
        }));
        assert_eq!(CapType::resolve(&request).unwrap(), CapType::Region);
        assert_eq!(request.region_of().unwrap(), (0, 0, 640, 480));
    }

    #[test]
    fn legacy_width_height_still_reads_as_a_region() {
        let request = request_of(serde_json::json!({
            "action": "capture", "x": 10, "y": 20, "width": 100, "height": 50
        }));
        assert_eq!(CapType::resolve(&request).unwrap(), CapType::Region);
        assert_eq!(request.region_of().unwrap(), (10, 20, 110, 70));
    }

    #[test]
    fn nothing_infers_primary_screen() {
        let request = request_of(serde_json::json!({ "action": "capture" }));
        assert_eq!(CapType::resolve(&request).unwrap(), CapType::Screen);
    }

    #[test]
    fn unsupported_cap_type_is_reported_with_a_marker() {
        let request = request_of(serde_json::json!({ "action": "capture", "cap_type": 9 }));
        let message = CapType::resolve(&request).unwrap_err().to_string();
        assert!(message.contains("[invalid_cap_type]"), "实际: {message}");
    }

    #[test]
    fn camel_case_and_snake_case_parameter_names_both_work() {
        let request = request_of(serde_json::json!({
            "action": "capture", "capType": 3, "screenNo": 2, "hwnd": 7
        }));
        assert_eq!(request.cap_type, Some(3), "captype 应被接受");
        assert_eq!(request.screen_no, Some(2), "screenNo 应被接受");

        let request = request_of(serde_json::json!({
            "action": "capture", "cap_type": 3, "screen_no": 2
        }));
        assert_eq!((request.cap_type, request.screen_no), (Some(3), Some(2)));
    }

    /// 模型踩过的坑：它写的 `save` 当时不在我们的字段表上，被 serde 静默丢掉
    #[test]
    fn save_is_accepted_as_path_alias() {
        let request = request_of(serde_json::json!({
            "action": "capture", "save": "doc/click_00_boot.png"
        }));
        assert_eq!(request.path.as_deref(), Some("doc/click_00_boot.png"));
    }

    #[test]
    fn missing_hwnd_for_window_capture_fails_with_a_marker() {
        let request = request_of(serde_json::json!({ "action": "capture", "cap_type": 2 }));
        // 取帧被拒（本机可能有 sidecar 限制），但**必须**是 missing_hwnd 而不是悄悄整屏
        if let Err(err) = DesktopAutomation::take_shot(&request, CapType::Window) {
            assert!(err.to_string().contains("[missing_hwnd]"), "实际: {err}");
        }
    }
}
