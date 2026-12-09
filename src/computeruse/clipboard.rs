//! 剪贴板读写（`clipboard_get` / `clipboard_set`）。
//!
//! ## 为什么要有它
//!
//! 读界面文字有一条**结构化**的路（UIA TextPattern / CDP DOM，见 `uia.rs`），
//! 但**有些界面根本没有可读的结构**（自绘控件、游戏、远程桌面、部分 Electron 画布）。
//! 这时唯一能拿到「用户真正看到并复制的东西」的办法就是读剪贴板 ——
//! 比如让用户 Ctrl+C 一下，或直接读上一条复制的内容。
//!
//! ## 安全口径
//!
//! - `clipboard_get` = **只读观测** ⇒ 放行（与「列窗口 / 截图 / 读 UI 树」同一档）。
//! - `clipboard_set` = 写用户剪贴板 ⇒ 放行，但**回包不回显内容**（写什么不重要，
//!   重要的是「写成功没有」；回显会把用户剪贴板里的敏感内容塞进上下文）。
//! - 读到的内容**由模型自己决定要不要用**；本模块只负责如实返回。
//!
//! ⚠️ 读剪贴板会**读到用户自己的敏感内容**（密码、验证码…）。这是「读界面文字」
//!    这件事本身的性质，不是本模块引入的 —— 模型本来就能看到用户屏幕上的一切。

use crate::common::AppResult;

/// 剪贴板里的文本（读）。
pub fn clipboard_get() -> AppResult<String> {
    platform::get_text()
}

/// 写剪贴板（写）。
pub fn clipboard_set(text: &str) -> AppResult<()> {
    platform::set_text(text)
}

/// 平台实现：Windows 用 `OpenClipboard` + `CF_UNICODETEXT`。
#[cfg(target_os = "windows")]
mod platform {
    use crate::common::{AppError, AppResult};
    use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    /// 剪贴板文本格式号（`CF_UNICODETEXT` = 13）。
    const CF_TEXT: u32 = CF_UNICODETEXT.0 as u32;

    /// 打开剪贴板（失败给出可诊断的错误码）。
    fn open() -> AppResult<()> {
        unsafe { OpenClipboard(HWND(std::ptr::null_mut())) }.map_err(|error| {
            AppError::Storage(format!(
                "[clipboard_busy] 打开剪贴板失败：{error}（剪贴板可能正被别的程序独占）"
            ))
        })
    }

    pub fn get_text() -> AppResult<String> {
        open()?;
        let result = unsafe {
            match GetClipboardData(CF_TEXT) {
                Ok(handle) if !handle.0.is_null() => {
                    let ptr = GlobalLock(HGLOBAL(handle.0));
                    if ptr.is_null() {
                        return Err(AppError::Storage(
                            "[clipboard_read_failed] 剪贴板数据锁定失败".to_owned(),
                        ));
                    }
                    let text = windows::core::PCWSTR(ptr as *const u16).to_string().unwrap_or_default();
                    let _ = GlobalUnlock(HGLOBAL(handle.0));
                    Ok(text)
                }
                _ => Ok(String::new()),
            }
        };
        let _ = unsafe { CloseClipboard() };
        result
    }

    pub fn set_text(text: &str) -> AppResult<()> {
        open()?;
        let result = unsafe {
            let _ = EmptyClipboard();
            let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            let handle = GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|error| {
                AppError::Storage(format!("[clipboard_write_failed] 分配剪贴板内存失败：{error}"))
            })?;
            let ptr = GlobalLock(handle);
            if ptr.is_null() {
                return Err(AppError::Storage(
                    "[clipboard_write_failed] 剪贴板内存锁定失败".to_owned(),
                ));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr as *mut u16, wide.len());
            let _ = GlobalUnlock(handle);
            SetClipboardData(CF_TEXT, HANDLE(handle.0))
                .map(|_| ())
                .map_err(|error| AppError::Storage(format!("[clipboard_write_failed] 写剪贴板失败：{error}")))
        };
        let _ = unsafe { CloseClipboard() };
        result
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use crate::common::{AppError, AppResult};

    pub fn get_text() -> AppResult<String> {
        Err(AppError::Storage(
            "[clipboard_unsupported] 当前平台不支持剪贴板".to_owned(),
        ))
    }

    pub fn set_text(_text: &str) -> AppResult<()> {
        Err(AppError::Storage(
            "[clipboard_unsupported] 当前平台不支持剪贴板".to_owned(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::AppError;

    /// 写进去能原样读回来 —— 但**必须先备份、读完还原**。
    ///
    /// 🔴 单测跑在开发机上 ⇒ 改的就是**用户自己的剪贴板**。不还原等于
    ///    每次跑测试都把用户复制的东西清掉（实测踩过，用户当场发现）。
    #[test]
    fn round_trip_keeps_text_and_restores_user_clipboard() {
        let saved = clipboard_get().unwrap_or_default();
        let text = "MEMOC-CLIP-7731";
        let result = clipboard_set(text)
            .and_then(|_| clipboard_get())
            .and_then(|got| {
                if got == text {
                    Ok(())
                } else {
                    Err(AppError::Storage(format!("读回的是 {got:?}，不是 {text:?}")))
                }
            });
        // 还原（尽力而为：还原失败也不能让测试崩掉）。
        let _ = clipboard_set(&saved);
        assert!(result.is_ok(), "剪贴板往返失败");
    }
}
