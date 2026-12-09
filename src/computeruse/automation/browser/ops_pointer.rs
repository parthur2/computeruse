//! `handle_browser` 的 `BrowserOp` 构造组：悬停 / 双击 / 滚动 / 聚焦 / Cookie。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::{BrowserOp, ClickOpts};

impl DesktopAutomation {
    /// 悬停 / 双击。
    pub(super) fn browser_op_hover(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserHover => {
                let offset = match (request.x, request.y) {
                    (Some(x), Some(y)) => Some((x, y)),
                    _ => None,
                };
                BrowserOp::Hover {
                    url: request.url.clone(),
                    selector: request
                        .selector
                        .clone()
                        .ok_or_else(|| AppError::Storage("browser_hover 缺少 selector".to_owned()))?,
                    timeout_ms: request.duration.unwrap_or(5_000),
                    frame: request.frame.clone(),
                    opts: ClickOpts {
                        button: None,
                        modifiers: request.modifiers.clone().unwrap_or_default(),
                        offset,
                    },
                }
            }
            DesktopAction::BrowserDblClick => {
                let offset = match (request.x, request.y) {
                    (Some(x), Some(y)) => Some((x, y)),
                    _ => None,
                };
                BrowserOp::DblClick {
                    url: request.url.clone(),
                    selector: request.selector.clone().ok_or_else(|| {
                        AppError::Storage("browser_dblclick 缺少 selector".to_owned())
                    })?,
                    timeout_ms: request.duration.unwrap_or(5_000),
                    frame: request.frame.clone(),
                    opts: ClickOpts {
                        button: request.button.clone(),
                        modifiers: request.modifiers.clone().unwrap_or_default(),
                        offset,
                    },
                }
            }
            _ => unreachable!("browser_op_hover: 非本组 action"),
        })
    }

    /// 滚动 / 聚焦 / Cookie 读写。
    pub(super) fn browser_op_pointer_misc(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserScroll => BrowserOp::Scroll {
                url: request.url.clone(),
                delta_x: request.x.unwrap_or(0),
                delta_y: request.y.unwrap_or(0),
            },
            DesktopAction::BrowserFocus => BrowserOp::Focus {
                url: request.url.clone(),
                selector: request
                    .selector
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_focus 缺少 selector".to_owned()))?,
                focus: request.focus.unwrap_or(true),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserGetCookies => BrowserOp::GetCookies {
                url: request.url.clone(),
            },
            DesktopAction::BrowserSetCookie => BrowserOp::SetCookie {
                url: request.url.clone(),
                name: request
                    .name
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_set_cookie 缺少 name".to_owned()))?,
                value: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_set_cookie 缺少 text(值)".to_owned())
                })?,
                domain: request.cookie_domain.clone(),
                path: request.cookie_path.clone(),
            },
            DesktopAction::BrowserClearCookies => BrowserOp::ClearCookies {
                url: request.url.clone(),
            },
            _ => unreachable!("browser_op_pointer_misc: 非本组 action"),
        })
    }
}
