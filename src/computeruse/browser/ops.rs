use super::types::{Assertion, ClickOpts, LocatorSel, MockRule, QueryBy};

/// 浏览器通道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserChannel {
    /// 内置 WebView（wry，主线程驱动）
    Embedded,
    /// 外置 Edge/Chrome（CDP WebSocket）
    Cdp,
}

/// 浏览器操作。
#[derive(Debug, Clone)]
pub enum BrowserOp {
    /// 导航到 URL（wait_until=load|domcontentloaded|networkidle，默认 load）
    Navigate {
        url: String,
        wait_until: String,
    },
    /// 执行任意 JS 表达式（读取/控制 DOM），返回 JSON 值。
    Eval {
        url: Option<String>,
        expression: String,
        /// iframe selector（同源 iframe 内执行；空=主 frame）
        frame: Option<String>,
        /// CDP frameId（跨域 iframe 执行；优先于 frame）
        frame_id: Option<String>,
    },
    /// 可交互元素快照（a/button/input/textarea 等 text+selector+位置）。
    Snapshot {
        url: Option<String>,
        frame: Option<String>,
    },
    /// 等待元素出现且可见（timeout_ms 内轮询；仅外置 CDP 支持）。
    Wait {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
    },
    /// 点击指定 selector 的元素（auto-wait；opts=按钮/修饰键/偏移，默认左键）。
    Click {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
        opts: ClickOpts,
        /// 定位器选择（nth/first/last + strict）；None=首个匹配
        loc: Option<LocatorSel>,
    },
    /// 向指定 selector 的元素输入文本（auto-wait）。
    Type {
        url: Option<String>,
        selector: String,
        text: String,
        timeout_ms: u64,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 按键/组合键（如 "Enter"、"Ctrl+A"；仅外置 CDP 支持）。
    Press { url: Option<String>, key: String },
    /// 语义化定位：按文本/角色/placeholder/css 查找元素，返回匹配元素（text+selector+位置）。
    Query {
        url: Option<String>,
        by: QueryBy,
        frame: Option<String>,
    },
    /// 断言：验证元素状态/文本/值/数量/URL，返回 {passed, actual}。
    Assert {
        url: Option<String>,
        assertion: Assertion,
        frame: Option<String>,
        timeout_ms: u64,
        retry_interval_ms: u64,
    },
    /// 列出外置浏览器所有标签页（targetId/title/url）。
    ListPages,
    /// 列出页面 frame 树（frameId/url/name/parentId，供跨域 iframe 定位）。
    ListFrames { url: Option<String> },
    /// 网络 mock：导航后拦截匹配 URL 的请求，按规则返回假响应（duration_ms 后放行）。
    Mock {
        url: String,
        rules: Vec<MockRule>,
        duration_ms: u64,
    },
    /// 下拉选择（selectOption）
    Select {
        url: Option<String>,
        selector: String,
        value: String,
        timeout_ms: u64,
        frame: Option<String>,
    },
    /// 刷新页面
    Reload { url: Option<String> },
    /// 后退一页
    Back { url: Option<String> },
    /// 前进一页
    Forward { url: Option<String> },
    /// 悬停元素（opts=修饰键/偏移，默认中心无修饰）
    Hover {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
        opts: ClickOpts,
    },
    /// 双击元素（opts=按钮/修饰键/偏移，默认 left 无 modifier）
    DblClick {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
        opts: ClickOpts,
    },
    /// 鼠标滚轮滚动（delta_x/delta_y）
    Scroll {
        url: Option<String>,
        delta_x: i32,
        delta_y: i32,
    },
    /// 聚焦/失焦元素
    Focus {
        url: Option<String>,
        selector: String,
        focus: bool,
        frame: Option<String>,
    },
    /// 获取 cookies
    GetCookies { url: Option<String> },
    /// 设置 cookie
    SetCookie {
        url: Option<String>,
        name: String,
        value: String,
        domain: Option<String>,
        path: Option<String>,
    },
    /// 清空 cookies
    ClearCookies { url: Option<String> },
    /// 读取 localStorage
    StorageGet { url: Option<String> },
    /// 写入 localStorage
    StorageSet {
        url: Option<String>,
        key: String,
        value: String,
    },
    /// 清空 localStorage
    StorageClear { url: Option<String> },
    /// 设置视口（viewport）
    Viewport {
        url: Option<String>,
        width: i64,
        height: i64,
        mobile: bool,
    },
    /// 设置 User-Agent
    UserAgent {
        url: Option<String>,
        user_agent: String,
    },
    /// 等待特定请求（Network.requestWillBeSent 匹配 URL 子串）
    WaitRequest {
        url: Option<String>,
        pattern: String,
        timeout_ms: u64,
    },
    /// 等待特定响应（Network.responseReceived 匹配 URL 子串）
    WaitResponse {
        url: Option<String>,
        pattern: String,
        timeout_ms: u64,
    },
    /// 新建标签页（Target.createTarget），返回 targetId
    NewPage {
        url: Option<String>,
        target_url: String,
    },
    /// 关闭标签页（target_id）
    ClosePage {
        url: Option<String>,
        target_id: String,
    },
    /// 获取页面标题
    Title { url: Option<String> },
    /// 获取当前 URL
    Url { url: Option<String> },
    /// 获取页面 HTML（outerHTML）
    Content { url: Option<String> },
    /// 等待页面加载完成（Page.loadEventFired）
    WaitLoad {
        url: Option<String>,
        timeout_ms: u64,
    },
    /// 逐键输入到聚焦元素（Input.insertText）
    KeyboardType { url: Option<String>, text: String },
    /// 网页截图（selector 指定则元素截图，full_page 全页）
    Screenshot {
        url: Option<String>,
        selector: Option<String>,
        full_page: bool,
    },
    /// 上传 file(s) to input[type=file]（file_paths 支持 multiple）
    Upload {
        url: Option<String>,
        selector: String,
        file_paths: Vec<String>,
    },
    /// 设置下载目录
    SetDownload {
        url: Option<String>,
        download_path: String,
    },
    /// 等待 URL 包含子串
    WaitUrl {
        url: Option<String>,
        pattern: String,
        timeout_ms: u64,
    },
    /// 等待 JS 条件为真
    WaitFunction {
        url: Option<String>,
        expression: String,
        timeout_ms: u64,
    },
    /// 勾选/取消勾选复选框（check=true 勾选，false 取消）
    Check {
        url: Option<String>,
        selector: String,
        check: bool,
        timeout_ms: u64,
        frame: Option<String>,
    },
    /// 清空输入框内容
    Clear {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
    },
    /// 对话框处理（dialog_action=accept/dismiss/auto_accept/auto_dismiss/status；prompt_text 供 accept 输入）
    DialogHandle {
        url: Option<String>,
        dialog_action: String,
        prompt_text: Option<String>,
    },
    /// 等待新标签页/popup 出现（pattern=URL 子串过滤，可选）
    WaitPopup {
        url: Option<String>,
        pattern: Option<String>,
        timeout_ms: u64,
    },
    /// 元素拖拽到另一元素（HTML5 drag events：source→target）
    DragTo {
        url: Option<String>,
        source: String,
        target: String,
        timeout_ms: u64,
        frame: Option<String>,
    },
    /// 定位器计数（selector 匹配元素数量；对应 Playwright locator.count()）。
    LocatorCount {
        url: Option<String>,
        selector: String,
        frame: Option<String>,
    },
    /// 元素边界框（x/y/width/height，视口坐标；对应 Playwright boundingBox()）。
    BoundingBox {
        url: Option<String>,
        selector: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 元素属性读取（attribute=属性名；返回字符串值或 null；对应 locator.get_attribute()）。
    GetAttribute {
        url: Option<String>,
        selector: String,
        attribute: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 元素文本读取（text_kind=inner|text；对应 locator.inner_text()/text_content()）。
    GetText {
        url: Option<String>,
        selector: String,
        text_kind: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 输入框值读取（对应 locator.input_value()）。
    GetValue {
        url: Option<String>,
        selector: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 元素可见性查询（对应 locator.is_visible()）。
    IsVisible {
        url: Option<String>,
        selector: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 捕获网络请求/响应日志（kind=request|response，pattern=URL 子串过滤，duration_ms 窗口）。
    NetworkCapture {
        url: Option<String>,
        kind: String,
        pattern: Option<String>,
        duration_ms: u64,
    },
    /// 捕获 console 日志（level=log|info|warn|error|debug，pattern=消息子串过滤，duration_ms 窗口；对应 page.on('console')）。
    ConsoleCapture {
        url: Option<String>,
        level: String,
        pattern: Option<String>,
        duration_ms: u64,
    },
    /// 捕获页面 JS 异常（pageerror，pattern=消息子串过滤，duration_ms 窗口；对应 page.on('pageerror')）。
    PageErrorCapture {
        url: Option<String>,
        pattern: Option<String>,
        duration_ms: u64,
    },
    /// 渲染 HTML 内容到当前页（不导航；对应 Playwright page.set_content）。
    SetContent {
        url: Option<String>,
        html: String,
    },
    /// 滚动元素进入视口（对应 locator.scroll_into_view_if_needed）。
    ScrollIntoView {
        url: Option<String>,
        selector: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 模拟媒体类型/颜色方案（Emulation.setEmulatedMedia；对应 Playwright page.emulateMedia）。
    EmulateMedia {
        url: Option<String>,
        color_scheme: Option<String>,
        media: Option<String>,
    },
    /// 覆盖地理位置（Emulation.setGeolocationOverride；对应 Playwright page.setGeolocation）。
    SetGeolocation {
        url: Option<String>,
        latitude: f64,
        longitude: f64,
        accuracy: Option<f64>,
    },
    /// 设置额外 HTTP 请求头（Network.setExtraHTTPHeaders；对应 Playwright page.setExtraHTTPHeaders）。
    SetExtraHeaders {
        url: Option<String>,
        headers: Vec<(String, String)>,
    },
    /// 切换离线模式（Network.emulateNetworkConditions；对应 Playwright context.setOffline）。
    SetOffline { url: Option<String>, offline: bool },
    /// 设置 HTTP Basic 认证凭据（Authorization: Basic 头；对应 Playwright browser.newContext(httpCredentials)）。
    SetHttpAuth {
        url: Option<String>,
        username: String,
        password: String,
    },
    /// 在定位器匹配元素作用域内执行 JS 表达式（el 绑定到目标元素；对应 locator.evaluate()）。
    LocatorEvaluate {
        url: Option<String>,
        selector: String,
        expression: String,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
    /// 保存浏览器存储状态（cookies + localStorage → JSON；对应 page.context().storageState()）。
    StorageStateSave { url: Option<String> },
    /// 点击并等待下载完成，返回下载文件路径（对应 Playwright page.expectDownload()）。
    ExpectDownload {
        url: Option<String>,
        selector: Option<String>,
        timeout_ms: u64,
    },
    /// 一键设备模拟（device=iPhone 14/Pixel 7/iPad 等预设名，设置 viewport+UA+touch+scale）
    EmulateDevice {
        url: Option<String>,
        device: String,
    },
    /// 覆盖时区（timezone=IANA 如 Asia/Shanghai；对应 Emulation.setTimezoneOverride）
    SetTimezone {
        url: Option<String>,
        timezone: String,
    },
    /// 覆盖区域（locale=zh-CN/en-US 等；对应 Emulation.setLocaleOverride）
    SetLocale {
        url: Option<String>,
        locale: String,
    },
    /// 触摸点击（selector + index/strict；对应 locator.tap()，移动端触摸事件）
    Tap {
        url: Option<String>,
        selector: String,
        timeout_ms: u64,
        frame: Option<String>,
        loc: Option<LocatorSel>,
    },
}
