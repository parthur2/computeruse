//! A-63 UIA 元素树模块：Windows UI Automation 元素树获取 + element_id 定位。
//!
//! 对标 MCP Computer Use 的 get_app_state（截图 + 无障碍 UI 树 + element_id）。
//! 提供：
//! - `get_ui_tree`：枚举目标窗口内 UI 元素树（name/role/rect/automation_id/enabled + element_id）
//! - `find_element_by_id`：按 element_id 反查元素矩形（供 element_click/element_set_value）
//! - control_type 数字 → 语义名映射

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::common::{AppError, AppResult};
use crate::computeruse::ocr_adapter::TextPosition;

// Windows-only 的两段实现搬到这里（本文件体积余量太小，不能再原地加函数）。
mod windows_only;

// ─── 数据结构 ────────────────────────────────────────────────────

/// UI 自动化元素（树节点）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UiElement {
    /// 唯一稳定 ID（树路径索引，如 "0" / "0.1" / "0.1.2"，快照会话内有效）
    pub element_id: String,
    /// 可访问名（CurrentName）
    pub name: String,
    /// 控件类型语义名（Button/Edit/Text/...）
    pub role: String,
    /// UIA_ControlTypeId 原始值
    pub control_type: i32,
    /// 包围矩形左上 x
    pub x: i32,
    /// 包围矩形左上 y
    pub y: i32,
    /// 宽度
    pub width: i32,
    /// 高度
    pub height: i32,
    /// 是否可用（CurrentIsEnabled）
    pub enabled: bool,
    /// 是否屏幕外（CurrentIsOffscreen）
    pub offscreen: bool,
    /// AutomationId（CurrentAutomationId）
    pub automation_id: String,
    /// 元素的**实际文字内容**（TextPattern 取的正文；输入框走 ValuePattern）。
    ///
    /// 与 `name`（可访问名 = 控件标签）**不是一回事**：记事本编辑区的 name 是
    /// 「文本编辑器」，`text` 才是里面打的字。读界面文字要用这个，别用 name。
    #[serde(default)]
    pub text: String,
    /// 子节点
    pub children: Vec<UiElement>,
}

impl UiElement {
    /// 元素中心坐标（供点击）
    pub fn center(&self) -> (i32, i32) {
        (self.x + self.width / 2, self.y + self.height / 2)
    }
}

/// 这些角色**自己带正文**（富文本编辑区 / 输入框 / 静态文本）。
pub fn is_text_bearing_role(role: &str) -> bool {
    matches!(role, "Document" | "Edit" | "Text")
}

/// 把元素树里的 `text` 汇总成一段纯文本（去重、保序、限长）。
///
/// 🔴 与 OCR 文本的区别：这里是**控件里真的写着什么**（原文），不是从像素猜的。
pub fn collect_window_text(tree: &[UiElement], max_chars: usize) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    gather_texts(tree, &mut lines, &mut seen);
    lines.join("\n").chars().take(max_chars).collect()
}

/// 递归收集非空文本（去重保序）。
fn gather_texts(nodes: &[UiElement], lines: &mut Vec<String>, seen: &mut HashSet<String>) {
    for node in nodes {
        let text = node.text.trim();
        if !text.is_empty() && seen.insert(text.to_owned()) {
            lines.push(text.to_owned());
        }
        gather_texts(&node.children, lines, seen);
    }
}

/// UI 树快照结果
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiTreeResult {
    /// 目标窗口句柄
    pub window_hwnd: u64,
    /// 窗口标题
    pub window_title: String,
    /// 元素总数（含后代）
    pub element_count: usize,
    /// 实际遍历深度
    pub max_depth: usize,
    /// 根级元素（含后代）
    pub tree: Vec<UiElement>,
    /// 窗口屏幕左上角 x（UIA rect 与 OCR 文本区域统一为屏幕绝对坐标）
    pub window_x: i32,
    /// 窗口屏幕左上角 y
    pub window_y: i32,
    /// 窗口截图 PNG 落盘路径（OCR 开启时生成；避免超大 base64 撑爆工具结果，
    /// 需要视觉时按路径读取文件）
    pub screenshot_path: Option<String>,
    /// OCR 识别出的窗口内文本区域（屏幕绝对坐标；OCR 未启用/失败/无内容时为空）
    pub text_overlays: Vec<TextPosition>,
    /// 窗口内的**结构化文字**（各元素 text 去重拼接；**不是 OCR**）。
    #[serde(default)]
    pub text: String,
}

/// UI 树会话快照（进程内缓存，供 element_id 反查）
struct UiTreeSnapshot {
    /// 元素 ID → 元素
    pub elements: HashMap<String, UiElement>,
    /// 本次快照的目标窗口 hwnd。
    ///
    /// 必须存：`element_id` 只是"树路径索引"（`0.1.2`），要还原成**活的 UIA 元素**
    /// 做 `Invoke` / `SetValue` 直调，就得从根窗口重新走一遍路径。而隐藏桌面上的
    /// 窗口只在该桌面的线程上可访问，所以还要拿它去反查该走哪张桌面。
    pub window_hwnd: u64,
}

// ─── 进程内缓存 ─────────────────────────────────────────────────

/// 最近一次 UI 树快照（LLM 同一轮次内：ui_tree → element_click/set_value）
static LAST_SNAPSHOT: OnceLock<std::sync::Mutex<Option<UiTreeSnapshot>>> = OnceLock::new();

fn snapshot_store() -> &'static std::sync::Mutex<Option<UiTreeSnapshot>> {
    LAST_SNAPSHOT.get_or_init(|| std::sync::Mutex::new(None))
}

// ─── 公共入口 ────────────────────────────────────────────────────

/// 获取目标窗口的 UI 元素树（对标 get_app_state）。
/// `max_depth` 覆盖配置深度上限；窗口通过 hwnd 或关键字（keyword）定位。
/// `ocr_enabled` 时额外截取窗口并 OCR 识别文本区域（合并进 text_overlays，失败不阻塞主流程）。
pub fn get_ui_tree(
    hwnd: Option<u64>,
    keyword: Option<&str>,
    max_depth: Option<usize>,
    max_nodes: usize,
    ocr_enabled: bool,
) -> AppResult<UiTreeResult> {
    #[cfg(target_os = "windows")]
    {
        return windows_only::build_ui_tree_result(hwnd, keyword, max_depth, max_nodes, ocr_enabled);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, keyword, max_depth, max_nodes, ocr_enabled);
        Err(AppError::Storage("UIA 元素树仅支持 Windows".to_owned()))
    }
}

/// 按 element_id 反查元素矩形（供 element_click / element_set_value）。
/// 返回元素中心坐标与矩形。若快照为空或 ID 不存在返回错误。
pub fn find_element_by_id(element_id: &str) -> AppResult<UiElement> {
    let store = snapshot_store()
        .lock()
        .map_err(|_| AppError::Storage("UI 树缓存锁获取失败".to_owned()))?;
    let snapshot = store
        .as_ref()
        .ok_or_else(|| AppError::Storage("尚无 UI 树快照，请先调用 ui_tree".to_owned()))?;
    snapshot
        .elements
        .get(element_id)
        .cloned()
        .ok_or_else(|| AppError::Storage(format!("元素 {element_id} 不在快照中，请重新 ui_tree")))
}

/// 供桌面断言（assert element）读取最近一次 UI 树快照的全部元素。
/// 返回元素 ID → 元素 映射的克隆。
pub fn snapshot_for_assert() -> AppResult<HashMap<String, UiElement>> {
    let store = snapshot_store()
        .lock()
        .map_err(|_| AppError::Storage("UI 树缓存锁获取失败".to_owned()))?;
    let snapshot = store
        .as_ref()
        .ok_or_else(|| AppError::Storage("尚无 UI 树快照，请先调用 ui_tree".to_owned()))?;
    Ok(snapshot.elements.clone())
}

// ─── UIA 直调（不碰真实光标 / 键盘）────────────────────────────

/// `[no_uia_pattern]`：元素既没有 InvokePattern 也没有任何可用的直调通道。
///
/// 🔴 与 `builtin.desktop.use` 的 description 里那份标记清单**逐字一致** ——
/// 由守卫 `isolation_violation_marker_declared` 双向比对（`AGENTS.md` §3.7）。
pub const NO_UIA_PATTERN_MARKER: &str = "[no_uia_pattern]";

/// 最近一次 `ui_tree` 的目标窗口 hwnd。
pub fn snapshot_hwnd() -> AppResult<u64> {
    let store = snapshot_store()
        .lock()
        .map_err(|_| AppError::Storage("UI 树缓存锁获取失败".to_owned()))?;
    let snapshot = store
        .as_ref()
        .ok_or_else(|| AppError::Storage("尚无 UI 树快照，请先调用 ui_tree".to_owned()))?;
    Ok(snapshot.window_hwnd)
}

/// 在"元素所属桌面"的线程上执行。
///
/// UIA 是**按调用线程所在桌面**工作的：目标窗口在隐藏桌面上时，从用户桌面的线程去
/// `ElementFromHandle` 会拿不到（或拿到空树）。所以要先反查该 hwnd 归属哪张隐藏桌面，
/// 命中就走 `run_on_desktop` 的专用线程，没命中（普通用户桌面窗口）就原地执行。
///
/// 这条封装是"UIA 直调在隐藏桌面上也能用"的全部秘密，调用方无需关心。
fn on_element_desktop<T, F>(f: F) -> AppResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> AppResult<T> + Send + 'static,
{
    let owner = snapshot_hwnd()
        .ok()
        .and_then(|h| super::hidden_desktop::owner_of(h as isize));
    match owner {
        Some(desktop) => desktop.run_on_desktop(f)?,
        None => f(),
    }
}

/// 直接触发元素（优先 `InvokePattern`，回退 `LegacyIAccessible::DoDefaultAction`）。
///
/// **这是把"点按钮"从真光标换成零侵入直调的第 2 优先级通道**（方案 §6.6）：
/// `Invoke()` 不移动 OS 光标、不需要前台焦点，所以在隐藏桌面上照样好使。
///
/// 失败时若带 [`NO_UIA_PATTERN_MARKER`]，说明该控件本就不可直调 —— 调用方据此决定
/// 是否降级到坐标点击（[`super::automation`] 的路由表就是这么写的）。
pub fn invoke_element(element_id: &str) -> AppResult<()> {
    let id = element_id.to_owned();
    on_element_desktop(move || windows_impl_invoke(&id))
}

/// 通过 `ValuePattern` 直接写值（可编辑控件）。
///
/// 同样不碰光标与键盘。⚠️ UIA 规范允许 provider 要求"元素已获得键盘焦点"才接受
/// `SetValue`（部分 WinForms / 旧 MFC 控件如此），实测这类控件会直接报错 ——
/// 此时调用方应按路由表降级。错误信息里保留原始 provider 错误，别吞掉。
pub fn set_value_element(element_id: &str, value: &str) -> AppResult<()> {
    let id = element_id.to_owned();
    let v = value.to_owned();
    on_element_desktop(move || windows_impl_set_value(&id, &v))
}

#[cfg(target_os = "windows")]
fn windows_impl_invoke(element_id: &str) -> AppResult<()> {
    windows_impl::invoke_element_raw(element_id)
}

#[cfg(not(target_os = "windows"))]
fn windows_impl_invoke(_element_id: &str) -> AppResult<()> {
    Err(AppError::Storage("UIA 直调仅支持 Windows".to_owned()))
}

#[cfg(target_os = "windows")]
fn windows_impl_set_value(element_id: &str, value: &str) -> AppResult<()> {
    windows_impl::set_value_element_raw(element_id, value)
}

#[cfg(not(target_os = "windows"))]
fn windows_impl_set_value(_element_id: &str, _value: &str) -> AppResult<()> {
    Err(AppError::Storage("UIA 直调仅支持 Windows".to_owned()))
}

/// 错误是不是"该控件压根没有直调通道"（而不是别的失败）。
///
/// 路由表靠它决定要不要降级：别的失败（比如快照过期）不该被静默吞掉换成坐标点击。
pub fn is_missing_pattern(err: &AppError) -> bool {
    format!("{err}").contains(NO_UIA_PATTERN_MARKER)
}

/// 递归统计元素数与最大深度，并摊平到 ID 映射。
fn count_and_flatten(
    tree: &[UiElement],
    depth: usize,
    count: &mut usize,
    max_depth: &mut usize,
    flat: &mut HashMap<String, UiElement>,
) {
    for el in tree {
        *count += 1;
        *max_depth = (*max_depth).max(depth);
        flat.insert(el.element_id.clone(), el.clone());
        if !el.children.is_empty() {
            count_and_flatten(&el.children, depth + 1, count, max_depth, flat);
        }
    }
}

// ─── control_type 映射 ──────────────────────────────────────────

/// UIA_ControlTypeId → 语义名映射。
fn control_type_name(id: i32) -> &'static str {
    match id {
        50000 => "Button",
        50001 => "Calendar",
        50002 => "CheckBox",
        50003 => "ComboBox",
        50004 => "Edit",
        50005 => "Hyperlink",
        50006 => "Image",
        50007 => "ListItem",
        50008 => "List",
        50009 => "Menu",
        50010 => "MenuBar",
        50011 => "MenuItem",
        50012 => "ProgressBar",
        50013 => "RadioButton",
        50014 => "ScrollBar",
        50015 => "Slider",
        50016 => "Spinner",
        50017 => "StatusBar",
        50018 => "Tab",
        50019 => "TabItem",
        50020 => "Text",
        50021 => "ToolBar",
        50022 => "ToolTip",
        50023 => "Tree",
        50024 => "TreeItem",
        50025 => "Custom",
        50026 => "Group",
        50027 => "Thumb",
        50028 => "DataGrid",
        50029 => "DataItem",
        50030 => "Document",
        50031 => "SplitButton",
        50032 => "Window",
        50033 => "Pane",
        50034 => "Header",
        50035 => "HeaderItem",
        50036 => "Table",
        50037 => "TitleBar",
        50038 => "Separator",
        50039 => "SemanticZoom",
        50040 => "AppBar",
        _ => "Unknown",
    }
}

/// 保存窗口截图 PNG 到数据根目录 `capture/` 子目录，返回文件路径字符串。
/// 落盘失败返回 None（不影响 OCR 主流程）。
fn save_window_shot(png_data: &[u8]) -> Option<String> {
    let root = crate::storage::data_root().ok()?;
    let dir = root.join("capture");
    std::fs::create_dir_all(&dir).ok()?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = dir.join(format!("ui_tree_{ts}.png"));
    std::fs::write(&path, png_data).ok()?;
    Some(path.to_string_lossy().into_owned())
}

/// 窗口解析：hwnd 优先，否则按关键字查找窗口。
///
/// 🔴 口径（2026-11-14 修订）：**只读观测放行** —— 取 UI 树 / 定位元素是"看"，
/// 受保护进程的窗口照样可以取树。**写界面**（Invoke / SetValue）在
/// [`resolve_live_element`] 里单独过闸。
#[cfg(target_os = "windows")]
fn resolve_hwnd(hwnd: Option<u64>, keyword: Option<&str>) -> AppResult<u64> {
    if let Some(h) = hwnd {
        return Ok(h);
    }
    let Some(kw) = keyword else {
        // 与 `ui_tree` 的口径一致：不给窗口就取**当前前台窗口**。
        return super::window_manager::get_active_window()
            .ok()
            .flatten()
            .map(|w| w.hwnd)
            .ok_or_else(|| AppError::Storage("缺少 hwnd 或 window/keyword 参数，且取不到前台窗口".to_owned()));
    };
    let result = super::window_manager::find_window(Some(kw), None, None)?;
    result
        .window
        .map(|w| w.hwnd)
        .ok_or_else(|| AppError::Storage(format!("未找到窗口: {kw}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_type_name_mapping() {
        assert_eq!(control_type_name(50000), "Button");
        assert_eq!(control_type_name(50004), "Edit");
        assert_eq!(control_type_name(50020), "Text");
        assert_eq!(control_type_name(999999), "Unknown");
    }

    #[test]
    fn count_and_flatten_works() {
        let tree = vec![UiElement {
            element_id: "0".to_owned(),
            name: "root".to_owned(),
            role: "Pane".to_owned(),
            control_type: 50033,
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            enabled: true,
            offscreen: false,
            automation_id: String::new(),
            children: vec![UiElement {
                element_id: "0.0".to_owned(),
                name: "btn".to_owned(),
                role: "Button".to_owned(),
                control_type: 50000,
                x: 10,
                y: 10,
                width: 20,
                height: 20,
                enabled: true,
                offscreen: false,
                automation_id: "btn1".to_owned(),
                children: vec![],
                ..Default::default()
            }],
            ..Default::default()
        }];
        let mut count = 0usize;
        let mut depth = 0usize;
        let mut flat = HashMap::new();
        count_and_flatten(&tree, 1, &mut count, &mut depth, &mut flat);
        assert_eq!(count, 2);
        assert_eq!(depth, 2);
        assert!(flat.contains_key("0"));
        assert!(flat.contains_key("0.0"));
        let btn = flat.get("0.0").unwrap();
        assert_eq!((btn.x + btn.width / 2, btn.y + btn.height / 2), (20, 20));
    }
}

// ─── Windows 实现 ────────────────────────────────────────────────

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Children,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    use windows::core::BSTR;

    /// 确保当前线程已初始化 COM（UIA 客户端必需）。
    ///
    /// 🔴 2026-10-12 实测：stdio 模式下新进程第一条 `ui_tree` 直接
    /// `CoCreateInstance(CUIAutomation)` 必报 `0x800401F0 尚未调用 CoInitialize`——
    /// 全仓此前没有任何 COM 初始化点（宿主模式是靠同线程上其它组件先初始化了 COM 才没炸）。
    /// ⚠️ 套间模型必须是 **STA（APARTMENTTHREADED）**：实测 MTA 初始化下
    /// `FindAll(TreeScope_Children)` 恒返回 0 个元素（对照：.NET/PowerShell 客户端
    /// 都是 STA，同一窗口 78 个子节点全拿得到）。`S_OK` / `S_FALSE` /
    /// `RPC_E_CHANGED_MODE`（已按另一种模型初始化，COM 仍可用）都算成功。
    fn ensure_com_initialized() -> AppResult<()> {
        const RPC_E_CHANGED_MODE: i32 = -2147417850; // 0x80010106
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr.is_err() && hr.0 != RPC_E_CHANGED_MODE {
            return Err(AppError::Storage(format!(
                "CoInitializeEx 失败: {hr}（0x{:08X}）",
                hr.0
            )));
        }
        Ok(())
    }

    /// 构建窗口元素树（根元素直接子级起，含后代）。
    pub fn build_tree(
        hwnd: u64,
        max_depth: Option<usize>,
        max_nodes: usize,
    ) -> AppResult<(String, Vec<UiElement>)> {
        ensure_com_initialized()?;
        // 创建 UIAutomation 实例
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL) }
                .map_err(|e| AppError::Storage(format!("UIAutomation 创建失败: {e}")))?;

        let hwnd_ptr = HWND(hwnd as *mut core::ffi::c_void);
        let root: IUIAutomationElement = unsafe { automation.ElementFromHandle(hwnd_ptr) }
            .map_err(|e| AppError::Storage(format!("ElementFromHandle 失败: {e}")))?;

        let title = unsafe { root.CurrentName() }
            .map(|n| n.to_string())
            .unwrap_or_default();

        let depth_limit = max_depth.unwrap_or(8).clamp(1, 50);
        // 重置跨递归节点计数
        NODE_COUNT.with(|c| c.set(0));
        // 根元素 id 前缀空串；子级 element_id 从 "0" 开始（collect_children 用 parent_id+"."+i）
        let children = collect_children(&automation, &root, 0, depth_limit, max_nodes, "root")?;

        Ok((title, children))
    }

    /// 窗口屏幕左上角坐标（GetWindowRect）。失败返回 (0, 0)。
    pub fn window_origin(hwnd: u64) -> (i32, i32) {
        let hwnd = HWND(hwnd as *mut core::ffi::c_void);
        let mut rect = windows::Win32::Foundation::RECT::default();
        unsafe {
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return (0, 0);
            }
        }
        (rect.left, rect.top)
    }

    /// 递归收集指定元素的直接子级（TreeScope_Children），深度受限、节点数截断。
    /// element_id 形如 "0"、"0.1"、"0.1.2"（树路径索引）。
    fn collect_children(
        automation: &IUIAutomation,
        element: &IUIAutomationElement,
        depth: usize,
        max_depth: usize,
        max_nodes: usize,
        parent_id: &str,
    ) -> AppResult<Vec<UiElement>> {
        if depth >= max_depth {
            return Ok(Vec::new());
        }
        let condition = unsafe { automation.CreateTrueCondition() }
            .map_err(|e| AppError::Storage(format!("CreateTrueCondition 失败: {e}")))?;
        let array = unsafe { element.FindAll(TreeScope_Children, &condition) }
            .map_err(|e| AppError::Storage(format!("FindAll 失败: {e}")))?;
        let length = unsafe { array.Length() }.unwrap_or(0);

        // 全局节点计数：用 Cell 跨递归共享
        NODE_COUNT.with(|c| {
            let mut cur = c.get();
            let mut out = Vec::new();
            for i in 0..length {
                if cur >= max_nodes {
                    break;
                }
                cur += 1;
                c.set(cur);
                let child = unsafe { array.GetElement(i) }
                    .map_err(|e| AppError::Storage(format!("GetElement({i}) 失败: {e}")))?;
                let element_id = if parent_id == "root" {
                    format!("{i}")
                } else {
                    format!("{parent_id}.{i}")
                };
                let mut node = to_ui_element(&child, &element_id)?;
                // 递归子级（深度+1）
                node.children = collect_children(
                    automation,
                    &child,
                    depth + 1,
                    max_depth,
                    max_nodes,
                    &element_id,
                )?;
                // 文本只取一次：叶子节点各取各的；容器型（Document/Edit/Text）也取一次。
                // 🔴 不能让每个祖先都取 —— Chromium 的 Document 元素会返回**整页正文**，
                //    祖先逐个取 = 同一份全文取 N 遍（慢且重复）。
                if node.children.is_empty() || is_text_bearing_role(&node.role) {
                    node.text = super::windows_only::element_text(&child);
                }
                out.push(node);
            }
            Ok(out)
        })
    }

    /// 单元素转 UiElement（读取 name/role/rect/enabled/offscreen/automation_id）。
    fn to_ui_element(element: &IUIAutomationElement, element_id: &str) -> AppResult<UiElement> {
        let name = unsafe { element.CurrentName() }
            .map(|b: BSTR| b.to_string())
            .unwrap_or_default();
        let control_type = unsafe { element.CurrentControlType() }
            .map(|t| t.0)
            .unwrap_or(0);
        let rect = unsafe { element.CurrentBoundingRectangle() }.unwrap_or_default();
        let enabled = unsafe { element.CurrentIsEnabled() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let offscreen = unsafe { element.CurrentIsOffscreen() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let automation_id = unsafe { element.CurrentAutomationId() }
            .map(|b: BSTR| b.to_string())
            .unwrap_or_default();

        let role = control_type_name(control_type).to_owned();
        let x = rect.left;
        let y = rect.top;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        Ok(UiElement {
            element_id: element_id.to_owned(),
            name,
            role,
            control_type,
            x,
            y,
            width,
            height,
            enabled,
            offscreen,
            automation_id,
            text: String::new(),
            children: Vec::new(),
        })
    }

    // ─── 直调（Invoke / SetValue）────────────────────────────────

    /// 把 `element_id`（树路径索引，如 `0.1.2`）还原成**活的** UIA 元素。
    ///
    /// 路径遍历与 [`collect_children`] 的编号方式严格对称：每一段都是"父元素
    /// `FindAll(TreeScope_Children, trueCondition)` 结果里的下标"。
    /// 两者不对称的话，`element_click` 会点到隔壁控件 —— 所以改任一边都必须同步另一边。
    ///
    /// 🔴 **写界面前必须过自身防护闸**：Invoke / SetValue 是"动"不是"看"，
    /// 对宿主自己的窗口做等于让被测流程把宿主界面点坏（Invoke 常常就是"点关闭"）。
    pub fn resolve_live_element(element_id: &str) -> AppResult<IUIAutomationElement> {
        if element_id.trim().is_empty() {
            return Err(AppError::Storage("element_id 为空".to_owned()));
        }
        ensure_com_initialized()?;
        let hwnd = super::snapshot_hwnd()?;
        crate::computeruse::self_guard::guard_window(hwnd, "操作界面元素")?;
        let automation: IUIAutomation =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL) }
                .map_err(|e| AppError::Storage(format!("UIAutomation 创建失败: {e}")))?;
        let root: IUIAutomationElement =
            unsafe { automation.ElementFromHandle(HWND(hwnd as *mut core::ffi::c_void)) }.map_err(
                |e| {
                    AppError::Storage(format!(
                        "ElementFromHandle 失败（hwnd={hwnd:#x}，窗口可能已关闭或不在当前桌面）: {e}"
                    ))
                },
            )?;

        let mut cur = root;
        for seg in element_id.split('.') {
            let idx: i32 = seg.parse().map_err(|_| {
                AppError::Storage(format!("element_id `{element_id}` 的片段 `{seg}` 不是数字"))
            })?;
            let condition = unsafe { automation.CreateTrueCondition() }
                .map_err(|e| AppError::Storage(format!("CreateTrueCondition 失败: {e}")))?;
            let array = unsafe { cur.FindAll(TreeScope_Children, &condition) }
                .map_err(|e| AppError::Storage(format!("FindAll 失败: {e}")))?;
            let len = unsafe { array.Length() }.unwrap_or(0);
            if idx < 0 || idx >= len {
                return Err(AppError::Storage(format!(
                    "元素 {element_id} 的第 {idx} 段越界（父级只有 {len} 个子元素）—— \
                     界面可能已变化，请重新 ui_tree 取最新 element_id"
                )));
            }
            cur = unsafe { array.GetElement(idx) }
                .map_err(|e| AppError::Storage(format!("GetElement({idx}) 失败: {e}")))?;
        }
        Ok(cur)
    }

    /// 直调触发：`InvokePattern` → `LegacyIAccessible::DoDefaultAction`。
    pub fn invoke_element_raw(element_id: &str) -> AppResult<()> {
        use windows::Win32::UI::Accessibility::{
            IUIAutomationInvokePattern, IUIAutomationLegacyIAccessiblePattern, UIA_InvokePatternId,
            UIA_LegacyIAccessiblePatternId,
        };

        let el = resolve_live_element(element_id)?;

        if let Ok(p) =
            unsafe { el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
        {
            return unsafe { p.Invoke() }.map_err(|e| {
                AppError::Storage(format!(
                    "InvokePattern::Invoke 失败（元素 {element_id}）: {e}"
                ))
            });
        }

        if let Ok(p) = unsafe {
            el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(
                UIA_LegacyIAccessiblePatternId,
            )
        } {
            return unsafe { p.DoDefaultAction() }.map_err(|e| {
                AppError::Storage(format!(
                    "LegacyIAccessible::DoDefaultAction 失败（元素 {element_id}）: {e}"
                ))
            });
        }

        Err(AppError::Storage(format!(
            "{} 元素 {element_id} 的控件既不支持 InvokePattern 也不支持 \
             LegacyIAccessible，无法直调（自绘控件常见）。\
             下一步：① 若这是 WebView 页面里的元素，改用 ui_tree 给的 `cdp:<n>` 元素；\
             ② 若必须按坐标点，只能退回可见流程（该窗口在隐藏桌面上时坐标点击会被拒）。",
            super::NO_UIA_PATTERN_MARKER
        )))
    }

    /// 直调写值：`ValuePattern::SetValue`。
    pub fn set_value_element_raw(element_id: &str, value: &str) -> AppResult<()> {
        use windows::Win32::UI::Accessibility::{IUIAutomationValuePattern, UIA_ValuePatternId};

        let el = resolve_live_element(element_id)?;
        let p: IUIAutomationValuePattern =
            unsafe { el.GetCurrentPatternAs(UIA_ValuePatternId) }.map_err(|_| {
                AppError::Storage(format!(
                    "{} 元素 {element_id} 的控件不支持 ValuePattern，无法直调写值。\
                     下一步：改用 ui_tree 的 `cdp:<n>` 元素，或退回可见流程。",
                    super::NO_UIA_PATTERN_MARKER
                ))
            })?;

        let read_only = unsafe { p.CurrentIsReadOnly() }
            .map(|b| b.as_bool())
            .unwrap_or(false);
        if read_only {
            return Err(AppError::Storage(format!(
                "元素 {element_id} 标记为只读，SetValue 会被 provider 拒绝"
            )));
        }

        unsafe { p.SetValue(&BSTR::from(value)) }.map_err(|e| {
            AppError::Storage(format!(
                "ValuePattern::SetValue 失败（元素 {element_id}）: {e}。\
                 部分 provider 要求元素先获得键盘焦点才接受写值"
            ))
        })
    }

    thread_local! {
        /// 跨递归共享的节点计数（collect_children 全局截断）
        static NODE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
}
