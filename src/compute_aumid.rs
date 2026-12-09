//! 进程 AppUserModelID —— sidecar crate 内的唯一字面量 + 唯一实现。
//!
//! ## 与 memochat 版的差异（为什么没有 build.rs）
//!
//! memochat 里 sidecar 是独立 crate（不在 workspace），编译期拿不到主 crate
//! 的符号，AUMID 只能由 sidecar 的 `build.rs` 在编译期从主 crate 源码抽出
//! 字面量、以 `MEMOCHAT_APP_AUMID` 环境变量注入。memowgpu 里本 crate 就在
//! workspace 内，这个前提不成立 —— AUMID 单一来源直接收进本模块，
//! `main.rs` 调 [`set_for_current_process`]，build.rs 不再移植。
//!
//! Windows 任务管理器"应用"标签页按 AUMID 把同组进程折叠成一个应用组；
//! 本 crate 设了自己的 AUMID（宿主 memogi 尚未设 AUMID，暂不并入任何组；
//! 宿主将来要分组时，在本模块补同一字面量的宿主侧消费点）。

/// sidecar 进程的 AppUserModelID。
pub const APP_AUMID: &str = "com.memogi.app";

/// 把本进程登记为 [`APP_AUMID`] 这个应用的一员。失败**不 panic** ——
/// AUMID 设不上只影响任务管理器归组，不该挂掉 sidecar 启动。
#[cfg(windows)]
pub fn set_for_current_process() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    let wide: Vec<u16> = APP_AUMID.encode_utf16().collect();
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(PCWSTR(wide.as_ptr()));
    }
}

/// 非 Windows 平台：纯空操作 —— 让调用点不必写 `#[cfg(windows)]` 分支。
#[cfg(not(windows))]
pub fn set_for_current_process() {}

#[cfg(test)]
mod tests {
    use super::*;

    /// 字面量不允许含空格、不允许超 128 字符（MSDN 对 AppUserModelID 的格式要求）。
    /// 不是格式的话 `SetCurrentProcessExplicitAppUserModelID` 会直接失败，
    /// 而失败原因是"格式不合法"还是"权限不足"在调用现场看不出来 —— 提前卡住。
    #[test]
    fn app_aumid_format_is_valid() {
        assert!(!APP_AUMID.contains(' '), "AUMID 不允许含空格");
        assert!(
            APP_AUMID.len() <= 128,
            "AUMID 超 128 字符（当前 {}）",
            APP_AUMID.len()
        );
        assert!(!APP_AUMID.is_empty(), "AUMID 不能为空字符串");
    }
}
