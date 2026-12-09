use super::*;

/// console level 过滤：requested=all 匹配全部；error 同时匹配 warning（severity grouping）；
/// 否则精确 match on log|info|warn|error|debug。
pub(super) fn level_matches(event_level: &str, requested: &str) -> bool {
    if requested == "all" || requested.is_empty() {
        return true;
    }
    if requested == "error" && event_level == "warning" {
        return true;
    }
    event_level == requested
}

/// 定位器选择参数序列化（index=null 或数字；strict=布尔），供 JS `locPick` 使用。
pub(super) fn loc_args_js(loc: &Option<LocatorSel>) -> (String, String) {
    match loc {
        Some(l) => (
            l.index.map(|i| i.to_string()).unwrap_or_else(|| "null".to_owned()),
            if l.strict { "true" } else { "false" }.to_owned(),
        ),
        None => ("null".to_owned(), "false".to_owned()),
    }
}

/// 将修饰键列表转为 CDP 位掩码（Alt=1, Ctrl=2, Meta=4, Shift=8）。
pub(super) fn cdp_modifier_bits(modifiers: &[String]) -> u32 {
    let mut bits = 0u32;
    for m in modifiers {
        match m.trim().to_ascii_lowercase().as_str() {
            "alt" => bits |= 1,
            "ctrl" | "control" => bits |= 2,
            "meta" | "win" | "cmd" | "super" => bits |= 4,
            "shift" => bits |= 8,
            _ => {}
        }
    }
    bits
}

/// 将常见按键名归一化为 CDP `KeyboardEvent.key` 标准值（未识别原样返回）。
pub(super) fn normalize_cdp_key(key: &str) -> String {
    let lower = key.trim().to_ascii_lowercase();
    // F1-F12 功能键：直接大写
    if let Some(f) = lower.strip_prefix('f') {
        if let Ok(n) = f.parse::<u8>() {
            if (1..=12).contains(&n) {
                return lower.to_ascii_uppercase();
            }
        }
    }
    match lower.as_str() {
        "enter" | "return" => "Enter".to_owned(),
        "tab" => "Tab".to_owned(),
        "escape" | "esc" => "Escape".to_owned(),
        "space" | " " => " ".to_owned(),
        "backspace" => "Backspace".to_owned(),
        "delete" | "del" => "Delete".to_owned(),
        "arrowup" | "up" => "ArrowUp".to_owned(),
        "arrowdown" | "down" => "ArrowDown".to_owned(),
        "arrowleft" | "left" => "ArrowLeft".to_owned(),
        "arrowright" | "right" => "ArrowRight".to_owned(),
        "home" => "Home".to_owned(),
        "end" => "End".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        _ => key.trim().to_owned(),
    }
}

/// CDP 操作类型。
#[derive(Debug, Clone)]
pub enum CdpOp {
    /// 导航到 URL（wait_until=load|domcontentloaded|networkidle）
    Navigate(String, String),
    /// 执行任意 JS（expression, frame selector, frame_id 跨域）
    Eval(String, Option<String>, Option<String>),
    /// 快照（frame selector）
    Snapshot(Option<String>),
    /// 等待元素（selector, timeout_ms, frame）
    Wait(String, u64, Option<String>),
    /// 点击元素（selector, timeout_ms, frame, opts, loc）
    Click(String, u64, Option<String>, ClickOpts, Option<LocatorSel>),
    /// 输入文本（selector, text, timeout_ms, frame）
    Type(String, String, u64, Option<String>),
    /// 按键/组合键（key）
    Press(String),
    /// 语义化定位（by, frame）
    Query(QueryBy, Option<String>),
    /// 断言带自动重试（assertion, frame, timeout_ms, retry_interval_ms）
    Assert(Assertion, Option<String>, u64, u64),
    /// 列出所有标签页
    ListPages,
    /// 列出页面 frame 树（跨域 iframe 定位）
    ListFrames,
    /// 网络 mock（url, rules, duration_ms）
    Mock(String, Vec<MockRule>, u64),
    /// 下拉选择（selector, value, timeout_ms, frame）
    Select(String, String, u64, Option<String>),
    /// 刷新
    Reload,
    /// 后退
    Back,
    /// 前进
    Forward,
    /// 悬停（selector, timeout_ms, frame, opts）
    Hover(String, u64, Option<String>, ClickOpts),
    /// 双击（selector, timeout_ms, frame, opts）
    DblClick(String, u64, Option<String>, ClickOpts),
    /// 滚轮（delta_x, delta_y）
    Scroll(i32, i32),
    /// 聚焦/失焦（selector, focus, frame）
    Focus(String, bool, Option<String>),
    /// 获取 cookies
    GetCookies,
    /// 设置 cookie（name, value, url, domain, path）
    SetCookie(
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
    /// 清空 cookies
    ClearCookies,
    /// 读取 localStorage
    StorageGet,
    /// 写入 localStorage（key, value）
    StorageSet(String, String),
    /// 清空 localStorage
    StorageClear,
    /// 设置视口（width, height, device_scale_factor, mobile）
    Viewport(i64, i64, f64, bool),
    /// 设置 User-Agent
    UserAgent(String),
    /// 等待请求（pattern, timeout_ms）
    WaitRequest(String, u64),
    /// 等待响应（pattern, timeout_ms）
    WaitResponse(String, u64),
    /// 新建标签页（url）
    NewPage(String),
    /// 关闭标签页（targetId）
    ClosePage(String),
    /// 获取标题
    Title,
    /// 获取当前 URL
    Url,
    /// 获取页面 HTML
    Content,
    /// 等待加载完成
    WaitLoad,
    /// 逐键输入（text）
    KeyboardType(String),
    /// 网页截图（selector, full_page）
    Screenshot(Option<String>, bool),
    /// 上传 file(s)（selector, file_paths）
    Upload(String, Vec<String>),
    /// 设置下载目录（download_path）
    SetDownload(String),
    /// 等待 URL 包含子串（pattern, timeout_ms）
    WaitUrl(String, u64),
    /// 等待 JS 条件为真（expression, timeout_ms）
    WaitFunction(String, u64),
    /// 勾选/取消勾选复选框（selector, check, timeout_ms, frame）
    Check(String, bool, u64, Option<String>),
    /// 清空输入框（selector, timeout_ms, frame）
    Clear(String, u64, Option<String>),
    /// 对话框处理（dialog_action, prompt_text）
    DialogHandle(String, Option<String>),
    /// 等待新标签页/popup（pattern, timeout_ms）
    WaitPopup(Option<String>, u64),
    /// 元素拖拽到另一元素（source, target, timeout_ms, frame）
    DragTo(String, String, u64, Option<String>),
    /// 定位器计数（selector, frame）
    LocatorCount(String, Option<String>),
    /// 元素边界框（selector, frame, loc）
    BoundingBox(String, Option<String>, Option<LocatorSel>),
    /// 元素属性读取（selector, attribute, frame, loc）
    GetAttribute(String, String, Option<String>, Option<LocatorSel>),
    /// 元素文本读取（selector, text_kind, frame, loc）
    GetText(String, String, Option<String>, Option<LocatorSel>),
    /// 输入框值读取（selector, frame, loc）
    GetValue(String, Option<String>, Option<LocatorSel>),
    /// 元素可见性查询（selector, frame, loc）
    IsVisible(String, Option<String>, Option<LocatorSel>),
    /// 捕获网络请求/响应日志（kind, pattern, duration_ms）
    NetworkCapture(String, Option<String>, u64),
    /// 捕获 console 日志（level, pattern, duration_ms）
    ConsoleCapture(String, Option<String>, u64),
    /// 捕获页面 JS 异常（pattern, duration_ms）
    PageErrorCapture(Option<String>, u64),
    /// 渲染 HTML 内容到当前页（html）
    SetContent(String),
    /// 滚动元素进入视口（selector, frame, loc）
    ScrollIntoView(String, Option<String>, Option<LocatorSel>),
    /// 模拟媒体/颜色方案（colorScheme, media）
    EmulateMedia(Option<String>, Option<String>),
    /// 覆盖地理位置（latitude, longitude, accuracy）
    SetGeolocation(f64, f64, Option<f64>),
    /// 设置额外 HTTP 请求头（headers 键值对列表）
    SetExtraHeaders(Vec<(String, String)>),
    /// 切换离线模式（offline）
    SetOffline(bool),
    /// 设置 HTTP Basic 认证凭据（username, password）
    SetHttpAuth(String, String),
    /// 定位器求值（selector, expression, frame, loc）
    LocatorEvaluate(String, String, Option<String>, Option<LocatorSel>),
    /// 保存浏览器存储状态（cookies + localStorage）
    StorageStateSave,
    /// 点击并等待下载（selector, timeout_ms）
    ExpectDownload(Option<String>, u64),
    /// 一键设备模拟（device name）
    EmulateDevice(String),
    /// 覆盖时区（timezone IANA）
    SetTimezone(String),
    /// 覆盖区域（locale）
    SetLocale(String),
    /// 触摸点击（selector, timeout_ms, frame, loc）
    Tap(String, u64, Option<String>, Option<LocatorSel>),
}
