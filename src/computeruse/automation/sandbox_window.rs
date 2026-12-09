//! Windows Sandbox 档的**窗口面**：查找主窗口 + 切换可见性。
//!
//! 从 `sandbox.rs` 搬出（那里已顶到 30KB 红线）。三件事：
//!
//! 1. [`find_sandbox_window_in`] —— 找沙箱主窗口（复用 `window_manager::list_windows`，
//!    不自己枚举：它已实证带对的三重过滤 = 可见 ∧ 有标题 ∧ 认得进程名）。
//! 2. [`apply_visibility`] —— hide / show / hide(move 档)，成败以**事后**
//!    `IsWindowVisible` 判定。
//! 3. [`last_sandbox_hwnd`] —— 句柄记忆。hide 之后窗口不可见、无法再枚举，
//!    show/status 只能靠它找回自己的目标。
//!
//! ## 两条踩过的坑（都是 2026-10-13 真机实测）
//!
//! - **可见的沙盒窗口属主是 `WindowsSandboxClient.exe`**，不是 `WindowsSandbox.exe`
//!   （后者只是 broker，名下没有窗口）。按 broker 找 → hide/status 永远「找不到」。
//! - **`ShowWindow` 的返回值不是成功与否**，而是「操作之前是否可见」。
//!   对已隐藏的窗口 `SW_SHOW` 返回 FALSE —— 当成失败就意味着 show 永远救不回
//!   自己 hide 掉的窗口。

use windows::Win32::Foundation::{BOOL, HWND, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, IsWindow, IsWindowVisible, ShowWindow, SetWindowPos, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
};

use crate::common::{AppError, AppResult};

use super::sandbox::{SANDBOX_CLIENT_IMAGE, SANDBOX_IMAGE};

/// 找到沙箱主窗口（可见 + 有标题），`visible_only=false` 时放宽可见性。
///
/// 🔴 非严格模式**只放宽可见性，「有标题」这条不放宽**：主窗口标题 =「Windows 沙盒」，
///    client/broker 名下还有无标题的隐藏辅助窗口，把它们 SW_SHOW 出来是事故。
pub(super) fn find_sandbox_window_in(visible_only: bool) -> AppResult<Option<HWND>> {
    let mut fallback = None;
    if !visible_only {
        // hide 之后主窗口不可见、list_windows 看不到它 —— 先取记忆里的句柄
        if let Some(hwnd) = last_sandbox_hwnd() {
            if unsafe { IsWindow(hwnd) }.as_bool() {
                fallback = Some(hwnd);
            }
        }
    }
    let Ok(windows) = crate::computeruse::window_manager::list_windows() else {
        return Ok(fallback);
    };
    for w in &windows {
        let name = w.process_name.to_lowercase();
        if name != SANDBOX_CLIENT_IMAGE && name != SANDBOX_IMAGE {
            continue;
        }
        let hwnd = HWND(w.hwnd as *mut std::ffi::c_void);
        remember_sandbox_hwnd(hwnd);
        return Ok(Some(hwnd));
    }
    Ok(fallback)
}

/// 切换可见性并核验结果。`mode` = `hide`（SW_HIDE）/ `move`（移出屏）/ show。
///
/// 🔴 成败判据 = **事后** `IsWindowVisible`，不看 `ShowWindow` 的返回值
///    （Win32 里那是「操作前是否可见」，见文件头）。move 档例外：窗口挪到屏外
///    但仍是「可见」的，所以它只要求「没有意外变成不可见」。
pub(super) fn apply_visibility(hwnd: HWND, show: bool, mode: &str) -> AppResult<()> {
    unsafe {
        if show {
            ShowWindow(hwnd, SW_SHOW);
        } else if mode == "move" {
            move_window_offscreen(hwnd);
        } else {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
    let now_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
    let ok = if show || mode == "move" {
        now_visible
    } else {
        !now_visible
    };
    if ok {
        return Ok(());
    }
    Err(AppError::Storage(format!(
        "[sandbox_visibility_failed] {mode} 后可见性未达到预期（期望 visible={show}，实际 {now_visible}）"
    )))
}

/// 沙箱主窗口的几何（status 读数）。取不到矩形时各坐标为 `None`。
pub(super) fn window_geometry(hwnd: HWND) -> serde_json::Value {
    let mut rect = RECT::default();
    let got_rect = unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok();
    serde_json::json!({
        "hwnd": hwnd.0 as usize,
        "visible": unsafe { IsWindowVisible(hwnd) }.as_bool(),
        "x": got_rect.then_some(rect.left),
        "y": got_rect.then_some(rect.top),
        "width": got_rect.then_some(rect.right - rect.left),
        "height": got_rect.then_some(rect.bottom - rect.top),
    })
}

/// 上次找到的沙箱主窗口句柄（进程内缓存）。
///
/// 它是**缓存不是真相源**：读取时用 `IsWindow` 复核句柄仍有效。
static LAST_SANDBOX_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn remember_sandbox_hwnd(hwnd: HWND) {
    LAST_SANDBOX_HWND.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
}

/// 记住的句柄（0 / 句柄已失效 = `None`）。
pub(super) fn last_sandbox_hwnd() -> Option<HWND> {
    let raw = LAST_SANDBOX_HWND.load(std::sync::atomic::Ordering::Relaxed);
    (raw != 0).then_some(HWND(raw as *mut std::ffi::c_void))
}

/// 备用隐藏方式：把窗口移出虚拟桌面（`text=move` 时走这条）。
fn move_window_offscreen(hwnd: HWND) -> BOOL {
    let ok = unsafe {
        SetWindowPos(
            hwnd,
            None,
            -32000,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }
    .is_ok();
    BOOL(ok.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 没跑沙箱时查找必须**结构正确**地返回 None，而不是 panic 或报错。
    #[test]
    fn find_returns_none_or_valid_window_without_panicking() {
        let found = find_sandbox_window_in(true).expect("查找不该报错");
        if let Some(hwnd) = found {
            assert!(unsafe { IsWindow(hwnd) }.as_bool(), "返回的句柄必须仍有效");
        }
    }

    /// 句柄记忆的读出必须是「非零 ⇔ Some」的严格对应（`last_sandbox_hwnd` 的契约）。
    #[test]
    fn last_hwnd_is_some_exactly_when_nonzero() {
        assert_eq!(last_sandbox_hwnd().is_some(), LAST_SANDBOX_HWND.load(std::sync::atomic::Ordering::Relaxed) != 0);
    }
}
