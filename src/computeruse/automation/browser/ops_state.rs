//! `handle_browser` 的 `BrowserOp` 构造组：storage / viewport / UA / 页面信息与等待。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::BrowserOp;

impl DesktopAutomation {
    /// localStorage 读写清空 / viewport / user-agent。
    pub(super) fn browser_op_storage(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserStorageGet => BrowserOp::StorageGet {
                url: request.url.clone(),
            },
            DesktopAction::BrowserStorageSet => BrowserOp::StorageSet {
                url: request.url.clone(),
                key: request.name.clone().ok_or_else(|| {
                    AppError::Storage("browser_storage_set 缺少 name(键)".to_owned())
                })?,
                value: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_storage_set 缺少 text(值)".to_owned())
                })?,
            },
            DesktopAction::BrowserStorageClear => BrowserOp::StorageClear {
                url: request.url.clone(),
            },
            DesktopAction::BrowserViewport => BrowserOp::Viewport {
                url: request.url.clone(),
                width: request.width.unwrap_or(1280) as i64,
                height: request.height.unwrap_or(720) as i64,
                mobile: request.mobile.unwrap_or(false),
            },
            DesktopAction::BrowserUserAgent => BrowserOp::UserAgent {
                url: request.url.clone(),
                user_agent: request
                    .user_agent
                    .clone()
                    .or_else(|| request.text.clone())
                    .ok_or_else(|| {
                        AppError::Storage("browser_user_agent 缺少 user_agent".to_owned())
                    })?,
            },
            _ => unreachable!("browser_op_storage: 非本组 action"),
        })
    }

    /// 请求/响应等待 / 标签页新建关闭 / 标题 URL content / 加载等待。
    pub(super) fn browser_op_page(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserWaitRequest => BrowserOp::WaitRequest {
                url: request.url.clone(),
                pattern: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_wait_request 缺少 text(URL 子串)".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
            },
            DesktopAction::BrowserWaitResponse => BrowserOp::WaitResponse {
                url: request.url.clone(),
                pattern: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_wait_response 缺少 text(URL 子串)".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
            },
            DesktopAction::BrowserNewPage => BrowserOp::NewPage {
                url: None,
                target_url: request.url.clone().ok_or_else(|| {
                    AppError::Storage("browser_new_page 缺少 url(新页面地址)".to_owned())
                })?,
            },
            DesktopAction::BrowserClosePage => BrowserOp::ClosePage {
                url: request.url.clone(),
                target_id: request.target_id.clone().ok_or_else(|| {
                    AppError::Storage("browser_close_page 缺少 target_id".to_owned())
                })?,
            },
            DesktopAction::BrowserTitle => BrowserOp::Title {
                url: request.url.clone(),
            },
            DesktopAction::BrowserUrl => BrowserOp::Url {
                url: request.url.clone(),
            },
            DesktopAction::BrowserContent => BrowserOp::Content {
                url: request.url.clone(),
            },
            DesktopAction::BrowserWaitLoad => BrowserOp::WaitLoad {
                url: request.url.clone(),
                timeout_ms: request.duration.unwrap_or(15_000),
            },
            _ => unreachable!("browser_op_page: 非本组 action"),
        })
    }
}
