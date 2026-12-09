use super::*;
use crate::common::AppError;

impl DesktopAutomation {
    // ─── 窗口管理 ────────────────────────────────────────────────

    pub(super) fn handle_list_windows() -> AppResult<DesktopResponse> {
        let windows = super::super::window_manager::list_windows()?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "windows": windows,
                "count": windows.len(),
            })),
            error: None,
        })
    }

    pub(super) fn handle_find_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let result = super::super::window_manager::find_window(
            request.keyword.as_deref().or(request.window.as_deref()),
            request.hwnd,
            request.class_name.as_deref(),
        )?;

        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: None,
        })
    }

    pub(super) fn handle_get_active_window() -> AppResult<DesktopResponse> {
        let window = super::super::window_manager::get_active_window()?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "found": window.is_some(),
                "window": window,
            })),
            error: None,
        })
    }

    pub(super) fn handle_activate_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let success = super::super::window_manager::activate_window(hwnd)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_move_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let x = request
            .x
            .ok_or_else(|| AppError::Storage("缺少 x 参数".to_owned()))?;
        let y = request
            .y
            .ok_or_else(|| AppError::Storage("缺少 y 参数".to_owned()))?;

        let success = super::super::window_manager::move_window(hwnd, x, y)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_resize_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let width = request
            .width
            .ok_or_else(|| AppError::Storage("缺少 width 参数".to_owned()))?;
        let height = request
            .height
            .ok_or_else(|| AppError::Storage("缺少 height 参数".to_owned()))?;

        let success = super::super::window_manager::resize_window(hwnd, width, height)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_minimize_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let success = super::super::window_manager::minimize_window(hwnd)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_maximize_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let success = super::super::window_manager::maximize_window(hwnd)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_restore_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let success = super::super::window_manager::restore_window(hwnd)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_close_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let success = super::super::window_manager::close_window(hwnd)?;
        Ok(Self::window_op_response(success))
    }

    pub(super) fn handle_focus_window(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = Self::resolve_window_hwnd(request)?;
        let topmost = request.topmost.unwrap_or(true);
        let success = super::super::window_manager::set_topmost(hwnd, topmost)?;
        Ok(Self::window_op_response(success))
    }

    /// 窗口操作结果：失败时附兜底错误文案。
    /// 正常路径底层已抛 Err（带 Win32 错误码）；此兜底覆盖非 Windows stub 返回 Ok(false) 的场景。
    pub(super) fn window_op_response(success: bool) -> DesktopResponse {
        DesktopResponse {
            success,
            data: None,
            error: if success {
                None
            } else {
                Some("窗口操作失败（Win32 API 返回失败）".to_owned())
            },
        }
    }

    pub(super) fn handle_get_window_info(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let result = super::super::window_manager::find_window(
            request.keyword.as_deref().or(request.window.as_deref()),
            request.hwnd,
            request.class_name.as_deref(),
        )?;

        Ok(DesktopResponse {
            success: result.found,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: if result.found {
                None
            } else {
                Some("未找到窗口".to_owned())
            },
        })
    }

    // ─── 屏幕管理 ────────────────────────────────────────────────

    pub(super) fn handle_list_screens() -> AppResult<DesktopResponse> {
        let screens = super::super::display_manager::list_screens()?;
        let primary = screens.iter().find(|s| s.is_primary);

        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "screens": screens,
                "primary_screen": primary,
            })),
            error: None,
        })
    }

}
