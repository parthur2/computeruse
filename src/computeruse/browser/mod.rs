//! A-61 computeruse 浏览器操作：外置 CDP 通道。
//!
//! 独立于 web_search 的独立功能：r_c_use 的 `browser_*` 动作经本模块执行
//! 浏览器自动化（导航 / 任意 JS 求值读 DOM / 可交互元素快照 / 点击 / 输入）。
//! - 外置通道：Edge/Chrome 调试端口 + Chrome DevTools Protocol（`cdp`）
//!
//! 说明：sidecar 独立进程无宿主 WebView，已移除原「内置通道」（`embedded`，
//! 依赖 wry + 宿主 websearch 主线程驱动）。`BrowserChannel::Embedded` 变体
//! 保留以兼容调用方，但执行时返回不支持错误。

pub mod cdp;

mod expr;
mod ops;
mod types;

pub use expr::*;
pub use ops::*;
pub use types::*;

use crate::common::AppResult;


/// 统一入口（R3）：按通道执行一次浏览器操作。
///
/// `port`/`browser_path` 仅外置 CDP 使用（0 = 自动档：复用本 profile 已有的浏览器，
/// 否则从 `cdp::DEFAULT_BROWSER_PORT` 起探测一个空闲端口并拉起浏览器；
/// 显式传值 = 连该端口上已开着的浏览器。空 path = 自动探测系统 Edge/Chrome）；
/// `target_id` 指定外置浏览器标签页（多标签页切换，None=第一个 page）。
pub async fn execute(
    channel: BrowserChannel,
    port: u16,
    browser_path: &str,
    target_id: Option<String>,
    op: BrowserOp,
) -> AppResult<serde_json::Value> {
    match channel {
        BrowserChannel::Cdp => {
            let cdp_op = to_cdp_op(&op);
            cdp::run_cdp_operation(port, browser_path, target_id, cdp_op).await
        }
        // sidecar 独立进程无宿主 WebView —— 内置通道不可用。
        BrowserChannel::Embedded => Err(crate::common::AppError::Webview(
            "内置 WebView 通道未在 sidecar 中提供，请使用 CDP 通道".to_owned(),
        )),
    }
}

/// `BrowserOp` → `cdp::CdpOp` 映射分派（各映射组见下方 `cdp_op_*`）。
///
/// or-pattern 逐个列出全部变体：新增 `BrowserOp` 变体时此处会**编译报错**，
/// 不会静默漏映射。
fn to_cdp_op(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::Navigate { .. } | BrowserOp::Eval { .. } | BrowserOp::Snapshot { .. } | BrowserOp::Wait { .. } | BrowserOp::Click { .. } | BrowserOp::Type { .. } | BrowserOp::Press { .. } | BrowserOp::Query { .. } => cdp_op_a(op),
        BrowserOp::Assert { .. } | BrowserOp::ListPages | BrowserOp::ListFrames { .. } | BrowserOp::Mock { .. } | BrowserOp::Select { .. } | BrowserOp::Reload { .. } | BrowserOp::Back { .. } | BrowserOp::Forward { .. } | BrowserOp::Hover { .. } => cdp_op_b(op),
        BrowserOp::DblClick { .. } | BrowserOp::Scroll { .. } | BrowserOp::Focus { .. } | BrowserOp::GetCookies { .. } | BrowserOp::SetCookie { .. } | BrowserOp::ClearCookies { .. } | BrowserOp::StorageGet { .. } | BrowserOp::StorageSet { .. } | BrowserOp::StorageClear { .. } => cdp_op_c(op),
        BrowserOp::Viewport { .. } | BrowserOp::UserAgent { .. } | BrowserOp::WaitRequest { .. } | BrowserOp::WaitResponse { .. } | BrowserOp::NewPage { .. } | BrowserOp::ClosePage { .. } | BrowserOp::Title { .. } | BrowserOp::Url { .. } | BrowserOp::Content { .. } | BrowserOp::WaitLoad { .. } | BrowserOp::KeyboardType { .. } | BrowserOp::Screenshot { .. } | BrowserOp::Upload { .. } | BrowserOp::SetDownload { .. } => cdp_op_d(op),
        BrowserOp::WaitUrl { .. } | BrowserOp::WaitFunction { .. } | BrowserOp::Check { .. } | BrowserOp::Clear { .. } | BrowserOp::DialogHandle { .. } | BrowserOp::WaitPopup { .. } => cdp_op_e(op),
        BrowserOp::DragTo { .. } | BrowserOp::LocatorCount { .. } | BrowserOp::BoundingBox { .. } | BrowserOp::GetAttribute { .. } => cdp_op_f(op),
        BrowserOp::GetValue { .. } | BrowserOp::IsVisible { .. } | BrowserOp::NetworkCapture { .. } | BrowserOp::ConsoleCapture { .. } | BrowserOp::PageErrorCapture { .. } => cdp_op_g(op),
        BrowserOp::GetText { .. } | BrowserOp::SetContent { .. } | BrowserOp::ScrollIntoView { .. } | BrowserOp::EmulateMedia { .. } | BrowserOp::SetGeolocation { .. } => cdp_op_h(op),
        BrowserOp::SetExtraHeaders { .. } | BrowserOp::SetOffline { .. } | BrowserOp::SetHttpAuth { .. } | BrowserOp::LocatorEvaluate { .. } | BrowserOp::StorageStateSave { .. } | BrowserOp::ExpectDownload { .. } => cdp_op_i(op),
        BrowserOp::EmulateDevice { .. } | BrowserOp::SetTimezone { .. } | BrowserOp::SetLocale { .. } | BrowserOp::Tap { .. } => cdp_op_j(op),
    }
}

/// 映射组 A：导航 / 求值 / 快照 / 等待 / 点击 / 输入 / 按键 / 查询。
fn cdp_op_a(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::Navigate { url, wait_until } => {
            cdp::CdpOp::Navigate(url.clone(), wait_until.clone())
        }
        BrowserOp::Eval {
            expression,
            frame,
            frame_id,
            ..
        } => cdp::CdpOp::Eval(expression.clone(), frame.clone(), frame_id.clone()),
        BrowserOp::Snapshot { frame, .. } => cdp::CdpOp::Snapshot(frame.clone()),
        BrowserOp::Wait {
            selector,
            timeout_ms,
            frame,
            ..
        } => cdp::CdpOp::Wait(selector.clone(), *timeout_ms, frame.clone()),
        BrowserOp::Click {
            selector,
            timeout_ms,
            frame,
            opts,
            loc,
            ..
        } => {
            cdp::CdpOp::Click(
                selector.clone(),
                *timeout_ms,
                frame.clone(),
                opts.clone(),
                loc.clone(),
            )
        }
        BrowserOp::Type {
            selector,
            text,
            timeout_ms,
            frame,
            ..
        } => cdp::CdpOp::Type(selector.clone(), text.clone(), *timeout_ms, frame.clone()),
        BrowserOp::Press { key, .. } => cdp::CdpOp::Press(key.clone()),
        BrowserOp::Query { by, frame, .. } => cdp::CdpOp::Query(by.clone(), frame.clone()),
        _ => unreachable!("cdp_op_a: 非本组 BrowserOp"),
    }
}

/// 映射组 B：断言 / 标签页与 frame 列举 / mock / 选择 / 前进后退 / 悬停。
fn cdp_op_b(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::Assert {
            assertion,
            frame,
            timeout_ms,
            retry_interval_ms,
            ..
        } => cdp::CdpOp::Assert(
            assertion.clone(),
            frame.clone(),
            *timeout_ms,
            *retry_interval_ms,
        ),
        BrowserOp::ListPages => cdp::CdpOp::ListPages,
        BrowserOp::ListFrames { .. } => cdp::CdpOp::ListFrames,
        BrowserOp::Mock {
            url,
            rules,
            duration_ms,
        } => cdp::CdpOp::Mock(url.clone(), rules.clone(), *duration_ms),
        BrowserOp::Select {
            selector,
            value,
            timeout_ms,
            frame,
            ..
        } => {
            cdp::CdpOp::Select(selector.clone(), value.clone(), *timeout_ms, frame.clone())
        }
        BrowserOp::Reload { .. } => cdp::CdpOp::Reload,
        BrowserOp::Back { .. } => cdp::CdpOp::Back,
        BrowserOp::Forward { .. } => cdp::CdpOp::Forward,
        BrowserOp::Hover {
            selector,
            timeout_ms,
            frame,
            opts,
            ..
        } => cdp::CdpOp::Hover(
            selector.clone(),
            *timeout_ms,
            frame.clone(),
            opts.clone(),
        ),
        _ => unreachable!("cdp_op_b: 非本组 BrowserOp"),
    }
}

/// 映射组 C：双击 / 滚动 / 聚焦 / Cookie / storage。
fn cdp_op_c(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::DblClick {
            selector,
            timeout_ms,
            frame,
            opts,
            ..
        } => cdp::CdpOp::DblClick(
            selector.clone(),
            *timeout_ms,
            frame.clone(),
            opts.clone(),
        ),
        BrowserOp::Scroll {
            delta_x, delta_y, ..
        } => cdp::CdpOp::Scroll(*delta_x, *delta_y),
        BrowserOp::Focus {
            selector,
            focus,
            frame,
            ..
        } => cdp::CdpOp::Focus(selector.clone(), *focus, frame.clone()),
        BrowserOp::GetCookies { .. } => cdp::CdpOp::GetCookies,
        BrowserOp::SetCookie {
            name,
            value,
            domain,
            path,
            ..
        } => cdp::CdpOp::SetCookie(
            name.clone(),
            value.clone(),
            None,
            domain.clone(),
            path.clone(),
        ),
        BrowserOp::ClearCookies { .. } => cdp::CdpOp::ClearCookies,
        BrowserOp::StorageGet { .. } => cdp::CdpOp::StorageGet,
        BrowserOp::StorageSet { key, value, .. } => {
            cdp::CdpOp::StorageSet(key.clone(), value.clone())
        }
        BrowserOp::StorageClear { .. } => cdp::CdpOp::StorageClear,
        _ => unreachable!("cdp_op_c: 非本组 BrowserOp"),
    }
}

/// 映射组 D：viewport / UA / 请求响应等待 / 标签页 / 页面信息 / 键盘 / 截图 / 上传下载。
fn cdp_op_d(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::Viewport {
            width,
            height,
            mobile,
            ..
        } => cdp::CdpOp::Viewport(*width, *height, 1.0, *mobile),
        BrowserOp::UserAgent { user_agent, .. } => {
            cdp::CdpOp::UserAgent(user_agent.clone())
        }
        BrowserOp::WaitRequest {
            pattern,
            timeout_ms,
            ..
        } => cdp::CdpOp::WaitRequest(pattern.clone(), *timeout_ms),
        BrowserOp::WaitResponse {
            pattern,
            timeout_ms,
            ..
        } => cdp::CdpOp::WaitResponse(pattern.clone(), *timeout_ms),
        BrowserOp::NewPage { target_url, .. } => cdp::CdpOp::NewPage(target_url.clone()),
        BrowserOp::ClosePage { target_id, .. } => cdp::CdpOp::ClosePage(target_id.clone()),
        BrowserOp::Title { .. } => cdp::CdpOp::Title,
        BrowserOp::Url { .. } => cdp::CdpOp::Url,
        BrowserOp::Content { .. } => cdp::CdpOp::Content,
        BrowserOp::WaitLoad { .. } => cdp::CdpOp::WaitLoad,
        BrowserOp::KeyboardType { text, .. } => cdp::CdpOp::KeyboardType(text.clone()),
        BrowserOp::Screenshot {
            selector,
            full_page,
            ..
        } => cdp::CdpOp::Screenshot(selector.clone(), *full_page),
        BrowserOp::Upload {
            selector,
            file_paths,
            ..
        } => cdp::CdpOp::Upload(selector.clone(), file_paths.clone()),
        BrowserOp::SetDownload { download_path, .. } => {
            cdp::CdpOp::SetDownload(download_path.clone())
        }
        _ => unreachable!("cdp_op_d: 非本组 BrowserOp"),
    }
}

/// 映射组 E：URL/函数等待 / 勾选 / 清空 / 对话框 / 弹窗。
fn cdp_op_e(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::WaitUrl {
            pattern,
            timeout_ms,
            ..
        } => cdp::CdpOp::WaitUrl(pattern.clone(), *timeout_ms),
        BrowserOp::WaitFunction {
            expression,
            timeout_ms,
            ..
        } => cdp::CdpOp::WaitFunction(expression.clone(), *timeout_ms),
        BrowserOp::Check {
            selector,
            check,
            timeout_ms,
            frame,
            ..
        } => cdp::CdpOp::Check(
            selector.clone(),
            *check,
            *timeout_ms,
            frame.clone(),
        ),
        BrowserOp::Clear {
            selector,
            timeout_ms,
            frame,
            ..
        } => cdp::CdpOp::Clear(selector.clone(), *timeout_ms, frame.clone()),
        BrowserOp::DialogHandle {
            dialog_action,
            prompt_text,
            ..
        } => cdp::CdpOp::DialogHandle(dialog_action.clone(), prompt_text.clone()),
        BrowserOp::WaitPopup {
            pattern,
            timeout_ms,
            ..
        } => cdp::CdpOp::WaitPopup(pattern.clone(), *timeout_ms),
        _ => unreachable!("cdp_op_e: 非本组 BrowserOp"),
    }
}

/// 映射组 F：拖拽 / 定位器计数 / 包围盒 / 取属性。
fn cdp_op_f(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::DragTo {
            source,
            target,
            timeout_ms,
            frame,
            ..
        } => cdp::CdpOp::DragTo(
            source.clone(),
            target.clone(),
            *timeout_ms,
            frame.clone(),
        ),
        BrowserOp::LocatorCount {
            selector,
            frame,
            ..
        } => cdp::CdpOp::LocatorCount(selector.clone(), frame.clone()),
        BrowserOp::BoundingBox {
            selector,
            frame,
            loc,
            ..
        } => cdp::CdpOp::BoundingBox(
            selector.clone(),
            frame.clone(),
            loc.clone(),
        ),
        BrowserOp::GetAttribute {
            selector,
            attribute,
            frame,
            loc,
            ..
        } => cdp::CdpOp::GetAttribute(
            selector.clone(),
            attribute.clone(),
            frame.clone(),
            loc.clone(),
        ),
        _ => unreachable!("cdp_op_f: 非本组 BrowserOp"),
    }
}

/// 映射组 G：取值 / 可见性 / 网络与控制台抓取。
fn cdp_op_g(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::GetValue {
            selector,
            frame,
            loc,
            ..
        } => cdp::CdpOp::GetValue(selector.clone(), frame.clone(), loc.clone()),
        BrowserOp::IsVisible {
            selector,
            frame,
            loc,
            ..
        } => cdp::CdpOp::IsVisible(selector.clone(), frame.clone(), loc.clone()),
        BrowserOp::NetworkCapture {
            kind,
            pattern,
            duration_ms,
            ..
        } => cdp::CdpOp::NetworkCapture(
            kind.clone(),
            pattern.clone(),
            *duration_ms,
        ),
        BrowserOp::ConsoleCapture {
            level,
            pattern,
            duration_ms,
            ..
        } => cdp::CdpOp::ConsoleCapture(
            level.clone(),
            pattern.clone(),
            *duration_ms,
        ),
        BrowserOp::PageErrorCapture {
            pattern,
            duration_ms,
            ..
        } => cdp::CdpOp::PageErrorCapture(pattern.clone(), *duration_ms),
        _ => unreachable!("cdp_op_g: 非本组 BrowserOp"),
    }
}

/// 映射组 H：取文本 / 设置内容 / 滚动到可见 / 媒体与地理模拟。
fn cdp_op_h(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::GetText {
            selector,
            text_kind,
            frame,
            loc,
            ..
        } => cdp::CdpOp::GetText(
            selector.clone(),
            text_kind.clone(),
            frame.clone(),
            loc.clone(),
        ),
        BrowserOp::SetContent { html, .. } => cdp::CdpOp::SetContent(html.clone()),
        BrowserOp::ScrollIntoView {
            selector,
            frame,
            loc,
            ..
        } => cdp::CdpOp::ScrollIntoView(
            selector.clone(),
            frame.clone(),
            loc.clone(),
        ),
        BrowserOp::EmulateMedia {
            color_scheme,
            media,
            ..
        } => cdp::CdpOp::EmulateMedia(color_scheme.clone(), media.clone()),
        BrowserOp::SetGeolocation {
            latitude,
            longitude,
            accuracy,
            ..
        } => cdp::CdpOp::SetGeolocation(*latitude, *longitude, *accuracy),
        _ => unreachable!("cdp_op_h: 非本组 BrowserOp"),
    }
}

/// 映射组 I：额外请求头 / 离线 / HTTP 认证 / 定位器求值 / storage state / 下载等待。
fn cdp_op_i(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::SetExtraHeaders { headers, .. } => {
            cdp::CdpOp::SetExtraHeaders(headers.clone())
        }
        BrowserOp::SetOffline { offline, .. } => cdp::CdpOp::SetOffline(*offline),
        BrowserOp::SetHttpAuth {
            username,
            password,
            ..
        } => cdp::CdpOp::SetHttpAuth(username.clone(), password.clone()),
        BrowserOp::LocatorEvaluate {
            selector,
            expression,
            frame,
            loc,
            ..
        } => cdp::CdpOp::LocatorEvaluate(
            selector.clone(),
            expression.clone(),
            frame.clone(),
            loc.clone(),
        ),
        BrowserOp::StorageStateSave { .. } => cdp::CdpOp::StorageStateSave,
        BrowserOp::ExpectDownload {
            selector,
            timeout_ms,
            ..
        } => cdp::CdpOp::ExpectDownload(selector.clone(), *timeout_ms),
        _ => unreachable!("cdp_op_i: 非本组 BrowserOp"),
    }
}

/// 映射组 J：设备模拟 / 时区 / locale / tap。
fn cdp_op_j(op: &BrowserOp) -> cdp::CdpOp {
    match op {
        BrowserOp::EmulateDevice { device, .. } => {
            cdp::CdpOp::EmulateDevice(device.clone())
        }
        BrowserOp::SetTimezone { timezone, .. } => {
            cdp::CdpOp::SetTimezone(timezone.clone())
        }
        BrowserOp::SetLocale { locale, .. } => cdp::CdpOp::SetLocale(locale.clone()),
        BrowserOp::Tap {
            selector,
            timeout_ms,
            frame,
            loc,
            ..
        } => cdp::CdpOp::Tap(
            selector.clone(),
            *timeout_ms,
            frame.clone(),
            loc.clone(),
        ),
        _ => unreachable!("cdp_op_j: 非本组 BrowserOp"),
    }
}

#[cfg(test)]
mod tests;
