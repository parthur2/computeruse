//! 无感测试隔离的底座：在 `WinSta0` 内建一张用户永远看不到的桌面。
//!
//! 方案与实测依据见 `doc/invisible-test-isolation.md`（§3 语义 / §12 P0 实测）。
//!
//! ## 三条 Win32 语义（方案为什么成立）
//!
//! 1. **桌面必须建在交互窗口站 `WinSta0` 内**（`CreateDesktopW` 的 `lpszDevice` 传窗口站名，
//!    第二参数 `pDevmode` 传 null 表示"用它的默认桌面"）。官方定义：
//!    "The interactive window station is the only window station that can display a user
//!    interface or receive user input. ... It is always named 'WinSta0'."
//!    另建窗口站是 noninteractive 的 —— 既显示不了 UI、也接不到输入，等于自己把方案废掉。
//! 2. **`CreateProcessW` + `STARTUPINFOW.lpDesktop`** 让被测程序**连同它此后弹出的所有子窗口**
//!    都归属这张桌面。一次指定、全程生效，不需要逐个搬窗口。
//! 3. **切线程桌面，绝不切屏幕**：`SetThreadDesktop` 把**当前线程**绑到目标桌面，
//!    才能对该桌面的窗口做 UIA / `PrintWindow` 取证。线程一旦绑过桌面就不能再改绑，
//!    所以每次都要用**全新的专用线程**（[`HiddenDesktop::run_on_desktop`] 已封装）。
//!
//! ## 红线（由守卫 `no_forbidden_api_in_hidden_desktop` 强制）
//!
//! 本文件**禁止出现**下列符号（写字面量会让守卫自证违规，所以这里只描述类别）：
//! - **屏幕级桌面切换 API** —— 它会把用户整块屏幕切走。全仓唯一永久禁用的 API。
//! - **三个全局输入注入 API**（键盘注入 / 鼠标注入 / 光标定位）。
//!
//! 输入侧为什么不需要它们：非输入桌面上这些 API **结构性失效**（必然 `ERROR_ACCESS_DENIED`），
//! 这不是缺陷而是 Windows 的锁屏同源机制。好处是"想误伤用户键鼠也做不到"成了
//! **API 级保证**，而不是靠代码纪律 —— 这是本方案最强的技术卖点（见方案 §3.1）。
//!
//! ## 残留与清理
//!
//! `CloseDesktop` **不会杀进程**，只让窗口悬空。所以清理顺序固定为
//! **先杀进程树 → 再关桌面**（[`HiddenDesktop::close`] 已按此顺序实现）。

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::common::{AppError, AppResult};

/// 桌面全访问权限（`DESKTOP_ALL_ACCESS`）。
///
/// 用字面量而非 crate 常量：该值的导出名在 windows-rs 各版本间变动过，
/// 而它是文档化的稳定位掩码（`DESKTOP_CREATEWINDOW | ... | STANDARD_RIGHTS_REQUIRED`）。
const DESKTOP_ALL_ACCESS: u32 = 0x000F_01FF;

/// 建桌面后等待可见窗口出现的默认轮询上限（毫秒）。
pub const DEFAULT_WAIT_WINDOW_MS: u64 = 15_000;

/// `isolation_launch` 不指定 `desktop` 时用的默认 tag。
///
/// tag 是**复用键**（[`create_or_reuse`]）：同一个 tag 永远指向同一张活着的桌面。
/// 放在这里而不是散在调用方：桌面命名（含 `-{pid}` 后缀）是 `hidden_desktop` 的内部约定，
/// 调用方只该关心"我这一类测试用哪个 tag"。
pub const DEFAULT_DESKTOP_TAG: &str = "MemoTest";

/// 本进程该用的桌面 tag：默认值 + 进程级隔离 id 派生（见 [`crate::computeruse::isolation_id`]）。
///
/// 隔离 id 未设置时**逐字返回** [`DEFAULT_DESKTOP_TAG`] —— 常驻模式（宿主 stdio 驱动）
/// 不设 id，于是这一层的存在对既有行为零影响。
///
/// 之所以不把 id 直接塞进 [`DEFAULT_DESKTOP_TAG`] 常量：常量是编译期的，
/// 而 id 来自命令行；两者混一处会让"默认值"这个唯一事实源变成两个。
pub fn default_tag() -> String {
    crate::computeruse::isolation_id::desktop_tag(DEFAULT_DESKTOP_TAG)
}

/// 窗口面积下限：小于它的"可见窗口"通常是系统杂项（见方案 §12.4 实测）。
const MIN_INTERESTING_AREA: i64 = 200 * 200;

// ─── 结构拆分（对外路径 `hidden_desktop::*` 不变） ─────────────────
//
// 子模块经 `use super::*` 取用本文件的 use / 常量；公共 API 由下面的
// `pub use` 原样导出，调用方路径与行为均不变。内部共享的函数显式引入，
// 保持 crate 私有（不进公共 API）。

mod desktop;
mod level;
mod process;
mod registry;
mod sentinel;
mod window;

pub use desktop::HiddenDesktop;
pub use level::IsolationLevel;
pub use process::process_image_name;
pub use registry::{
    all, close_all, close_desktop, create_or_reuse, cursor_pos, find_by_tag,
    foreground_is_isolated, get, isolation_in_effect, owner_of, point_hits_isolated_window,
    register,
};
pub use sentinel::{
    Sentinel, SentinelReport, UserDesktopBaseline, foreground_hwnd, sentinel_running,
    sentinel_start, sentinel_stop, user_desktop_baseline, user_window_count,
};
pub use window::DesktopWindow;

use level::quote_arg;
use process::{child_env_block, enum_desktop_windows_raw, kill_process_trees};

/// 输入注入被拒时抛出的稳定标记。
///
/// 🔴 与 `builtin.desktop.use` description 里的标记清单**必须逐字一致** ——
/// 由守卫 `isolation_violation_marker_declared` 双向比对（`AGENTS.md` §3.7）。
pub const ISOLATION_VIOLATION_MARKER: &str = "[isolation_violation]";

/// 隐藏桌面不可用时抛出的稳定标记（非 Windows / 建桌面失败）。
pub const ISOLATION_UNAVAILABLE_MARKER: &str = "[isolation_unavailable]";

/// 在隐藏桌面上启动失败时抛出的稳定标记。
pub const ISOLATION_LAUNCH_FAILED_MARKER: &str = "[isolation_launch_failed]";

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ─── 守卫测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
