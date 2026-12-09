//! 系统进程枚举与终止（**被测程序级**）。
//!
//! ## 与 [`super::process`] 的分工
//!
//! [`super::process`] 管的是 sidecar **自己拉起**的命令进程（跑一段命令、等它结束、
//! 收尾回收）。本模块管的是**机器上的任意进程**：模型要回答「刚才那个窗口是哪个
//! 进程」「把它关掉」这类问题时用它。
//!
//! ## 安全闸
//!
//! `stop` 是**危险行为** ⇒ 必须过两道闸（与关窗口同一口径）：
//! - [`super::self_guard`]：宿主注入的 PID 名单（宿主自身 + 它的直接子进程）。
//! - [`super::parent_guard`]：sidecar 自己、宿主本体、以及 `msedgewebview2.exe`
//!   （杀掉它等于把宿主的界面打死）。
//!
//! 只读观测（`list`）**一律放行**，但受保护的进程照样列得出来、只是标上
//! `protected: true` —— 与窗口列表同一口径：模型得看得见，才知道该换哪个目标。

use serde::Serialize;

use crate::common::AppResult;

/// 一个进程的信息（只读观测）。
#[derive(Debug, Clone, Serialize)]
pub struct ProcessInfo {
    /// 进程 id
    pub pid: u32,
    /// 父进程 id
    pub parent_pid: u32,
    /// 进程名（不含路径，不含 `.exe`）
    pub name: String,
    /// 可执行文件完整路径（取不到就是空串 —— 提权进程会拒绝查询）
    pub exe_path: String,
    /// 这个进程当前有多少个顶层窗口
    pub window_count: usize,
    /// 是否属于受保护进程（看得见、动不得）
    pub protected: bool,
}

/// 终止结果。
#[derive(Debug, Clone, Serialize)]
pub struct StopReport {
    /// 被请求终止的根进程
    pub pid: u32,
    /// 实际纳入终止的 pid 列表（含子孙，按终止顺序）
    pub target_pids: Vec<u32>,
    /// 已确认终止的 pid
    pub stopped: Vec<u32>,
    /// 因为受保护而**跳过**的 pid（没有终止）
    pub skipped_protected: Vec<u32>,
    /// 终止失败的 pid 与原因
    pub failed: Vec<StopFailure>,
    /// 是否走了温和关闭（先发 WM_CLOSE 等它自己退）
    pub graceful: bool,
    /// 温和关闭后仍在运行的 pid
    pub still_running: Vec<u32>,
}

/// 终止失败的一条记录。
#[derive(Debug, Clone, Serialize)]
pub struct StopFailure {
    /// 没停下来的 pid
    pub pid: u32,
    /// 原因
    pub error: String,
}

/// 进程是否受保护（宿主名单 ∪ 父进程保护集合）。
pub fn is_protected(pid: u32) -> bool {
    super::self_guard::is_denied_pid(pid) || super::parent_guard::is_protected_pid(pid)
}

/// 列出进程（可按名字过滤）。
///
/// `name_filter` 为空 ⇒ 全列；否则按**子串**匹配（进程名或完整路径，大小写不敏感）。
pub fn list_processes(name_filter: Option<&str>) -> AppResult<Vec<ProcessInfo>> {
    let raw = raw_processes()?;
    let windows = super::window_manager::list_windows().unwrap_or_default();
    let filter = name_filter
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase());

    Ok(raw
        .into_iter()
        .filter(|item| match filter.as_deref() {
            None => true,
            Some(needle) => {
                item.name.to_ascii_lowercase().contains(needle)
                    || item.exe_path.to_ascii_lowercase().contains(needle)
            }
        })
        .map(|item| {
            let window_count = windows
                .iter()
                .filter(|window| window.process_id == item.pid)
                .count();
            ProcessInfo {
                pid: item.pid,
                parent_pid: item.parent_pid,
                name: item.name,
                exe_path: item.exe_path,
                window_count,
                protected: is_protected(item.pid),
            }
        })
        .collect())
}

/// 终止进程。
///
/// force=false：先给它的顶层窗口发 `WM_CLOSE`（让它自己保存/退出），等一小会儿；
///   还没退就**如实报告仍在运行**，不擅自强杀（要强杀模型自己加 force=true）。
/// force=true：直接 `TerminateProcess`。
/// tree=true：连它的**所有子孙进程**一起处理（先子后父）。
pub fn stop_process(pid: u32, force: bool, tree: bool) -> AppResult<StopReport> {
    if pid == 0 {
        return Err(crate::common::AppError::Storage(
            "[missing_pid] process_stop 需要 pid".to_owned(),
        ));
    }
    // 🔴 动手这一层就要过宿主保护闸（不是只靠调用方自觉）——
    //    结构守卫 `every_termination_site_goes_through_parent_guard` 盯着这条线。
    super::parent_guard::guard_process_stop(pid)?;
    if is_protected(pid) {
        return Err(crate::common::AppError::Storage(format!(
            "[protected_process] 进程 pid={pid} 属于受保护进程（宿主自身及其子进程）—— 不许终止"
        )));
    }

    let mut targets = vec![pid];
    if tree {
        let raw = raw_processes()?;
        targets = collect_tree(&raw, pid);
    }
    // 受保护的子孙**跳过**（不终止），并在报告里点名 —— 静默跳过等于骗模型。
    let mut skipped_protected = Vec::new();
    let mut target_pids = Vec::new();
    for target in targets {
        if target != pid && is_protected(target) {
            skipped_protected.push(target);
            continue;
        }
        target_pids.push(target);
    }

    let mut report = StopReport {
        pid,
        target_pids: target_pids.clone(),
        stopped: Vec::new(),
        skipped_protected,
        failed: Vec::new(),
        graceful: !force,
        still_running: Vec::new(),
    };
    for target in target_pids {
        match terminate_one(target, force) {
            Ok(true) => report.stopped.push(target),
            Ok(false) => report.still_running.push(target),
            Err(error) => report.failed.push(StopFailure {
                pid: target,
                error,
            }),
        }
    }
    Ok(report)
}

/// 终止单个进程；返回 true = 已退出，false = 温和关闭后仍在运行。
fn terminate_one(pid: u32, force: bool) -> Result<bool, String> {
    if force {
        terminate_hard(pid).map(|_| true)
    } else {
        request_close(pid);
        wait_exit(pid, 2000)
    }
}

/// 收集 pid 的全部子孙（**自底向上**：先子后父 ⇒ 父进程不会在子进程之前消失）。
fn collect_tree(raw: &[RawProcess], root: u32) -> Vec<u32> {
    let mut children: Vec<(u32, u32)> = raw
        .iter()
        .map(|item| (item.pid, item.parent_pid))
        .collect();
    let mut out = vec![root];
    let mut frontier = vec![root];
    while let Some(parent) = frontier.pop() {
        let mut found = Vec::new();
        children.retain(|(pid, ppid)| {
            if *ppid == parent {
                found.push(*pid);
                false
            } else {
                true
            }
        });
        for pid in found.iter().rev() {
            out.push(*pid);
            frontier.push(*pid);
        }
    }
    // 反转 ⇒ 子进程在前
    out.reverse();
    out
}

// ─── 平台实现 ────────────────────────────────────────────────────

/// 平台无关的中间结构（ToolHelp 拿到的原始项）。
struct RawProcess {
    pid: u32,
    parent_pid: u32,
    name: String,
    exe_path: String,
}

#[cfg(target_os = "windows")]
fn raw_processes() -> AppResult<Vec<RawProcess>> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|error| {
        crate::common::AppError::Storage(format!("[process_enum_failed] 进程快照失败：{error}"))
    })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while ok {
        let name = {
            let raw: Vec<u16> = entry
                .szExeFile
                .iter()
                .copied()
                .take_while(|value| *value != 0)
                .collect();
            String::from_utf16_lossy(&raw)
        };
        out.push(RawProcess {
            pid: entry.th32ProcessID,
            parent_pid: entry.th32ParentProcessID,
            name: name.trim_end_matches(".exe").to_owned(),
            exe_path: exe_path_of(entry.th32ProcessID),
        });
        ok = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    Ok(out)
}

#[cfg(not(target_os = "windows"))]
fn raw_processes() -> AppResult<Vec<RawProcess>> {
    Ok(Vec::new())
}

/// 进程可执行文件完整路径（取不到返回空串）。
#[cfg(target_os = "windows")]
fn exe_path_of(pid: u32) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::core::PWSTR;

    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(handle);
        if !ok || len == 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

#[cfg(not(target_os = "windows"))]
fn exe_path_of(_pid: u32) -> String {
    String::new()
}

/// 给进程的所有顶层窗口发 `WM_CLOSE`（温和关闭）。
#[cfg(target_os = "windows")]
fn request_close(pid: u32) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};

    for window in super::window_manager::list_windows().unwrap_or_default() {
        if window.process_id != pid {
            continue;
        }
        let hwnd = windows::Win32::Foundation::HWND(window.hwnd as *mut std::ffi::c_void);
        let _ = unsafe { PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

#[cfg(not(target_os = "windows"))]
fn request_close(_pid: u32) {}

/// 强杀进程。
#[cfg(target_os = "windows")]
fn terminate_hard(pid: u32) -> Result<(), String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|error| format!("打开进程失败：{error}"))?;
        let result = TerminateProcess(handle, 1).map_err(|error| format!("终止失败：{error}"));
        let _ = CloseHandle(handle);
        result
    }
}

#[cfg(not(target_os = "windows"))]
fn terminate_hard(_pid: u32) -> Result<(), String> {
    Err("当前平台不支持终止进程".to_owned())
}

/// 等进程退出；返回 true = 已退出。
#[cfg(target_os = "windows")]
fn wait_exit(pid: u32, timeout_ms: u64) -> Result<bool, String> {
    use windows::Win32::Foundation::{CloseHandle, WAIT_TIMEOUT};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SYNCHRONIZE,
    };

    unsafe {
        let Ok(handle) = OpenProcess(
            PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        ) else {
            // 打不开通常意味着进程已经没了（权限不足是另一种情况）⇒ 当作已退出。
            return Ok(true);
        };
        let wait = WaitForSingleObject(handle, timeout_ms as u32);
        let mut code = 0u32;
        let queried = GetExitCodeProcess(handle, &mut code).is_ok();
        let _ = CloseHandle(handle);
        if wait == WAIT_TIMEOUT {
            return Ok(false);
        }
        Ok(!queried || code != 0)
    }
}

#[cfg(not(target_os = "windows"))]
fn wait_exit(_pid: u32, _timeout_ms: u64) -> Result<bool, String> {
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, parent_pid: u32) -> RawProcess {
        RawProcess {
            pid,
            parent_pid,
            name: "x".to_owned(),
            exe_path: String::new(),
        }
    }

    /// 进程树要**自底向上**（先子后父）⇒ 父不会在子之前消失。
    #[test]
    fn tree_is_collected_children_first() {
        let items = vec![
            raw(1, 0),
            raw(2, 1),
            raw(3, 2),
            raw(4, 2),
            raw(5, 3),
            raw(9, 8),
        ];
        let tree = collect_tree(&items, 1);
        assert_eq!(tree.len(), 5, "1 的子孙共 5 个（9 不属于这棵树）");
        assert!(!tree.contains(&9), "别人的进程不能混进来");
        // 父一定排在它的孩子后面
        let pos = |pid: u32| tree.iter().position(|item| *item == pid).unwrap();
        assert!(pos(1) > pos(2), "2 是 1 的孩子，必须先于 1");
        assert!(pos(2) > pos(3), "3 是 2 的孩子");
        assert!(pos(2) > pos(4), "4 是 2 的孩子");
        assert!(pos(3) > pos(5), "5 是 3 的孩子，必须最先");
        assert_eq!(tree[0], 5, "最底层的孩子排最前");
    }
}
