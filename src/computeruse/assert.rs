//! A-63 桌面断言模块：自动判定桌面操作成败（对标 browser_assert 重试机制）。
//!
//! 断言类型：
//! - `text`：OCR 文字存在断言（target 文字，可选 hwnd 限定窗口内）
//! - `no_text`：OCR 文字不存在断言
//! - `window`：窗口存在断言（keyword/hwnd）
//! - `window_active`：窗口为前台断言
//! - `element`：UIA 元素树中按 name/role 存在断言
//!
//! 重试机制：`duration`（总超时）+ `retry_interval`（轮询间隔），通过立即返回。

use serde::{Deserialize, Serialize};

use crate::common::{AppError, AppResult};

// ─── 断言定义 ────────────────────────────────────────────────────

/// 桌面断言方式
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopAssertKind {
    /// OCR 文字存在
    Text,
    /// OCR 文字不存在
    NoText,
    /// 窗口存在
    Window,
    /// 窗口为前台
    WindowActive,
    /// UIA 元素存在（按 name 或 role）
    Element,
}

/// 桌面断言请求
#[derive(Debug, Clone, Deserialize)]
pub struct DesktopAssertRequest {
    /// 断言方式
    pub assert_by: DesktopAssertKind,
    /// 目标文字（text/no_text 用）
    pub target: Option<String>,
    /// 窗口句柄（限定窗口内 OCR / 指定窗口）
    pub hwnd: Option<u64>,
    /// 窗口关键字（window/window_active 用）
    pub window: Option<String>,
    /// 元素名（element 用，与 role 二选一）
    pub name: Option<String>,
    /// 元素角色（element 用，与 name 二选一）
    pub role: Option<String>,
    /// 总超时（毫秒，默认 5000）
    pub duration: Option<u64>,
    /// 重试间隔（毫秒，默认 200）
    pub retry_interval: Option<u64>,
}

/// 单次断言评估结果
#[derive(Debug, Clone, Serialize)]
pub struct AssertCheck {
    /// 是否通过
    pub passed: bool,
    /// 断言方式
    pub assert_by: String,
    /// 实际观测值（失败时提供便于 LLM 重试）
    pub actual: Option<String>,
    /// 是否超时
    pub timeout: bool,
}

/// 断言执行结果（含重试汇总）
#[derive(Debug, Clone, Serialize)]
pub struct DesktopAssertResult {
    /// 是否通过
    pub passed: bool,
    /// 断言方式
    pub assert_by: String,
    /// 实际观测值
    pub actual: Option<String>,
    /// 是否超时
    pub timeout: bool,
    /// 尝试次数
    pub attempts: u32,
    /// 总耗时（毫秒）
    pub elapsed_ms: u64,
}

// ─── 公共入口（R3）───────────────────────────────────────────────

/// 执行桌面断言（带重试轮询）。
/// `duration` 内每 `retry_interval` 评估一次；通过立即返回。
///
/// 🔴 口径（2026-11-14 修订）：**只读观测放行** —— 断言是"看"，
/// 受保护进程的窗口照样可以被断言。
pub fn run_desktop_assert(req: &DesktopAssertRequest) -> AppResult<DesktopAssertResult> {
    let duration = req.duration.unwrap_or(5_000);
    let retry_interval = req.retry_interval.unwrap_or(200);
    let assert_by = kind_name(&req.assert_by);

    let start = std::time::Instant::now();
    let mut attempts = 0u32;
    loop {
        attempts += 1;
        let check = evaluate_once(req)?;
        if check.passed {
            return Ok(DesktopAssertResult {
                passed: true,
                assert_by,
                actual: check.actual,
                timeout: false,
                attempts,
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
        if start.elapsed().as_millis() as u64 >= duration {
            return Ok(DesktopAssertResult {
                passed: false,
                assert_by,
                actual: check.actual,
                timeout: true,
                attempts,
                elapsed_ms: start.elapsed().as_millis() as u64,
            });
        }
        std::thread::sleep(std::time::Duration::from_millis(retry_interval));
    }
}

// ─── 单次评估 ────────────────────────────────────────────────────

/// 单次断言评估（不重试）。
fn evaluate_once(req: &DesktopAssertRequest) -> AppResult<AssertCheck> {
    match &req.assert_by {
        DesktopAssertKind::Text => evaluate_text(req),
        DesktopAssertKind::NoText => evaluate_no_text(req),
        DesktopAssertKind::Window => {
            let kw = req.window.as_deref().or(req.target.as_deref());
            let found = find_window_bool(kw, req.hwnd)?;
            Ok(AssertCheck {
                passed: found,
                assert_by: "window".to_owned(),
                actual: Some(if found {
                    "窗口存在".to_owned()
                } else {
                    "窗口不存在".to_owned()
                }),
                timeout: false,
            })
        }
        DesktopAssertKind::WindowActive => {
            let kw = req.window.as_deref().or(req.target.as_deref());
            let active = window_is_active(kw, req.hwnd)?;
            Ok(AssertCheck {
                passed: active,
                assert_by: "window_active".to_owned(),
                actual: Some(if active {
                    "窗口为前台".to_owned()
                } else {
                    "窗口非前台".to_owned()
                }),
                timeout: false,
            })
        }
        DesktopAssertKind::Element => {
            let name = req.name.as_deref();
            let role = req.role.as_deref();
            let (found, detail) = element_exists(name, role, req.hwnd)?;
            Ok(AssertCheck {
                passed: found,
                assert_by: "element".to_owned(),
                actual: Some(detail),
                timeout: false,
            })
        }
    }
}

/// `evaluate_once` 的 `assert_by=text` 分支。
fn evaluate_text(req: &DesktopAssertRequest) -> AppResult<AssertCheck> {
    let target = req
        .target
        .as_deref()
        .ok_or_else(|| AppError::Storage("assert text 缺少 target 文字".to_owned()))?;
    let found = ocr_has_text(target, req.hwnd)?;
    Ok(AssertCheck {
        passed: found,
        assert_by: "text".to_owned(),
        actual: Some(if found {
            format!("找到文字 '{target}'")
        } else {
            format!("未找到文字 '{target}'")
        }),
        timeout: false,
    })
}

/// `evaluate_once` 的 `assert_by=no_text` 分支。
fn evaluate_no_text(req: &DesktopAssertRequest) -> AppResult<AssertCheck> {
    let target = req
        .target
        .as_deref()
        .ok_or_else(|| AppError::Storage("assert no_text 缺少 target 文字".to_owned()))?;
    let found = ocr_has_text(target, req.hwnd)?;
    Ok(AssertCheck {
        passed: !found,
        assert_by: "no_text".to_owned(),
        actual: Some(if found {
            format!("仍存在文字 '{target}'")
        } else {
            format!("文字 '{target}' 已消失")
        }),
        timeout: false,
    })
}

// ─── 底层观测 ────────────────────────────────────────────────────

/// OCR 判断指定文字是否出现在屏幕/窗口内。
fn ocr_has_text(target: &str, hwnd: Option<u64>) -> AppResult<bool> {
    let temp_path = if let Some(h) = hwnd {
        // 窗口内 OCR：复用统一取帧路由（Chromium 走 CDP / 原生走 PrintWindow）
        let shot = super::screen_capture::capture_for_window(h)?;
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD
            .decode(&shot.base64)
            .map_err(|e| AppError::Storage(format!("解码截图失败: {e}")))?;
        super::ocr_adapter::save_temp_image(&png)?
    } else {
        // 全屏 OCR
        let shot = super::screen_capture::capture_screen_by_id(None)?;
        use base64::Engine;
        let png = base64::engine::general_purpose::STANDARD
            .decode(&shot.base64)
            .map_err(|e| AppError::Storage(format!("解码截图失败: {e}")))?;
        super::ocr_adapter::save_temp_image(&png)?
    };
    let result =
        super::ocr_adapter::find_text_in_image(temp_path.to_str().unwrap_or_default(), target);
    let _ = std::fs::remove_file(temp_path);
    Ok(result.map(|r| r.found).unwrap_or(false))
}

/// 判断窗口是否存在。
fn find_window_bool(keyword: Option<&str>, hwnd: Option<u64>) -> AppResult<bool> {
    let result = super::window_manager::find_window(keyword, hwnd, None)?;
    Ok(result.found)
}

/// 判断窗口是否为前台。
fn window_is_active(keyword: Option<&str>, hwnd: Option<u64>) -> AppResult<bool> {
    // 目标窗口：优先 hwnd，否则关键字查找
    let target_hwnd = if let Some(h) = hwnd {
        Some(h)
    } else if let Some(kw) = keyword {
        super::window_manager::find_window(Some(kw), None, None)?
            .window
            .map(|w| w.hwnd)
    } else {
        None
    };
    let Some(t) = target_hwnd else {
        return Ok(false);
    };
    let active = super::window_manager::get_active_window()?;
    Ok(active.map(|w| w.hwnd == t).unwrap_or(false))
}

/// 判断 UIA 元素树中是否存在指定 name/role 元素。
fn element_exists(
    name: Option<&str>,
    role: Option<&str>,
    hwnd: Option<u64>,
) -> AppResult<(bool, String)> {
    if name.is_none() && role.is_none() {
        return Err(AppError::Storage(
            "assert element 需 name 或 role 参数".to_owned(),
        ));
    }
    // 使用最近一次 ui_tree 快照（先 uia 模块的 find_element_by_id 无法按 name 查询，直接读快照缓存）
    let store = super::uia::snapshot_for_assert()?;
    let mut found = false;
    let mut detail = String::new();
    for el in store.values() {
        let name_match = name.map(|n| el.name.contains(n)).unwrap_or(true);
        let role_match = role
            .map(|r| el.role.eq_ignore_ascii_case(r))
            .unwrap_or(true);
        if name_match && role_match {
            found = true;
            detail = format!(
                "元素 name='{}' role='{}' id={}",
                el.name, el.role, el.element_id
            );
            break;
        }
    }
    if !found {
        detail = format!(
            "未找到 name={} role={} 的元素（请先 ui_tree 刷新快照）",
            name.unwrap_or("任意"),
            role.unwrap_or("任意")
        );
    }
    let _ = hwnd;
    Ok((found, detail))
}

/// 断言方式名（用于返回）
fn kind_name(kind: &DesktopAssertKind) -> String {
    match kind {
        DesktopAssertKind::Text => "text".to_owned(),
        DesktopAssertKind::NoText => "no_text".to_owned(),
        DesktopAssertKind::Window => "window".to_owned(),
        DesktopAssertKind::WindowActive => "window_active".to_owned(),
        DesktopAssertKind::Element => "element".to_owned(),
    }
}

// ─── 单元测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_name_mapping() {
        assert_eq!(kind_name(&DesktopAssertKind::Text), "text");
        assert_eq!(kind_name(&DesktopAssertKind::NoText), "no_text");
        assert_eq!(kind_name(&DesktopAssertKind::Window), "window");
        assert_eq!(kind_name(&DesktopAssertKind::WindowActive), "window_active");
        assert_eq!(kind_name(&DesktopAssertKind::Element), "element");
    }

    #[test]
    fn element_exists_requires_name_or_role() {
        // 无 name/role → 报错
        let req = DesktopAssertRequest {
            assert_by: DesktopAssertKind::Element,
            target: None,
            hwnd: None,
            window: None,
            name: None,
            role: None,
            duration: Some(100),
            retry_interval: Some(20),
        };
        let err = element_exists(None, None, None);
        assert!(err.is_err());
        let _ = run_desktop_assert(&req);
    }
}
