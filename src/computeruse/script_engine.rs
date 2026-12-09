//! A-61 完整 JSONL 脚本引擎：变量 / 条件 / 循环 / 函数 / 错误处理 / 超时。
//!
//! r_c_use `run_script` 的统一执行入口（R3）。
//! 设计文档：`doc/product_archive/a61_script_engine.md` 第 2 节。
//! 语法要点：
//! - 每步是 JSON 对象，`action` 为子动作或脚本控制字（set_var / increment）。
//! - 控制字段：output / if / label / goto / define / params / body / call / args /
//!   return / set_var / increment / on_error。
//! - 变量：`$name`、`$name.prop`，字符串内自动替换。

use serde_json::Value;

use crate::common::AppResult;

mod actions;
mod condition;
mod dispatcher;
mod flow;
mod helpers;
mod types;
mod vars;

use dispatcher::ScriptContext;
use flow::ControlFlow;
pub use types::{DesktopAutomationConfig, ScriptLimits, ScriptResult};

// ─── 统一入口（R3） ────────────────────────────────────────────

/// 脚本引擎统一入口：执行 JSONL 步骤序列。
///
/// 兼容旧版「顺序步骤」脚本：无 if/label/变量时按无条件普通步骤依次执行。
pub fn execute_script(steps: &[Value], limits: &ScriptLimits) -> AppResult<ScriptResult> {
    let mut ctx = ScriptContext::new(limits);
    ctx.scan_labels(steps);
    let labels = ctx.labels.clone();
    let mut results = Vec::new();
    let mut script_error: Option<String> = None;
    let mut i = 0usize;

    while i < steps.len() {
        let step_no = i + 1;
        // A-63：stop 模式失败不丢弃已执行部分——记录失败原因后停止，
        // results 已含失败步骤条目与之前成功步骤，LLM 可见部分结果。
        let flow = match ctx.run_step(&steps[i], &labels, &mut results, step_no) {
            Ok(flow) => flow,
            Err(err) => {
                script_error = Some(err.to_string());
                break;
            }
        };
        // 长步骤（如 wait）完成后复查超时
        if let Err(err) = ctx.check_timeout() {
            script_error = Some(err.to_string());
            break;
        }
        i = match flow {
            ControlFlow::Next => i + 1,
            ControlFlow::Jump(idx) => idx,
            // 顶层 return 结束脚本
            ControlFlow::Return(_) => break,
        };
    }

    Ok(ScriptResult {
        steps_executed: results.len(),
        results,
        variables: Value::Object(
            ctx.vars
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        error: script_error,
    })
}

// ─── 单元测试（A-61 §7.1：SE-01 ~ SE-10） ─────────────────────

#[cfg(test)]
mod tests;
