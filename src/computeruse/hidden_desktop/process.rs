use super::*;

// ─── 进程树终止 ──────────────────────────────────────────────────

// ─── 子进程环境块 ────────────────────────────────────────────────

/// 构造子进程环境块 `K=V\0…K=V\0\0`：**父进程环境 ∪ 覆盖项**（后者覆盖前者）。
///
/// ## 为什么不能「只放 envs」
///
/// `CreateProcessW` 的 `lpEnvironment` 非 NULL 时是**完整替换**，不是追加。
/// 老实现把 `envs` 原样拼成环境块传下去，于是 `isolation_launch` 只要带了
/// `envs`，被测程序就**丢掉整个环境** —— 没有 `PATH`、没有 `SystemRoot`、
/// 没有 `USERPROFILE` / `LOCALAPPDATA`。对外承诺的却是「追加/覆盖」
/// （见 `isolation_launch` 的 description），实测症状是程序起得来但处处不对：
/// GUI 拿不到主题、`dirs::data_local_dir()` 返回 `None`、子进程找不到任何命令。
///
/// 返回 `None` 表示「不构造，交给 `CreateProcessW` 继承」—— 覆盖项为空时这才是
/// 最忠实的做法（也省一次全环境拷贝）。
///
/// 取父环境用 `std::env::vars_os()` 而不是 `GetEnvironmentStringsW`：后者会多带
/// `=C:=C:\…` 这类**没有键名**的驱动器条目，那种东西原样搬进新环境块没有意义，
/// 而 `vars_os` 天然只给正规的 `KEY=VALUE`。
#[cfg(target_os = "windows")]
pub(crate) fn child_env_block(overrides: &[(String, String)]) -> Option<Vec<u16>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

    if overrides.is_empty() {
        return None;
    }

    // 环境块里混进 NUL 会**把它截断**，后面的条目全部静默丢失 ——
    // 与其污染整块，不如丢掉那一条。
    let has_nul = |s: &std::ffi::OsStr| s.encode_wide().any(|c| c == 0);

    let mut pairs: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, v)| !k.is_empty() && !has_nul(k) && !has_nul(v))
        .collect();

    for (k, v) in overrides {
        let key = OsString::from(k);
        // 键名大小写不敏感：Windows 上 `Path` 与 `PATH` 是同一个变量，
        // 不做这个匹配就会出现「两个 PATH」，实际生效的是哪一个全看顺序。
        match pairs.iter_mut().find(|(ek, _)| ek.eq_ignore_ascii_case(&key)) {
            Some(slot) => slot.1 = OsString::from(v),
            None => pairs.push((key, OsString::from(v))),
        }
    }

    let mut out: Vec<u16> = Vec::new();
    for (k, v) in &pairs {
        out.extend(k.encode_wide());
        out.push(b'=' as u16);
        out.extend(v.encode_wide());
        out.push(0);
    }
    // 收尾的双 NUL：`K=V\0` 之后还要一个空串表示结束
    out.push(0);
    Some(out)
}

/// 取某个 pid 的可执行文件名（小写）。
///
/// 取不到就返回 `None` —— 取不到是**正常情况**，不是错误：受保护/更高完整性级别
/// 的进程会拒绝 `PROCESS_QUERY_LIMITED_INFORMATION`。调用方必须把 `None` 当
/// "不匹配"处理（宁可漏杀，绝不误杀）。
#[cfg(target_os = "windows")]
pub fn process_image_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    if pid == 0 {
        return None;
    }
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(h);
        r.ok()?;
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let name = full.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
        if name.is_empty() { None } else { Some(name) }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn process_image_name(_pid: u32) -> Option<String> {
    None
}

/// 按 pid 杀掉整棵进程树。
///
/// 用 `taskkill /T /F` 而不是 `TerminateProcess`：被测程序常有子进程（Chromium 的
/// renderer/GPU 进程、Tauri 的 WebView2 宿主），只杀主进程会留下一堆孤儿。
///
/// 🔴 **逐个过父进程保护闸**（`parent_guard::is_protected_pid`）。
/// 本函数是"误杀"最容易发生的一处：输入来自 `reap_targets`（**桌面枚举**出来的 pid），
/// 不是我们自己记账的 pid 清单 —— 枚举判据一旦宽了一格，杀掉的就是宿主的界面进程。
/// 被拒的那些只记 stderr、**不中断整批**：其余目标该收的还要收。
pub(crate) fn kill_process_trees(pids: &[u32]) {
    #[cfg(target_os = "windows")]
    {
        use crate::computeruse::parent_guard;
        for pid in pids {
            if parent_guard::is_protected_pid(*pid) {
                eprintln!(
                    "[computeruse] {}",
                    parent_guard::refusal_text(*pid, "终止进程树")
                );
                continue;
            }
            let _ = std::process::Command::new("taskkill")
                .args(["/pid", &pid.to_string(), "/T", "/F"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pids;
    }
}

/// 从 raw 句柄枚举某张桌面的顶层窗口。
#[cfg(target_os = "windows")]
pub(crate) fn enum_desktop_windows_raw(handle: isize) -> Vec<DesktopWindow> {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::System::StationsAndDesktops::{EnumDesktopWindows, HDESK};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam.0 as *mut Vec<DesktopWindow>);

        let mut title_buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut title_buf).max(0) as usize;
        let title = String::from_utf16_lossy(&title_buf[..n.min(title_buf.len())]);

        let mut class_buf = [0u16; 256];
        let cn = GetClassNameW(hwnd, &mut class_buf).max(0) as usize;
        let class_name = String::from_utf16_lossy(&class_buf[..cn.min(class_buf.len())]);

        let mut rect = RECT::default();
        let _ = GetWindowRect(hwnd, &mut rect);

        let mut pid: u32 = 0;
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));

        out.push(DesktopWindow {
            hwnd: hwnd.0 as i64,
            title,
            class_name,
            x: rect.left,
            y: rect.top,
            width: rect.right - rect.left,
            height: rect.bottom - rect.top,
            visible: IsWindowVisible(hwnd).as_bool(),
            pid,
        });

        BOOL(1)
    }

    let mut v: Vec<DesktopWindow> = Vec::new();
    let _ = unsafe {
        EnumDesktopWindows(
            HDESK(handle as *mut std::ffi::c_void),
            Some(cb),
            LPARAM(&mut v as *mut Vec<DesktopWindow> as isize),
        )
    };
    v
}

// ─── 活动桌面注册表 ─────────────────────────────────────────────
