//! 步骤执行实现：define / call / goto / set_var / increment / 子动作分发。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::common::{AppError, AppResult};
use crate::computeruse::automation::{DesktopAutomation, DesktopRequest};

use super::dispatcher::ScriptContext;
use super::flow::ControlFlow;
use super::helpers::build_labels;
use super::types::FunctionDef;

impl<'a> ScriptContext<'a> {
    /// 定义函数（define + params + body）。
    pub(super) fn exec_define(&mut self, step: &Value) -> AppResult<ControlFlow> {
        // 兼容 `{"define":"fn"}` 与 `{"action":"define","name":"fn"}` 两种写法
        let name = step
            .get("define")
            .and_then(Value::as_str)
            .or_else(|| step.get("name").and_then(Value::as_str))
            .ok_or_else(|| AppError::Storage("define 缺少函数名".to_owned()))?;
        let params = step
            .get("params")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let body = step
            .get("body")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let labels = build_labels(&body);
        self.funcs.insert(
            name.to_owned(),
            FunctionDef {
                params,
                body,
                labels,
            },
        );
        Ok(ControlFlow::Next)
    }

    /// 调用函数（call + args），output 接收返回值。
    pub(super) fn exec_call(
        &mut self,
        step: &Value,
        results: &mut Vec<Value>,
        step_no: usize,
    ) -> AppResult<ControlFlow> {
        // 兼容 `{"call":"fn"}` 与 `{"action":"call","name":"fn"}` 两种写法
        let name = step
            .get("call")
            .and_then(Value::as_str)
            .or_else(|| step.get("name").and_then(Value::as_str))
            .ok_or_else(|| AppError::Storage("call 缺少函数名".to_owned()))?;
        let func = self
            .funcs
            .get(name)
            .cloned()
            .ok_or_else(|| AppError::Storage(format!("未定义函数: {name}")))?;

        // 递归深度防护（max_depth）
        if self.depth >= self.limits.max_depth {
            return Err(AppError::Storage(format!(
                "函数调用深度超过上限 {}",
                self.limits.max_depth
            )));
        }

        let args = step.get("args").cloned().unwrap_or_else(|| json!({}));
        let saved = self.bind_params(&func, &args);
        self.depth += 1;
        let ret = self.run_block(&func);
        self.depth -= 1;
        self.restore_params(saved);

        let ret_value = ret?;
        if let Some(out) = step.get("output").and_then(Value::as_str) {
            self.set_var_path(out, ret_value.clone())?;
        }
        results.push(json!({
            "step": step_no,
            "success": true,
            "data": ret_value,
            "call": name,
        }));
        Ok(ControlFlow::Next)
    }

    /// 绑定函数参数（进入函数前保存旧值，动态作用域）。
    pub(super) fn bind_params(&mut self, func: &FunctionDef, args: &Value) -> Vec<(String, Option<Value>)> {
        let mut saved = Vec::new();
        let Some(obj) = args.as_object() else {
            return saved;
        };
        for param in &func.params {
            if let Some(arg) = obj.get(param) {
                let arg = self.eval_value(arg);
                let prev = self.vars.remove(param);
                self.vars.insert(param.clone(), arg);
                saved.push((param.clone(), prev));
            }
        }
        saved
    }

    /// 恢复函数调用前的参数旧值。
    pub(super) fn restore_params(&mut self, saved: Vec<(String, Option<Value>)>) {
        for (name, prev) in saved {
            match prev {
                Some(v) => {
                    self.vars.insert(name, v);
                }
                None => {
                    self.vars.remove(&name);
                }
            }
        }
    }

    /// 执行函数体，返回 return 值（无 return 时为 null）。
    pub(super) fn run_block(&mut self, func: &FunctionDef) -> AppResult<Value> {
        let labels = func.labels.clone();
        let mut inner_results = Vec::new();
        let mut i = 0usize;
        while i < func.body.len() {
            let flow = self.handle_step(&func.body[i], &labels, &mut inner_results, 0)?;
            i = match flow {
                ControlFlow::Next => i + 1,
                ControlFlow::Jump(idx) => idx,
                ControlFlow::Return(v) => return Ok(v),
            };
        }
        Ok(Value::Null)
    }

    /// 跳转到标签（label + goto 实现循环）。
    pub(super) fn exec_goto(
        &mut self,
        step: &Value,
        labels: &BTreeMap<String, usize>,
    ) -> AppResult<ControlFlow> {
        // 兼容 `{"goto":"label"}` 与 `{"action":"goto","label":"label"}` 两种写法
        let label = step
            .get("goto")
            .and_then(Value::as_str)
            .or_else(|| step.get("label").and_then(Value::as_str))
            .ok_or_else(|| AppError::Storage("goto 缺少 label".to_owned()))?;
        let idx = labels
            .get(label)
            .copied()
            .ok_or_else(|| AppError::Storage(format!("goto 目标标签不存在: {label}")))?;
        Ok(ControlFlow::Jump(idx))
    }

    /// set_var：name + value 写入变量。
    pub(super) fn exec_set_var(&mut self, step: &Value) -> AppResult<ControlFlow> {
        let name = step
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Storage("set_var 缺少 name".to_owned()))?;
        let value = step.get("value").cloned().unwrap_or(Value::Null);
        let value = self.eval_value(&value);
        self.set_var_path(name, value)?;
        Ok(ControlFlow::Next)
    }

    /// increment：name + value（默认 1）累加变量。
    pub(super) fn exec_increment(&mut self, step: &Value) -> AppResult<ControlFlow> {
        let name = step
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Storage("increment 缺少 name".to_owned()))?;
        let delta = step.get("value").and_then(Value::as_i64).unwrap_or(1);
        let current = self.get_var(name);
        let next = match current {
            Value::Number(n) => n.as_i64().unwrap_or(0) + delta,
            Value::String(s) => s.parse::<i64>().unwrap_or(0) + delta,
            _ => delta,
        };
        self.set_var_path(name, Value::from(next))?;
        Ok(ControlFlow::Next)
    }

    /// 执行子动作（反序列化为 DesktopRequest 后交给 DesktopAutomation）。
    pub(super) fn exec_action(
        &mut self,
        step: &Value,
        results: &mut Vec<Value>,
        step_no: usize,
    ) -> AppResult<ControlFlow> {
        let resolved = self.substitute_step(step);
        let request: DesktopRequest = serde_json::from_value(resolved)
            .map_err(|e| AppError::Storage(format!("步骤 {step_no} 参数解析失败: {e}")))?;

        let response = DesktopAutomation::execute(request)?;
        if !response.success {
            let msg = response
                .error
                .unwrap_or_else(|| "子动作执行失败".to_owned());
            return Err(AppError::Storage(msg));
        }
        let data = response.data.unwrap_or(Value::Null);

        // output 将子动作结果写入变量
        if let Some(out) = step.get("output").and_then(Value::as_str) {
            self.set_var_path(out, data.clone())?;
        }
        results.push(json!({ "step": step_no, "success": true, "data": data }));
        Ok(ControlFlow::Next)
    }

}
