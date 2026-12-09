//! Windows Sandbox 档：宿主侧动作（launch / hide / show / status / send）。
//!
//! ## 这族动作在**哪一侧执行**
//!
//! 在**宿主**上执行（普通桌面）。沙箱客户机与宿主桌面结构性隔离，客户机内的
//! cu 既看不见宿主窗口、也够不着宿主文件系统 —— 所以「起沙箱、切窗口可见性、
//! 投命令」必须发生在宿主侧；「点沙箱里的 UI、截沙箱里的图」由客户机内的
//! cu agent（`cu -agent=<dir>`）执行，两侧靠**映射文件夹**交接：
//!
//! ```text
//! 宿主 cu（sandbox_send）──写──▶ <share>/in/cmd-<seq>.json
//! 客户机 cu agent ──读──▶ 执行 DesktopAutomation::execute ──写──▶ <share>/out/res-<seq>.json
//! 宿主 cu（sandbox_send）◀──轮询── 同上（映射文件夹无文件通知，只能轮询）
//! ```
//!
//! ## 为什么 hide 默认是 SW_HIDE
//!
//! 用户要求「隐藏/显示切换」。SW_HIDE 在真机验证可用（VM 会话不停摆）；
//! 若换成移出屏幕方案，`text` 传 `move`（保留的备用路径，见 [`hide_mode`]）。

use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::common::{AppError, AppResult};
use crate::computeruse::automation::DesktopRequest;

use super::sandbox_window::{apply_visibility, find_sandbox_window_in, window_geometry};
use super::DesktopResponse;

/// WindowsSandbox.exe 的进程镜像名（大小写不敏感比较）
pub(super) const SANDBOX_IMAGE: &str = "windowssandbox.exe";
/// 🔴 可见的「Windows 沙盒」主窗口的属主（2026-10-13 list_windows 实测）：
///    WindowsSandbox.exe 只是 broker、名下无可见窗口；UI 窗口归
///    WindowsSandboxClient.exe。hide/show/status 的窗口查找认它。
pub(super) const SANDBOX_CLIENT_IMAGE: &str = "windowssandboxclient.exe";
/// WindowsSandbox.exe 全路径（系统组件固定位置；直启不走文件关联）
const SANDBOX_EXE_PATH: &str = "C:\\Windows\\System32\\WindowsSandbox.exe";
/// 映射文件夹轮询间隔（官方：它不送文件系统通知）
const SEND_POLL_MS: u64 = 200;
/// `sandbox_send` 缺省等待结果的超时（毫秒）
const SEND_DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// 容器栈恢复计划任务的名字（`-setup-sandbox-reset` 注册、`sandbox_reset` 触发）
const RESET_TASK_NAME: &str = "MemoSandboxReset";
/// vmmemCmZygote.exe（vmcompute 的 zygote）：在场 = 容器栈层需要恢复。
/// 🔴 它是受保护进程，非管理员杀不动（2026-10-13 实测）——恢复必须走提权路径。
const ZYGOTE_IMAGE: &str = "vmmemCmZygote.exe";
/// 容器栈恢复动作（计划任务与 runas 兜底跑同一条）：杀 zygote + 重启 vmcompute
const RECOVER_PS: &str = "Stop-Process -Name vmmemCmZygote -Force -ErrorAction SilentlyContinue; Restart-Service vmcompute -Force";

impl super::DesktopAutomation {
    /// sandbox_* 动作族的统一入口（execute 的 or-pattern 分派到这里再细分）。
    pub(super) fn handle_sandbox(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        match request.action {
            super::action::DesktopAction::SandboxLaunch => Self::handle_sandbox_launch(request),
            super::action::DesktopAction::SandboxHide => Self::handle_sandbox_visibility(request, false),
            super::action::DesktopAction::SandboxShow => Self::handle_sandbox_visibility(request, true),
            super::action::DesktopAction::SandboxStatus => Self::handle_sandbox_status(request),
            super::action::DesktopAction::SandboxSend => Self::handle_sandbox_send(request),
            super::action::DesktopAction::SandboxReset => Self::handle_sandbox_reset(request),
            _ => Err(AppError::Storage(
                "[not_sandbox] 非 sandbox 动作进入 sandbox 分派（不应发生）".to_owned(),
            )),
        }
    }

    /// `sandbox_launch`：启动 Windows Sandbox（CreateProcessW 直指
    /// `WindowsSandbox.exe <wsb>`）。
    ///
    /// 🔴 不走 ShellExecuteW 的 .wsb 文件关联：实测（2026-10-13）关联派发路径
    ///    返回成功但进程随即消失；直启子进程稳定存活。
    pub(super) fn handle_sandbox_launch(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let wsb = launch_path_of(request)?;
        let pid = spawn_sandbox(&wsb)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "launched": true,
                "pid": pid,
                "wsb": wsb,
                // 主窗口要几秒才出现；就绪与否用 sandbox_status 轮询
                "hint": "沙箱正在启动；用 sandbox_status 轮询窗口出现，用 sandbox_send 等客户机 agent 握手",
            })),
            error: None,
        })
    }

    /// `sandbox_hide` / `sandbox_show`：切换沙箱窗口可见性。
    ///
    /// 🔴 hide 只找可见窗口（隐藏已隐藏的没有意义，SW_HIDE 还会报失败）；
    ///    show 必须放开可见性——hide 之后的窗口不可见，严格查找会自己
    ///    把 show 锁死（2026-10-13 实测）。
    pub(super) fn handle_sandbox_visibility(
        request: &DesktopRequest,
        show: bool,
    ) -> AppResult<DesktopResponse> {
        let hwnd = find_sandbox_window_in(!show)?;
        let Some(hwnd) = hwnd else {
            return Err(AppError::Storage(
                "[sandbox_window_missing] 找不到 Windows Sandbox 主窗口（进程没在跑？用 sandbox_status 看）"
                    .to_owned(),
            ));
        };
        // 备用路径：hide 用「移出屏幕」而不是 SW_HIDE（text=move）。真机验证
        // SW_HIDE 不挂起会话后它只是保留项；SW_HIDE 是默认。
        let mode = request.text.as_deref().unwrap_or("hide");
        apply_visibility(hwnd, show, mode)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "hwnd": hwnd.0 as usize,
                "visible": show,
                "mode": if show { json!("show") } else { json!(mode) },
            })),
            error: None,
        })
    }

    /// `sandbox_status`：进程在不在（以窗口为准）+ 窗口几何。
    ///
    /// 🔴 用非严格查找：hide 之后窗口不可见，严格查找会报 `running:false`
    ///    —— 那读数会被误读成「沙箱没了」（2026-10-13 实测）。
    pub(super) fn handle_sandbox_status(_request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let hwnd = find_sandbox_window_in(false)?;
        let data = match hwnd {
            Some(hwnd) => json!({ "running": true, "window": window_geometry(hwnd) }),
            None => json!({ "running": false, "window": null }),
        };
        Ok(DesktopResponse {
            success: true,
            data: Some(data),
            error: None,
        })
    }

    /// `sandbox_send`：投一条命令进客户机 agent 的队列并等结果。
    ///
    /// 🔴 命令文件的内容 = **payload 字符串原样落盘**（agent 侧解析成
    /// `DesktopRequest`，字段失配在那一侧报错）——本侧不做二次校验，
    /// 避免两套 schema 漂移。
    pub(super) fn handle_sandbox_send(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let root = send_root_of(request)?;

        // `text:"stop"` = 优雅退出哨兵：放 <root>/in/stop 文件后立即返回（agent
        // 轮询到就退出）。这是文件协议（见模块头），不是又一条线上动作 ——
        // 不投命令、不等结果；沙箱窗口要关仍由调用方决定（关窗即整体销毁）。
        if request.text.as_deref().map(str::trim) == Some("stop") {
            return send_stop(root);
        }

        let payload = send_payload_of(request)?;
        let (in_dir, out_dir) = send_dirs(root)?;

        let stem = format!("cmd-{}-{}", millis_stamp(), std::process::id());
        let cmd_path = in_dir.join(format!("{stem}.json"));
        std::fs::write(&cmd_path, payload)
            .map_err(|e| AppError::Storage(format!("[send_write_failed] 写命令文件失败: {e}")))?;

        let timeout =
            Duration::from_millis(request.duration.unwrap_or(SEND_DEFAULT_TIMEOUT_MS));
        let res_path = out_dir.join(format!("res-{stem}.json"));
        wait_for_result(&res_path, timeout).map(|value| DesktopResponse {
            success: true,
            data: Some(value),
            error: None,
        })
    }

    /// `sandbox_reset`：测试前清场 + 容器栈自恢复。
    ///
    /// 三级兼容（用户拍板 2026-10-13）：① 杀前端残留（无需提权）；② 容器栈层脏
    /// （vmmemCmZygote 在场）时**优先计划任务触发**（全自动无弹窗）；③ 任务未注册
    /// → runas 提权兜底（UAC 一次）+ 提示一次性注册 `-setup-sandbox-reset`。
    ///
    /// 🔴 给 `path`（共享目录根）时**额外清队列**：上一轮遗留的 `in\stop` 哨兵
    ///    会让新一轮 agent 起来 0.12 秒就「优雅退出」（agent 启动第一件事就是
    ///    看见 stop 就退），宿主投的命令无人消费 —— 2026-10-13 实测踩过。
    pub(super) fn handle_sandbox_reset(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let front_killed = kill_stale_sandbox_processes();
        let (queue_cleared, queue_hint) = match request.path.as_deref() {
            Some(root) => {
                let (n, err) = clear_queue(root);
                (n, err)
            }
            None => (0, String::new()),
        };
        let zygote_present = image_present(ZYGOTE_IMAGE);
        let (recovered_via, mut hint) = if zygote_present {
            match reset_via_task() {
                Ok(()) => ("schtasks".to_owned(), String::new()),
                Err(task_err) => reset_via_runas(&task_err)?,
            }
        } else {
            ("none".to_owned(), String::new())
        };
        if !queue_hint.is_empty() {
            hint = queue_hint;
        }
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "reset": true,
                "front_killed": front_killed,
                "queue_cleared": queue_cleared,
                "zygote_present": zygote_present,
                "recovered_via": recovered_via,
                "hint": hint,
            })),
            error: None,
        })
    }
}

/// 清空共享队列（`in\*` / `out\*` / `in\stop`）。返回删除计数与失败原因（空串 = 全好）。
///
/// 🔴 `in\stop` 必须一起删：它是上一轮的退出哨兵，留着会让**下一轮** agent
///    起手就退，宿主的命令全部无人消费 —— 症状是「send 全部超时」。
fn clear_queue(root: &str) -> (usize, String) {
    let (in_dir, out_dir) = match send_dirs(root.trim()) {
        Ok(dirs) => dirs,
        Err(e) => return (0, format!("[reset_queue_failed] {e}")),
    };
    let mut removed = 0usize;
    for dir in [&in_dir, &out_dir] {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            // in\stop 不是 .json，两轮之间必须清；只删本协议自己的文件
            let ours = name == "stop" || name.starts_with("cmd-") || name.starts_with("res-");
            if ours && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    (removed, String::new())
}

/// `sandbox_send` 的 `path` 校验：共享目录根必填。
fn send_root_of(request: &DesktopRequest) -> AppResult<&str> {
    request
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::Storage(
                "[missing_path] sandbox_send 需要 `path` = 共享目录根（与客户机 agent 的 -agent 同一个目录）"
                    .to_owned(),
            )
        })
}

/// `sandbox_send` 的 `payload` 校验：必须是合法 JSON 的 DesktopRequest 字符串。
fn send_payload_of(request: &DesktopRequest) -> AppResult<String> {
    let payload = request
        .payload
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            AppError::Storage(
                "[missing_payload] sandbox_send 需要 `payload` = 一条完整的 DesktopRequest JSON 字符串（例如 {\"action\":\"ui_tree\",\"hwnd\":123}）"
                    .to_owned(),
            )
        })?;
    serde_json::from_str::<Value>(payload).map_err(|e| {
        AppError::Storage(format!("[invalid_payload] payload 不是合法 JSON：{e}"))
    })?;
    Ok(payload.to_owned())
}

/// 建好并返回 `<root>/in` 与 `<root>/out`（映射文件夹轮询的两个端点）。
fn send_dirs(root: &str) -> AppResult<(std::path::PathBuf, std::path::PathBuf)> {
    let root = std::path::Path::new(root);
    let in_dir = root.join("in");
    let out_dir = root.join("out");
    std::fs::create_dir_all(&in_dir)
        .map_err(|e| AppError::Storage(format!("[send_dir_failed] 建 in\\ 失败: {e}")))?;
    std::fs::create_dir_all(&out_dir)
        .map_err(|e| AppError::Storage(format!("[send_dir_failed] 建 out\\ 失败: {e}")))?;
    Ok((in_dir, out_dir))
}

/// `sandbox_send text:"stop"`：放退出哨兵文件（`handle_sandbox_send` 的一支）。
fn send_stop(root: &str) -> AppResult<DesktopResponse> {
    let in_dir = std::path::Path::new(root).join("in");
    std::fs::create_dir_all(&in_dir)
        .map_err(|e| AppError::Storage(format!("[send_dir_failed] 建 in\\ 失败: {e}")))?;
    std::fs::write(in_dir.join("stop"), "")
        .map_err(|e| AppError::Storage(format!("[send_write_failed] 写 stop 失败: {e}")))?;
    Ok(DesktopResponse {
        success: true,
        data: Some(json!({
            "stop_requested": true,
            "sentinel": std::path::Path::new(root).join("in").join("stop").display().to_string(),
        })),
        error: None,
    })
}

/// 轮询等结果文件（映射文件夹无文件通知，只能轮询）。
///
/// 🔴 读到的文件可能是半截 —— agent 侧用 `.tmp` → rename 落盘，但 RDP 重定向
/// 面仍可能给出中间态：解析失败时继续轮询到超时，不立即报错。
fn wait_for_result(res_path: &std::path::Path, timeout: Duration) -> AppResult<Value> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(text) = std::fs::read_to_string(res_path) {
            match serde_json::from_str::<Value>(&text) {
                Ok(value) => {
                    let _ = std::fs::remove_file(res_path);
                    return Ok(value);
                }
                Err(_) => { /* 半截文件，继续等 */ }
            }
        }
        if Instant::now() >= deadline {
            return Err(AppError::Storage(format!(
                "[sandbox_send_timeout] {:.0}s 内没等到客户机结果（{}）—— \
                 agent 没起？命令执行卡住了？查 <share>/out/ 下的心跳与日志",
                timeout.as_secs_f32(),
                res_path.display()
            )));
        }
        std::thread::sleep(Duration::from_millis(SEND_POLL_MS));
    }
}

/// `sandbox_launch` 的参数校验：`path` 必填且必须是存在的 .wsb 文件。
fn launch_path_of(request: &DesktopRequest) -> AppResult<String> {
    let wsb = request
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::Storage("[missing_path] sandbox_launch 需要 `path` = .wsb 配置文件的绝对路径（映射目录与 LogonCommand 都写在里面）".to_owned()))?;
    if !std::path::Path::new(wsb).is_file() {
        return Err(AppError::Storage(format!(
            "[wsb_missing] 找不到 .wsb 文件：{wsb}"
        )));
    }
    Ok(wsb.to_owned())
}

/// 起一个 WindowsSandbox.exe 宿主进程，返回 pid。
///
/// 🔴 只验证它**活过了启动瞬间**（200ms 内不消失）——沙箱会常驻到窗口被关；
///    立即退出 = 上一次容器还没销毁（官方一次只允许一个实例）。
fn spawn_sandbox(wsb: &str) -> AppResult<u32> {
    use windows::Win32::Foundation::WAIT_OBJECT_0;
    use windows::Win32::System::Threading::{
        CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let mut cmd: Vec<u16> = format!("\"{}\" \"{}\"", SANDBOX_EXE_PATH, wsb.replace('/', "\\"))
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut si = STARTUPINFOW::default();
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi = PROCESS_INFORMATION::default();
    unsafe {
        CreateProcessW(
            None,
            windows::core::PWSTR(cmd.as_mut_ptr()),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(0),
            None,
            None,
            &si,
            &mut pi,
        )
    }
    .map_err(|e| {
        AppError::Storage(format!(
            "[sandbox_launch_failed] CreateProcess 失败: {e}（Windows Sandbox 功能未启用？）"
        ))
    })?;
    std::thread::sleep(Duration::from_millis(200));
    // WAIT_OBJECT_0 = 已退出（signaled）；WAIT_TIMEOUT = 还活着
    let exited =
        unsafe { windows::Win32::System::Threading::WaitForSingleObject(pi.hProcess, 0) }
            == WAIT_OBJECT_0;
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
        let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
    }
    if exited {
        return Err(AppError::Storage(
            "[sandbox_exited] WindowsSandbox.exe 启动后立即退出（上一次沙箱还没被销毁？官方一次只允许一个实例）"
                .to_owned(),
        ));
    }
    Ok(pi.dwProcessId)
}

fn millis_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default()
}

/// 计划任务触发恢复（全自动、无弹窗）。任务未注册或触发失败 = `Err`（调用方落 runas）。
fn reset_via_task() -> Result<(), String> {
    let queried = std::process::Command::new("schtasks")
        .args(["/query", "/tn", RESET_TASK_NAME])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("schtasks /query 执行失败: {e}"))?;
    if !queried.success() {
        return Err(format!("恢复任务 `{RESET_TASK_NAME}` 未注册"));
    }
    let out = std::process::Command::new("schtasks")
        .args(["/run", "/tn", RESET_TASK_NAME])
        .output()
        .map_err(|e| format!("schtasks /run 执行失败: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "schtasks /run 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

/// 计划任务不可用时的兜底：runas 提权跑同一条恢复命令（UAC 一次）。
/// 🔴 无论结果都把「一次性注册」提示打给 stderr（用户拍板：未注册必须提示）。
fn reset_via_runas(task_err: &str) -> AppResult<(String, String)> {
    let hint = format!(
        "容器栈恢复任务 `{RESET_TASK_NAME}` 未注册或触发失败（{task_err}）。\
         一次性注册（管理员跑一次，之后恢复全自动无弹窗）：cu.exe -setup-sandbox-reset。\
         本次已走 UAC 提权兜底。"
    );
    eprintln!("[computeruse] {hint}");
    let result =
        crate::computeruse::elevation::run_elevated("powershell", &["-NoProfile", "-Command", RECOVER_PS], None);
    if !result.success {
        return Err(AppError::Storage(format!(
            "[sandbox_reset_failed] UAC 提权恢复失败（用户取消或执行出错）：{}；{hint}",
            result.error.as_deref().unwrap_or("?")
        )));
    }
    Ok(("runas".to_owned(), hint))
}

/// 杀残留沙箱前端进程（用户态，无需提权）。官方单实例 —— launch 前清场。
///
/// 🔴 按 pid 逐个杀且**每个 pid 先过父进程保护闸**（`parent_guard` 守卫的要求：
/// 所有终止点必须过闸；闸对 windowssandbox.exe 的 pid 天然放行——它既不是父进程
/// 也不是自己，更不是 WebView2 家族）。返回是否真的杀了东西；无残留 = false。
fn kill_stale_sandbox_processes() -> bool {
    let mut killed = false;
    // broker 与 client 都杀：任一存活都会挡住下一次 launch（单实例）
    for image in [SANDBOX_IMAGE, SANDBOX_CLIENT_IMAGE] {
        for pid in pids_of_image(image) {
            let guard = crate::computeruse::parent_guard::is_protected_pid(pid);
            if guard {
                eprintln!(
                    "[computeruse] {}",
                    crate::computeruse::parent_guard::refusal_text(pid, "杀沙箱残留")
                );
                continue;
            }
            let ok = std::process::Command::new("taskkill")
                .args(["/F", "/PID", &pid.to_string(), "/T"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            killed |= ok;
        }
    }
    killed
}

/// tasklist CSV 输出（`/FO CSV /NH`）的第二列 = pid。
fn pids_of_image(image: &str) -> Vec<u32> {
    let Ok(out) = std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {image}"), "/FO", "CSV", "/NH"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split(',').nth(1))
        .filter_map(|cell| cell.trim_matches('"').parse::<u32>().ok())
        .collect()
}

/// 按镜像名查进程在场（tasklist 过滤查询；省一个 ToolHelp feature）。
fn image_present(image: &str) -> bool {
    std::process::Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(image))
        .unwrap_or(false)
}

/// `-setup-sandbox-reset`：一次性注册容器栈恢复计划任务（**必须管理员**）。
///
/// 任务以 SYSTEM 身份运行，内容 = [`RECOVER_PS`]（杀 zygote + 重启 vmcompute）；
/// 之后 `sandbox_reset` 用 `schtasks /run` 触发即全自动、无 UAC（触发不需要管理员）。
pub fn setup_reset_task() -> Result<String, String> {
    if !crate::computeruse::elevation::is_elevated() {
        return Err(
            "注册容器栈恢复任务需要管理员权限：请以管理员身份运行 cu.exe -setup-sandbox-reset"
                .to_owned(),
        );
    }
    let tr = format!("powershell -NoProfile -Command \"{RECOVER_PS}\"");
    let out = std::process::Command::new("schtasks")
        .args([
            "/create", "/tn", RESET_TASK_NAME, "/ru", "SYSTEM", "/sc", "once", "/st", "00:00",
            "/f", "/tr", &tr,
        ])
        .output()
        .map_err(|e| format!("schtasks /create 执行失败: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "schtasks /create 失败: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(format!(
        "已注册计划任务 `{RESET_TASK_NAME}`（SYSTEM 身份：杀 {ZYGOTE_IMAGE} + 重启 vmcompute）。\
         之后 sandbox_reset 触发恢复全自动、无 UAC 弹窗。"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本机没开沙箱/没跑沙箱时也应**结构正确**地报「没在跑」，而不是 panic。
    #[test]
    fn status_reports_running_false_when_no_window() {
        let response = super::super::DesktopAutomation::handle_sandbox_status(
            &serde_json::from_value::<DesktopRequest>(json!({ "action": "sandbox_status" }))
                .unwrap(),
        )
        .unwrap();
        assert!(response.success);
        let data = response.data.unwrap();
        // 窗口在不在都行，但 running 必须与「窗口找没找到」一致
        let has_window = data["window"].is_object();
        assert_eq!(data["running"].as_bool(), Some(has_window));
    }

    /// sandbox_send 缺 payload 必须报 missing_payload，而不是静默发空命令
    #[test]
    fn send_without_payload_is_rejected_with_a_marker() {
        let request = serde_json::from_value::<DesktopRequest>(json!({
            "action": "sandbox_send", "path": "D:/nowhere"
        }))
        .unwrap();
        let err = super::super::DesktopAutomation::handle_sandbox_send(&request)
            .unwrap_err()
            .to_string();
        assert!(err.contains("[missing_payload]"), "实际: {err}");
    }

    /// sandbox_launch 缺 path 必须报 missing_path
    #[test]
    fn launch_without_path_is_rejected_with_a_marker() {
        let request = serde_json::from_value::<DesktopRequest>(json!({
            "action": "sandbox_launch"
        }))
        .unwrap();
        let err = super::super::DesktopAutomation::handle_sandbox_launch(&request)
            .unwrap_err()
            .to_string();
        assert!(err.contains("[missing_path]"), "实际: {err}");
    }

    /// 🔴 `handle_sandbox_reset` **整体**不进自动测试：真机调用有副作用（会杀
    /// 沙箱残留进程；容器栈层脏时走 runas 会弹 UAC）。它的可自动验证部分拆在
    /// 下面两个单元里：队列清理（clear_queue）与镜像探测（image_present）。
    #[test]
    fn image_present_false_for_a_name_that_cannot_exist() {
        assert!(!image_present("no-such-image-xyz-9q.exe"));
    }

    #[test]
    fn image_present_true_for_a_process_that_always_runs() {
        // explorer.exe 在任何交互会话里都在 —— 它不在 = 机器状态本身坏了
        assert!(image_present("explorer.exe"));
    }

    /// 🔴 `clear_queue` 必须连 `in\stop` 一起删：留着会让下一轮 agent 起手就退
    /// （agent 启动第一件事就是看见 stop 就优雅退出），症状 = send 全部超时。
    #[test]
    fn clear_queue_removes_stop_sentinel_and_protocol_files() {
        let root = std::env::temp_dir().join(format!("cu-queue-test-{}", std::process::id()));
        let (in_dir, out_dir) = send_dirs(root.to_str().unwrap()).unwrap();
        std::fs::write(in_dir.join("stop"), "").unwrap();
        std::fs::write(in_dir.join("cmd-1-2.json"), "{}").unwrap();
        std::fs::write(out_dir.join("res-cmd-1-2.json"), "{}").unwrap();
        // 不属于本协议的文件不许被误删
        std::fs::write(in_dir.join("keep-me.txt"), "x").unwrap();

        let (removed, err) = clear_queue(root.to_str().unwrap());

        assert!(err.is_empty(), "清队列不该报错: {err}");
        assert_eq!(removed, 3, "应删 stop + cmd + res 共 3 个");
        assert!(!in_dir.join("stop").exists(), "stop 哨兵必须被删");
        assert!(in_dir.join("keep-me.txt").exists(), "非协议文件必须保留");
        std::fs::remove_dir_all(&root).ok();
    }
}
