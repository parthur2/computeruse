//! 隐藏桌面集成测试的共享 helper（`hidden_desktop_isolation*.rs` 两个测试文件共用）。
//!
//! 集成测试按 crate（测试二进制）编译，helper 只保留这一份，两侧 `mod common;` 引用；
//! 不在任何一侧复制粘贴（公共函数唯一）。
#![cfg(target_os = "windows")]
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// 同一二进制内的测试串行闸。
///
/// 隐藏桌面注册表是**进程级**全局状态，默认并行跑会让"我这张桌面还在不在"互相干扰
/// （实测：`create_close_cycle` 数到 32 张而不是 30 张，另外 2 张属于并行中的邻居）。
/// 断言依赖全局状态时，就必须把测试串起来跑。
pub fn serial() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 记事本候选路径。
///
/// 优先 `System32` 下的经典版：新版 Windows 把记事本搬到了 WindowsApps（Store 应用），
/// 那种形态第一次启动会走 Store 授权、还可能带 UAC —— 会干扰"零打扰"的判据。
pub fn notepad_candidates() -> Vec<PathBuf> {
    [
        r"C:\Windows\System32\notepad.exe",
        r"C:\Windows\notepad.exe",
        r"C:\Windows\SysWOW64\notepad.exe",
    ]
    .iter()
    .map(PathBuf::from)
    .filter(|p| p.is_file())
    .collect()
}

pub fn notepad_or_skip() -> Option<PathBuf> {
    let list = notepad_candidates();
    if list.is_empty() {
        eprintln!("[skip] 本机没有可用的 notepad.exe，跳过（不算失败）");
        return None;
    }
    Some(list[0].clone())
}

/// 在**用户桌面**上造一个**用户看不见**的顶层窗口。
///
/// 这是哨兵负向对照的关键道具。没有它就只能二选一：
/// 要么放弃负向对照（哨兵退化成"永远说无违规"的空壳也没人知道），
/// 要么真弹一个记事本窗口来测 —— 而那正是本方案要消灭的东西。
///
/// 做法：预定义窗口类 `STATIC` + 样式 `WS_POPUP` 且**不带** `WS_VISIBLE`，
/// 也不调用 `ShowWindow`。于是它：
/// - 出现在 `EnumWindows` 里（哨兵的"用户桌面窗口总数"判据能看见）
/// - 完全不可见、不抢焦点、不进 Alt-Tab（用户看不见）
///
/// `EnumWindows` 枚举的是"屏幕上所有顶层窗口"，本身就包含大量不可见窗口
/// （`user_window_count()` 在本机量到的是几百个），所以这条不是取巧。
#[cfg(target_os = "windows")]
pub fn create_invisible_user_desktop_window() -> windows::Win32::Foundation::HWND {
    use windows::Win32::Foundation::{HINSTANCE, HWND};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, HMENU, WINDOW_EX_STYLE, WINDOW_STYLE, WS_POPUP,
    };
    use windows::core::PCWSTR;

    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();

    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(WS_POPUP.0),
            0,
            0,
            0,
            0,
            // ⚠️ windows-rs 0.58 里"没有这个参数"要写成 `None::<&T>` ——
            // 本 crate 的绑定**没有** `Param<T> for Option<T>` 的 blanket 实现
            // （只有 `Param<T> for Option<&T>`），写 `None::<HWND>` 编译不过。
            None::<&HWND>,
            None::<&HMENU>,
            None::<&HINSTANCE>,
            None,
        )
        .expect("创建不可见顶层窗口失败")
    }
}

/// 系统 Edge/Chrome 路径探测（与 sidecar `browser::cdp::probe_browser_path` 同口径）。
pub fn browser_candidates() -> Vec<PathBuf> {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let pf = std::env::var("ProgramFiles").unwrap_or_default();
    let pf86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();
    [
        format!("{local}\\Microsoft\\Edge\\Application\\msedge.exe"),
        format!("{pf}\\Microsoft\\Edge\\Application\\msedge.exe"),
        format!("{pf86}\\Microsoft\\Edge\\Application\\msedge.exe"),
        format!("{local}\\Google\\Chrome\\Application\\chrome.exe"),
        format!("{pf}\\Google\\Chrome\\Application\\chrome.exe"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .filter(|p| p.is_file())
    .collect()
}

pub fn browser_or_skip() -> Option<PathBuf> {
    let list = browser_candidates();
    if list.is_empty() {
        eprintln!("[skip] 本机没有 Edge/Chrome，跳过 CDP 隔离测试（不算失败）");
        return None;
    }
    Some(list[0].clone())
}
