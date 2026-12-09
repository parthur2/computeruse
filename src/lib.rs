//! cu —— 桌面自动化 Sidecar（独立 Cargo 项目）
//!
//! 编译产物：memoc_cu.exe（NDJSON over stdio 的独立进程）。
//! 也可作为 lib 被其它 crate 依赖，提供桌面自动化能力。
//!
//! 模块结构：
//! - common: 内部公共类型（AppError/AppResult）
//! - security: 路径安全（PathScope）
//! - stubs: 主 crate 依赖桩（config/services/storage/utils）
//! - computeruse: 完整的桌面自动化实现

pub mod cli;
pub mod common;
pub mod compute_aumid;
// 效率模式（EcoQoS + Idle 优先级）：任务管理器「状态」列那片绿叶。
// 代价与关闭方式写在模块头 —— 自动化操作会变慢，设 MEMOCHAT_ECO_MODE=0 可关。
pub mod eco_mode;
pub mod security;
pub mod stubs;
pub mod computeruse;

// computeruse 内部通过 crate::utils、crate::services 等引用宿主模块；
// 独立编译时使用 stubs 提供的桩实现。
pub use stubs as utils;
pub use stubs as services;
pub use stubs as config;
pub use stubs as storage;

/// ⚠️ **已废弃 / 不是真值源**：这是早期从 LLMFlow 带过来的精简 schema
/// （22 个 action、6 个参数），早已与 [`computeruse::automation::DesktopAction`] 漂移
/// （连 `isolation_*` 都不在里面），且全仓没有任何调用点。
///
/// 给模型看的 schema 真值源在**宿主侧**（MemoChat 是 `src-tauri/src/computeruse/mod.rs`
/// 的 `r_c_use_schema()`，由跨 crate 守卫比对 `DesktopAction`）。本函数保留只为不破坏
/// 「作为 lib 被依赖」的旧接口 —— **不要照它维护，也不要假设它和宿主侧等价**。
pub fn computeruse_schemas() -> Vec<serde_json::Value> {
    vec![serde_json::json!({
        "name": "r_c_use",
        "description": "[桌面自动化] 截图、输入控制、文字识别、窗口管理、浏览器操作等",
        "parameters": {
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "description": "操作类型",
                    "enum": [
                        "capture", "find", "find_all", "click", "type", "key", "scroll", "drag",
                        "move_mouse", "wait", "list_windows", "find_window",
                        "ui_tree", "element_click", "element_set_value",
                        "run_script", "assert",
                        "browser_navigate", "browser_eval", "browser_snapshot",
                        "browser_click", "browser_type"
                    ]
                },
                "text": { "type": "string" },
                "x": { "type": "integer" },
                "y": { "type": "integer" },
                "target": { "type": "string" },
                "selector": { "type": "string" },
                "url": { "type": "string" }
            },
            "required": ["action"]
        }
    })]
}

/// 处理工具调用——调用 DesktopAutomation::execute，返回 JSON 值。
///
/// 信封同样由 [`computeruse::automation::encode_response`] 构造（与
/// `main.rs` 的 stdio 循环是同一个函数），所以这里的返回值形状与线上一致：
/// `{"success","error","data"}` 恰好一层。
///
/// 行为说明：`execute` 失败**不再**返回 `Err`，而是返回 `success: false` 的
/// 信封 —— 与线上路径对齐（调用方判 `success` 字段即可，不必分辨"传输错"与
/// "业务错"两种失败形态）。参数解析失败仍返回 `Err`：那是调用方自己的 bug。
pub fn handle_invoke(tool_name: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    if tool_name == "r_c_use" {
        use computeruse::automation::{DesktopAutomation, DesktopRequest, encode_response};
        let req: DesktopRequest = serde_json::from_value(args)
            .map_err(|e| format!("[computeruse] 参数解析失败: {e}"))?;
        Ok(encode_response(DesktopAutomation::execute(req)))
    } else {
        Err(format!("[computeruse] 未知工具: {tool_name}"))
    }
}
