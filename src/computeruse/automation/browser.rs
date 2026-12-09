//! 浏览器操作入口：`action` → `BrowserOp` 构造分派（分组见 `browser/` 子模块），
//! 再交给 `crate::computeruse::browser::execute` 执行。

use super::*;
use crate::common::AppError;
use crate::computeruse::browser::{BrowserChannel, BrowserOp, LocatorSel};

mod ops_get;
mod ops_io;
mod ops_misc;
mod ops_nav;
mod ops_pointer;
mod ops_query;
mod ops_state;

impl DesktopAutomation {
    // ─── 浏览器操作（A-61 computeruse，内置/外置双通道）──────────

    pub(super) fn handle_browser(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        // 定位器选择（index + strict）；无参数时为 None（取首个匹配，向后兼容）。
        let loc = if request.index.is_some() || request.strict {
            Some(LocatorSel {
                index: request.index,
                strict: request.strict,
            })
        } else {
            None
        };

        let channel = match request.browser_channel.as_deref() {
            Some("embedded") => BrowserChannel::Embedded,
            _ => BrowserChannel::Cdp,
        };
        let op = Self::browser_op(request, loc)?;

        let port = request.browser_port.unwrap_or(0);
        let browser_path = request.browser_path.clone().unwrap_or_default();
        let target_id = request.target_id.clone();
        // 本函数运行在 blocking 线程（ToolDispatcher spawn_blocking）；建 current_thread
        // runtime 桥接 CDP async（WebSocket）调用。
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| AppError::Storage(format!("浏览器 runtime 构建失败: {e}")))?;
        let result = rt.block_on(crate::computeruse::browser::execute(
            channel,
            port,
            &browser_path,
            target_id,
            op,
        ))?;

        Ok(DesktopResponse {
            success: true,
            data: Some(result),
            error: None,
        })
    }

    /// `handle_browser` 的 `action` → `BrowserOp` 构造分派（各构造组见 `browser/` 子模块）。
    pub(super) fn browser_op(
        request: &DesktopRequest,
        loc: Option<LocatorSel>,
    ) -> AppResult<BrowserOp> {
        match request.action {
            DesktopAction::BrowserNavigate | DesktopAction::BrowserEval | DesktopAction::BrowserSnapshot | DesktopAction::BrowserWait | DesktopAction::BrowserPress | DesktopAction::BrowserListPages | DesktopAction::BrowserListFrames => Self::browser_op_nav(request),
            DesktopAction::BrowserClick | DesktopAction::BrowserType => Self::browser_op_click(request, loc),
            DesktopAction::BrowserQuery | DesktopAction::BrowserAssert => Self::browser_op_query(request),
            DesktopAction::BrowserMock | DesktopAction::BrowserSelect | DesktopAction::BrowserReload | DesktopAction::BrowserBack | DesktopAction::BrowserForward => Self::browser_op_mock(request),
            DesktopAction::BrowserHover | DesktopAction::BrowserDblClick => Self::browser_op_hover(request),
            DesktopAction::BrowserScroll | DesktopAction::BrowserFocus | DesktopAction::BrowserGetCookies | DesktopAction::BrowserSetCookie | DesktopAction::BrowserClearCookies => Self::browser_op_pointer_misc(request),
            DesktopAction::BrowserStorageGet | DesktopAction::BrowserStorageSet | DesktopAction::BrowserStorageClear | DesktopAction::BrowserViewport | DesktopAction::BrowserUserAgent => Self::browser_op_storage(request),
            DesktopAction::BrowserWaitRequest | DesktopAction::BrowserWaitResponse | DesktopAction::BrowserNewPage | DesktopAction::BrowserClosePage | DesktopAction::BrowserTitle | DesktopAction::BrowserUrl | DesktopAction::BrowserContent | DesktopAction::BrowserWaitLoad => Self::browser_op_page(request),
            DesktopAction::BrowserKeyboardType | DesktopAction::BrowserScreenshot | DesktopAction::BrowserUpload | DesktopAction::BrowserSetDownload | DesktopAction::BrowserWaitUrl => Self::browser_op_input(request),
            DesktopAction::BrowserWaitFunction | DesktopAction::BrowserCheck | DesktopAction::BrowserUncheck | DesktopAction::BrowserClear | DesktopAction::BrowserDialog => Self::browser_op_waitfn(request),
            DesktopAction::BrowserWaitPopup | DesktopAction::BrowserDragto | DesktopAction::BrowserLocatorCount => Self::browser_op_popup(request),
            DesktopAction::BrowserBoundingBox | DesktopAction::BrowserGetAttribute | DesktopAction::BrowserGetText | DesktopAction::BrowserGetValue => Self::browser_op_get(request, loc),
            DesktopAction::BrowserIsVisible | DesktopAction::BrowserScrollIntoView => Self::browser_op_visible(request, loc),
            DesktopAction::BrowserNetworkCapture | DesktopAction::BrowserConsoleCapture | DesktopAction::BrowserPageErrorCapture | DesktopAction::BrowserSetContent => Self::browser_op_capture(request),
            DesktopAction::BrowserEmulateMedia | DesktopAction::BrowserSetGeolocation | DesktopAction::BrowserSetExtraHeaders | DesktopAction::BrowserSetOffline | DesktopAction::BrowserSetHttpAuth => Self::browser_op_emulate(request),
            DesktopAction::BrowserLocatorEvaluate | DesktopAction::BrowserStorageStateSave | DesktopAction::BrowserExpectDownload => Self::browser_op_locator_eval(request, loc),
            DesktopAction::BrowserEmulateDevice | DesktopAction::BrowserSetTimezone | DesktopAction::BrowserSetLocale | DesktopAction::BrowserTap => Self::browser_op_device(request, loc),
            // 兜底：未来新增 Browser* action 未补分支时不 panic，返回 Err 供 LLM 可见。
            _ => Err(AppError::Storage(format!(
                "handle_browser 未实现 action: {:?}",
                request.action
            ))),
        }
    }
}
