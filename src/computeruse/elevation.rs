//! 权限提升模块：Windows UAC 提权支持。
//!
//! 功能：
//! - 检测当前进程是否以管理员权限运行
//! - 以管理员权限运行命令（通过 ShellExecute "runas" 动词）
//!
//! 设计原则：
//! - 用户主动确认 UAC，不绕过安全机制
//! - 仅在需要时请求提权，遵循最小权限原则
//! - 提权失败时提供清晰的错误提示

use std::path::Path;

/// 权限提升结果
#[derive(Debug)]
pub struct ElevationResult {
    /// 是否成功启动
    pub success: bool,
    /// 错误信息（如果有）
    pub error: Option<String>,
    /// 用户是否取消了 UAC 确认
    pub user_cancelled: bool,
}

/// 检测当前进程是否以管理员权限运行
///
/// # 返回
/// - `true`: 当前进程具有管理员权限
/// - `false`: 当前进程为普通用户权限
pub fn is_elevated() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows_is_elevated()
    }
    #[cfg(not(target_os = "windows"))]
    {
        // Unix: 检查是否为 root 用户
        unsafe { libc::getuid() == 0 }
    }
}

/// 以管理员权限运行命令
///
/// # 参数
/// - `command`: 要执行的命令（如 "cmd"）
/// - `args`: 命令参数（如 ["/c", "npm install"]）
/// - `working_dir`: 工作目录（可选）
///
/// # 返回
/// - `ElevationResult`: 包含执行结果和状态信息
///
/// # 注意
/// 此函数会触发 UAC 确认对话框，用户需要手动确认。
/// 如果用户取消，`user_cancelled` 将为 `true`。
pub fn run_elevated(command: &str, args: &[&str], working_dir: Option<&Path>) -> ElevationResult {
    #[cfg(target_os = "windows")]
    {
        windows_run_elevated(command, args, working_dir)
    }
    #[cfg(not(target_os = "windows"))]
    {
        unix_run_elevated(command, args, working_dir)
    }
}

/// 以管理员权限运行命令（带完整参数字符串）
///
/// # 参数
/// - `full_command`: 完整命令行（如 "cmd /c npm install"）
/// - `working_dir`: 工作目录（可选）
///
/// # 返回
/// - `ElevationResult`: 包含执行结果和状态信息
pub fn run_elevated_string(full_command: &str, working_dir: Option<&Path>) -> ElevationResult {
    // 解析命令字符串
    let parts: Vec<&str> = full_command.split_whitespace().collect();
    if parts.is_empty() {
        return ElevationResult {
            success: false,
            error: Some("空命令".to_string()),
            user_cancelled: false,
        };
    }
    let command = parts[0];
    // r35: parts 为 Vec<&str> 元素切片，非字符串字节索引
    let args = &parts[1..];
    run_elevated(command, args, working_dir)
}

// ─── Windows 实现 ──────────────────────────────────────────────────

#[cfg(target_os = "windows")]
fn windows_is_elevated() -> bool {
    // 简化实现：使用 PowerShell 检测管理员权限
    // 这样可以避免 windows crate 版本兼容问题
    use std::process::Command;

    let output = Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "[Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)",
        ])
        .output();

    match output {
        Ok(output) => {
            let stdout = String::from_utf8_lossy(&output.stdout)
                .trim()
                .to_lowercase();
            stdout == "true"
        }
        Err(_) => false,
    }
}

#[cfg(target_os = "windows")]
fn windows_run_elevated(
    command: &str,
    args: &[&str],
    working_dir: Option<&Path>,
) -> ElevationResult {
    // 使用 PowerShell 的 Start-Process -Verb RunAs 来请求提权
    // 这是更可靠的方法，避免了 windows crate 版本问题
    use std::process::Command;

    let ps_args = elevation_ps_args(command, args, working_dir);

    match Command::new("powershell").args(&ps_args).status() {
        Ok(status) => {
            if status.success() {
                ElevationResult {
                    success: true,
                    error: None,
                    user_cancelled: false,
                }
            } else {
                // 退出码 1 通常是用户取消了 UAC
                let user_cancelled = status.code() == Some(1);
                ElevationResult {
                    success: false,
                    error: Some(format!("命令执行失败，退出码: {:?}", status.code())),
                    user_cancelled,
                }
            }
        }
        Err(e) => {
            let user_cancelled = e.kind() == std::io::ErrorKind::PermissionDenied;
            ElevationResult {
                success: false,
                error: Some(format!("执行失败: {}", e)),
                user_cancelled,
            }
        }
    }
}

/// `windows_run_elevated` 的 PowerShell 参数（带 working_dir 时改写第 3 个参数）。
#[cfg(target_os = "windows")]
fn elevation_ps_args(command: &str, args: &[&str], working_dir: Option<&Path>) -> Vec<String> {
    let working_dir_str = working_dir.map(|p| p.to_string_lossy().to_string());

    let mut ps_args = vec![
        "-NoProfile".to_string(),
        "-Command".to_string(),
        format!(
            "Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait",
            command,
            args.join(" ")
        ),
    ];

    if let Some(dir) = working_dir_str {
        ps_args[2] = format!(
            "Start-Process -FilePath '{}' -ArgumentList '{}' -WorkingDirectory '{}' -Verb RunAs -Wait",
            command,
            args.join(" "),
            dir
        );
    }
    ps_args
}

// ─── Unix 实现 ─────────────────────────────────────────────────────

#[cfg(not(target_os = "windows"))]
fn unix_run_elevated(command: &str, args: &[&str], working_dir: Option<&Path>) -> ElevationResult {
    use std::process::Command;

    let mut cmd = Command::new("sudo");
    cmd.arg(command);
    cmd.args(args);
    if let Some(dir) = working_dir {
        cmd.current_dir(dir);
    }

    match cmd.status() {
        Ok(status) => {
            if status.success() {
                ElevationResult {
                    success: true,
                    error: None,
                    user_cancelled: false,
                }
            } else {
                ElevationResult {
                    success: false,
                    error: Some(format!("命令执行失败，退出码: {:?}", status.code())),
                    user_cancelled: false,
                }
            }
        }
        Err(e) => {
            let user_cancelled = e.kind() == std::io::ErrorKind::PermissionDenied;
            ElevationResult {
                success: false,
                error: Some(format!("执行失败: {}", e)),
                user_cancelled,
            }
        }
    }
}

// ─── 测试 ──────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_elevated_runs_without_panic() {
        // 只测试函数能正常运行，不崩溃
        let _ = is_elevated();
    }

    #[test]
    fn test_elevation_result_display() {
        let result = ElevationResult {
            success: true,
            error: None,
            user_cancelled: false,
        };
        assert!(result.success);
        assert!(result.error.is_none());
        assert!(!result.user_cancelled);
    }

    #[test]
    fn test_run_elevated_empty_command() {
        let result = run_elevated_string("", None);
        assert!(!result.success);
        assert!(result.error.is_some());
        assert!(result.error.unwrap().contains("空命令"));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_windows_elevation() {
        // 测试实际提权（需要用户确认 UAC）
        // 注意：这个测试会弹出 UAC 对话框，仅在手动测试时运行
        if std::env::var("RUN_ELEVATION_TEST").is_ok() {
            let result = run_elevated("cmd", &["/c", "echo", "test"], None);
            println!("Elevation result: {:?}", result);
        }
    }
}
