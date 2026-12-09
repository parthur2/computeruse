//! 父进程：①守护线程（父进程一消失就清理隐藏桌面并退出）②保护闸（任何终止类
//! 操作都不许打到父进程及其 WebView2 进程上）。
//!
//! # 一、守护线程
//!
//! **正常路径已经够用，不需要这里兜底**：app 退出（包括被 `taskkill /F` 强杀）时
//! 会销毁它持有的 stdin 写端，sidecar 在 `main` 的读循环里拿到 EOF，
//! 走 [`hidden_desktop::close_all`] 再退出。实测 `printf ... | cu`
//! 就能看到这条路径生效（stderr 会打 `sidecar exited`）。
//!
//! 这条路径的漏洞是**主循环一旦卡住就不成立**：`main` 是单线程的，
//! 正卡在一次桌面操作（长 `wait`、慢 OCR、某个挂住的 GUI 调用）里时**不会去读 stdin**，
//! EOF 要等它回来才被发现；真的卡死就永远等不到。
//!
//! 后果不是"多一个空闲进程"那么轻 —— 隐藏桌面上那些被测程序（Chrome 等）
//! 是 `CreateProcessW` 起的，没有任何窗口提示用户去关，会在任务管理器里静默堆积。
//! 守护线程不参与主循环，父进程一消失就醒来做清理，把这条路径补上。
//!
//! ## 为什么不用 Job Object
//!
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 是**强杀**语义：它能保证 sidecar 进程不残留，
//! 但**不给清理机会** —— 隐藏桌面上的被测程序照样留着，正是要消灭的那个形态。
//! 而且 Windows 11 记事本这类"存根 + AppModel broker"的程序根本不在 job 里
//! （真身与存根无父子关系），`reap_targets` 那套按桌面枚举的判据才是够得着它们的。
//! 所以这里选"能被唤醒的守护线程"，而不是内核级强杀。
//!
//! ## 为什么 ppid 由环境变量传
//!
//! Windows 没有"取父进程 pid"的直给 API（要 `Toolhelp32Snapshot` 反向查表）。
//! 父进程本来就知道自己是谁，启动时顺手写进 env 既简单又无歧义。
//! 未设置该变量时本模块的守护线程**完全静默**（保持既有行为）—— sidecar 是共享
//! 可执行文件，其它宿主（如 LLMFlow）不传也不受影响。
//!
//! # 二、保护闸（[`is_protected_pid`]）
//!
//! ## 为什么必须有
//!
//! computeruse 的终止类动作共三处，全部吃**外部输入**（模型给的 hwnd / 桌面枚举出来的 pid）：
//! 1. `l_proc_stop` → `taskkill`（[`super::process::stop`]）；
//! 2. 隐藏桌面收尾 → `taskkill /T /F`（[`super::hidden_desktop`]）；
//! 3. `close_window` → `WM_CLOSE`（[`super::window_manager::close_window`]）。
//!
//! 而宿主与被测程序的**窗口标题经常是互换的**：本仓 MemoChat 自己的 Tauri title 是
//! `AI Editor`，被测的 memowgpu 反而叫 `MemoChat`。于是"找错窗口"是常态而非意外 ——
//! 一次 `close_window` 打到自己窗口上，宿主就「莫名其妙关掉了」，而且日志里没有任何错误
//! （那是正常退出）。
//!
//! ⚠️ 2026-09-29 起宿主二进制由 `app.exe` 更名为 `memochat.exe`（`src-tauri/Cargo.toml`
//! 的 `[package] name`），与 memowgpu 的 `app.exe` 不再撞名。这是**副产品，不是判据**：
//! 下面保护集合里三条没有一条依赖宿主叫什么名字 —— 值得依赖的只有 pid。
//! 靠 prompt 里叮嘱"别关自己"防不住：那不是判据，是祈祷。
//!
//! ## 判据（受保护集合 = 三个条件的并集）
//!
//! 1. sidecar 自己 —— 自杀同样不该发生；
//! 2. [`PARENT_PID_ENV`] 指的**父进程本体**（pid 相等，不需要任何名字查询）；
//! 3. 映像名恰为 `msedgewebview2.exe` 的进程。父进程的 WebView2 管理器与它下面的
//!    renderer / gpu-process / utility 子进程**全是这个名字**（2026-09-29 实测：
//!    `D:\tools\memo\app.exe` 42528 → 9668 `--embedded-browser-webview=1` 及其 7 个子进程），
//!    杀掉其中任何一个都等于把宿主的界面打死。
//!
//! ## 为什么第 3 条按"映像名"而不是按"父进程的后代"
//!
//! 血缘判据会**误伤正常流程**：被测程序是 sidecar 亲自 `CreateProcessW` 起的，
//! 血缘上正是宿主的后代（app.exe → sidecar → 被测程序），按血缘保护就再也关不掉
//! 被测程序的窗口了。名字判据不会：外置浏览器（`browser_*` 族）是
//! `chrome.exe` / `msedge.exe`，隐藏桌面上的被测程序是它自己的名字，都不受影响。
//!
//! ## 失败方向
//!
//! 取不到映像名（对方是提权进程时 `OpenProcess` 会失败）⇒ 按"不匹配"处理，
//! 即这一条**宁可漏保护也不误报**（与 `reap_targets` 的既有口径一致）。
//! 第 2 条不受影响：pid 相等不需要名字，宿主本体在任何情况下都拦得住。
//! 残留缺口见 `doc/computeruse-parent-protection-2026-09-29.md`。

use crate::common::{AppError, AppResult};

/// 父进程 pid 的环境变量名。
///
/// 刻意用中性的 `COMPUTERUSE_` 前缀而不是 `MEMOCHAT_`：本 sidecar 是被多个宿主
/// 共用的可执行文件（仓库里 `llmflow` 也启动同名程序）。
pub const PARENT_PID_ENV: &str = "COMPUTERUSE_PARENT_PID";

/// 拒绝终止受保护进程时的**稳定失败标记**。
///
/// 用途有两个，都不能省：模型据此知道"不是参数写错了，是这条路被禁止"，
/// 从而换方法而不是原样重试；宿主侧 `DESKTOP_FAIL_MARKERS` 有它的镜像，
/// 由跨 crate 守卫逐字比对 —— 改名而不改另一边 ⇒ 测试红。
pub const PROTECTED_MARKER: &str = "[protected_process]";

/// 受保护的映像名：WebView2 的管理器与它的 renderer / gpu / utility 子进程全用它。
const WEBVIEW2_IMAGE: &str = "msedgewebview2.exe";

// ─── 一、守护线程 ────────────────────────────────────────────────

/// 若父进程设置了 [`PARENT_PID_ENV`]，起一个守护线程等它退出。
///
/// 非 Windows 平台直接返回：本模块的清理目标是 Win32 桌面对象。
pub fn spawn() {
    #[cfg(target_os = "windows")]
    {
        let Some(ppid) = parent_pid() else {
            return;
        };
        let spawned = std::thread::Builder::new()
            .name("parent-guard".to_owned())
            .spawn(move || wait_for_parent_exit(ppid));
        if let Err(err) = spawned {
            // 守护起不来不致命：正常路径（stdin EOF）仍然覆盖绝大多数退出场景
            eprintln!("[computeruse] 父进程守护线程启动失败（不影响正常退出路径）: {err}");
        }
    }
}

/// 读取并校验 `COMPUTERUSE_PARENT_PID`。
///
/// pid 0 视为未设置：`OpenProcess(0)` 会失败，本来也等不到什么。
///
/// **不缓存**：读 env 是纯内存操作，而缓存会让单测（要构造各种 env 组合）
/// 与将来的"宿主变更父进程"都变成不可能。
pub fn parent_pid() -> Option<u32> {
    std::env::var(PARENT_PID_ENV)
        .ok()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .filter(|pid| *pid != 0)
}

#[cfg(target_os = "windows")]
fn wait_for_parent_exit(ppid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };

    // 只申请 SYNCHRONIZE：本模块要的是"能不能等它"，不是"能不能查它/改它"。
    // 权限要得越小，越不容易因为对方是提权进程而失败。
    //
    // `OpenProcess` 失败只可能是"父进程已经没了"或"权限不足"，两种都应当
    // **放弃守护而不是立刻清理** —— 否则一次权限问题就变成 sidecar 自杀。
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, ppid) }) else {
        return;
    };

    // 句柄一旦拿到，语义就是确定的：父进程结束 → 内核 signal → 这里返回。
    // 不存在"误判父已退出"的可能（对比轮询 `GetExitCodeProcess`：
    // 查询失败既可能是父已消失、也可能是权限不足，两者必须靠额外逻辑消歧）。
    let _ = unsafe { WaitForSingleObject(handle, INFINITE) };
    let _ = unsafe { CloseHandle(handle) };

    eprintln!(
        "[computeruse] 父进程 {ppid} 已退出，清理隐藏桌面后结束 sidecar（主循环可能已卡住）"
    );
    // 顺序与 main 收尾一致：先收拾隐藏桌面上的被测程序，再退出。
    super::hidden_desktop::close_all();
    std::process::exit(0);
}

// ─── 二、保护闸 ──────────────────────────────────────────────────

/// 目标 pid 是否属于「绝不能终止」集合（判据见模块头 §二）。
///
/// 三处终止点共用这一个判据 —— 不要各自实现一份：分开写必然漂移，
/// 而漂移的后果是"某一条路上宿主还是会被打死"，且没有任何测试会提醒。
pub fn is_protected_pid(target_pid: u32) -> bool {
    let image = image_name_of(target_pid);
    protected(
        std::process::id(),
        parent_pid(),
        target_pid,
        image.as_deref(),
    )
}

/// 受保护判定的**纯核心**：不碰系统，可在任意平台单测（含非 Windows CI）。
///
/// 与 [`is_protected_pid`] 分开不是为了抽象，是为了**举证**：三条件的并集语义
/// 只能靠构造输入来钉住，而真跑一遍系统调用没法覆盖"取不到映像名""宿主没传 env"
/// 这些分支。
pub(crate) fn protected(
    self_pid: u32,
    parent: Option<u32>,
    target_pid: u32,
    target_image: Option<&str>,
) -> bool {
    if target_pid == 0 {
        return false;
    }
    if target_pid == self_pid {
        return true;
    }
    if parent == Some(target_pid) {
        return true;
    }
    target_image.is_some_and(is_webview2_image)
}

/// 映像名是否为 WebView2 家族（**全名精确匹配**，不认前后缀）。
///
/// 必须是等值比较：`contains` 会让 `xmsedgewebview2.exe`、`msedgewebview2.exe.bak`
/// 这类名字也命中（那些是被测程序自己的名字，本就该能关）。
pub(crate) fn is_webview2_image(name: &str) -> bool {
    name.eq_ignore_ascii_case(WEBVIEW2_IMAGE)
}

/// 统一拒绝文案：以 [`PROTECTED_MARKER`] 开头，后接"为什么"和"怎么办"。
pub fn refusal_text(target_pid: u32, action: &str) -> String {
    format!(
        "{PROTECTED_MARKER} 拒绝{action}：pid {target_pid} 是宿主进程本身或其 WebView2 进程\
         （`{WEBVIEW2_IMAGE}`）。动它等于把宿主界面打死，所以这条路上永久禁止。\
         请换一个目标；若确实要结束宿主，由用户手动关。"
    )
}

/// `close_window` 的保护闸：目标窗口属于受保护进程即拒绝。
///
/// 放在这里而不是 `window_manager` 里，是为了让"哪个 hwnd 属于谁"的判定与
/// 保护集合只此一份；`window_manager` 只负责调用。
pub fn guard_window_close(hwnd: u64) -> AppResult<()> {
    let pid = window_owner_pid(hwnd);
    if is_protected_pid(pid) {
        return Err(AppError::Storage(refusal_text(pid, "关闭窗口")));
    }
    Ok(())
}

/// 终止**进程**的保护闸（`process_stop` 的入口闸）。
///
/// 🔴 为什么单独一个入口：终止进程比关窗口更狠 —— 关窗口可以再打开，
///    终止进程会让宿主自己（或它的直接子进程）**当场消失**。
///    ⇒ 判据与 [`guard_window_close`] 同源（[`is_protected_pid`]），
///    但**必须**在**动手的那一层**就拦住，不能只靠调用方自觉。
pub fn guard_process_stop(pid: u32) -> AppResult<()> {
    if is_protected_pid(pid) {
        return Err(AppError::Storage(refusal_text(pid, "终止进程")));
    }
    Ok(())
}

/// 窗口所属进程 pid（取不到返回 0，调用方按"不匹配"处理）。
///
/// `pub(crate)`：本仓有**两个**闸需要它 —— 本模块的终止闸与
/// [`super::self_guard`] 的操控闸。两处各写一份 Win32 调用必然漂移，
/// 而漂移的后果是"某一条路上宿主还是会被打死"，且没有任何测试会提醒。
#[cfg(target_os = "windows")]
pub(crate) fn window_owner_pid(hwnd: u64) -> u32 {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    let mut pid: u32 = 0;
    let h = HWND(hwnd as *mut std::ffi::c_void);
    let _ = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn window_owner_pid(_hwnd: u64) -> u32 {
    0
}

/// 取进程映像名（全路径的最后一段，小写）。
///
/// 唯一入口是 `hidden_desktop::process_image_name`（宿主侧
/// `AGENTS.md` §3.7 的同款要求：不要在第二个地方再实现一遍取名字）。
/// **非 Windows 返回 `None`** —— 本闸在那里只有 pid 级判据，与模块头 §失败方向 一致。
#[cfg(target_os = "windows")]
fn image_name_of(pid: u32) -> Option<String> {
    super::hidden_desktop::process_image_name(pid)
}

#[cfg(not(target_os = "windows"))]
fn image_name_of(_pid: u32) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_pid_env_name_is_stable() {
        // 名字是对外契约：宿主（Tauri 侧 `ComputerUseClient::spawn`）按它写入，
        // 改名而不改另一边 → 守护静默失效，而且没有任何测试会红。
        assert_eq!(PARENT_PID_ENV, "COMPUTERUSE_PARENT_PID");
    }

    #[test]
    fn missing_env_yields_none() {
        // SAFETY: 测试单线程读写自身进程环境；用唯一键避免与其它测试互踩。
        let key = format!("{PARENT_PID_ENV}_TEST_ABSENT");
        unsafe { std::env::remove_var(&key) };
        assert_eq!(std::env::var(&key).ok(), None);
    }

    #[test]
    fn zero_and_garbage_pid_are_ignored() {
        assert_eq!("0".parse::<u32>().ok().filter(|p| *p != 0), None);
        assert_eq!(
            "abc".parse::<u32>().ok().filter(|p| *p != 0),
            None,
            "非数字必须被忽略而不是 panic"
        );
        assert_eq!(" 42 ".trim().parse::<u32>().ok(), Some(42), "要容忍空白");
    }

    // ─── 保护闸的判据 ────────────────────────────────────────────

    /// 自己：自杀同样禁止（`stop_all` 之类将来若被改成"按名字找回自己"就靠这条兜住）。
    #[test]
    fn self_is_protected() {
        assert!(protected(10, Some(20), 10, None));
        assert!(protected(10, None, 10, None), "宿主没传 env 时自己也受保护");
    }

    /// 父进程本体：**pid 相等即可**，不依赖映像名查询（这是最强的一条保证）。
    #[test]
    fn parent_pid_is_protected_without_any_name_lookup() {
        assert!(protected(10, Some(20), 20, None));
        assert!(
            protected(10, Some(20), 20, Some("whatever.exe")),
            "名字看得出别的，也不能让它变成可杀"
        );
    }

    /// WebView2 全家：管理器与 renderer / gpu / utility 同名，任何一个都不能杀。
    #[test]
    fn webview2_family_is_protected_case_insensitively() {
        for name in [
            "msedgewebview2.exe",
            "MSEDGEWEBVIEW2.EXE",
            "MsEdgeWebView2.Exe",
        ] {
            assert!(protected(10, Some(20), 99, Some(name)), "{name} 应受保护");
        }
    }

    /// 精确匹配：被测程序自己的名字（含前缀/后缀的近名）必须仍然可关。
    #[test]
    fn lookalike_names_are_not_protected() {
        for name in [
            "xmsedgewebview2.exe",
            "msedgewebview2.exe.bak",
            "msedgewebview2",
            "msedge.exe",
            "chrome.exe",
            "app.exe",
        ] {
            assert!(
                !protected(10, Some(20), 99, Some(name)),
                "{name} 不是 WebView2 家族，不该被拦（否则正常的调试流程会被挡死）"
            );
        }
    }

    /// pid 0 是"取不到"的哨兵值：拿不到窗口属主时绝不能把整个闸变成"一律拒绝"。
    #[test]
    fn zero_pid_and_unreadable_name_fail_open_for_non_parent() {
        assert!(!protected(10, Some(20), 0, None), "pid 0 不是任何人");
        assert!(
            !protected(10, Some(20), 99, None),
            "取不到映像名 ⇒ 按不匹配处理（漏保护可接受，误杀不可接受）"
        );
    }

    /// 宿主不传 env（共享可执行文件被别的宿主使用）：只剩"自己"一条判据，不得误伤。
    #[test]
    fn absent_parent_env_does_not_protect_anything_else() {
        assert!(!protected(10, None, 20, Some("app.exe")));
        assert!(!protected(10, None, 20, None));
        assert!(
            protected(10, None, 10, None),
            "但自己仍然受保护 —— 与宿主是否传 env 无关"
        );
    }

    /// 拒绝文案必须带标记（`AGENTS.md` §3.7：失败信息以稳定标记开头）。
    #[test]
    fn refusal_text_starts_with_the_marker() {
        let text = refusal_text(1234, "关闭窗口");
        assert!(text.starts_with(PROTECTED_MARKER), "文案：{text}");
        assert!(text.contains("1234"), "要带上被判定的 pid，便于排查：{text}");
    }

    // ─── 结构守卫：每个终止点都必须过闸 ──────────────────────────

    /// 🔴 三处终止点**一个都不能漏接**。
    ///
    /// 为什么用扫源码而不是只写单测：漏接的表现是"某个动作照旧能杀宿主"，
    /// 而这在单测里永远测不到（单测只会调那几个已接线的函数）。
    ///
    /// ⚠️ 判据**扫目录不写死文件名**：写死文件名的话，将来把 `kill_process_trees`
    /// 挪到别的文件就会变成假绿（守卫还在扫旧文件）—— 这类守卫的价值全在"跟着代码走"。
    /// ⚠️ 整行注释不算：`desktop.rs` 的文档里就写着 `taskkill /T` 一词（解释历史缺陷），
    /// 它自己并不发终止调用。
    #[test]
    fn every_termination_site_goes_through_parent_guard() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src")
            .join("computeruse");
        let mut files = Vec::new();
        collect_rs(&root, &mut files);
        assert!(files.len() > 30, "只找到 {} 个源文件，扫目录失效了", files.len());

        // 真能结束进程 / 关窗口的系统调用字面量
        let needles = ["taskkill", "WM_CLOSE", "TerminateProcess("];
        let mut guarded = Vec::new();
        for (path, text) in &files {
            let rel = path.strip_prefix(&root).unwrap_or(path).display().to_string();
            if rel.contains("tests") {
                continue; // 测试文件在注释与断言里复述这些字面量
            }
            let code = strip_line_comments(text);
            if !needles.iter().any(|n| code.contains(n)) {
                continue;
            }
            assert!(
                code.contains("parent_guard"),
                "{rel} 里有终止类系统调用，却没有引用 parent_guard —— \
                 这条路上的宿主保护是缺的。要么接上闸，要么把终止调用挪到已接线的函数里"
            );
            guarded.push(rel);
        }
        assert!(
            guarded.len() >= 3,
            "只认出 {} 个终止点文件（{guarded:?}）—— 判据失效了，守卫会变成永远通过",
            guarded.len()
        );
    }

    /// 去掉 `//` 之后的内容（粗糙但够用：这些文件里没有带 `//` 的字符串字面量）。
    fn strip_line_comments(src: &str) -> String {
        src.lines()
            .map(|l| match l.find("//") {
                Some(i) => &l[..i],
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn collect_rs(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs(&path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    out.push((path, text));
                }
            }
        }
    }
}
