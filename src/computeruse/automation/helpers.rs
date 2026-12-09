use super::*;
use crate::common::AppError;

impl DesktopAutomation {
    // ─── 辅助函数 ────────────────────────────────────────────────

    /// 解析窗口句柄（优先使用 hwnd，否则通过关键字查找）
    ///
    /// 🔴 本函数**只服务于窗口操控类动作**（激活 / 移动 / 改尺寸 / 最小化 / 最大化 /
    /// 恢复 / 关闭 / 置顶 —— 见 `automation/windows.rs` 的 8 个调用点），
    /// 这些都是危险行为，故过自身防护闸。
    /// 只读观测（列窗口 / 找窗口 / 截图 / UI 树）**不走本函数**，不受此闸限制。
    pub(super) fn resolve_window_hwnd(request: &DesktopRequest) -> AppResult<u64> {
        if let Some(hwnd) = request.hwnd {
            super::super::self_guard::guard_window(hwnd, "解析窗口句柄")?;
            return Ok(hwnd);
        }

        let keyword = request
            .keyword
            .as_deref()
            .or(request.window.as_deref())
            .ok_or_else(|| AppError::Storage("缺少 window/hwnd/keyword 参数".to_owned()))?;

        let result = super::super::window_manager::find_window(Some(keyword), None, None)?;

        if result.found {
            if let Some(window) = result.window {
                return Ok(window.hwnd);
            }
        }

        Err(AppError::Storage(format!("未找到窗口: {keyword}")))
    }

    /// 查找文字位置（内部辅助；支持屏幕或窗口内查找）
    pub(super) fn find_text_position(
        target: &str,
        screen_id: Option<u32>,
        hwnd: Option<u64>,
    ) -> AppResult<super::super::ocr_adapter::FindResult> {
        let temp_path = Self::capture_to_temp(screen_id, hwnd)?;
        let result =
            super::super::ocr_adapter::find_text_in_image(temp_path.to_str().unwrap_or_default(), target)?;
        let _ = std::fs::remove_file(temp_path);
        Ok(result)
    }
}

/// 把 `["KEY=VALUE", ...]` 解析成环境变量对。
///
/// 🔴 格式不对的条目**直接忽略**（宁可少传，不要传坏）：一个写错的 `KEY=VALUE`
///    传给子进程可能让它的配置解析整体失败，比不传更难查。
/// 🔴 **键去掉首尾空白，值原样保留**（值里可能刻意带空格，不能顺手 trim）。
/// 🔴 这是**唯一**的 `KEY=VALUE` 解析入口：`launch_app`（普通启动）与
///    `isolation_launch`（隐藏桌面启动）都要用 ⇒ 口径必须一致，不能各写一份。
pub(crate) fn parse_env_pairs(items: &[String]) -> Vec<(String, String)> {
    items
        .iter()
        .filter_map(|item| {
            item.split_once('=')
                .map(|(k, v)| (k.trim().to_owned(), v.to_owned()))
                .filter(|(k, _)| !k.is_empty())
        })
        .collect()
}

/// 把 `project_root` 盖到**每个脚本步骤**上。
///
/// 为什么要逐条写：脚本引擎把每一行独立反序列化成 `DesktopRequest`
/// （`script_engine::actions::exec_action`），**不继承** `run_script` 外层的任何字段。
/// 缺了这一步，脚本里的 `capture` 就不知道项目根在哪，只能落到临时目录。
///
/// 为什么要覆盖而不是「有就留着」：脚本是模型写的 —— 允许它自带 `project_root`
/// 等于让它挑落盘目录。默认值朴素地把图塞进别的地方，比给出一把写任意目录的钥匙安全。
pub(crate) fn with_project_root(steps: &[serde_json::Value], root: Option<&str>) -> Vec<serde_json::Value> {
    let Some(root) = root.map(str::trim).filter(|s| !s.is_empty()) else {
        return steps.to_vec();
    };
    steps
        .iter()
        .map(|step| {
            let mut next = step.clone();
            if let Some(map) = next.as_object_mut() {
                map.insert("project_root".to_owned(), serde_json::json!(root));
            }
            next
        })
        .collect()
}
