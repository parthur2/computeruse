//! A-61 computeruse 浏览器操作：外置浏览器 CDP 通道（独立于 web_search）。
//!
//! 连接用户已启动（`--remote-debugging-port`）的 Edge/Chrome，经 Chrome DevTools
//! Protocol（WebSocket）实现浏览器自动化：导航、任意 JS 求值（读 DOM）、可交互元素
//! 快照、点击、输入。与 web_search 的 `websearch/cdp.rs` 相互独立（computeruse 专用）。
//!
//! 流程：
//! 1. `GET /json/list` 挑一个 page target（见 [`pick_default_target`]：优先本进程
//!    上次用过的那张页，其次真实网页，浏览器自己的内部页垫底）→ `webSocketDebuggerUrl`
//! 2. WS 连接（tokio-tungstenite，版本锁定 0.24）
//! 3. `Runtime.evaluate` 执行脚本；`Page.navigate` + 等 `loadEventFired` 导航
//!
//! 端口不通时自动拉起 `--remote-debugging-port` 进程（配置 browser_path 或探测系统 Edge/Chrome）。

use std::time::Duration;

use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use crate::common::{AppError, AppResult};
use crate::computeruse::hidden_desktop;

use super::{
    Assertion, ClickOpts, LocatorSel, MockRule, QueryBy, assert_expression, check_expression,
    clear_expression, frame_root, locator_evaluate_expression, query_expression,
    scroll_into_view_expression,
};

/// CDP 请求/响应超时（毫秒）。
const CDP_TIMEOUT_MS: u64 = 15_000;
/// 等待浏览器调试端口就绪的最长时间（毫秒）。
const LAUNCH_WAIT_MS: u64 = 6_000;

/// 隐藏桌面上等待浏览器调试端口就绪的最长时间（毫秒）。
///
/// 比可见路径宽松得多，两个理由都是实测出来的：
/// 1. 隐藏桌面**没有显示器**，Chromium 走软渲染 + 冷启动，P0 探针里 Chrome 要 30s 左右才起来
///    （可见桌面上通常 2~3s）。6s 对隔离路径就是必然超时。
/// 2. 没有用户在等那扇窗 —— 多等十几秒的代价只是这一次调用慢，而**误判失败**的代价是
///    调用方回退到"请手动启动浏览器"，把隔离路径彻底废掉。
///
/// 上限取 20s 而不是 30s：Tauri 侧 `ComputerUseClient::CALL_TIMEOUT` 是 30s，
/// 内部等待必须留出请求/响应与后续操作的空间。
const ISOLATED_LAUNCH_WAIT_MS: u64 = 20_000;

/// 全局对话框自动处理策略（0=auto_dismiss 缺省，1=auto_accept，2=manual）。
static DIALOG_POLICY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// 最近一次捕获的对话框（供 browser_dialog status 查询；含 type/message/已处理结果）。
static LAST_DIALOG: std::sync::Mutex<Option<Value>> = std::sync::Mutex::new(None);

/// 当前对话框策略名称。
fn dialog_policy_name() -> &'static str {
    match DIALOG_POLICY.load(std::sync::atomic::Ordering::Relaxed) {
        1 => "auto_accept",
        2 => "manual",
        _ => "auto_dismiss",
    }
}

/// 外置浏览器 CDP 会话（持有与 page target 的 WebSocket）。
pub struct CdpSession {
    ws: WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    next_id: u32,
    /// 本会话连的是哪个调试端口。
    ///
    /// 为什么要存下来：`wait_for_popup` / `wait_popup_url` 需要回读 `/json/list`，
    /// 而原先这两处**硬编码 `9222`** —— 调用方一旦显式传了别的 `browser_port`
    /// （或自动档按占用探测出别的端口之后），popup 检测就会去连**另一个**浏览器：
    /// 轻则"没等到弹窗"，重则读到别人的标签页。端口必须跟会话走。
    port: u16,
}


/// CDP 生产代码按职责拆分到同目录子模块；本文件保留模块文档、头部 `use`、
/// 常量/静态量与 [`CdpSession`] 类型定义，其余经 `mod` + `pub use` 再导出：
/// 既有 `crate::computeruse::browser::cdp::*` 引用路径与全部公共 API 不变。
mod actions;
mod dialog;
mod flows;
mod helpers;
mod launch;
mod operation;
mod session;
mod target;

pub use actions::*;
pub use dialog::*;
pub use flows::*;
pub use helpers::*;
pub use launch::*;
pub use operation::*;
pub use session::*;
pub use target::*;

#[cfg(test)]
mod tests;
