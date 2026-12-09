//! 交互路由的**第 4 优先级**通道：定向消息投递（`PostMessage`）。
//!
//! 为什么需要它（方案 §6.6 优先级表第 4 行）：
//! - 第 1~3 优先级（CDP / `InvokePattern` / `ValuePattern`）都要求控件**暴露语义节点**；
//!   自绘控件、部分老 MFC 控件在 UIA 树里是个空壳，直调无从下手。
//! - 第 5 优先级（enigo → 全局注入）在隐藏桌面上**结构性失效**，而且会打扰用户。
//! - `PostMessage` 直接往**目标窗口的消息队列**投递，不需要它是前台、不需要它可见、
//!   也不需要动 OS 光标 —— 正好补上这个缺口。
//!
//! ## 与全局注入的本质差别（这才是它能用的原因）
//!
//! `PostMessage` 投给**指定 hwnd 的消息队列**；全局注入投给**输入桌面的输入队列**。
//! 前者与"桌面是不是活动的"无关，后者强依赖。所以隐藏桌面上的窗口收得到前者、收不到后者。
//!
//! ## 已知边界（诚实标注，别当它是万能兜底）
//!
//! - **只实现鼠标**。文本输入走 `PostMessage` 需要自己处理 `WM_CHAR` 的字符集与焦点，
//!   各框架差异极大，做不可靠不如不做 —— 隐藏桌面上的文本输入依赖 UIA `ValuePattern`。
//! - 目标窗口必须**在跑消息循环**（正常 GUI 程序都满足；卡死的窗口会静默丢消息）。
//! - 部分控件会校验"消息来源是真实输入"（比如某些游戏 / 安全控件），此时无效 —— 属方案 §4 的 E 组。

use crate::common::{AppError, AppResult};

use super::input_control::MouseButton;

/// 投递一次鼠标点击（按下 + 抬起；`double` 时中间夹一次 `WM_LBUTTONDBLCLK`）。
///
/// `screen_x` / `screen_y` 是**屏幕绝对坐标**（与 `UiElement` 的 x/y 同一坐标系），
/// 内部会 `ScreenToClient` 转成客户区坐标再算 lParam。
pub fn post_mouse_click(
    hwnd: u64,
    screen_x: i32,
    screen_y: i32,
    button: MouseButton,
    double: bool,
) -> AppResult<()> {
    #[cfg(target_os = "windows")]
    {
        return post_mouse_click_windows(hwnd, screen_x, screen_y, button, double);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, screen_x, screen_y, button, double);
        Err(AppError::Storage(
            "定向消息投递仅支持 Windows".to_owned(),
        ))
    }
}

/// `post_mouse_click` 的 Windows 实现：屏幕坐标 → 客户区坐标 + lParam 打包。
#[cfg(target_os = "windows")]
fn post_mouse_click_windows(
    hwnd: u64,
    screen_x: i32,
    screen_y: i32,
    button: MouseButton,
    double: bool,
) -> AppResult<()> {
    use windows::Win32::Foundation::{HWND, LPARAM, POINT};
    // ⚠️ ScreenToClient 在 Graphics::Gdi（与 GetWindowDC 同处），不在 WindowsAndMessaging。
    use windows::Win32::Graphics::Gdi::ScreenToClient;

    let h = HWND(hwnd as *mut std::ffi::c_void);
    let mut pt = POINT {
        x: screen_x,
        y: screen_y,
    };
    // ScreenToClient 返回 BOOL（不是 Result），失败只有 false 可用
    if !unsafe { ScreenToClient(h, &mut pt) }.as_bool() {
        return Err(AppError::Storage(format!(
            "ScreenToClient 失败（hwnd={hwnd:#x}）—— 窗口可能已销毁"
        )));
    }

    // lParam 的打包方式由文档写死：低 16 位 x、高 16 位 y（都是客户区坐标的有符号低半字）。
    let lparam = LPARAM((((pt.x as u16) as isize) | (((pt.y as u16) as isize) << 16)) as isize);
    post_mouse_events(h, hwnd, lparam, button, double)
}

/// `post_mouse_click_windows` 的消息投递序列（move → down → [dbl] → up）。
#[cfg(target_os = "windows")]
fn post_mouse_events(
    h: windows::Win32::Foundation::HWND,
    hwnd: u64,
    lparam: windows::Win32::Foundation::LPARAM,
    button: MouseButton,
    double: bool,
) -> AppResult<()> {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{
        PostMessageW, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK,
        WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
    };

    const MK_LBUTTON: usize = 0x0001;
    const MK_RBUTTON: usize = 0x0002;
    const MK_MBUTTON: usize = 0x0010;

    let (down, up, dbl, mk) = match button {
        MouseButton::Left => (WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, MK_LBUTTON),
        MouseButton::Right => (WM_RBUTTONDOWN, WM_RBUTTONUP, WM_RBUTTONDOWN, MK_RBUTTON),
        MouseButton::Middle => (WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MBUTTONDBLCLK, MK_MBUTTON),
    };

    let send = |msg: u32, wparam: usize| -> AppResult<()> {
        unsafe { PostMessageW(h, msg, WPARAM(wparam), lparam) }.map_err(|e| {
            AppError::Storage(format!(
                "PostMessageW 失败（hwnd={hwnd:#x}, msg=0x{msg:04X}）: {e}"
            ))
        })
    };

    // 先给一条移动消息：不少控件要靠它更新内部 hover / 命中状态，否则点了没反应。
    send(WM_MOUSEMOVE, 0)?;
    send(down, mk)?;
    if double {
        send(dbl, mk)?;
    }
    send(up, 0)?;
    Ok(())
}

/// 投递一次鼠标移动（不带按键）。
pub fn post_mouse_move(hwnd: u64, screen_x: i32, screen_y: i32) -> AppResult<()> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_MOUSEMOVE};

        let h = HWND(hwnd as *mut std::ffi::c_void);
        let mut pt = POINT {
            x: screen_x,
            y: screen_y,
        };
        // ScreenToClient 返回 BOOL（不是 Result），失败只有 false 可用
        if !unsafe { ScreenToClient(h, &mut pt) }.as_bool() {
            return Err(AppError::Storage(format!(
                "ScreenToClient 失败（hwnd={hwnd:#x}）—— 窗口可能已销毁"
            )));
        }
        let lparam = LPARAM((((pt.x as u16) as isize) | (((pt.y as u16) as isize) << 16)) as isize);
        unsafe { PostMessageW(h, WM_MOUSEMOVE, WPARAM(0), lparam) }
            .map_err(|e| AppError::Storage(format!("PostMessageW(WM_MOUSEMOVE) 失败: {e}")))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, screen_x, screen_y);
        Err(AppError::Storage("定向消息投递仅支持 Windows".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    /// lParam 打包是这条通道最容易写错的地方：x 在低半字、y 在高半字，
    /// 且**负数（副屏左侧 / 窗口上方的客户区坐标）必须按有符号低半字截断**。
    #[test]
    fn lparam_packs_xy_signed_low_half() {
        fn pack(x: i32, y: i32) -> isize {
            (((x as u16) as isize) | (((y as u16) as isize) << 16)) as isize
        }
        assert_eq!(pack(0, 0), 0);
        assert_eq!(pack(10, 20), (10 | (20 << 16)) as isize);
        // 负数：低半字是补码，解包时要按 i16 读回
        let p = pack(-1, -2);
        let lx = (p & 0xFFFF) as u16 as i16;
        let ly = ((p >> 16) & 0xFFFF) as u16 as i16;
        assert_eq!((lx, ly), (-1, -2));
    }
}
