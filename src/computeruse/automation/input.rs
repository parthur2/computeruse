use super::*;
use crate::common::AppError;

impl DesktopAutomation {
    // ─── 点击 ────────────────────────────────────────────────────

    pub(super) fn handle_click(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let button = match request.button.as_deref() {
            Some("right") => super::super::input_control::MouseButton::Right,
            Some("middle") => super::super::input_control::MouseButton::Middle,
            _ => super::super::input_control::MouseButton::Left,
        };

        // 优先级：坐标点击 > 文字定位点击
        if let (Some(x), Some(y)) = (request.x, request.y) {
            super::super::input_control::mouse_click(x, y, button, request.double)?;
        } else if let Some(target) = &request.target {
            // 通过 OCR 查找文字位置
            let find_result = Self::find_text_position(target, request.screen_id, request.hwnd)?;

            if find_result.found {
                if let Some(pos) = find_result.position {
                    super::super::input_control::mouse_click(pos.x, pos.y, button, request.double)?;
                } else {
                    return Err(AppError::Storage(format!(
                        "找到文字 '{target}' 但无法获取位置"
                    )));
                }
            } else {
                return Err(AppError::Storage(format!("未找到文字: {target}")));
            }
        } else {
            return Err(AppError::Storage("缺少 x/y 或 target 参数".to_owned()));
        }

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 输入文字 ────────────────────────────────────────────────

    pub(super) fn handle_type(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let text = request
            .text
            .as_deref()
            .ok_or_else(|| AppError::Storage("缺少 text 参数".to_owned()))?;

        super::super::input_control::type_text(text)?;

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 按键 ────────────────────────────────────────────────────

    pub(super) fn handle_key(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let key = request
            .key
            .as_deref()
            .ok_or_else(|| AppError::Storage("缺少 key 参数".to_owned()))?;

        let modifiers = request.modifiers.clone().unwrap_or_default();

        // 支持快捷键格式（如 "ctrl+c"）
        if key.contains('+') && modifiers.is_empty() {
            let (main_key, mods) = super::super::input_control::parse_shortcut(key)?;
            super::super::input_control::press_key(&main_key, &mods)?;
        } else {
            super::super::input_control::press_key(key, &modifiers)?;
        }

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 滚动 ────────────────────────────────────────────────────

    pub(super) fn handle_scroll(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let direction = match request.direction.as_deref() {
            Some("up") => super::super::input_control::ScrollDirection::Up,
            Some("down") => super::super::input_control::ScrollDirection::Down,
            Some("left") => super::super::input_control::ScrollDirection::Left,
            Some("right") => super::super::input_control::ScrollDirection::Right,
            _ => super::super::input_control::ScrollDirection::Down,
        };

        let amount = request.amount.unwrap_or(3);

        // 如果指定了坐标，先移动鼠标
        if let (Some(x), Some(y)) = (request.x, request.y) {
            super::super::input_control::move_mouse(x, y)?;
        }

        super::super::input_control::mouse_scroll(direction, amount)?;

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 拖拽 ────────────────────────────────────────────────────

    pub(super) fn handle_drag(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let from_x = request
            .x
            .ok_or_else(|| AppError::Storage("缺少 x 参数".to_owned()))?;
        let from_y = request
            .y
            .ok_or_else(|| AppError::Storage("缺少 y 参数".to_owned()))?;
        let to_x = request
            .to_x
            .ok_or_else(|| AppError::Storage("缺少 to_x 参数".to_owned()))?;
        let to_y = request
            .to_y
            .ok_or_else(|| AppError::Storage("缺少 to_y 参数".to_owned()))?;

        super::super::input_control::mouse_drag(from_x, from_y, to_x, to_y)?;

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 移动鼠标 ────────────────────────────────────────────────

    pub(super) fn handle_move_mouse(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let x = request
            .x
            .ok_or_else(|| AppError::Storage("缺少 x 参数".to_owned()))?;
        let y = request
            .y
            .ok_or_else(|| AppError::Storage("缺少 y 参数".to_owned()))?;

        super::super::input_control::move_mouse(x, y)?;

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

    // ─── 等待 ────────────────────────────────────────────────────

    pub(super) fn handle_wait(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let duration = request.duration.unwrap_or(1000);
        std::thread::sleep(std::time::Duration::from_millis(duration));

        Ok(DesktopResponse {
            success: true,
            data: None,
            error: None,
        })
    }

}
