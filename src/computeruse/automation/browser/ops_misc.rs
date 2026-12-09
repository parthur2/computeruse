//! `handle_browser` 的 `BrowserOp` 构造组：抓包 / 模拟 / 定位器求值 / 设备与时区。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::{BrowserOp, LocatorSel};

impl DesktopAutomation {
    /// 网络 / 控制台 / 页面错误抓取 + 设置页面内容。
    pub(super) fn browser_op_capture(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserNetworkCapture => BrowserOp::NetworkCapture {
                url: request.url.clone(),
                kind: request.target.clone().unwrap_or_else(|| "request".to_owned()),
                pattern: request.query_name.clone(),
                duration_ms: request.duration.unwrap_or(3_000),
            },
            DesktopAction::BrowserConsoleCapture => BrowserOp::ConsoleCapture {
                url: request.url.clone(),
                level: request.target.clone().unwrap_or_else(|| "all".to_owned()),
                pattern: request.query_name.clone(),
                duration_ms: request.duration.unwrap_or(3_000),
            },
            DesktopAction::BrowserPageErrorCapture => BrowserOp::PageErrorCapture {
                url: request.url.clone(),
                pattern: request.query_name.clone(),
                duration_ms: request.duration.unwrap_or(3_000),
            },
            DesktopAction::BrowserSetContent => BrowserOp::SetContent {
                url: request.url.clone(),
                html: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_set_content 缺少 text(HTML)".to_owned())
                })?,
            },
            _ => unreachable!("browser_op_capture: 非本组 action"),
        })
    }

    /// 媒体 / 地理 / 请求头 / 离线 / HTTP 认证模拟。
    pub(super) fn browser_op_emulate(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserEmulateMedia => BrowserOp::EmulateMedia {
                url: request.url.clone(),
                color_scheme: request.query_name.clone(),
                media: request.target.clone(),
            },
            DesktopAction::BrowserSetGeolocation => BrowserOp::SetGeolocation {
                url: request.url.clone(),
                // x/y 作为整数 lat/lng（×1e6 微度，如 39908600 = 39.9086°）
                latitude: request.x.unwrap_or(0) as f64 / 1_000_000.0,
                longitude: request.y.unwrap_or(0) as f64 / 1_000_000.0,
                // duration 作为精度（米），默认 100m
                accuracy: request.duration.map(|d| d as f64),
            },
            DesktopAction::BrowserSetExtraHeaders => BrowserOp::SetExtraHeaders {
                url: request.url.clone(),
                headers: request
                    .text
                    .clone()
                    .map(|t| {
                        serde_json::from_str::<std::collections::HashMap<String, String>>(&t)
                            .map(|m| m.into_iter().collect::<Vec<_>>())
                            .unwrap_or_default()
                    })
                    .unwrap_or_default(),
            },
            DesktopAction::BrowserSetOffline => BrowserOp::SetOffline {
                url: request.url.clone(),
                offline: request.target.as_deref() == Some("on"),
            },
            DesktopAction::BrowserSetHttpAuth => BrowserOp::SetHttpAuth {
                url: request.url.clone(),
                username: request.query_name.clone().ok_or_else(|| {
                    AppError::Storage("browser_set_http_auth 缺少 query_name(username)".to_owned())
                })?,
                password: request.text.clone().unwrap_or_default(),
            },
            _ => unreachable!("browser_op_emulate: 非本组 action"),
        })
    }

    /// 定位器内求值 / storage state / 下载等待。
    pub(super) fn browser_op_locator_eval(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserLocatorEvaluate => BrowserOp::LocatorEvaluate {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_locator_evaluate 缺少 selector".to_owned())
                })?,
                expression: request.expression.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_locator_evaluate 缺少 expression".to_owned(),
                    )
                })?,
                frame: request.frame.clone(),
                loc,
            },
            DesktopAction::BrowserStorageStateSave => BrowserOp::StorageStateSave {
                url: request.url.clone(),
            },
            DesktopAction::BrowserExpectDownload => BrowserOp::ExpectDownload {
                url: request.url.clone(),
                selector: request.selector.clone(),
                timeout_ms: request.duration.unwrap_or(30_000),
            },
            _ => unreachable!("browser_op_locator_eval: 非本组 action"),
        })
    }

    /// 设备 / 时区 / locale 模拟 + tap。
    pub(super) fn browser_op_device(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserEmulateDevice => BrowserOp::EmulateDevice {
                url: request.url.clone(),
                device: request.query_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_emulate_device 缺少 query_name（设备名）".to_owned(),
                    )
                })?,
            },
            DesktopAction::BrowserSetTimezone => BrowserOp::SetTimezone {
                url: request.url.clone(),
                timezone: request.query_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_set_timezone 缺少 query_name（IANA 时区）".to_owned(),
                    )
                })?,
            },
            DesktopAction::BrowserSetLocale => BrowserOp::SetLocale {
                url: request.url.clone(),
                locale: request.query_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_set_locale 缺少 query_name（locale 如 zh-CN）".to_owned(),
                    )
                })?,
            },
            DesktopAction::BrowserTap => BrowserOp::Tap {
                url: request.url.clone(),
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_tap 缺少 selector".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
                loc,
            },
            _ => unreachable!("browser_op_device: 非本组 action"),
        })
    }
}
