//! 自身防护（禁忌）：禁止 computeruse 对宿主自身及其子进程做**危险行为**。
//!
//! 参数来源（宿主拉起 sidecar 时注入，R1 参数驱动）：
//! - `COMPUTERUSE_DENY_PIDS`：逗号分隔 PID 名单（形如 `113,2411,3222,3345`）；
//! - `COMPUTERUSE_DENY_PROCESS`：逗号分隔进程名名单（`.exe` 可省略，大小写不敏感）；
//! - `COMPUTERUSE_DENY_SELF`：`0`/`false` 关闭本防护（默认启用）；
//! - `COMPUTERUSE_DENY_MODE`：`control`（默认）只拦危险行为；`all` 连全屏读取也拦。
//!
//! ## 口径（2026-11-14 修订）：**只读观测放行，危险行为拒绝**
//!
//! | 类别 | 动作 | 对受保护 pid 的判定 |
//! |---|---|---|
//! | 终止类 | 关窗口 / 杀进程 | ❌ 拒绝 |
//! | 注入类 | 点击 / 打字 / 按键 / 拖拽 / 滚轮 / 移动鼠标 | ❌ 拒绝 |
//! | 窗口操控类 | 激活 / 移动 / 改尺寸 / 最小化 / 最大化 / 恢复 / 置顶 | ❌ 拒绝 |
//! | 界面写 | 元素 Invoke / SetValue | ❌ 拒绝 |
//! | **只读观测** | 列窗口 / 找窗口 / 截图 / UI 树 / 元素定位 / OCR / 断言 | ✅ **放行** |
//!
//! 🔴 修订原因：先前把「查看 / 列表 / 识别」也一并拦掉 ⇒ 模型连宿主有哪些窗口都看不见，
//!    只能反复换关键字重试；而且「看得见」和「动得着」混成一条闸，闸的名不符实。
//!    **护栏该拦的是"会出事"的动作，不是"看得见"。**
//!
//! 收口原则：拦截点落在**底层公共函数**（输入路由 / 窗口操作 / 进程终止 / UIA 直调），
//! 因此 automation、assert、uia、element 等所有上层路径都被覆盖，无绕过面。
//! 本进程自身 PID 与 exe 名会自动并入名单（sidecar 场景下即侧车自身）。
//!
//! ## 与 [`super::parent_guard`] 的关系：**并集，不替代**
//!
//! - `parent_guard` 管**终止类**（杀进程 / 关窗口）：自身、父进程、WebView2 全家；
//! - `self_guard` 管**危险行为**（关窗口 / 杀进程 / 输入注入 / 改窗口 / 界面写）：
//!   宿主注入的 PID 名单（自身 + 子进程）里的任何一个都不许被这样操作。
//!
//! 两个闸的失败文案共用同一个稳定标记 [`super::parent_guard::PROTECTED_MARKER`]，
//! 便于宿主侧只认一个标记就判定"这条路被禁止了"。

use std::collections::HashSet;
use std::sync::LazyLock;

use crate::common::{AppError, AppResult};

use super::parent_guard::PROTECTED_MARKER;

/// 注入型禁止 PID 环境变量（逗号分隔）。
pub const DENY_PIDS_ENV: &str = "COMPUTERUSE_DENY_PIDS";
/// 注入型禁止进程名环境变量（逗号分隔）。
pub const DENY_PROCESS_ENV: &str = "COMPUTERUSE_DENY_PROCESS";
/// 开关环境变量（`0`/`false` 关闭）。
pub const ENABLED_ENV: &str = "COMPUTERUSE_DENY_SELF";
/// 模式环境变量（`control` 默认 / `all`）。
pub const MODE_ENV: &str = "COMPUTERUSE_DENY_MODE";

/// 防护模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardMode {
    /// 仅拦操控（输入 / 窗口操作 / 窗口级读取）——默认。
    Control,
    /// 连全屏截图与 OCR 读取也拦。
    All,
}

/// 禁止名单：PID 集合 + 进程名集合。
#[derive(Debug, Default, Clone)]
pub struct DenySet {
    pids: HashSet<u32>,
    names: HashSet<String>,
}

impl DenySet {
    /// 从环境变量装载，并把本进程自身 PID / exe 名并入（幂等）。
    pub fn from_env() -> Self {
        let mut pids: HashSet<u32> = HashSet::new();
        for pid in Self::parse_pids(&env_raw(DENY_PIDS_ENV)) {
            pids.insert(pid);
        }
        // 自动并入本进程自身：sidecar 场景下即侧车自身（宿主名单是拉起前写的，抓不到自己）。
        pids.insert(std::process::id());

        let mut names: HashSet<String> = HashSet::new();
        for name in Self::parse_names(&env_raw(DENY_PROCESS_ENV)) {
            names.insert(name);
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(name) = exe.file_name().and_then(|name| name.to_str()) {
                names.insert(normalize_name(name));
            }
        }
        Self { pids, names }
    }

    /// 解析逗号分隔的 PID 名单（容忍空白；非数字与 0 一律忽略）。
    pub fn parse_pids(raw: &str) -> Vec<u32> {
        raw.split(',')
            .filter_map(|item| item.trim().parse::<u32>().ok())
            .filter(|pid| *pid != 0)
            .collect()
    }

    /// 解析逗号分隔的进程名名单（去 `.exe`、去空白、小写；空项忽略）。
    pub fn parse_names(raw: &str) -> Vec<String> {
        raw.split(',')
            .map(normalize_name)
            .filter(|name| !name.is_empty())
            .collect()
    }

    /// PID 是否在名单内。
    pub fn contains_pid(&self, pid: u32) -> bool {
        pid != 0 && self.pids.contains(&pid)
    }

    /// 进程名是否在名单内（大小写不敏感、`.exe` 可省略）。
    pub fn contains_name(&self, name: &str) -> bool {
        let key = normalize_name(name);
        !key.is_empty() && self.names.contains(&key)
    }
}

/// 进程名归一化（去 `.exe`、去空白、小写）。
///
/// ⚠️ 顺序要紧：**先小写再剥后缀**。反过来（先 `trim_end_matches(".exe")` 再小写）
/// 会让 `MSEDGEWEBVIEW2.EXE` 剥不掉后缀 —— 名单里写大写 `.EXE` 的进程就永远拦不住。
fn normalize_name(raw: &str) -> String {
    raw.trim()
        .to_lowercase()
        .trim_end_matches(".exe")
        .trim()
        .to_owned()
}

/// 读环境变量的原始值（未设置返回空串）。
fn env_raw(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

/// 全局禁止名单：首次访问时装载环境变量（此后不再重读 —— env 由宿主在拉起前写死）。
static DENY: LazyLock<DenySet> = LazyLock::new(DenySet::from_env);

/// 防护是否启用（`COMPUTERUSE_DENY_SELF=0|false` 可关闭）。
pub fn enabled() -> bool {
    enabled_from(std::env::var(ENABLED_ENV).ok().as_deref())
}

/// 防护是否启用的纯判据（`raw` 为 env 原值）。
pub(crate) fn enabled_from(raw: Option<&str>) -> bool {
    !matches!(raw, Some("0") | Some("false"))
}

/// 当前防护模式。
pub fn mode() -> GuardMode {
    mode_from(std::env::var(MODE_ENV).ok().as_deref())
}

/// 防护模式的纯判据（`raw` 为 env 原值）。
pub(crate) fn mode_from(raw: Option<&str>) -> GuardMode {
    match raw {
        Some("all") => GuardMode::All,
        _ => GuardMode::Control,
    }
}

/// 判定 PID 是否在禁止名单中。
pub fn is_denied_pid(pid: u32) -> bool {
    if !enabled() || pid == 0 {
        return false;
    }
    DENY.contains_pid(pid)
}

/// 判定进程名是否在禁止名单中（`.exe` 可省略，大小写不敏感）。
pub fn is_denied_process_name(name: &str) -> bool {
    if !enabled() {
        return false;
    }
    DENY.contains_name(name)
}

/// 判定「进程 id + 进程名」是否属于禁止名单。
///
/// 🔴 收「标量」而不是 `WindowInfo`：否则 `self_guard` 要反向依赖 `window_manager`
/// 的类型，而 `window_manager` 又要用这里的谓词给窗口打 `protected` 标记 ⇒ 循环依赖。
pub fn is_denied_window_parts(pid: u32, name: &str) -> bool {
    is_denied_pid(pid) || is_denied_process_name(name)
}

/// 判定窗口句柄是否属于禁止名单（按窗口所属进程 PID）。
pub fn is_denied_window(hwnd: u64) -> bool {
    if !enabled() || hwnd == 0 {
        return false;
    }
    let pid = super::parent_guard::window_owner_pid(hwnd);
    is_denied_pid(pid)
}

/// 判定屏幕坐标所在窗口是否属于禁止名单。
pub fn is_denied_point(x: i32, y: i32) -> bool {
    if !enabled() {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        is_denied_window(win::hwnd_at_point(x, y))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (x, y);
        false
    }
}

/// 判定当前前台窗口是否属于禁止名单（键盘输入会落到前台窗口）。
pub fn is_denied_foreground() -> bool {
    if !enabled() {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        is_denied_window(win::foreground_hwnd())
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// 统一的拒绝文案（带稳定标记 + 为什么不许 + 怎么办）。
fn deny_text(what: &str, detail: String) -> String {
    format!(
        "{PROTECTED_MARKER} 拒绝{what}：{detail}。\
         该进程在宿主的保护名单里（宿主自己及其子进程），对它做**危险操作**\
         （关闭 / 杀进程 / 输入注入 / 改窗口 / 写界面）一律拒绝。\
         查看与识别不受限 —— 你仍然可以列窗口、找窗口、截图、取 UI 树。\
         请换一个目标窗口。"
    )
}

/// 构造统一的拒绝错误。
fn deny_error(what: &str, detail: String) -> AppError {
    AppError::Storage(deny_text(what, detail))
}

/// 终止类动作用的拒绝文案（与 [`super::parent_guard::refusal_text`] 同形）。
pub fn refusal_text(target_pid: u32, action: &str) -> String {
    deny_text(action, format!("进程 pid={target_pid} 属于受保护进程"))
}

/// 守卫：窗口句柄属于禁止名单时返回明确错误。
pub fn guard_window(hwnd: u64, what: &str) -> AppResult<()> {
    if is_denied_window(hwnd) {
        let pid = super::parent_guard::window_owner_pid(hwnd);
        return Err(deny_error(
            what,
            format!("窗口 hwnd={hwnd} 属于受保护进程（pid={pid}）"),
        ));
    }
    Ok(())
}

/// 守卫：屏幕坐标落在被禁窗口上时返回明确错误。
pub fn guard_point(x: i32, y: i32, what: &str) -> AppResult<()> {
    if is_denied_point(x, y) {
        return Err(deny_error(
            what,
            format!("目标坐标 ({x},{y}) 落在受保护进程的窗口上"),
        ));
    }
    Ok(())
}

/// 守卫：当前前台窗口属于禁止名单时返回明确错误（键盘输入用）。
pub fn guard_foreground(what: &str) -> AppResult<()> {
    if is_denied_foreground() {
        return Err(deny_error(
            what,
            "当前前台窗口属于受保护进程".to_owned(),
        ));
    }
    Ok(())
}

/// 守卫：全屏级读取（截图 / OCR）——仅 `mode=all` 时拦截。
pub fn guard_full_screen(what: &str) -> AppResult<()> {
    if mode() == GuardMode::All {
        return Err(deny_error(
            what,
            "当前为 all 模式：禁止对自身屏幕做读取".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
mod win {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, WindowFromPoint,
    };

    /// 取当前前台窗口句柄（无效返回 0）。
    pub fn foreground_hwnd() -> u64 {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_invalid() {
            0
        } else {
            hwnd.0 as usize as u64
        }
    }

    /// 取屏幕坐标所在窗口句柄（无窗口返回 0）。
    pub fn hwnd_at_point(x: i32, y: i32) -> u64 {
        let hwnd = unsafe { WindowFromPoint(POINT { x, y }) };
        if hwnd.is_invalid() {
            0
        } else {
            hwnd.0 as usize as u64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 环境变量名是对外契约：宿主按名字写入，改名而不改另一边 ⇒ 防护静默失效。
    #[test]
    fn env_names_are_stable() {
        assert_eq!(DENY_PIDS_ENV, "COMPUTERUSE_DENY_PIDS");
        assert_eq!(DENY_PROCESS_ENV, "COMPUTERUSE_DENY_PROCESS");
        assert_eq!(ENABLED_ENV, "COMPUTERUSE_DENY_SELF");
        assert_eq!(MODE_ENV, "COMPUTERUSE_DENY_MODE");
    }

    /// 宿主给的名单形态就是「逗号分隔的 pid 串」，解析必须原样吃下。
    #[test]
    fn pid_list_parses_the_host_format() {
        assert_eq!(DenySet::parse_pids("113,2411,3222,3345"), vec![
            113, 2411, 3222, 3345
        ]);
        assert_eq!(DenySet::parse_pids(" 113 , 2411 "), vec![113, 2411]);
        assert_eq!(DenySet::parse_pids("113,,2411,"), vec![113, 2411]);
    }

    /// 脏数据必须被忽略而不是 panic 或整条失效。
    #[test]
    fn pid_list_ignores_garbage_and_zero() {
        assert_eq!(DenySet::parse_pids("113,abc,,0,-5"), vec![113]);
        assert_eq!(DenySet::parse_pids(""), Vec::<u32>::new());
    }

    /// 进程名归一化：`.exe` 可省略、大小写不敏感。
    #[test]
    fn process_names_normalize() {
        assert_eq!(DenySet::parse_names("memochat.exe,Chrome"), vec![
            "memochat".to_owned(),
            "chrome".to_owned()
        ]);
        assert_eq!(DenySet::parse_names("  MSEDGEWEBVIEW2.EXE "), vec![
            "msedgewebview2".to_owned()
        ]);
    }

    /// 名单命中判定：pid 精确匹配，0 不算任何人。
    #[test]
    fn deny_set_membership() {
        let mut set = DenySet::default();
        set.pids.insert(113);
        set.names.insert("memochat".to_owned());
        assert!(set.contains_pid(113));
        assert!(!set.contains_pid(114));
        assert!(!set.contains_pid(0));
        assert!(set.contains_name("memochat.exe"));
        assert!(set.contains_name("MemoChat"));
        assert!(!set.contains_name("chrome.exe"));
    }

    /// 开关：`0` / `false` 关闭，其余（含未设置）都启用。
    #[test]
    fn enabled_flag_semantics() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("1")));
        assert!(!enabled_from(Some("0")));
        assert!(!enabled_from(Some("false")));
    }

    /// 模式：只有 `all` 才进全屏拦截，其余都是 control。
    #[test]
    fn mode_semantics() {
        assert_eq!(mode_from(None), GuardMode::Control);
        assert_eq!(mode_from(Some("control")), GuardMode::Control);
        assert_eq!(mode_from(Some("all")), GuardMode::All);
        assert_eq!(mode_from(Some("whatever")), GuardMode::Control);
    }

    /// 拒绝文案必须带稳定标记 + 带上被判定的目标。
    #[test]
    fn refusal_text_carries_marker() {
        let text = format!("{}", deny_error("关闭窗口", "pid=113".to_owned()));
        assert!(text.contains(PROTECTED_MARKER), "文案：{text}");
        assert!(text.contains("113"), "要带上目标，便于排查：{text}");
    }

    /// 🔴 拦截点必须落在底层公共函数上，否则上层有绕过面。
    ///
    /// 为什么扫源码而不是只写单测：漏接的表现是"某个动作照旧能操控宿主"，
    /// 而这在单测里永远测不到（单测只会调已接线的函数）。
    /// ⚠️ 判据扫的是**具体出口**，不是裸的 Win32 调用 —— 隐藏桌面沙箱自己的窗
    ///（`automation/sandbox_window.rs` 里的 `ShowWindow`）是隔离设施的一部分，
    /// 那扇窗本来就该被藏起来 / 放出来，不在保护范围里。
    #[test]
    fn every_control_surface_goes_through_the_guard() {
        let cases: &[(&str, &str, &str)] = &[
            ("input_control.rs", "route_by_point", "self_guard::is_denied_point"),
            ("input_control.rs", "route_by_foreground", "self_guard::is_denied_foreground"),
            ("window_manager.rs", "activate_window", "self_guard::guard_window"),
            ("window_manager.rs", "move_window", "self_guard::guard_window"),
            ("window_manager.rs", "resize_window", "self_guard::guard_window"),
            ("window_manager.rs", "minimize_window", "self_guard::guard_window"),
            ("window_manager.rs", "maximize_window", "self_guard::guard_window"),
            ("window_manager.rs", "restore_window", "self_guard::guard_window"),
            ("window_manager.rs", "close_window", "self_guard::guard_window"),
            ("window_manager.rs", "set_topmost", "self_guard::guard_window"),
            ("uia.rs", "resolve_live_element", "self_guard::guard_window"),
            ("automation/helpers.rs", "resolve_window_hwnd", "self_guard::guard_window"),
            ("process.rs", "stop", "self_guard::is_denied_pid"),
        ];
        for (file, func, needle) in cases {
            let body = fn_body(file, func);
            assert!(!body.is_empty(), "{file} 里找不到函数 {func}（改名了？）");
            assert!(
                body.contains(needle),
                "{file} 的 {func} 没有接自身防护闸（缺 {needle}）—— \
                 这条路上的宿主保护是缺的。要么接上闸，要么把调用挪到已接线的函数里"
            );
        }
    }

    /// 🔴 反向守卫：**只读观测路径不许接闸**（口径 2026-11-14）。
    ///
    /// 为什么要有反向断言：护栏的价值在于"拦该拦的"，不是"拦得越多越好"。
    /// 把列窗口 / 找窗口 / 截图 / UI 树也拦掉，模型连宿主有哪些窗口都看不见，
    /// 只会换个关键字反复重试 —— 护栏反过来变成了故障源。
    #[test]
    fn readonly_surfaces_must_not_be_guarded() {
        let cases: &[(&str, &str)] = &[
            ("window_manager.rs", "list_windows"),
            ("window_manager.rs", "pick_window"),
            ("screen_capture.rs", "capture_window"),
            ("screen_capture.rs", "capture_for_window"),
            ("uia.rs", "resolve_hwnd"),
            ("assert.rs", "run_desktop_assert"),
        ];
        for (file, func) in cases {
            let body = fn_body(file, func);
            assert!(!body.is_empty(), "{file} 里找不到函数 {func}（改名了？）");
            assert!(
                !body.contains("guard_window"),
                "{file} 的 {func} 是**只读观测**路径，不该接自身防护闸 —— \
                 只读放行、危险行为才拒绝（护栏拦的是会出事的动作，不是看得见）"
            );
        }
    }

    /// 取出源文件里某个**顶层**函数的源码片段（从签名行到行首为 `}` 的那行）。
    ///
    /// file：相对 `src/computeruse/` 的文件名；name：函数名。
    fn fn_body(file: &str, name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("computeruse")
            .join(file);
        let src = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("读不到 {file}：{e}"));
        let mut out = String::new();
        let mut inside = false;
        for line in src.lines() {
            if inside {
                out.push_str(line);
                out.push('\n');
                if line == "}" {
                    break;
                }
                continue;
            }
            // 注释行里的 "fn " 不是定义（文档里常写「参见 fn xxx」），跳过。
            if line.trim_start().starts_with("//") {
                continue;
            }
            let Some(pos) = line.find("fn ") else {
                continue;
            };
            let sig = line[pos + 3..].split('(').next().unwrap_or("").trim();
            if sig == name {
                inside = true;
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }
}
