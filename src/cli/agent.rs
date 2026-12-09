//! `cu -agent=<工作目录>`：沙箱客户机内的命令队列执行引擎。
//!
//! ## 为什么要有它
//!
//! Windows Sandbox 的 `wsb exec` 拿不回 stdout（官方文档原文），22H2 连 wsb CLI
//! 都没有 —— 宿主想**逐条驱动**客户机内的桌面自动化，唯一通道是映射文件夹。
//! 本模式让沙箱内的 cu 常驻：轮询 `in\` 里的命令文件、执行、把结果写回 `out\`。
//!
//! ## 协议（与 `automation/sandbox.rs` 的 `sandbox_send` 成对）
//!
//! ```text
//! in\cmd-<millis>-<pid>.json   宿主写；内容 = 一条完整的 DesktopRequest JSON
//! out\res-<同名>.json          客户机写（.tmp → rename）；内容 = 线上信封
//!                              （encode_response 的三字段形状）
//! in\stop                      任意一方放这个文件 = agent 优雅退出
//! ```
//!
//! 🔴 单写单读：宿主只写 `in\`，agent 只写 `out\`；命令执行完就删，
//!    保证 `in\` 里没有第二消费者。
//!
//! ## 被测程序
//!
//! `-app=<exe>`：agent 起循环**前**拉起被测程序（同一客户机，正常桌面），
//! 退出时杀掉它的进程树 —— 沙箱整体销毁是兜底，这里是主动收尾。

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::computeruse::automation::{
    encode_response, DesktopAutomation, DesktopRequest,
};

/// 轮询间隔（毫秒）
const POLL_MS: u64 = 300;

/// agent 主循环。返回进程退出码（0 = 正常停；1 = 起被测程序失败）。
pub fn run_agent(args: &super::CliArgs) -> i32 {
    let Some(work_dir) = args.agent.as_deref() else {
        return 1;
    };
    let root = PathBuf::from(work_dir);
    let in_dir = root.join("in");
    let out_dir = root.join("out");
    if let Err(e) = std::fs::create_dir_all(&in_dir).and_then(|_| std::fs::create_dir_all(&out_dir))
    {
        eprintln!("[cu-agent] 建队列目录失败: {e}");
        return 1;
    }
    eprintln!(
        "[cu-agent] started, work={} in={} out={} app={:?}",
        root.display(),
        in_dir.display(),
        out_dir.display(),
        args.app
    );

    // 被测程序：先拉起，退出时收尾（进程句柄留在这里，收尾在 bottom）
    let mut app_child = args.app.as_deref().and_then(|exe| launch_app(exe, &root));

    // 就绪握手：宿主的驱动脚本轮询这个文件（映射文件夹无文件通知，只能轮询）；
    // 出现 = agent 在收命令了。写 .tmp 再 rename，宿主读不到半截文件。
    let ready = out_dir.join("ready.json");
    let ready_tmp = out_dir.join("ready.json.tmp");
    let _ = std::fs::write(
        &ready_tmp,
        format!(
            "{{\"pid\":{},\"time_millis\":{}}}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or_default()
        ),
    );
    let _ = std::fs::rename(&ready_tmp, &ready);

    let code = drain_loop(&in_dir, &out_dir, args.project_root.as_deref());

    let _ = std::fs::remove_file(&ready);
    if let Some(mut child) = app_child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
    eprintln!("[cu-agent] exited");
    code
}

/// 拉起被测程序（工作目录 = 共享根，首启动数据根随之落在映射目录，宿主可查）。
fn launch_app(exe: &str, work_root: &Path) -> Option<std::process::Child> {
    match std::process::Command::new(exe)
        .current_dir(work_root)
        .spawn()
    {
        Ok(child) => {
            eprintln!("[cu-agent] app launched pid={} exe={}", child.id(), exe);
            Some(child)
        }
        Err(e) => {
            eprintln!("[cu-agent] 起被测程序失败（{e}）：{exe}");
            None
        }
    }
}

/// 主循环：扫命令 → 执行 → 写结果 → 删命令。返回退出码。
fn drain_loop(in_dir: &Path, out_dir: &Path, project_root: Option<&str>) -> i32 {
    loop {
        if in_dir.join("stop").is_file() {
            let _ = std::fs::remove_file(in_dir.join("stop"));
            return 0;
        }
        let Ok(entries) = std::fs::read_dir(in_dir) else {
            std::thread::sleep(Duration::from_millis(POLL_MS));
            continue;
        };
        let mut cmds: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension().and_then(|s| s.to_str()) == Some("json")
                    && p.file_stem()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.starts_with("cmd-"))
            })
            .collect();
        cmds.sort();
        for cmd in cmds {
            execute_one(&cmd, out_dir, project_root);
        }
        std::thread::sleep(Duration::from_millis(POLL_MS));
    }
}

/// 执行一条命令并把结果落到 `out\res-<同名>.json`（`.tmp` → rename）。
///
/// 🔴 任何失败（读不到、解析不了、执行出错）都**必须**写一条失败结果 ——
///    宿主的 `sandbox_send` 在轮询这个文件，不回话它就空等到超时。
fn execute_one(cmd_path: &Path, out_dir: &Path, project_root: Option<&str>) {
    let Some(stem) = cmd_path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    let response = std::fs::read_to_string(cmd_path)
        .map_err(|e| format!("读命令文件失败: {e}"))
        .and_then(|text| {
            inject_project_root(&text, project_root)
        })
        .and_then(|text| {
            serde_json::from_str::<DesktopRequest>(&text)
                .map_err(|e| format!("DesktopRequest 解析失败（字段名对吗？）: {e}"))
        })
        .map_or_else(
            |err| serde_json::json!({ "success": false, "error": err, "data": null }),
            |request| encode_response(DesktopAutomation::execute(request)),
        );

    let res_path = out_dir.join(format!("res-{stem}.json"));
    let tmp = out_dir.join(format!("res-{stem}.json.tmp"));
    if let Err(e) =
        std::fs::write(&tmp, serde_json::to_string(&response).unwrap_or_default())
    {
        eprintln!("[cu-agent] 写结果失败（{}）: {e}", res_path.display());
        return;
    }
    if std::fs::rename(&tmp, &res_path).is_err() {
        // 已有同名结果（宿主重发同 seq）时 rename 会失败 —— 覆盖它
        let _ = std::fs::remove_file(&res_path);
        let _ = std::fs::rename(&tmp, &res_path);
    }
    let _ = std::fs::remove_file(cmd_path);
    eprintln!("[cu-agent] served {stem}");
}

/// 给命令 JSON 注入 `-project-root`（capture 的截图落盘根 = 映射目录）。
///
/// 🔴 覆盖而不是「没有才填」：与 CLI 脚本引擎同一条安全口径 ——
///    命令是外部给的，落盘目录由 agent 的启动参数说了算。
fn inject_project_root(text: &str, project_root: Option<&str>) -> Result<String, String> {
    let Some(root) = project_root.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(text.to_owned());
    };
    let mut value: Value =
        serde_json::from_str(text).map_err(|e| format!("JSON 解析失败: {e}"))?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("project_root".to_owned(), Value::from(root));
    }
    serde_json::to_string(&value).map_err(|e| format!("JSON 重编码失败: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// project_root 注入必须**覆盖**命令里自带的同名键（安全口径）
    #[test]
    fn project_root_overrides_the_command_own_value() {
        let out = inject_project_root(
            r#"{"action":"capture","project_root":"C:/Windows"}"#,
            Some("D:/share"),
        )
        .unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["project_root"], "D:/share");
    }

    /// 没给 project_root 时命令必须原样通过
    #[test]
    fn command_passes_through_without_project_root() {
        let text = r#"{"action":"wait","duration":1}"#;
        assert_eq!(inject_project_root(text, None).unwrap(), text);
    }

    /// 坏 JSON 要报错而不是吞掉 —— agent 侧报错才能变成 out\ 里的失败结果
    #[test]
    fn broken_json_is_an_error_not_a_silent_pass() {
        assert!(inject_project_root("{oops", Some("D:/share")).is_err());
    }
}
