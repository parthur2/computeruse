//! A-34 窗口管理模块：窗口枚举、查找、操作。

use crate::common::{AppError, AppResult};
use serde::{Deserialize, Serialize};

/// 窗口信息
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    /// 窗口句柄（Windows: HWND 数值）
    pub hwnd: u64,
    /// 窗口标题
    pub title: String,
    /// 窗口类名
    pub class_name: String,
    /// 进程 ID
    pub process_id: u32,
    /// 进程名称
    pub process_name: String,
    /// 位置 x
    pub x: i32,
    /// 位置 y
    pub y: i32,
    /// 宽度
    pub width: i32,
    /// 高度
    pub height: i32,
    /// 是否可见
    pub is_visible: bool,
    /// 是否最小化
    pub is_minimized: bool,
    /// 是否最大化
    pub is_maximized: bool,
    /// 是否前台窗口
    pub is_foreground: bool,
    /// 是否在宿主的保护名单里（自身 + 子进程）。
    ///
    /// 🔴 **只读观测放行、危险行为拒绝**（见 `self_guard`）：受保护窗口照样列得出来，
    /// 但这个标记告诉模型"看得见、动不得" —— 免得它反复去点然后反复被拒。
    #[serde(default)]
    pub protected: bool,
}

/// 窗口查找结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowFindResult {
    /// 是否找到
    pub found: bool,
    /// 窗口信息（找到时有值）
    pub window: Option<WindowInfo>,
}

/// 列出所有可见窗口（**受保护进程的窗口照列**，只打 `protected` 标记）。
///
/// 🔴 口径（2026-11-14 修订）：**只读观测放行** —— 模型需要"看得见有哪些窗口"才能决定点哪个；
/// 把它藏掉只会让模型换个关键字反复重试。真正危险的动作（关 / 杀 / 输入 / 改窗口）
/// 由各操作入口的闸拦下。
pub fn list_windows() -> AppResult<Vec<WindowInfo>> {
    Ok(raw_windows()?
        .into_iter()
        .map(|mut window| {
            window.protected = super::self_guard::is_denied_window_parts(
                window.process_id,
                &window.process_name,
            );
            window
        })
        .collect())
}

/// 未过滤的窗口枚举。
///
/// 自身防护闸要看到**原始集合**才能区分"这个窗口被禁止"与"没有这个窗口"——
/// 过滤掉之后模型只会得到"没找到"，于是换个关键字反复重试。
fn raw_windows() -> AppResult<Vec<WindowInfo>> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::list_windows_impl()
    }

    #[cfg(not(target_os = "windows"))]
    {
        Ok(Vec::new())
    }
}

/// 查找窗口（按标题关键字、类名或句柄）。
///
/// 命中受保护进程的窗口时**直接报错**（而不是"没找到"）——
/// 模型据此知道"这条路被禁止"，从而换目标而不是反复重试。
pub fn find_window(
    keyword: Option<&str>,
    hwnd: Option<u64>,
    class_name: Option<&str>,
) -> AppResult<WindowFindResult> {
    let windows = raw_windows()?;
    match pick_window(&windows, keyword, hwnd, class_name)? {
        Some(window) => Ok(WindowFindResult {
            found: true,
            window: Some(window),
        }),
        None => Ok(WindowFindResult {
            found: false,
            window: None,
        }),
    }
}

/// `find_window` 的匹配本体：句柄 → 类名 → 关键字。
///
/// 🔴 只读观测**不受自身防护闸限制**（口径 2026-11-14）：找得到 ≠ 动得了。
/// 真要关 / 激活 / 改它时，由对应操作入口的闸拒绝。
fn pick_window(
    windows: &[WindowInfo],
    keyword: Option<&str>,
    hwnd: Option<u64>,
    class_name: Option<&str>,
) -> AppResult<Option<WindowInfo>> {
    if let Some(hwnd) = hwnd {
        if let Some(window) = windows.iter().find(|w| w.hwnd == hwnd) {
            return Ok(Some(window.clone()));
        }
    }

    if let Some(class) = class_name {
        if let Some(window) = windows.iter().find(|w| w.class_name.contains(class)) {
            return Ok(Some(window.clone()));
        }
    }

    // 按关键字查找：进程名优先，其次标题（A-63 修复：避免资源管理器标题含
    // 关键字时误匹配非目标窗口——如用户开着 llmflow 目录，Explorer 标题含 "llmflow"）。
    if let Some(kw) = keyword {
        let kw_lower = kw.to_lowercase();
        if let Some(window) = find_window_by_keyword(windows, &kw_lower) {
            return Ok(Some(window.clone()));
        }
    }
    Ok(None)
}

/// `find_window` 的关键字匹配：进程名优先，其次标题；`kw_lower` 需已小写。
fn find_window_by_keyword<'a>(windows: &'a [WindowInfo], kw_lower: &str) -> Option<&'a WindowInfo> {
    // 进程名匹配优先（如 llmflow.exe 命中 "llmflow"）
    if let Some(window) = windows
        .iter()
        .find(|w| w.process_name.to_lowercase().contains(kw_lower))
    {
        return Some(window);
    }
    // 标题匹配兜底
    windows
        .iter()
        .find(|w| w.title.to_lowercase().contains(kw_lower))
}

/// 获取当前活动窗口
pub fn get_active_window() -> AppResult<Option<WindowInfo>> {
    #[cfg(target_os = "windows")]
    {
        windows_impl::get_active_window_impl()
    }

    #[cfg(not(target_os = "windows"))]
    {
        Ok(None)
    }
}

/// 激活窗口（置为前台）
///
/// 🔴 首行是自身防护闸：受保护进程（宿主自身及其子进程）的窗口不许被激活。
pub fn activate_window(hwnd: u64) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "激活窗口")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::activate_window_impl(hwnd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Ok(false)
    }
}

/// 移动窗口
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被移动。
pub fn move_window(hwnd: u64, x: i32, y: i32) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "移动窗口")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::move_window_impl(hwnd, x, y)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, x, y);
        Ok(false)
    }
}

/// 调整窗口大小
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被改尺寸。
pub fn resize_window(hwnd: u64, width: i32, height: i32) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "调整窗口大小")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::resize_window_impl(hwnd, width, height)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, width, height);
        Ok(false)
    }
}

/// 最小化窗口
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被最小化。
pub fn minimize_window(hwnd: u64) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "最小化窗口")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::minimize_window_impl(hwnd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Ok(false)
    }
}

/// 最大化窗口
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被最大化。
pub fn maximize_window(hwnd: u64) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "最大化窗口")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::maximize_window_impl(hwnd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Ok(false)
    }
}

/// 恢复窗口
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被还原。
pub fn restore_window(hwnd: u64) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "恢复窗口")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::restore_window_impl(hwnd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Ok(false)
    }
}

/// 关闭窗口
///
/// 🔴 首行两道闸：**父进程保护闸**（`WM_CLOSE` 打到宿主自己的窗口上，宿主就"莫名其妙
/// 关掉了"——Tauri 的 title 与被测程序常常互换，模型找错窗口是常态；本函数是全仓
/// 唯一的 `WM_CLOSE` 出口，闸放在这一处即全覆盖）与**自身防护闸**（宿主注入的
/// PID 名单）。判据见 [`super::parent_guard`] / [`super::self_guard`] 模块头。
pub fn close_window(hwnd: u64) -> AppResult<bool> {
    super::parent_guard::guard_window_close(hwnd)?;
    super::self_guard::guard_window(hwnd, "关闭窗口")?;

    #[cfg(target_os = "windows")]
    {
        windows_impl::close_window_impl(hwnd)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        Ok(false)
    }
}

/// 设置窗口置顶
///
/// 🔴 首行是自身防护闸：受保护进程的窗口不许被置顶。
pub fn set_topmost(hwnd: u64, topmost: bool) -> AppResult<bool> {
    super::self_guard::guard_window(hwnd, "设置窗口置顶")?;
    #[cfg(target_os = "windows")]
    {
        windows_impl::set_topmost_impl(hwnd, topmost)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, topmost);
        Ok(false)
    }
}

// ─── Windows 实现 ────────────────────────────────────────────────

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM};
    use windows::Win32::System::Threading::{
        AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, SetActiveWindow, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, ASFW_ANY, BringWindowToTop, EnumWindows, GetClassNameW,
        GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
        HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, IsZoomed,
        PostMessageW, SetForegroundWindow, SetWindowPos, ShowWindow, SW_MAXIMIZE, SW_MINIMIZE,
        SW_RESTORE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_CLOSE,
    };

    /// 构造 Win32 调用失败错误（含错误码，供 LLM 诊断）。
    fn win32_err(action: &str) -> AppError {
        let code = windows::core::Error::from_win32().code().0;
        AppError::Storage(format!("{action}失败（Win32 错误码 {code:#x}）"))
    }

    /// 列出所有可见窗口
    pub fn list_windows_impl() -> AppResult<Vec<WindowInfo>> {
        let mut windows: Vec<WindowInfo> = Vec::new();

        unsafe {
            let _ = EnumWindows(
                Some(enum_windows_callback),
                LPARAM(&mut windows as *mut Vec<WindowInfo> as isize),
            );
        }

        Ok(windows)
    }

    unsafe extern "system" fn enum_windows_callback(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let windows = unsafe { &mut *(lparam.0 as *mut Vec<WindowInfo>) };

        // 只处理可见窗口
        let is_visible = unsafe { IsWindowVisible(hwnd).as_bool() };
        if is_visible {
            let mut title_buf = [0u16; 512];
            let title_len = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
            // r35: 字节数组切片（非字符串），无字符边界 panic
            let title = String::from_utf16_lossy(&title_buf[..title_len as usize]);

            let mut class_buf = [0u16; 256];
            let class_len = unsafe { GetClassNameW(hwnd, &mut class_buf) };
            // r35: 字节数组切片（非字符串），无字符边界 panic
            let class_name = String::from_utf16_lossy(&class_buf[..class_len as usize]);

            if !title.is_empty() {
                let mut rect = windows::Win32::Foundation::RECT::default();
                unsafe {
                    let _ = GetWindowRect(hwnd, &mut rect);
                }

                // A-63：取进程 ID + 进程名（供 find_window 进程名优先匹配）
                let mut process_id: u32 = 0;
                unsafe {
                    let _ = GetWindowThreadProcessId(hwnd, Some(&mut process_id));
                }
                let process_name = process_name_of(process_id);

                windows.push(WindowInfo {
                    hwnd: hwnd.0 as u64,
                    title,
                    class_name,
                    process_id,
                    process_name,
                    x: rect.left,
                    y: rect.top,
                    width: rect.right - rect.left,
                    height: rect.bottom - rect.top,
                    is_visible: true,
                    is_minimized: unsafe { IsIconic(hwnd).as_bool() },
                    is_maximized: unsafe { IsZoomed(hwnd).as_bool() },
                    is_foreground: false,
                    protected: false,
                });
            }
        }

        BOOL::from(true)
    }

    /// 获取进程可执行文件名（不含路径），失败返回空串。
    fn process_name_of(process_id: u32) -> String {
        if process_id == 0 {
            return String::new();
        }
        unsafe {
            let handle = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) {
                Ok(h) => h,
                Err(_) => return String::new(),
            };
            let mut buf = [0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(handle);
            if !ok || size == 0 {
                return String::new();
            }
            // r35: 字节数组切片（非字符串），无字符边界 panic（注：逃生口标记须半角冒号）
            let path = String::from_utf16_lossy(&buf[..size as usize]);
            path.rsplit('\\').next().unwrap_or("").to_owned()
        }
    }

    /// 获取当前活动窗口
    pub fn get_active_window_impl() -> AppResult<Option<WindowInfo>> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_invalid() {
                return Ok(None);
            }

            let windows = list_windows_impl()?;
            Ok(windows.into_iter().find(|w| w.hwnd == hwnd.0 as u64))
        }
    }

    /// 激活窗口（置为前台）；失败返回 Err（带 Win32 错误码）。
    ///
    /// 🔴 **Windows 的前台锁**：非前台进程调 `SetForegroundWindow` 会被系统拒绝
    ///    （「用户正在打字」时尤其明显）⇒ 表现为「点了激活但窗口没切过来」。
    ///    绕法按 Win32 官方口径与实测顺序来：
    ///    ① 先直接试（没被锁时这就够，**不产生任何副作用**）；
    ///    ② 被拒 ⇒ `AllowSetForegroundWindow(ASFW_ANY)` 放行任何进程设前台；
    ///    ③ `AttachThreadInput` 把本线程的输入队列**挂到前台线程**上（成对 detach）；
    ///    ④ `BringWindowToTop` + `SetActiveWindow` + 再试 `SetForegroundWindow`；
    ///    ⑤ 还是不行 ⇒ 按一次**空 ALT 键**（keydown+keyup，系统据此放开前台锁）再试。
    ///
    /// ⚠️ ALT 解锁会往当前前台窗口发一次 ALT 键 —— 那一瞬间用户正在用的窗口
    ///    可能收到一个「菜单被激活」的事件（这是 Windows 上唯一的通用解锁手段）。
    pub fn activate_window_impl(hwnd: u64) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "activate_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            // 如果窗口最小化，先恢复
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            if SetForegroundWindow(hwnd).as_bool() {
                return Ok(true);
            }
            // ② 放行任何进程设前台（对本进程也有效：它把「谁能抢前台」的判定放宽）
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            // ③ 把输入队列挂到前台线程上
            let foreground = GetForegroundWindow();
            let fg_thread = if foreground.is_invalid() {
                0
            } else {
                GetWindowThreadProcessId(foreground, None)
            };
            let own_thread = GetCurrentThreadId();
            let attached = fg_thread != 0
                && fg_thread != own_thread
                && AttachThreadInput(own_thread, fg_thread, true).as_bool();
            // ④ 抬到最前 + 设活动窗口 + 再切前台
            let _ = BringWindowToTop(hwnd);
            let _ = SetActiveWindow(hwnd);
            let mut ok = SetForegroundWindow(hwnd).as_bool();
            if attached {
                let _ = AttachThreadInput(own_thread, fg_thread, false);
            }
            if !ok {
                // ⑤ 空 ALT 解锁：按下再松开 ALT，系统会放开前台锁
                keybd_event(VK_MENU.0 as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
                keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
                ok = SetForegroundWindow(hwnd).as_bool();
            }
            if !ok {
                return Err(AppError::Storage(format!(
                    "{}（Windows 前台锁没解开：目标窗口可能属于更高权限的进程，或用户正在键入）",
                    win32_err("activate_window")
                )));
            }
            Ok(true)
        }
    }

    /// 移动窗口；失败返回 Err（带 Win32 错误码）。
    pub fn move_window_impl(hwnd: u64, x: i32, y: i32) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "move_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            let mut rect = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);

            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;

            if !SetWindowPos(hwnd, None, x, y, width, height, SWP_NOZORDER | SWP_NOSIZE).is_ok() {
                return Err(win32_err("move_window"));
            }
            Ok(true)
        }
    }

    /// 调整窗口大小；失败返回 Err（带 Win32 错误码）。
    pub fn resize_window_impl(hwnd: u64, width: i32, height: i32) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "resize_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            let mut rect = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);

            if !SetWindowPos(
                hwnd,
                None,
                rect.left,
                rect.top,
                width,
                height,
                SWP_NOZORDER | SWP_NOMOVE,
            )
            .is_ok()
            {
                return Err(win32_err("resize_window"));
            }
            Ok(true)
        }
    }

    /// 最小化窗口。注意：ShowWindow 返回值是「此前可见性」而非操作成败（Win32 语义），
    /// 因此只做句柄有效性前置校验，调用后返回成功；句柄无效时返回 Err。
    pub fn minimize_window_impl(hwnd: u64) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "minimize_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
            Ok(true)
        }
    }

    /// 最大化窗口（ShowWindow 返回值语义同 minimize，见上）。
    pub fn maximize_window_impl(hwnd: u64) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "maximize_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            let _ = ShowWindow(hwnd, SW_MAXIMIZE);
            Ok(true)
        }
    }

    /// 恢复窗口（ShowWindow 返回值语义同 minimize，见上）。
    pub fn restore_window_impl(hwnd: u64) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "restore_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            let _ = ShowWindow(hwnd, SW_RESTORE);
            Ok(true)
        }
    }

    /// 关闭窗口；PostMessageW 失败返回 Err（带 Win32 错误码）。
    pub fn close_window_impl(hwnd: u64) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "close_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            if !PostMessageW(hwnd, WM_CLOSE, None, None).is_ok() {
                return Err(win32_err("close_window"));
            }
            Ok(true)
        }
    }

    /// 设置窗口置顶；SetWindowPos 失败返回 Err（带 Win32 错误码）。
    pub fn set_topmost_impl(hwnd: u64, topmost: bool) -> AppResult<bool> {
        unsafe {
            let hwnd = HWND(hwnd as *mut std::ffi::c_void);
            if !IsWindow(hwnd).as_bool() {
                return Err(AppError::Storage(
                    "focus_window 失败：窗口句柄无效（可能已销毁）".to_owned(),
                ));
            }
            // A-61 修复：置顶前记录窗口位置，防止系统/应用在置顶时把窗口移到其他显示器
            //（用户实测：focus_window 后 AutoWallpaper 窗口从主屏 (240,56) 漂移到副屏 y=-970）
            let mut rect = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(hwnd, &mut rect);
            let (ox, oy, ow, oh) = (
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
            );

            let insert_after = if topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            if !SetWindowPos(hwnd, insert_after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE).is_ok() {
                return Err(win32_err("focus_window"));
            }

            // 置顶后校验：若位置被改变（移出原显示器），移回原位（保持大小与 z 序）
            let mut after = windows::Win32::Foundation::RECT::default();
            let _ = GetWindowRect(hwnd, &mut after);
            if (after.left, after.top) != (ox, oy) {
                let _ = SetWindowPos(hwnd, None, ox, oy, ow, oh, SWP_NOZORDER | SWP_NOSIZE);
            }
            Ok(true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_list_windows() {
        let result = list_windows();
        assert!(result.is_ok());
        let windows = result.unwrap();
        println!("找到 {} 个窗口", windows.len());
        for w in windows.iter().take(5) {
            println!("  {}: {}", w.hwnd, w.title);
        }
    }

    #[test]
    fn test_find_window() {
        let result = find_window(Some("Chrome"), None, None);
        assert!(result.is_ok());
    }
}
