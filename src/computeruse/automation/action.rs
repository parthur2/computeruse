//! `DesktopAction` —— 桌面自动化动作枚举（对外契约的名字在这里）。
//!
//! 从 `types.rs` 拆出（2026-10-13，types.rs 逼近 30KB 单文件上限）。
//! 动作名 = 线上协议的 `action` 字段值（serde snake_case），
//! 宿主 schema（core-computeruse）的 enum 必须与本枚举对账
//! （回归测试见 core-computeruse `tests.rs`）。

use serde::Deserialize;

/// 桌面自动化动作
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesktopAction {
    // 基础操作
    Capture,
    Find,
    /// A-61：识别图像中全部文本块（text + 中心点 + 角点 + 置信度）
    FindAll,
    /// 表格抽取：按 profile 分格、多档检测投票，输出行记录 + Markdown
    OcrTable,
    Click,
    Type,
    Key,
    Scroll,
    Drag,
    MoveMouse,
    Wait,

    // 程序启动
    /// 启动本地桌面程序（画图 / 浏览器 / 聊天客户端…），返回 pid
    LaunchApp,

    // 窗口管理
    ListWindows,
    FindWindow,
    GetActiveWindow,
    ActivateWindow,
    MoveWindow,
    ResizeWindow,
    MinimizeWindow,
    MaximizeWindow,
    RestoreWindow,
    CloseWindow,
    FocusWindow,
    GetWindowInfo,

    // 屏幕管理
    ListScreens,

    // A-63 UI 元素树（UIA 定位）
    /// 枚举目标窗口 UI 元素树（对标 get_app_state）
    UiTree,
    /// 取窗口里的**结构化文字**（UIA TextPattern / CDP DOM；不是 OCR）
    UiText,
    /// 按 element_id 点击元素中心
    ElementClick,
    /// 语义定位：按可见文字（+可选角色）在最近一次 ui_tree 快照里找元素，返回 element_id
    ElementFind,
    /// 按 element_id 设值（focus + ValuePattern/type 兜底）
    ElementSetValue,

    // A-63 桌面断言
    /// 桌面断言（assert_by: text/no_text/window/window_active/element）
    Assert,

    // 进程级操作
    /// 列出进程（只读观测）
    ProcessList,
    /// 终止进程（危险行为，过宿主 pid 安全闸）
    ProcessStop,
    /// 读剪贴板文本（只读观测）
    ClipboardGet,
    /// 写剪贴板
    ClipboardSet,

    // A-63 录制回放
    /// 解析回放计划指定步骤为标准参数（不执行）
    ReplayResolve,
    /// 执行回放计划 verify 断言
    ReplayVerify,

    // 脚本执行
    RunScript,

    // ─── 无感隔离（隐藏桌面，方案 §6.8）─────────────────────────
    /// 探测当前环境能否使用隐藏桌面（建一张 → 枚举 → 关掉，返回证据）
    IsolationProbe,
    /// 当前隔离状态：等级 / 活着的桌面 / 它们上面的窗口
    IsolationStatus,
    /// 在隐藏桌面上启动一个程序（用户完全看不到）
    IsolationLaunch,
    /// 列出所有活着的隐藏桌面及其窗口
    IsolationList,
    /// 关闭隐藏桌面（先杀进程树再关桌面）；不给 `desktop` 就是全关
    IsolationClose,
    /// 起无感哨兵：按 `duration` 毫秒周期采样用户桌面，把「无感」变成可验证
    IsolationSentinelStart,
    /// 停哨兵并返回报告（`clean: false` = 无感不成立）
    IsolationSentinelStop,

    // ─── Windows Sandbox 档（OS 级销毁式隔离；这些动作在**宿主侧**执行）────
    /// 启动一个 Windows Sandbox 实例（`path` = .wsb 配置文件路径）
    SandboxLaunch,
    /// 隐藏沙箱窗口（测试期间用户看不到它；客户机内会话与 VM 不受影响）
    SandboxHide,
    /// 重新显示沙箱窗口（与 sandbox_hide 成对）
    SandboxShow,
    /// 沙箱状态：WindowsSandbox.exe 进程 / 主窗口（hwnd、可见性、位置）
    SandboxStatus,
    /// 把一条桌面自动化命令投进沙箱内 cu agent 的命令队列并等待结果
    /// （`path` = 共享目录根、`payload` = 完整的 DesktopRequest JSON、
    /// `duration` = 等结果超时毫秒，缺省 30000）
    SandboxSend,
    /// 测试前清场：杀残留沙箱前端进程；容器栈层脏（vmmemCmZygote 在场）时按
    /// 「计划任务（全自动）→ runas 提权（UAC 一次）」顺序恢复，未注册任务时
    /// 提示一次性注册 `cu -setup-sandbox-reset`
    SandboxReset,

    // A-61 浏览器操作（内置 WebView + 外置 CDP，独立于 web_search）
    BrowserNavigate,
    BrowserEval,
    BrowserSnapshot,
    BrowserClick,
    BrowserType,
    /// 等待元素出现且可见（duration=超时毫秒）
    BrowserWait,
    /// 按键/组合键（key 支持 "Enter"/"Ctrl+A"；仅外置 CDP）
    BrowserPress,
    /// 语义化定位（query_by=text/role/placeholder/css + query_name）
    BrowserQuery,
    /// 断言（assert_by=visible/text/value/count/url/exists + selector + text 期望）
    BrowserAssert,
    /// 列出外置浏览器所有标签页（多标签页切换入口）
    BrowserListPages,
    /// 列出页面 frame 树（跨域 iframe 定位）
    BrowserListFrames,
    /// 网络 mock（mock_rules JSON + duration 毫秒）
    BrowserMock,
    /// 下拉选择（selector + text=选项值）
    BrowserSelect,
    /// 刷新页面
    BrowserReload,
    /// 后退一页
    BrowserBack,
    /// 前进一页
    BrowserForward,
    /// 悬停元素（selector）
    BrowserHover,
    /// 双击元素（selector）
    BrowserDblClick,
    /// 鼠标滚轮滚动（x=delta_x, y=delta_y）
    BrowserScroll,
    /// 聚焦/失焦元素（selector + focus）
    BrowserFocus,
    /// 获取 cookies
    BrowserGetCookies,
    /// 设置 cookie（name + text=值 + cookie_domain/cookie_path）
    BrowserSetCookie,
    /// 清空 cookies
    BrowserClearCookies,
    /// 读取 localStorage
    BrowserStorageGet,
    /// 写入 localStorage（name=键 + text=值）
    BrowserStorageSet,
    /// 清空 localStorage
    BrowserStorageClear,
    /// 设置视口（width/height + mobile）
    BrowserViewport,
    /// 设置 User-Agent（text=UA）
    BrowserUserAgent,
    /// 等待特定请求（text=URL 子串 + duration=超时）
    BrowserWaitRequest,
    /// 等待特定响应（text=URL 子串 + duration=超时）
    BrowserWaitResponse,
    /// 新建标签页（url=新页面地址，返回 target_id）
    BrowserNewPage,
    /// 关闭标签页（target_id）
    BrowserClosePage,
    /// 获取页面标题
    BrowserTitle,
    /// 获取当前 URL
    BrowserUrl,
    /// 获取页面 HTML
    BrowserContent,
    /// 等待页面加载完成（duration=超时）
    BrowserWaitLoad,
    /// 逐键输入到聚焦元素（text=内容）
    BrowserKeyboardType,
    /// 网页截图（selector 可选 + full_page）
    BrowserScreenshot,
    /// 上传文件（selector + text=文件路径）
    BrowserUpload,
    /// 设置下载目录（text=下载路径）
    BrowserSetDownload,
    /// 等待 URL 包含子串（text=子串 + duration=超时）
    BrowserWaitUrl,
    /// 等待 JS 条件为真（expression + duration=超时）
    BrowserWaitFunction,
    /// 勾选复选框（selector；text="false" 取消勾选）
    BrowserCheck,
    /// 取消勾选复选框（selector）
    BrowserUncheck,
    /// 清空输入框（selector）
    BrowserClear,
    /// 对话框处理（dialog_action=accept/dismiss/auto_accept/auto_dismiss/status；text=prompt 输入文本）
    BrowserDialog,
    /// 等待新标签页/popup 出现（target=URL 子串过滤，可选 + duration=超时）
    BrowserWaitPopup,
    /// 元素拖拽到另一元素（selector=源 + target=目标 selector）
    BrowserDragto,
    /// 定位器计数（返回匹配可见元素数量；对应 Playwright locator.count()）
    #[serde(rename = "browser_locator_count")]
    BrowserLocatorCount,
    /// 元素边界框（x/y/width/height；对应 Playwright boundingBox()）
    #[serde(rename = "browser_bounding_box")]
    BrowserBoundingBox,
    /// 元素属性读取（assert_name=属性名；对应 locator.get_attribute()）
    #[serde(rename = "browser_get_attribute")]
    BrowserGetAttribute,
    /// 元素文本读取（text_kind=inner|text；对应 inner_text()/text_content()）
    #[serde(rename = "browser_get_text")]
    BrowserGetText,
    /// 输入框值读取（对应 locator.input_value()）
    #[serde(rename = "browser_get_value")]
    BrowserGetValue,
    /// 元素可见性查询（对应 locator.is_visible()）
    #[serde(rename = "browser_is_visible")]
    BrowserIsVisible,
    /// 捕获网络请求/响应日志（target=kind request|response，query_name=URL 子串过滤）
    #[serde(rename = "browser_network_capture")]
    BrowserNetworkCapture,
    /// 捕获 console 日志（target=level log|info|warn|error|debug|all，query_name=消息子串过滤；对应 page.on('console')）
    #[serde(rename = "browser_console_capture")]
    BrowserConsoleCapture,
    /// 捕获页面 JS 异常（query_name=消息子串过滤；对应 page.on('pageerror')）
    #[serde(rename = "browser_page_error_capture")]
    BrowserPageErrorCapture,
    /// 渲染 HTML 内容到当前页（text=HTML，不导航；对应 Playwright page.set_content）
    #[serde(rename = "browser_set_content")]
    BrowserSetContent,
    /// 滚动元素进入视口（selector + index/strict；对应 locator.scroll_into_view_if_needed）
    #[serde(rename = "browser_scroll_into_view")]
    BrowserScrollIntoView,
    /// 模拟媒体模式（query_name=colorScheme light|dark|no-preference，target=media screen|print；对应 page.emulateMedia）
    #[serde(rename = "browser_emulate_media")]
    BrowserEmulateMedia,
    /// 覆盖地理位置（x=latitude，y=longitude，duration=accuracy 米；对应 context.setGeolocation）
    #[serde(rename = "browser_set_geolocation")]
    BrowserSetGeolocation,
    /// 设置额外 HTTP 请求头（text=JSON 对象 {"k":"v"}；对应 page.setExtraHTTPHeaders）
    #[serde(rename = "browser_set_extra_headers")]
    BrowserSetExtraHeaders,
    /// 切换离线模式（target=on|off；对应 context.setOffline）
    #[serde(rename = "browser_set_offline")]
    BrowserSetOffline,
    /// 设置 HTTP 认证（query_name=username，text=password；对应 context.setHTTPCredentials）
    #[serde(rename = "browser_set_http_auth")]
    BrowserSetHttpAuth,
    /// 在定位器元素内执行 JS（selector + expression，el 变量绑定目标元素；对应 locator.evaluate）
    #[serde(rename = "browser_locator_evaluate")]
    BrowserLocatorEvaluate,
    /// 保存存储状态快照（cookies + localStorage JSON；对应 context.storageState）
    #[serde(rename = "browser_storage_state_save")]
    BrowserStorageStateSave,
    /// 等待下载完成（selector=可选点击触发，duration=超时；返回文件路径；对应 page.expectDownload）
    #[serde(rename = "browser_expect_download")]
    BrowserExpectDownload,
    /// 一键设备模拟（query_name=设备名 iPhone 14/Pixel 7/iPad 等；设置 viewport+UA+touch+scale）
    #[serde(rename = "browser_emulate_device")]
    BrowserEmulateDevice,
    /// 覆盖时区（query_name=IANA 时区如 Asia/Shanghai；对应 Emulation.setTimezoneOverride）
    #[serde(rename = "browser_set_timezone")]
    BrowserSetTimezone,
    /// 覆盖区域（query_name=locale 如 zh-CN/en-US；对应 Emulation.setLocaleOverride）
    #[serde(rename = "browser_set_locale")]
    BrowserSetLocale,
    /// 触摸点击（selector + index/strict；对应 locator.tap()，移动端触摸事件）
    #[serde(rename = "browser_tap")]
    BrowserTap,
}
