use super::*;

/// 进程内注册表：所有"当前活着"的隐藏桌面。
///
/// 存在的理由有两个，都不是可选的：
/// 1. **输入守卫要按 hwnd 反查归属**（`input_control` 的闸：目标在隐藏桌面上就拒绝注入）。
/// 2. **应用退出时要一次性清干净**（`close_all`），否则桌面句柄与 GUI 进程都会残留。
static REGISTRY: OnceLock<Mutex<Vec<Arc<HiddenDesktop>>>> = OnceLock::new();

fn registry() -> &'static Mutex<Vec<Arc<HiddenDesktop>>> {
    REGISTRY.get_or_init(|| Mutex::new(Vec::new()))
}

/// 登记一张新桌面。
pub fn register(desktop: Arc<HiddenDesktop>) {
    if let Ok(mut v) = registry().lock() {
        v.retain(|d| d.name() != desktop.name() && !d.is_closed());
        v.push(desktop);
    }
}

/// 按名字取回桌面。
pub fn get(name: &str) -> Option<Arc<HiddenDesktop>> {
    registry()
        .lock()
        .ok()?
        .iter()
        .find(|d| d.name() == name && !d.is_closed())
        .cloned()
}

/// 当前活着的全部桌面。
pub fn all() -> Vec<Arc<HiddenDesktop>> {
    registry()
        .lock()
        .map(|v| v.iter().filter(|d| !d.is_closed()).cloned().collect())
        .unwrap_or_default()
}

/// 隔离是否**正在生效**。
///
/// 这是全仓唯一判据，两个地方必须一致 —— 否则会出现自相矛盾的行为
/// （典型：屏幕截图被拒了、浏览器却照样弹到用户屏幕上）：
/// - [`crate::computeruse::automation`] 的屏幕级截图闸（`guard_screen_level_capture`）
/// - [`crate::computeruse::browser::cdp`] 拉起浏览器的路径（`launch_browser`）
///
/// 语义故意取"或"：只要①等级被显式打开**或**②当前有活着的隐藏桌面，
/// 就说明这次运行里有东西跑到用户看不见的地方去了 ——
/// 此时"把程序放到用户屏幕上"这件事就不可能代表这次测试的目标。
pub fn isolation_in_effect() -> bool {
    IsolationLevel::from_env().forbids_user_visible_actions() || !all().is_empty()
}

/// 按 tag 找一张活着的桌面。
///
/// 同名 tag 最多只应有一张：唯一入口是 [`create_or_reuse`]，它在同一把锁里
/// 完成"查 → 建 → 登记"，不做"先查后建"的两段式。
pub fn find_by_tag(tag: &str) -> Option<Arc<HiddenDesktop>> {
    all().into_iter().find(|d| d.tag() == tag)
}

/// 取一张 tag 匹配的桌面，没有就新建并登记。
///
/// 为什么复用而不是每次新建：桌面句柄是**按会话限量**的资源（句柄泄漏会累积到
/// 上限，见方案 §8.3），而"同一个用例反复拉起浏览器 / 反复启动被测程序"是常态。
/// 每次新建意味着模型必须记得每次都 `isolation_close`，忘一次就漏一张。
///
/// 🔴 锁粒度：整个"查 + 建 + 登记"在一次 `lock()` 里完成。
/// 拆成 `find_by_tag` 再 `create` 再 `register` 会有竞态 ——
/// 两个线程同时进来会各建一张 `{tag}-{pid}` 同名桌面，第二次 `CreateDesktopW`
/// 直接失败（名字已存在），表现为"偶发启动不了"。
pub fn create_or_reuse(tag: &str) -> AppResult<Arc<HiddenDesktop>> {
    let mut guard = registry()
        .lock()
        .map_err(|e| AppError::Storage(format!("[isolation_unavailable] 桌面注册表锁失败: {e}")))?;
    if let Some(existing) = guard.iter().find(|d| d.tag() == tag && !d.is_closed()) {
        return Ok(existing.clone());
    }
    let desktop = Arc::new(HiddenDesktop::create(tag)?);
    guard.push(desktop.clone());
    Ok(desktop)
}

/// 关闭并移除指定桌面；返回是否命中。
pub fn close_desktop(name: &str) -> bool {
    let hit = registry()
        .lock()
        .ok()
        .and_then(|mut v| {
            let pos = v.iter().position(|d| d.name() == name)?;
            Some(v.remove(pos))
        });
    match hit {
        Some(d) => {
            d.close();
            true
        }
        None => false,
    }
}

/// 关闭所有桌面（应用退出 / sidecar 退出时调用）。
pub fn close_all() {
    let list = registry()
        .lock()
        .map(|mut v| std::mem::take(&mut *v))
        .unwrap_or_default();
    for d in list {
        d.close();
    }
}

/// 某个 hwnd 是否落在**任意**隐藏桌面上。
///
/// 输入守卫的判据就是它：`true` → 禁止注入式输入（[`crate::computeruse::input_control`]）。
pub fn owner_of(hwnd: isize) -> Option<Arc<HiddenDesktop>> {
    all().into_iter().find(|d| d.owns(hwnd))
}

/// 坐标是否落在某个隐藏桌面窗口的矩形内。
///
/// 鼠标类注入按绝对坐标工作，所以判据是几何包含而不是"当前前台是谁"。
pub fn point_hits_isolated_window(x: i32, y: i32) -> bool {
    all()
        .iter()
        .filter_map(|d| d.windows().ok())
        .flatten()
        .any(|w| w.visible && w.contains_point(x, y))
}

/// 当前前台窗口是否在隐藏桌面上（键盘类注入的判据）。
#[cfg(target_os = "windows")]
pub fn foreground_is_isolated() -> bool {
    let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    owner_of(hwnd.0 as isize).is_some()
}

#[cfg(not(target_os = "windows"))]
pub fn foreground_is_isolated() -> bool {
    false
}

/// 当前光标位置（`mouse_scroll` 没有坐标入参，只能取光标）。
#[cfg(target_os = "windows")]
pub fn cursor_pos() -> (i32, i32) {
    let mut p = windows::Win32::Foundation::POINT::default();
    let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) };
    (p.x, p.y)
}

#[cfg(not(target_os = "windows"))]
pub fn cursor_pos() -> (i32, i32) {
    (0, 0)
}
