//! `handle_browser` 的 `BrowserOp` 构造组：导航 / 点击输入。
//!
//! 由 `browser.rs::browser_op` 按 action 分派进来；此处只做「action → BrowserOp」的构造，
//! 与拆分前的 match 臂逐字对应。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::{BrowserOp, ClickOpts, LocatorSel};

impl DesktopAutomation {
    /// 导航 / JS 求值 / 快照 / 等待元素 / 按键 / 标签页列举。
    pub(super) fn browser_op_nav(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserNavigate => BrowserOp::Navigate {
                url: request
                    .url
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_navigate 缺少 url".to_owned()))?,
                wait_until: request.wait_until.clone().unwrap_or_else(|| "load".to_owned()),
            },
            DesktopAction::BrowserEval => BrowserOp::Eval {
                url: request.url.clone(),
                expression: request
                    .expression
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_eval 缺少 expression".to_owned()))?,
                frame: request.frame.clone(),
                frame_id: request.frame_id.clone(),
            },
            DesktopAction::BrowserSnapshot => BrowserOp::Snapshot {
                url: request.url.clone(),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserWait => BrowserOp::Wait {
                url: request.url.clone(),
                selector: request
                    .selector
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_wait 缺少 selector".to_owned()))?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserPress => BrowserOp::Press {
                url: request.url.clone(),
                key: request
                    .key
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_press 缺少 key".to_owned()))?,
            },
            DesktopAction::BrowserListPages => BrowserOp::ListPages,
            DesktopAction::BrowserListFrames => BrowserOp::ListFrames {
                url: request.url.clone(),
            },
            _ => unreachable!("browser_op_nav: 非本组 action"),
        })
    }

    /// 点击 / 输入文本（带 locator 选择）。
    pub(super) fn browser_op_click(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserClick => {
                let offset = match (request.x, request.y) {
                    (Some(x), Some(y)) => Some((x, y)),
                    _ => None,
                };
                BrowserOp::Click {
                    url: request.url.clone(),
                    selector: request
                        .selector
                        .clone()
                        .ok_or_else(|| AppError::Storage("browser_click 缺少 selector".to_owned()))?,
                    timeout_ms: request.duration.unwrap_or(5_000),
                    frame: request.frame.clone(),
                    opts: ClickOpts {
                        button: request.button.clone(),
                        modifiers: request.modifiers.clone().unwrap_or_default(),
                        offset,
                    },
                    loc,
                }
            }
            DesktopAction::BrowserType => BrowserOp::Type {
                url: request.url.clone(),
                selector: request
                    .selector
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_type 缺少 selector".to_owned()))?,
                text: request
                    .text
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_type 缺少 text".to_owned()))?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
                loc,
            },
            _ => unreachable!("browser_op_click: 非本组 action"),
        })
    }
}
