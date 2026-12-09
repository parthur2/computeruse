//! A-41 批次 C：后台进程管理器——l_proc_start / logs / stop / list 的共享底座。
//!
//! 设计：
//! - 进程表为进程级全局（跨 turn 存活，服务型任务生命周期独立于对话轮次）；
//! - stdout/stderr 重定向到同一日志文件（OS 直写，无需泵线程），读取即 tail 文件；
//! - 所有输出经 E4 解码管道（decode_command_output_tagged），无编码遗留；
//! - stop 温和优先（Windows taskkill 无 /F → /F；Unix SIGTERM → SIGKILL）；
//! - **stop 前置父进程保护闸**（`parent_guard::is_protected_pid`）：受保护 pid 直接拒绝、
//!   连温和那一击都不发（判据与残留缺口见 `parent_guard` 模块头 §二）；
//! - 并发上限 8；会话隔离：stop 仅限创建该进程的会话。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use super::elevation;

/// 并发上限。
pub const MAX_PROCS: usize = 8;
/// 单次 logs 读取上限字符。
const LOG_TAIL_CHARS: usize = 50_000;

#[derive(Clone, Debug)]
pub struct ProcEntry {
    pub proc_id: String,
    pub pid: u32,
    pub name: String,
    pub command: String,
    pub conversation_id: String,
    pub log_path: PathBuf,
    #[allow(dead_code)]
    pub started_at: Instant,
}

static PROC_TABLE: Mutex<Option<HashMap<String, ProcEntry>>> = Mutex::new(None);
static PROC_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn with_table<R>(f: impl FnOnce(&mut HashMap<String, ProcEntry>) -> R) -> Option<R> {
    let mut guard = PROC_TABLE.lock().ok()?;
    Some(f(guard.get_or_insert_with(HashMap::new)))
}

/// 启动后台进程。成功返回 (proc_id, pid, log_path)。
pub fn start(
    command: &str,
    name: Option<&str>,
    cwd: Option<&PathBuf>,
    conversation_id: &str,
    data_root: &std::path::Path,
) -> Result<(String, u32, PathBuf), String> {
    let count = with_table(|m| m.len()).unwrap_or(0);
    if count >= MAX_PROCS {
        return Err(format!(
            "后台进程已达上限（{MAX_PROCS}）。请先用 l_proc_stop 停止不需要的任务或调用 l_proc_list 查看。"
        ));
    }
    let seq = PROC_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let proc_id = format!("proc-{seq}");
    let (log_path, log_file, err_file) = open_proc_log(data_root, &proc_id)?;
    let pid = spawn_shell_child(command, cwd, log_file, err_file, &proc_id)?;
    register_proc(&proc_id, pid, name, command, conversation_id, &log_path)?;
    Ok((proc_id, pid, log_path))
}

/// 建 `logs/procs/` 目录并打开 `<proc_id>.log`（stdout / stderr 各一份句柄）。
fn open_proc_log(
    data_root: &std::path::Path,
    proc_id: &str,
) -> Result<(PathBuf, std::fs::File, std::fs::File), String> {
    let log_dir = data_root.join("logs").join("procs");
    std::fs::create_dir_all(&log_dir).map_err(|e| format!("创建日志目录失败: {e}"))?;
    let log_path = log_dir.join(format!("{proc_id}.log"));
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("打开日志文件失败: {e}"))?;
    let err_file = log_file
        .try_clone()
        .map_err(|e| format!("克隆日志句柄失败: {e}"))?;
    Ok((log_path, log_file, err_file))
}

/// 起 shell 子进程（stdout / stderr 落到日志文件），并开线程等它退出后回收。
fn spawn_shell_child(
    command: &str,
    cwd: Option<&PathBuf>,
    log_file: std::fs::File,
    err_file: std::fs::File,
    proc_id: &str,
) -> Result<u32, String> {
    let (shell, shell_arg) = if cfg!(target_os = "windows") {
        ("cmd", "/c")
    } else {
        ("sh", "-c")
    };
    let mut cmd = std::process::Command::new(shell);
    cmd.arg(shell_arg)
        .arg(command)
        .stdout(std::process::Stdio::from(log_file))
        .stderr(std::process::Stdio::from(err_file))
        .stdin(std::process::Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    // Windows 隐藏控制台窗口
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let child = cmd.spawn().map_err(|e| format!("进程启动失败: {e}"))?;
    let pid = child.id();

    // 等待子进程退出并从表中移除（僵尸回收）
    let proc_id_clone = proc_id.to_owned();
    std::thread::spawn(move || {
        let _ = child.wait_with_output();
        if let Some(map) = PROC_TABLE.lock().ok().and_then(|mut g| g.take()) {
            let mut map = map;
            map.remove(&proc_id_clone);
            *PROC_TABLE.lock().ok()?.get_or_insert_with(HashMap::new) = map;
            Some(())
        } else {
            None
        }
    });
    Ok(pid)
}

/// 把刚启动的进程登记进进程表。
fn register_proc(
    proc_id: &str,
    pid: u32,
    name: Option<&str>,
    command: &str,
    conversation_id: &str,
    log_path: &PathBuf,
) -> Result<(), String> {
    let entry_name = name.unwrap_or_else(|| command.split_whitespace().next().unwrap_or("proc"));
    let entry = ProcEntry {
        proc_id: proc_id.to_owned(),
        pid,
        name: entry_name.to_owned(),
        command: command.to_owned(),
        conversation_id: conversation_id.to_owned(),
        log_path: log_path.clone(),
        started_at: Instant::now(),
    };
    with_table(|m| m.insert(proc_id.to_owned(), entry)).ok_or("proc table poisoned")?;
    Ok(())
}

/// 检查当前进程是否以管理员权限运行
pub fn is_elevated() -> bool {
    elevation::is_elevated()
}

/// 以管理员权限启动进程
///
/// # 参数
/// - `command`: 要执行的命令
/// - `working_dir`: 工作目录（可选）
///
/// # 返回
/// - `Ok(())`: 成功以管理员权限启动
/// - `Err(String)`: 错误信息
///
/// # 注意
/// 此函数会触发 UAC 确认对话框，用户需要手动确认。
/// 如果用户取消，返回错误但不视为异常。
pub fn start_elevated(command: &str, working_dir: Option<&Path>) -> Result<(), String> {
    let result = elevation::run_elevated_string(command, working_dir);
    if result.success {
        Ok(())
    } else if result.user_cancelled {
        Err("用户取消了权限提升".to_string())
    } else {
        Err(format!(
            "权限提升失败: {}",
            result.error.unwrap_or_default()
        ))
    }
}

/// 权限不足错误提示
///
/// # 返回
/// 包含提权建议的错误提示字符串
pub fn permission_error_hint() -> String {
    if elevation::is_elevated() {
        "当前已以管理员权限运行，但操作仍然失败。请检查命令是否正确。".to_string()
    } else {
        "权限不足。建议以管理员权限运行程序，或使用 start_elevated 函数请求提权。".to_string()
    }
}

/// 检查错误是否可能是权限问题
///
/// # 参数
/// - `error_msg`: 错误信息
///
/// # 返回
/// 如果错误可能是权限问题，返回 `true`
pub fn is_permission_error(error_msg: &str) -> bool {
    let lower = error_msg.to_lowercase();
    lower.contains("permission denied")
        || lower.contains("access denied")
        || lower.contains("权限不足")
        || lower.contains("拒绝访问")
        || lower.contains("operation not permitted")
        || lower.contains("eperm")
}

/// 读取最近 N 行日志（E4 解码管道）。
pub fn read_logs(proc_id: &str, tail: usize) -> Result<String, String> {
    let path = with_table(|m| m.get(proc_id).map(|e| e.log_path.clone()))
        .flatten()
        .ok_or_else(|| format!("进程 '{proc_id}' 不存在，请用 l_proc_list 查看活跃列表"))?;
    let raw = std::fs::read(&path).map_err(|e| format!("读取日志失败: {e}"))?;
    let (text, enc) = crate::computeruse::decode_command_output_tagged(&raw);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(tail.max(1));
    // r35: Vec 元素切片，非字符串字节索引
    let mut out = lines[start..].join("\n");
    // R35.1：String::truncate 按字节边界，中文长日志会 panic —— 改用字符安全截断
    out = crate::utils::llmflow_common::text::truncate_chars_with(&out, LOG_TAIL_CHARS, "");
    if enc != "utf-8" {
        out = format!("[encoding: {enc}]\n{out}");
    }
    Ok(out)
}

/// 温和终止：Windows taskkill（无 /F）→ 超时强杀；Unix SIGTERM → SIGKILL。
pub fn stop(proc_id: &str, caller_conversation: &str) -> Result<String, String> {
    let entry = with_table(|m| m.get(proc_id).cloned())
        .flatten()
        .ok_or_else(|| format!("进程 '{proc_id}' 不存在"))?;
    // 🔴 父进程保护闸：宿主进程本体、宿主的 WebView2 进程、sidecar 自己**一律不杀**。
    // 放在会话隔离校验之前：这是"绝对不能发生"的类别，与"谁能停谁"无关。
    // 拒绝时**不把条目从表里摘掉** —— 该进程还活着，摘掉只会让 `l_proc_list` 说谎。
    if crate::computeruse::parent_guard::is_protected_pid(entry.pid) {
        return Err(crate::computeruse::parent_guard::refusal_text(
            entry.pid,
            "终止后台进程",
        ));
    }
    // 🔴 自身防护闸：宿主注入的 PID 名单（自身 + 子进程）里的进程同样不许被终止。
    if crate::computeruse::self_guard::is_denied_pid(entry.pid) {
        return Err(crate::computeruse::self_guard::refusal_text(
            entry.pid,
            "终止后台进程",
        ));
    }
    // 会话隔离校验
    if entry.conversation_id != caller_conversation && !caller_conversation.is_empty() {
        return Err("拒绝：该进程由其他会话启动，无法在此停止".to_owned());
    }
    run_kill_sequence(entry.pid);
    with_table(|m| m.remove(proc_id));
    Ok(format!("进程 {proc_id}(pid {}) 已请求终止", entry.pid))
}

/// 两段式杀进程：温和终止 → 500ms 后仍存活则强杀。
fn run_kill_sequence(pid: u32) {
    let (shell, shell_arg) = if cfg!(target_os = "windows") {
        ("cmd", "/c")
    } else {
        ("sh", "-c")
    };
    // 第一击：温和终止
    let gentle = if cfg!(target_os = "windows") {
        format!("taskkill /PID {pid}")
    } else {
        format!("kill -TERM {pid}")
    };
    let _ = std::process::Command::new(shell)
        .arg(shell_arg)
        .arg(&gentle)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    std::thread::sleep(std::time::Duration::from_millis(500));
    // 仍存活 → 强杀
    if is_alive(pid) {
        let force = if cfg!(target_os = "windows") {
            format!("taskkill /F /PID {pid} /T")
        } else {
            format!("kill -KILL {pid}")
        };
        let _ = std::process::Command::new(shell)
            .arg(shell_arg)
            .arg(&force)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// 活跃清单（含存活探测）。
pub fn list(conversation_id: &str) -> Vec<(String, String, u32, bool)> {
    with_table(|m| {
        m.values()
            .map(|e| {
                let alive = e.conversation_id == conversation_id || conversation_id.is_empty();
                (
                    e.proc_id.clone(),
                    e.name.clone(),
                    e.pid,
                    alive && is_alive(e.pid),
                )
            })
            .collect()
    })
    .unwrap_or_default()
}

/// 全量回收（应用退出时）。
pub fn stop_all() {
    let all: Vec<ProcEntry> = with_table(|m| m.values().cloned().collect()).unwrap_or_default();
    for e in all {
        let _ = stop(&e.proc_id, "");
    }
}

/// PID 存活探测。
fn is_alive(pid: u32) -> bool {
    let (shell, shell_arg, script) = if cfg!(target_os = "windows") {
        ("cmd", "/c", format!("tasklist /FI \"PID eq {pid}\" /NH"))
    } else {
        ("sh", "-c", format!("ps -p {pid}"))
    };
    std::process::Command::new(shell)
        .arg(shell_arg)
        .arg(&script)
        .output()
        .map(|o| {
            let text = String::from_utf8_lossy(&o.stdout).to_lowercase();
            text.contains(&pid.to_string())
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A-41 PU5：验证 stop_all 能回收所有进程。
    #[test]
    fn pu5_stop_all_recovers_all_processes() {
        // 清空进程表
        with_table(|m| m.clear());

        // 启动几个后台进程（使用 sleep 命令模拟长驻任务）
        let data_root = std::env::temp_dir().join("llmflow-pu5-test");
        std::fs::create_dir_all(&data_root).expect("create data root");

        let cmd = if cfg!(target_os = "windows") {
            "ping -n 60 127.0.0.1 > nul"
        } else {
            "sleep 60"
        };

        // 启动 3 个进程
        for i in 0..3 {
            let result = start(
                cmd,
                Some(&format!("test-proc-{i}")),
                None,
                "conv-test",
                &data_root,
            );
            assert!(
                result.is_ok(),
                "PU5: 进程 {} 启动失败: {:?}",
                i,
                result.err()
            );
        }

        // 验证进程表有进程（至少3个，可能有其他测试遗留）
        let proc_list = list("conv-test");
        assert!(
            proc_list.len() >= 3,
            "PU5: 应有至少 3 个活跃进程，实际 {}",
            proc_list.len()
        );

        // 调用 stop_all
        stop_all();

        // 验证进程表已清空
        let proc_list_after = list("");
        assert_eq!(proc_list_after.len(), 0, "PU5: stop_all 后应无活跃进程");

        // 清理临时目录
        let _ = std::fs::remove_dir_all(&data_root);
    }

    /// A-41 PU7：验证跨会话 stop 被拒。
    #[test]
    fn pu7_cross_session_stop_rejected() {
        // 清空进程表
        with_table(|m| m.clear());

        let data_root = std::env::temp_dir().join("llmflow-pu7-test");
        std::fs::create_dir_all(&data_root).expect("create data root");

        let cmd = if cfg!(target_os = "windows") {
            "ping -n 60 127.0.0.1 > nul"
        } else {
            "sleep 60"
        };

        // 在会话 A 启动进程
        let result = start(cmd, Some("test-proc"), None, "conv-A", &data_root);
        assert!(result.is_ok(), "PU7: 进程启动失败");
        let (proc_id, _, _) = result.unwrap();

        // 尝试从会话 B 停止进程（应该失败）
        let stop_result = stop(&proc_id, "conv-B");
        assert!(stop_result.is_err(), "PU7: 跨会话 stop 应被拒绝");

        // 从会话 A 停止进程（应该成功）
        let stop_result = stop(&proc_id, "conv-A");
        assert!(stop_result.is_ok(), "PU7: 同会话 stop 应成功");

        // 清理
        let _ = std::fs::remove_dir_all(&data_root);
    }
}
