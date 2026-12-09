//! `handle_browser` 的 `BrowserOp` 构造组：查询 / 断言 / mock / 下拉选择 / 前进后退。

use super::super::*;
use crate::common::AppError;
use crate::computeruse::browser::BrowserOp;

impl DesktopAutomation {
    /// 语义化查询与断言。
    pub(super) fn browser_op_query(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserQuery => {
                use crate::computeruse::browser::QueryBy;
                let by = match request.query_by.as_deref().unwrap_or("text") {
                    "role" => QueryBy::Role {
                        role: request.query_name.clone().ok_or_else(|| {
                            AppError::Storage(
                                "browser_query query_by=role 缺少 query_name".to_owned(),
                            )
                        })?,
                        name: request.role_name.clone(),
                    },
                    "placeholder" => {
                        QueryBy::Placeholder(request.query_name.clone().ok_or_else(|| {
                            AppError::Storage(
                                "browser_query query_by=placeholder 缺少 query_name".to_owned(),
                            )
                        })?)
                    }
                    "css" => QueryBy::Css(request.query_name.clone().ok_or_else(|| {
                        AppError::Storage("browser_query query_by=css 缺少 query_name".to_owned())
                    })?),
                    _ => QueryBy::Text(request.query_name.clone().ok_or_else(|| {
                        AppError::Storage("browser_query 缺少 query_name".to_owned())
                    })?),
                };
                BrowserOp::Query {
                    url: request.url.clone(),
                    by,
                    frame: request.frame.clone(),
                }
            }
            DesktopAction::BrowserAssert => Self::browser_assert_op(request)?,
            _ => unreachable!("browser_op_query: 非本组 action"),
        })
    }

    /// 网络 mock / 下拉选择 / 刷新 / 后退 / 前进。
    pub(super) fn browser_op_mock(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(match request.action {
            DesktopAction::BrowserMock => BrowserOp::Mock {
                url: request
                    .url
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_mock 缺少 url".to_owned()))?,
                rules: {
                    use crate::computeruse::browser::MockRule;
                    let json_str = request.mock_rules.clone().ok_or_else(|| {
                        AppError::Storage("browser_mock 缺少 mock_rules JSON".to_owned())
                    })?;
                    serde_json::from_str::<Vec<MockRule>>(&json_str).map_err(|e| {
                        AppError::Storage(format!("browser_mock mock_rules 解析失败: {e}"))
                    })?
                },
                duration_ms: request.duration.unwrap_or(5_000),
            },
            DesktopAction::BrowserSelect => BrowserOp::Select {
                url: request.url.clone(),
                selector: request
                    .selector
                    .clone()
                    .ok_or_else(|| AppError::Storage("browser_select 缺少 selector".to_owned()))?,
                value: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_select 缺少 text(选项值)".to_owned())
                })?,
                timeout_ms: request.duration.unwrap_or(5_000),
                frame: request.frame.clone(),
            },
            DesktopAction::BrowserReload => BrowserOp::Reload {
                url: request.url.clone(),
            },
            DesktopAction::BrowserBack => BrowserOp::Back {
                url: request.url.clone(),
            },
            DesktopAction::BrowserForward => BrowserOp::Forward {
                url: request.url.clone(),
            },
            _ => unreachable!("browser_op_mock: 非本组 action"),
        })
    }
}
