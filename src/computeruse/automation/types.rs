use super::action::DesktopAction;
use crate::common::AppResult;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::json;

// ─── 请求参数 ────────────────────────────────────────────────────

/// 桌面自动化请求
#[derive(Debug, Clone, Deserialize)]
pub struct DesktopRequest {
    /// 动作类型
    pub action: DesktopAction,

    // ─── 通用参数 ────────────────────────────────────────────────
    /// 屏幕 ID
    pub screen_id: Option<u32>,
    /// x 坐标
    pub x: Option<i32>,
    /// y 坐标
    pub y: Option<i32>,
    /// 宽度
    pub width: Option<i32>,
    /// 高度
    pub height: Option<i32>,
    /// 文本内容
    pub text: Option<String>,
    /// 目标文字（用于 OCR 查找）
    pub target: Option<String>,
    /// 滚动方向
    pub direction: Option<String>,
    /// 滚动数量
    pub amount: Option<i32>,
    /// 等待时间（毫秒）
    pub duration: Option<u64>,
    /// 重试间隔（毫秒，browser_assert 自动重试用）
    pub retry_interval: Option<u64>,
    /// 按键名称
    pub key: Option<String>,
    /// 修饰键列表
    pub modifiers: Option<Vec<String>>,
    /// 鼠标按钮
    pub button: Option<String>,
    /// 是否双击
    #[serde(default)]
    pub double: bool,
    /// 拖拽目标 x
    pub to_x: Option<i32>,
    /// 拖拽目标 y
    pub to_y: Option<i32>,

    // ─── 窗口参数 ────────────────────────────────────────────────
    /// 窗口标题/关键字
    pub window: Option<String>,
    /// 窗口句柄
    pub hwnd: Option<u64>,
    /// 窗口关键字
    pub keyword: Option<String>,
    /// 窗口类名
    pub class_name: Option<String>,
    /// 是否置顶
    pub topmost: Option<bool>,

    // ─── 脚本参数 ────────────────────────────────────────────────
    /// 脚本步骤
    pub steps: Option<Vec<Value>>,

    // ─── A-63 UI 元素树 / 断言 / 回放参数 ─────────────────────
    /// UIA 元素 ID（element_click/element_set_value 用，ui_tree 返回）
    pub element_id: Option<String>,
    /// UI 树最大深度（ui_tree 用，覆盖配置）
    pub max_depth: Option<usize>,
    /// 取文本的最大字符数（ui_text 用；缺省 8000，上限 100000）
    pub max_chars: Option<usize>,
    /// UI 树来源（ui_tree 用）：auto/uia/cdp
    pub source: Option<String>,
    /// 元素角色（assert element 用；name 复用浏览器字段）
    pub role: Option<String>,
    /// 回放计划文件路径（replay_resolve/replay_verify 用）
    pub plan_path: Option<String>,
    /// 回放步骤号（replay_resolve/replay_verify 用，1-based）
    pub step: Option<u32>,
    /// 回放运行时输入值（replay_resolve 用，键对应 $input.xxx 模板）
    pub input_values: Option<Value>,

    // ─── 截图参数（cap_type 三档）───────────────────────────────
    //
    // 为什么要把「怎么截」做成显式参数：见 `automation/capture.rs` 文件头的
    // 「三种 `cap_type`」一节 —— `capture` 曾经**完全忽略 `hwnd`**，而错误文案却教模型「传 hwnd 按窗口取证」⇒ 模型照做，拿到的是主显示器
    // 整屏（1920×1080 base64 ≈ 39 万字符），一轮三次就把上下文顶到 105 万 token ——
    // 上游直接 `finish_reason=length`、`completion_tokens=0`，那一轮**一个字的总结都没有**。
    //
    // 所以这里定死三条契约：
    // 1. `cap_type` 缺省时按证据推断（`hwnd` ⇒ 2 / 矩形 ⇒ 3 / 否则 1）；
    // 2. `cap_type=2` **必须**给 `hwnd`，缺了不走「退化为整屏」那条老路，而是报错；
    // 3. 结果默认落盘不回灌 base64（`inline`），搬运走的字节数由调用方决定。
    /// 截图方式：**1** = 按屏幕序号截取整屏；**2** = 按窗口句柄 `hwnd` 取帧；
    /// **3** = 按矩形截取屏幕的一部分（`x`,`y` 左上 + `x1`,`y1` 右下）。
    ///
    /// 省略时按已有参数推断：`hwnd` 在 ⇒ 2；四边坐标齐全 ⇒ 3；都不在 ⇒ 1（主屏）。
    // 三种拼写都要认：需求里写的是 `captype`，而模型顺手写下 `capType` 的比例也不低 ——
    // 认不下来的后果不是报错，是**静默走推断分支**（与那次 `save` 被丢掉同一类失败）。
    #[serde(alias = "captype", alias = "capType")]
    pub cap_type: Option<u8>,
    /// 屏幕**序号**（1-based，`list_screens` 返回的 `no`）。`0` / 省略 = 主屏。
    ///
    /// ⚠️ 它**不是** `screen_id`（显示器的硬件 id，是一个大整数）—— 两个字段并存但语义
    /// 不同：`screen_id` 是历史参数，模型看不懂也猜不出来；给模型看的一律是序号。
    #[serde(alias = "screenNo", alias = "screen_no", alias = "screenno")]
    pub screen_no: Option<u32>,
    /// 区域右下角 x（`cap_type=3`）
    pub x1: Option<i32>,
    /// 区域右下角 y（`cap_type=3`）
    pub y1: Option<i32>,
    /// 是否把图片以 base64 回灌进工具结果。**默认 `false`** —— 只返回落盘路径与元信息。
    ///
    /// 为什么默认是关：2026-10-02 事故里，三次整屏 base64（51~54.5 万字符）把
    /// 131,072 窗口的请求顶到 1,048,570 token，导致该轮 LLM **零输出**。
    /// 需要看图时显式 `"inline": true`（这时请优先用 `cap_type=3` 缩到必要区域）。
    pub inline: Option<bool>,
    /// 落盘文件名（**只取文件名部分**，始终落在 `<项目根>/tmp/screenshot/` 下）。
    ///
    /// 别名 `save`：模型历史上按 `save` 传过这个位置，那时它被静默忽略（未知字段）——
    /// 接受而不放过，避免「写了等于没写」这类无声失败。
    #[serde(alias = "save")]
    pub path: Option<String>,
    /// 截图落盘的根目录（**由宿主按会话项目注入，模型填的同名键会被覆盖**）。
    ///
    /// sidecar 是常驻进程，自己不知道"当前项目"是哪个；而 `<项目根>/tmp/screenshot/`
    /// 这个位置必须跟着会话走 —— 同一个宿主里两个项目同时在跑，截图不能互相串。
    pub project_root: Option<String>,

    // ─── OCR 参数（本地图片 / 表格抽取）──────────────────────────
    /// 本地图片路径。给了它就不再截屏取证，直接识别这张图。
    ///
    /// 相对路径按 `project_root` 解析（sidecar 的 cwd 与调用方的项目目录不是一回事）。
    /// 别名 `image` / `imagePath`：模型两种写法都出现过，认不下来会静默退化成截屏。
    #[serde(alias = "image", alias = "imagePath")]
    pub image_path: Option<String>,
    /// 表格版式名（`ocr_table` 用）：内置 profile 名，省略或 `auto` 走自动推导。
    pub profile: Option<String>,
    /// 整页检测倍率列表（`ocr_table` 用）。缺省单倍率；低质量扫描件可给 `[1.0, 2.0]` 让多次结果投票。
    pub scales: Option<Vec<f64>>,
    /// 是否追加带状放大复核（`ocr_table` 用，默认 true）。
    pub thorough: Option<bool>,

// ─── 无感隔离参数（隐藏桌面）────────────────────────────────
    /// 隔离等级声明：`none` | `hidden_desktop`。
    ///
    /// ⚠️ 它**不是授权**，只是"这次调用期望的隔离档"，用于留痕与错误信息。
    /// 输入闸 / 截图闸的实际判据是"当前有没有活着的隐藏桌面"（结构性判据），
    /// 不依赖调用方自报 —— 自报字段永远可能填错，也可能被模型瞎填。
    pub isolation: Option<String>,
    /// `sandbox_send`：投进沙箱内 cu agent 的完整 DesktopRequest **JSON 字符串**。
    ///
    /// 为什么是字符串不是嵌套对象：`DesktopRequest` 反序列化时未知字段会被
    /// serde 静默丢掉（与那次 `save` 被丢同一类失败），嵌套对象根本到不了
    /// 分派层；字符串由 agent 侧原样解析，字段失配会**报错**而不是无声失败。
    pub payload: Option<String>,
    /// 目标隐藏桌面名（`isolation_launch` 复用已有桌面 / `isolation_close` 指定关闭对象）。
    /// 名字由 `isolation_launch` 返回，形如 `MemoTest-12345`。
    pub desktop: Option<String>,
    /// 要启动的可执行文件（`isolation_launch` 必填绝对路径；`launch_app` 可给程序名或完整路径）。
    pub exe: Option<String>,
    /// 可执行文件的命令行参数（`isolation_launch` / `launch_app`）。
    /// 接受数组 `["--a","b"]`，也接受一整串 `"--a b"` —— 模型两种写法都出现过。
    #[serde(default, deserialize_with = "super::launch::deserialize_args")]
    pub args: Option<Vec<String>>,
    /// 启动程序的工作目录（`launch_app`；缺省用宿主注入的 `project_root`）。
    pub workdir: Option<String>,
    /// 追加/覆盖的环境变量，形如 `"KEY=VALUE"`（`isolation_launch` / `launch_app`）。
    /// 实测必须用它传 `--remote-debugging-port` 之类：WebView2 的
    /// `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` 对 Tauri **无效**（wry 会显式覆盖，方案 §12.3）。
    pub envs: Option<Vec<String>>,
    /// 目标进程 id（`process_stop` 必填）。
    pub pid: Option<u32>,
    /// 是否**强杀**（`process_stop`；缺省 false = 先温和关闭，等它自己退）。
    pub force: Option<bool>,
    /// 是否连**子孙进程**一起处理（`process_stop`；缺省 false = 只动目标自己）。
    pub tree: Option<bool>,
    /// 被测程序（WebView2）调试端口的**读取端**覆盖。
    ///
    /// 缺省回落全局配置 `desktop.automation.cdp_port`（默认 9222）。
    ///
    /// 为什么需要调用级覆盖：`isolation_launch` 是用 `envs` 把
    /// `--remote-debugging-port=N` 传给被测程序的（**写入端**），而
    /// `ui_tree(source=cdp)` / `element_click` / `element_set_value` 要按同一个 N
    /// 去连它（**读取端**）。全局配置是**单值** —— 多实例下两个实例各测各的程序时
    /// 必然对不上，表现就是 `cdp:` 元素永远取不到、一路报"端口不可达"。
    /// 写入端能按调用传，读取端就必须也能。
    pub cdp_port: Option<u16>,

    // ─── 浏览器参数（A-61 computeruse 浏览器操作）───────────────
    /// 浏览器通道：embedded（内置 WebView）/ cdp（外置 Edge/Chrome，缺省）
    pub browser_channel: Option<String>,
    /// 目标 URL（browser_navigate 必填；内置通道其它操作必填）
    pub url: Option<String>,
    /// JS 表达式（browser_eval 必填）
    pub expression: Option<String>,
    /// 元素选择器（browser_click/browser_type 必填；可用 browser_snapshot 返回的 selector）
    pub selector: Option<String>,
    /// 外置浏览器调试端口。缺省 0 = **自动档**：该 profile 的浏览器还活着就直接复用它
    /// （端口从 profile 里的标记文件读），否则从 9222 起探测一个**空闲**端口并拉起浏览器
    /// —— 多个 MemoChat 实例并行时各自占不同端口，不必手动指定。
    /// 显式传值 = "连这台机器上该端口已经开着的浏览器"（例如复用用户自己起的 9222）。
    /// ⚠️ profile 目录按"本地运行路径"固定（见 `browser::cdp::browser_user_data_dir`），
    /// 而**同一个 profile 上只能有一个浏览器**（Chromium 独占锁：第二个进程会把命令行
    /// 转交给第一个后自行退出，端口永不监听）⇒ 并发实例会自动退到 `-1`..`-4` 槽位
    /// （见 `browser::cdp::claim_profile_slot`），显式端口不受槽位影响。
    pub browser_port: Option<u16>,
    /// 外置浏览器可执行文件路径（缺省自动探测系统 Edge/Chrome）
    pub browser_path: Option<String>,
    /// 语义化定位方式（browser_query）：text / role / placeholder / css
    pub query_by: Option<String>,
    /// 查询值（browser_query）：目标文本 / 角色名 / placeholder / css selector
    pub query_name: Option<String>,
    /// role 的可访问名（browser_query query_by=role 时可选）
    pub role_name: Option<String>,
    /// 断言方式（browser_assert）：visible / text / value / count / url / exists
    pub assert_by: Option<String>,
    /// 同源 iframe selector（browser_eval/snapshot/query/assert/click/type/wait 的 frame 参数，空=主 frame）
    pub frame: Option<String>,
    /// 外置浏览器标签页 target_id（browser_list_pages 返回后切换）
    pub target_id: Option<String>,
    /// CDP frameId（跨域 iframe 执行，browser_eval 优先于 frame）
    pub frame_id: Option<String>,
    /// 网络 mock 规则 JSON（browser_mock：`[{"pattern":"...","method?":"...","status?":200,"body?":"...","content_type?":"..."}]`）
    pub mock_rules: Option<String>,
    /// 聚焦/失焦开关（browser_focus）
    pub focus: Option<bool>,
    /// 断言属性名（browser_assert attribute/jsproperty）
    pub assert_name: Option<String>,
    /// cookie 名 / localStorage 键（browser_set_cookie / browser_storage_set）
    pub name: Option<String>,
    /// cookie 域名（browser_set_cookie）
    pub cookie_domain: Option<String>,
    /// cookie 路径（browser_set_cookie，缺省 /）
    pub cookie_path: Option<String>,
    /// 移动端视口开关（browser_viewport）
    pub mobile: Option<bool>,
    /// User-Agent（browser_user_agent）
    pub user_agent: Option<String>,
    /// 全页截图开关（browser_screenshot）
    pub full_page: Option<bool>,
    /// 对话框处理动作（browser_dialog）：accept/dismiss/auto_accept/auto_dismiss/status
    pub dialog_action: Option<String>,
    /// 定位器 nth 索引（0-based；browser_click/type/bounding_box/get_*/is_visible 用，对应 locator.nth()）
    pub index: Option<usize>,
    /// strict mode（true=要求恰好一个匹配，否则报错；对应 Playwright strict mode）
    #[serde(default)]
    pub strict: bool,
    /// 加载状态（browser_navigate：load|domcontentloaded|networkidle，默认 load）
    pub wait_until: Option<String>,
    /// 多文件上传路径列表（browser_upload multiple；缺省回退到 file_path）
    pub file_paths: Option<Vec<String>>,
}

// ─── 截图的三种取证方式 ──────────────────────────────────────────

/// 截图取帧的方式，对应 `DesktopRequest.cap_type` 的 **1 / 2 / 3**
///
/// | 值 | 取什么 | 必填参数 | 走哪条实现 |
/// |---|---|---|---|
/// | 1 | 某一块屏幕的整屏 | `screen_no`（缺省主屏） | `capture_screen_by_no` |
/// | 2 | **某个窗口** | `hwnd` | `capture_for_window`（WebView2 走 CDP，原生走 PrintWindow） |
/// | 3 | 屏幕上的一个矩形 | `x`,`y`,`x1`,`y1`（旧写法 `width`/`height` 也认） | `capture_rect` |
///
/// 🔴 **为什么以前是错的**：`handle_capture` 只读 `(x,y,width,height)` 和 `screen_id`，
/// `hwnd` 一个字都不看 —— 而 `guard_screen_level_capture` 的报错文案偏偏写着
/// 「下一步：改成按窗口取证 —— 传 `hwnd`」。模型照做 ⇒ 不被拒 ⇒ 拿到的是
/// 1920×1080 整屏 base64。2026-10-02 那轮三次 capture 就这么把上下文顶爆了。
/// 现在 `cap_type=2` 缺 `hwnd` **直接报错**，不再悄悄退化成整屏。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapType {
    Screen = 1,
    Window = 2,
    Region = 3,
}

impl CapType {
    pub fn as_u8(self) -> u8 {
        match self {
            CapType::Screen => 1,
            CapType::Window => 2,
            CapType::Region => 3,
        }
    }

    /// 确定这次用哪种方式：显式 `cap_type` 优先，省略时按**已有参数**推断。
    ///
    /// 推断顺序：`hwnd` ⇒ 窗口 / 矩形齐全 ⇒ 区域 / 否则 ⇒ 整屏主屏。
    /// 这条顺序让「只传了 hwnd」的老调用自动走上窗口取帧（正是以前它没走的那条）。
    pub fn resolve(request: &DesktopRequest) -> AppResult<Self> {
        match request.cap_type {
            Some(1) => Ok(CapType::Screen),
            Some(2) => Ok(CapType::Window),
            Some(3) => Ok(CapType::Region),
            Some(other) => Err(crate::common::AppError::Storage(format!(
                "[invalid_cap_type] cap_type 只接受 1/2/3：1=按屏幕序号整屏，\
                 2=按窗口句柄 hwnd，3=按矩形区域。收到了 {other}。"
            ))),
            None => {
                if request.hwnd.is_some() {
                    Ok(CapType::Window)
                } else if has_region(request) {
                    Ok(CapType::Region)
                } else {
                    Ok(CapType::Screen)
                }
            }
        }
    }
}

/// 矩形是否给全了：`x`,`y` 这一角 + 另一角（`x1`,`y1`）或旧写法的 `width`,`height`
fn has_region(request: &DesktopRequest) -> bool {
    let (Some(_), Some(_)) = (request.x, request.y) else {
        return false;
    };
    (request.x1.is_some() && request.y1.is_some())
        || (request.width.is_some() && request.height.is_some())
}

impl DesktopRequest {
    /// 取出这次要截的矩形 `(x, y, x1, y1)` —— 统一成**两点**形式。
    ///
    /// 兼容两种写法：右下角坐标（`x1`,`y1`，现在推荐的）与右下偏移（`width`,`height`，旧的）。
    pub fn region_of(&self) -> AppResult<(i32, i32, i32, i32)> {
        let x = self.x.ok_or_else(|| region_error("缺 x"))?;
        let y = self.y.ok_or_else(|| region_error("缺 y"))?;
        match (self.x1, self.y1, self.width, self.height) {
            (Some(x1), Some(y1), _, _) => Ok((x, y, x1, y1)),
            (_, _, Some(w), Some(h)) => Ok((x, y, x + w, y + h)),
            _ => Err(region_error("x/y 之外还需要 x1,y1（或 width,height）")),
        }
    }
}

fn region_error(what: &str) -> crate::common::AppError {
    crate::common::AppError::Storage(format!(
        "[invalid_region] cap_type=3 的矩形参数不全：{what}。\
         左上角 `x`,`y` + 右下角 `x1`,`y1`（都是虚拟桌面绝对坐标，副屏在主屏左边时可为负）；\
         旧写法 `x`,`y`,`width`,`height` 仍然支持。"
    ))
}


// ─── 响应结构 ────────────────────────────────────────────────────

/// 桌面自动化响应
#[derive(Debug, Clone, Serialize)]
pub struct DesktopResponse {
    /// 是否成功
    pub success: bool,
    /// 结果数据
    pub data: Option<Value>,
    /// 错误信息
    pub error: Option<String>,
}

// ─── 主服务 ──────────────────────────────────────────────────────

/// 把一次 [`DesktopAutomation::execute`] 的结果编成**线上响应**（NDJSON 的一行）。
///
/// 🔴 **这里是响应信封的唯一构造点。**
///
/// `DesktopResponse` 自带的 `success` / `data` / `error` **就是**线上信封本身，
/// 不允许再往外包一层。历史缺陷（v1.8.4 修）：`main.rs` 曾写成
/// `json!({ "success": true, "data": DesktopResponse })` —— 于是每个**成功**
/// 响应都变成 `{"data":{"data":<真实负载>,"error":null,"success":true},…}`，
/// 真实负载被埋进 `data.data`，而 `Err` 分支只有一层，两层/一层混杂。
/// 宿主侧 `src-tauri/src/computeruse/client.rs` 只剥一层信封，
/// 结果模型看到的工具结果是"一个 success 套着一个 success"。
///
/// 用**函数**而不是"记得别多包一层"来守：成功、`Err`、序列化失败三条路径
/// 都收敛到这里，信封形状因此必然一致。配套测试见本文件 `mod tests` 的
/// `response_envelope_is_exactly_one_layer`。
pub fn encode_response(result: AppResult<DesktopResponse>) -> Value {
    match result {
        Ok(response) => serde_json::to_value(&response).unwrap_or_else(|error| {
            json!({
                "success": false,
                "error": format!("响应序列化失败: {error}"),
                "data": null,
            })
        }),
        Err(error) => json!({
            "success": false,
            "error": format!("{error}"),
            "data": null,
        }),
    }
}

