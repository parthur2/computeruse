//! `handle_browser` 的 `BrowserOp` 构造组：弹窗等待 / 拖拽 / 元素取值 / 可见性。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::{BrowserOp, LocatorSel};

impl DesktopAutomation {
    /// 弹窗等待 / 拖拽 / 定位器计数。
    pub(super) fn browser_op_popup(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserWaitPopup => BrowserOp::WaitPopup {
                url: request.url.clone(),
                pattern: request.target.clone(),
                timeout_ms: request.duration.unwrap_or(10_000),
            },
            DesktopAction::BrowserDragto => BrowserOp::DragTo {
                url: request.url.clone(),
                source: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_dragto 缺少 selector（源元素）".to_owned())
                })?,
                target: request.target.clone().ok_or_else(|| {
                    AppError::Storage("browser_dragto 缺少 target（目标元素 selector）".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserLocatorCount => BrowserOp::LocatorCount {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_locator_count 缺少 selector".to_owned())
                })?,
                frame: request.frame.clone(),
            },
            _ => unreachable!("browser_op_popup: 非本组 action"),
        })
    }

    /// 元素取值（bounding box / 属性 / 文本 / 值）。
    pub(super) fn browser_op_get(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserBoundingBox => BrowserOp::BoundingBox {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_bounding_box 缺少 selector".to_owned())
                })?,
                frame: request.frame.clone(),
                loc,
            },
            DesktopAction::BrowserGetAttribute => BrowserOp::GetAttribute {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_get_attribute 缺少 selector".to_owned())
                })?,
                attribute: request.assert_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_get_attribute 缺少 assert_name（属性名）".to_owned(),
                    )
                })?,
                frame: request.frame.clone(),
                loc,
            },
            DesktopAction::BrowserGetText => BrowserOp::GetText {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_get_text 缺少 selector".to_owned())
                })?,
                text_kind: request.assert_name.clone().unwrap_or_else(|| "inner".to_owned()),
                frame: request.frame.clone(),
                loc,
            },
            DesktopAction::BrowserGetValue => BrowserOp::GetValue {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_get_value 缺少 selector".to_owned())
                })?,
                frame: request.frame.clone(),
                loc,
            },
            _ => unreachable!("browser_op_get: 非本组 action"),
        })
    }

    /// 可见性判定 / 滚动到可见。
    pub(super) fn browser_op_visible(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserIsVisible => BrowserOp::IsVisible {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_is_visible 缺少 selector".to_owned())
                })?,
                frame: request.frame.clone(),
                loc,
            },
            DesktopAction::BrowserScrollIntoView => BrowserOp::ScrollIntoView {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_scroll_into_view 缺少 selector".to_owned())
                })?,
                frame: request.frame.clone(),
                loc,
            },
            _ => unreachable!("browser_op_visible: 非本组 action"),
        })
    }
}
