//! `handle_browser` 的 `BrowserOp` 构造组：键盘输入 / 截图 / 上传下载 / 等待与对话框。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::BrowserOp;

impl DesktopAutomation {
    /// 键盘输入 / 截图 / 上传 / 下载目录 / URL 等待。
    pub(super) fn browser_op_input(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserKeyboardType => BrowserOp::KeyboardType {
                url: request.url.clone(),
                text: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_keyboard_type 缺少 text".to_owned())
                })?,
            },
            DesktopAction::BrowserScreenshot => BrowserOp::Screenshot {
                url: request.url.clone(),
                selector: request.selector.clone(),
                full_page: request.full_page.unwrap_or(false),
            },
            DesktopAction::BrowserUpload => {
                // 多文件：file_paths 优先；否则回退到单 text 路径。
                let file_paths = match request.file_paths.clone() {
                    Some(paths) if !paths.is_empty() => paths,
                    _ => vec![request.text.clone().ok_or_else(|| {
                        AppError::Storage("browser_upload 缺少 text(文件路径)".to_owned())
                    })?],
                };
                BrowserOp::Upload {
                    url: request.url.clone(),
                    selector: request
                        .selector
                        .clone()
                        .ok_or_else(|| AppError::Storage("browser_upload 缺少 selector".to_owned()))?,
                    file_paths,
                }
            }
            DesktopAction::BrowserSetDownload => BrowserOp::SetDownload {
                url: request.url.clone(),
                download_path: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_set_download 缺少 text(下载路径)".to_owned())
                })?,
            },
            DesktopAction::BrowserWaitUrl => BrowserOp::WaitUrl {
                url: request.url.clone(),
                pattern: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_wait_url 缺少 text(URL 子串)".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(10_000),
            },
            _ => unreachable!("browser_op_input: 非本组 action"),
        })
    }

    /// 条件等待 / 勾选 / 清空 / 对话框。
    pub(super) fn browser_op_waitfn(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserWaitFunction => BrowserOp::WaitFunction {
                url: request.url.clone(),
                expression: request.expression.clone().ok_or_else(|| {
                    AppError::Storage("browser_wait_function 缺少 expression".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(10_000),
            },
            DesktopAction::BrowserCheck | DesktopAction::BrowserUncheck => {
                let check = matches!(request.action, DesktopAction::BrowserCheck);
                BrowserOp::Check {
                    url: request.url.clone(),
                    selector: request.selector.clone().ok_or_else(|| {
                        AppError::Storage(
                            "browser_check/uncheck 缺少 selector".to_owned(),
                        )
                    })?,
                    check,
                    timeout_ms: request.duration.unwrap_or(5_000),
                    frame: request.frame.clone(),
                }
            }
            DesktopAction::BrowserClear => BrowserOp::Clear {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_clear 缺少 selector".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserDialog => BrowserOp::DialogHandle {
                url: request.url.clone(),
                dialog_action: request.dialog_action.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_dialog 缺少 dialog_action（accept/dismiss/auto_accept/auto_dismiss/status）".to_owned(),
                    )
                })?,
                prompt_text: request.text.clone(),
            },
            _ => unreachable!("browser_op_waitfn: 非本组 action"),
        })
    }
}
