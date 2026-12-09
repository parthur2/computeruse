//! 系统级动作：`process_list` / `process_stop`（进程）与 `clipboard_get` / `clipboard_set`（剪贴板）。

use serde_json::json;

use super::*;
use crate::common::AppError;

impl DesktopAutomation {
    /// 列出进程：pid / 父 pid / 名字 / 路径 / 窗口数 / 是否受保护。
    ///
    /// 🔴 **只读观测一律放行**：受保护进程照样列得出来，只是标 `protected: true`
    ///    —— 与窗口列表同一口径（看得见、动不得），免得模型换个工具反复试。
    pub(super) fn handle_process_list(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let filter = request.name.as_deref();
        let processes = super::super::sys_process::list_processes(filter)?;
        let count = processes.len();
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "count": count,
                "filter": filter.unwrap_or_default(),
                "processes": processes,
            })),
            error: None,
        })
    }

    /// 终止进程：pid 必填；force = 强杀；tree = 连子孙一起。
    ///
    /// 🔴 危险行为 ⇒ 闸在 `sys_process::stop_process` 里（宿主 pid 名单 + 父进程保护）。
    pub(super) fn handle_process_stop(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let pid = request.pid.ok_or_else(|| {
            AppError::Storage(
                "[missing_pid] computer_process_stop 需要 pid（用 computer_process action=process_list 查）"
                    .to_owned(),
            )
        })?;
        let force = request.force.unwrap_or(false);
        let tree = request.tree.unwrap_or(false);
        // 🔴 入口就过宿主保护闸（动手那一层还会再过一次 ⇒ 纵深防御）。
        super::super::parent_guard::guard_process_stop(pid)?;
        let report = super::super::sys_process::stop_process(pid, force, tree)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "report": report,
                "note": if force {
                    "force=true：直接强杀（不经过保存提示）。"
                } else {
                    "force=false：先发 WM_CLOSE 让它自己退；仍在 running 里就说明没退，再来一次带 force=true。"
                },
            })),
            error: None,
        })
    }

    /// 读剪贴板文本（只读观测）。
    ///
    /// 🔴 读的是**用户自己的剪贴板** ⇒ 可能含敏感内容（密码、验证码）。
    ///    这是「读界面文字」这件事本身的性质，不是本动作引入的 —— 模型本来就能看到屏幕。
    pub(super) fn handle_clipboard_get(_request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let text = super::super::clipboard::clipboard_get()?;
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "text": text,
                "chars": text.chars().count(),
                "empty": text.is_empty(),
            })),
            error: None,
        })
    }

    /// 写剪贴板（回包**不回显内容** —— 写什么不重要，写成功没有才重要）。
    pub(super) fn handle_clipboard_set(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let text = request.text.as_deref().unwrap_or_default();
        super::super::clipboard::clipboard_set(text)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "written": true,
                "chars": text.chars().count(),
                "note": "已替换剪贴板内容（原内容不保留）",
            })),
            error: None,
        })
    }
}
