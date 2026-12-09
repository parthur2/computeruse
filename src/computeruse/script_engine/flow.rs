//! 单步控制流（Next / Jump / Return）与控制字识别。

use serde_json::Value;

// ─── 控制流 ────────────────────────────────────────────────────

/// 单步执行结果的控制流指示。
pub(super) enum ControlFlow {
    /// 顺序执行下一步
    Next,
    /// 跳转到标签位置（步骤索引）
    Jump(usize),
    /// 从当前执行块返回（函数 return / 顶层 return 结束脚本）
    Return(Value),
}

/// 判断步骤是否属于指定脚本控制字。
/// 兼容直接字段（`{"goto":"label"}`）与 action 控制字（`{"action":"goto","label":"label"}`）两种写法。
pub(super) fn step_is(step: &Value, control: &str) -> bool {
    step.get(control).is_some() || step.get("action").and_then(Value::as_str) == Some(control)
}

