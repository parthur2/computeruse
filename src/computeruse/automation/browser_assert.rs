use super::*;
use crate::common::AppError;
use crate::computeruse::browser::{Assertion, BrowserOp};

impl DesktopAutomation {
    // 原 handle_browser 的 BrowserAssert 臂整体移出（结构拆分，逻辑不变）。
    pub(super) fn browser_assert_op(request: &DesktopRequest) -> AppResult<BrowserOp> {
        Ok(BrowserOp::Assert {
            url: request.url.clone(),
            assertion: Self::browser_assertion(request)?,
            frame: request.frame.clone(),
            timeout_ms: request.duration.unwrap_or(5_000),
            retry_interval_ms: request.retry_interval.unwrap_or(200),
        })
    }

    /// `browser_assert_op` 的断言构造：按 `assert_by` 路由到三组之一。
    fn browser_assertion(request: &DesktopRequest) -> AppResult<Assertion> {
        let by = request.assert_by.as_deref().unwrap_or("visible");
        match by {
            "exists" | "hidden" | "enabled" | "disabled" | "checked" | "focused" | "editable" => {
                Self::browser_assertion_selector(request, by)
            }
            "attribute" | "class" | "title" | "jsproperty" => {
                Self::browser_assertion_attr(request, by)
            }
            // "text" / "value" / "count" / "url" 以及未知值 → 文本类分支（含默认 visible）
            _ => Self::browser_assertion_text(request, by),
        }
    }

    /// 文本类断言（text/value/count/url）与默认 visible。
    fn browser_assertion_text(request: &DesktopRequest, by: &str) -> AppResult<Assertion> {
        Ok(match by {
            "text" => Assertion::Text {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert text 缺少 selector".to_owned())
                })?,
                expected: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert text 缺少 text 期望值".to_owned())
                })?,
            },
            "value" => Assertion::Value {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert value 缺少 selector".to_owned())
                })?,
                expected: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert value 缺少 text 期望值".to_owned())
                })?,
            },
            "count" => Assertion::Count {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert count 缺少 selector".to_owned())
                })?,
                expected: request
                    .text
                    .as_deref()
                    .and_then(|s| s.parse::<usize>().ok())
                    .ok_or_else(|| {
                        AppError::Storage(
                            "browser_assert count 需 text 为整数期望值".to_owned(),
                        )
                    })?,
            },
            "url" => Assertion::Url(request.text.clone().ok_or_else(|| {
                AppError::Storage("browser_assert url 缺少 text 期望子串".to_owned())
            })?),
            _ => Assertion::Visible(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert visible 缺少 selector".to_owned())
            })?),
        })
    }

    /// 仅取 selector 的单元素断言（exists/hidden/enabled/disabled/checked/focused/editable）。
    fn browser_assertion_selector(request: &DesktopRequest, by: &str) -> AppResult<Assertion> {
        Ok(match by {
            "exists" => Assertion::Exists(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert exists 缺少 selector".to_owned())
            })?),
            "hidden" => Assertion::Hidden(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert hidden 缺少 selector".to_owned())
            })?),
            "enabled" => Assertion::Enabled(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert enabled 缺少 selector".to_owned())
            })?),
            "disabled" => {
                Assertion::Disabled(request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert disabled 缺少 selector".to_owned())
                })?)
            }
            "checked" => Assertion::Checked(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert checked 缺少 selector".to_owned())
            })?),
            "focused" => Assertion::Focused(request.selector.clone().ok_or_else(|| {
                AppError::Storage("browser_assert focused 缺少 selector".to_owned())
            })?),
            "editable" => {
                Assertion::Editable(request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert editable 缺少 selector".to_owned())
                })?)
            }
            _ => unreachable!("browser_assertion_selector: 非本组 assert_by"),
        })
    }

    /// 带附加字段的断言（attribute/class/title/jsproperty）。
    fn browser_assertion_attr(request: &DesktopRequest, by: &str) -> AppResult<Assertion> {
        Ok(match by {
            "attribute" => Assertion::Attribute {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert attribute 缺少 selector".to_owned())
                })?,
                name: request.assert_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_assert attribute 缺少 assert_name".to_owned(),
                    )
                })?,
                expected: request.text.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_assert attribute 缺少 text 期望值".to_owned(),
                    )
                })?,
            },
            "class" => Assertion::Class {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert class 缺少 selector".to_owned())
                })?,
                expected: request.text.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert class 缺少 text 期望值".to_owned())
                })?,
            },
            "title" => Assertion::Title(request.text.clone().ok_or_else(|| {
                AppError::Storage("browser_assert title 缺少 text 期望子串".to_owned())
            })?),
            "jsproperty" => Assertion::JsProperty {
                selector: request.selector.clone().ok_or_else(|| {
                    AppError::Storage("browser_assert jsproperty 缺少 selector".to_owned())
                })?,
                property: request.assert_name.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_assert jsproperty 缺少 assert_name(属性名)".to_owned(),
                    )
                })?,
                expected: request.text.clone().ok_or_else(|| {
                    AppError::Storage(
                        "browser_assert jsproperty 缺少 text 期望值".to_owned(),
                    )
                })?,
            },
            _ => unreachable!("browser_assertion_attr: 非本组 assert_by"),
        })
    }
}
