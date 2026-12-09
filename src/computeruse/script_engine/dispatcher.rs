//! 执行上下文与单步分发：run_step / on_error 处理 / 控制字分发（R6）。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{AppError, AppResult};

use super::flow::{ControlFlow, step_is};
use super::types::{FunctionDef, ScriptLimits};

/// retry:N 每次重试间隔（毫秒）。
const RETRY_INTERVAL_MS: u64 = 500;

// ─── 执行上下文 ────────────────────────────────────────────────

/// 脚本执行上下文。
pub(super) struct ScriptContext<'a> {
    /// 安全上限
    pub(super) limits: &'a ScriptLimits,
    /// 全局变量表（`$name` / `$name.prop`）
    pub(super) vars: BTreeMap<String, Value>,
    /// 函数表
    pub(super) funcs: BTreeMap<String, FunctionDef>,
    /// 顶层标签位置
    pub(super) labels: BTreeMap<String, usize>,
    /// 迭代计数（防死循环）
    pub(super) iteration: usize,
    /// 函数调用深度（防递归爆炸）
    pub(super) depth: usize,
    /// 开始时间（整体超时）
    pub(super) started_at: Instant,
}

impl<'a> ScriptContext<'a> {
    pub(super) fn new(limits: &'a ScriptLimits) -> Self {
        Self {
            limits,
            vars: BTreeMap::new(),
            funcs: BTreeMap::new(),
            labels: BTreeMap::new(),
            iteration: 0,
            depth: 0,
            started_at: Instant::now(),
        }
    }

    /// 扫描顶层标签位置（goto 前向跳转需要）。
    /// 注意：goto 步骤的 `label` 字段是跳转目标而非标签定义，必须排除。
    pub(super) fn scan_labels(&mut self, steps: &[Value]) {
        for (i, step) in steps.iter().enumerate() {
            if let Some(name) = step.get("label").and_then(Value::as_str) {
                if !step_is(step, "goto") {
                    self.labels.insert(name.to_owned(), i);
                }
            }
        }
    }

    /// 执行单步（含 on_error=stop/continue/retry:N 处理）。
    pub(super) fn run_step(
        &mut self,
        step: &Value,
        labels: &BTreeMap<String, usize>,
        results: &mut Vec<Value>,
        step_no: usize,
    ) -> AppResult<ControlFlow> {
        let on_error = step
            .get("on_error")
            .and_then(Value::as_str)
            .unwrap_or("stop");

        match self.handle_step(step, labels, results, step_no) {
            Ok(flow) => Ok(flow),
            Err(err) => self.handle_failed_step(on_error, err, step, labels, results, step_no),
        }
    }

    /// 处理步骤失败：retry:N 重试 → continue 记录继续 → 默认 stop。
    pub(super) fn handle_failed_step(
        &mut self,
        on_error: &str,
        err: AppError,
        step: &Value,
        labels: &BTreeMap<String, usize>,
        results: &mut Vec<Value>,
        step_no: usize,
    ) -> AppResult<ControlFlow> {
        if let Some(rest) = on_error.strip_prefix("retry:") {
            let n = rest.trim().parse::<usize>().unwrap_or(0);
            for _ in 0..n {
                std::thread::sleep(Duration::from_millis(RETRY_INTERVAL_MS));
                match self.handle_step(step, labels, results, step_no) {
                    Ok(flow) => return Ok(flow),
                    Err(_) => continue,
                }
            }
        }
        let entry = json!({ "step": step_no, "success": false, "error": err.to_string() });
        results.push(entry);
        if on_error == "continue" {
            return Ok(ControlFlow::Next);
        }
        Err(err)
    }

    /// 单步分发：按控制字段分支拆分子函数（R6）。
    pub(super) fn handle_step(
        &mut self,
        step: &Value,
        labels: &BTreeMap<String, usize>,
        results: &mut Vec<Value>,
        step_no: usize,
    ) -> AppResult<ControlFlow> {
        self.bump_iteration()?;
        self.check_timeout()?;

        if step_is(step, "define") {
            return self.exec_define(step);
        }
        if step_is(step, "call") {
            if !self.condition_passes(step) {
                return Ok(ControlFlow::Next);
            }
            return self.exec_call(step, results, step_no);
        }
        // 条件求值失败视为 false（不阻塞脚本）
        if !self.condition_passes(step) {
            return Ok(ControlFlow::Next);
        }
        if step_is(step, "goto") {
            return self.exec_goto(step, labels);
        }
        if step_is(step, "return") {
            let value = step
                .get("return")
                .or_else(|| step.get("value"))
                .cloned()
                .unwrap_or(Value::Null);
            return Ok(ControlFlow::Return(self.eval_value(&value)));
        }
        if step.get("label").is_some() && step.get("action").is_none() {
            return Ok(ControlFlow::Next);
        }
        match step.get("action").and_then(Value::as_str) {
            Some("set_var") => self.exec_set_var(step),
            Some("increment") => self.exec_increment(step),
            _ => self.exec_action(step, results, step_no),
        }
    }

}
