//! A-34 桌面自动化主服务：统一入口，分发各种桌面自动化操作。

use crate::common::AppResult;

// ─── 对外契约（环境变量名） ───────────────────────────────────────

/// 由 `isolation_launch` **自动**写给被测进程的环境变量，值恒为 `"1"`。
///
/// ## 为什么要有它
///
/// 隐藏桌面只隔离**窗口**，不隔离**进程共用的系统资源**。WebView2 / Chromium 这类
/// 运行时的 browser 进程是按「user data folder」单例的：被测实例与用户正开着的实例
/// 只要用同一个 folder，就会 attach 到**同一个** `msedgewebview2.exe`。
/// 于是收尾的 `kill_process_trees`（`taskkill /F /T`）一杀被测实例，
/// **共享的 browser 进程跟着走，用户那个窗口直接白屏** ——
/// 现场就长成「用一次 computeruse，自己开着的程序就没了」。
///
/// 光靠 sidecar 没法解决：profile 目录是被测程序自己算的（Tauri 用
/// `%LOCALAPPDATA%\{identifier}`），只有被测程序自己能改。所以这里只负责
/// **如实声明「你是被隔离启动的」**，由被测程序自己决定要不要连带隔离 profile。
/// 见 MemoChat 侧 `src-tauri/src/webview_profile.rs`。
///
/// ## 为什么是中性前缀
///
/// 本 sidecar 是**共享可执行文件**（`llmflow` 也启动同名程序），不该认识
/// MemoChat 的私有变量名 —— 与 `parent_guard::PARENT_PID_ENV` 同一个理由。
/// 被测程序不认识这个变量时，多一个环境变量完全无害。
///
/// 调用方可以在 `envs` 里重写它（后面的条目覆盖前面的），例如传 `0` 表示
/// 「我知道会共享 browser 进程，别管」。
pub const ISOLATED_LAUNCH_ENV: &str = "COMPUTERUSE_ISOLATED_LAUNCH";

/// 被隔离程序的 WebView2 user data 目录名（宿主 MemoChat 侧
/// `webview_profile.rs::PROFILE_ENV` 的同名字符串）。
///
/// 与 [`ISOLATED_LAUNCH_ENV`] 的分工：那条是**声明**「你是被隔离启动的」，
/// 由被测程序自己决定怎么隔离；这条是**指名**隔离到哪个目录 —— 只在
/// 本进程有隔离 id 时由 [`super::isolation_id`] 派生并自动注入
/// （CLI 模式：`--id=<uuid>`，不给则用 pid 派生）。
///
/// 为什么必须自动注入、不能只靠调用方传：默认 profile 名是**固定值**，
/// 两个用例并行就会共用同一份 user data folder ⇒ 共用 `msedgewebview2.exe`
/// ⇒ 一边收尾强杀连坐另一边。派生的名字由 id 决定，模型不必知道这件事。
pub const WEBVIEW_PROFILE_ENV: &str = "MEMOCHAT_WEBVIEW_PROFILE";


mod action;
mod browser;
mod browser_assert;
mod capture;
mod element;
mod helpers;
mod input;
mod isolation;
mod launch;
mod ocr;
mod sandbox;
mod sandbox_window;
mod shot_store;
mod sys_ops;
mod types;
mod uitree;
mod windows;

pub use action::*;
pub use types::*;
/// 沙箱容器栈恢复的一次性注册入口（`-setup-sandbox-reset` 用，见 sandbox.rs）。
pub use sandbox::setup_reset_task;
/// CLI 后端的脚本步骤也走这一个注入器（`helpers` 模块本身保持私有）
pub(crate) use helpers::with_project_root;

/// 桌面自动化服务
pub struct DesktopAutomation;

impl DesktopAutomation {
    /// 执行桌面自动化动作
    pub fn execute(request: DesktopRequest) -> AppResult<DesktopResponse> {
        match request.action {
            DesktopAction::Capture => Self::handle_capture(&request),
            DesktopAction::Find => Self::handle_find(&request),
            DesktopAction::FindAll => Self::handle_find_all(&request),
            DesktopAction::OcrTable => Self::handle_ocr_table(&request),
            DesktopAction::Click => Self::handle_click(&request),
            DesktopAction::Type => Self::handle_type(&request),
            DesktopAction::Key => Self::handle_key(&request),
            DesktopAction::Scroll => Self::handle_scroll(&request),
            DesktopAction::Drag => Self::handle_drag(&request),
            DesktopAction::MoveMouse => Self::handle_move_mouse(&request),
            DesktopAction::Wait => Self::handle_wait(&request),
            DesktopAction::LaunchApp => Self::handle_launch_app(&request),
            DesktopAction::ListWindows => Self::handle_list_windows(),
            DesktopAction::FindWindow => Self::handle_find_window(&request),
            DesktopAction::GetActiveWindow => Self::handle_get_active_window(),
            DesktopAction::ActivateWindow => Self::handle_activate_window(&request), DesktopAction::MoveWindow => Self::handle_move_window(&request),
            DesktopAction::ResizeWindow => Self::handle_resize_window(&request), DesktopAction::MinimizeWindow => Self::handle_minimize_window(&request),
            DesktopAction::MaximizeWindow => Self::handle_maximize_window(&request), DesktopAction::RestoreWindow => Self::handle_restore_window(&request),
            DesktopAction::CloseWindow => Self::handle_close_window(&request), DesktopAction::FocusWindow => Self::handle_focus_window(&request),
            DesktopAction::GetWindowInfo => Self::handle_get_window_info(&request), DesktopAction::ListScreens => Self::handle_list_screens(),
            DesktopAction::UiTree => Self::handle_ui_tree(&request),
            DesktopAction::UiText => Self::handle_ui_text(&request),
            // 元素三件套并一行（isolation 同款排版）：都是 A-63 快照族
            DesktopAction::ElementClick => Self::handle_element_click(&request), DesktopAction::ElementFind => Self::handle_element_find(&request),
            DesktopAction::ElementSetValue => Self::handle_element_set_value(&request),
            DesktopAction::Assert => Self::handle_assert(&request),
            DesktopAction::ProcessList => Self::handle_process_list(&request),
            DesktopAction::ProcessStop => Self::handle_process_stop(&request),
            DesktopAction::ClipboardGet => Self::handle_clipboard_get(&request),
            DesktopAction::ClipboardSet => Self::handle_clipboard_set(&request),
            DesktopAction::ReplayResolve => Self::handle_replay_resolve(&request),
            DesktopAction::ReplayVerify => Self::handle_replay_verify(&request),
            DesktopAction::RunScript => Self::handle_run_script(&request),
            // ─── 无感隔离 ────────────────────────────────────────
            DesktopAction::IsolationProbe => Self::handle_isolation_probe(&request), DesktopAction::IsolationStatus => Self::handle_isolation_status(&request),
            DesktopAction::IsolationLaunch => Self::handle_isolation_launch(&request), DesktopAction::IsolationList => Self::handle_isolation_list(&request),
            DesktopAction::IsolationClose => Self::handle_isolation_close(&request), DesktopAction::IsolationSentinelStart => Self::handle_isolation_sentinel_start(&request),
            DesktopAction::IsolationSentinelStop => Self::handle_isolation_sentinel_stop(&request),
            // ─── Windows Sandbox 档（宿主侧执行，见 sandbox.rs 模块头）────────
            DesktopAction::SandboxLaunch | DesktopAction::SandboxHide | DesktopAction::SandboxShow
            | DesktopAction::SandboxStatus | DesktopAction::SandboxSend | DesktopAction::SandboxReset => Self::handle_sandbox(&request),
            // 浏览器动作（71 个 Browser* 变体）统一进 handle_browser；
            // 逐个变体列在 or-pattern 中以保证 match 穷尽（新增变体会编译报错）。
            DesktopAction::BrowserNavigate | DesktopAction::BrowserEval | DesktopAction::BrowserSnapshot | DesktopAction::BrowserClick | DesktopAction::BrowserType | DesktopAction::BrowserWait | DesktopAction::BrowserPress | DesktopAction::BrowserQuery | DesktopAction::BrowserAssert | DesktopAction::BrowserListPages | DesktopAction::BrowserListFrames | DesktopAction::BrowserMock
            | DesktopAction::BrowserSelect | DesktopAction::BrowserReload | DesktopAction::BrowserBack | DesktopAction::BrowserForward | DesktopAction::BrowserHover | DesktopAction::BrowserDblClick | DesktopAction::BrowserScroll | DesktopAction::BrowserFocus | DesktopAction::BrowserGetCookies | DesktopAction::BrowserSetCookie | DesktopAction::BrowserClearCookies | DesktopAction::BrowserStorageGet
            | DesktopAction::BrowserStorageSet | DesktopAction::BrowserStorageClear | DesktopAction::BrowserViewport | DesktopAction::BrowserUserAgent | DesktopAction::BrowserWaitRequest | DesktopAction::BrowserWaitResponse | DesktopAction::BrowserNewPage | DesktopAction::BrowserClosePage | DesktopAction::BrowserTitle | DesktopAction::BrowserUrl | DesktopAction::BrowserContent | DesktopAction::BrowserWaitLoad
            | DesktopAction::BrowserKeyboardType | DesktopAction::BrowserScreenshot | DesktopAction::BrowserUpload | DesktopAction::BrowserSetDownload | DesktopAction::BrowserWaitUrl | DesktopAction::BrowserWaitFunction | DesktopAction::BrowserCheck | DesktopAction::BrowserUncheck | DesktopAction::BrowserClear | DesktopAction::BrowserDialog | DesktopAction::BrowserWaitPopup | DesktopAction::BrowserDragto
            | DesktopAction::BrowserLocatorCount | DesktopAction::BrowserBoundingBox | DesktopAction::BrowserGetAttribute | DesktopAction::BrowserGetText | DesktopAction::BrowserGetValue | DesktopAction::BrowserIsVisible | DesktopAction::BrowserNetworkCapture | DesktopAction::BrowserConsoleCapture | DesktopAction::BrowserPageErrorCapture | DesktopAction::BrowserSetContent | DesktopAction::BrowserScrollIntoView | DesktopAction::BrowserEmulateMedia
            | DesktopAction::BrowserSetGeolocation | DesktopAction::BrowserSetExtraHeaders | DesktopAction::BrowserSetOffline | DesktopAction::BrowserSetHttpAuth | DesktopAction::BrowserLocatorEvaluate | DesktopAction::BrowserStorageStateSave | DesktopAction::BrowserExpectDownload | DesktopAction::BrowserEmulateDevice | DesktopAction::BrowserSetTimezone | DesktopAction::BrowserSetLocale | DesktopAction::BrowserTap => Self::handle_browser(&request),
        }
    }

}

#[cfg(test)]
mod tests;
