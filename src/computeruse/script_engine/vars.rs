//! 变量表读写与字符串替换：条件求值入口 / 迭代与超时 / `$var` 替换。

use serde_json::{Map, Value};

use crate::common::{AppError, AppResult};

use super::condition::CondParser;
use super::dispatcher::ScriptContext;
use super::helpers::{get_nested, set_nested, take_var_name};

impl<'a> ScriptContext<'a> {
    /// 条件判断：if 为空视为通过；求值失败视为 false。
    pub(super) fn condition_passes(&self, step: &Value) -> bool {
        match step.get("if").and_then(Value::as_str) {
            Some(cond) => self.eval_condition(cond),
            None => true,
        }
    }

    /// 求值条件表达式（语法错误 / 解析失败 → false）。
    pub(super) fn eval_condition(&self, cond: &str) -> bool {
        CondParser::new(cond, &self.vars).eval_root()
    }

    /// 迭代计数递增（防死循环强约束，R35 不阻断单步执行）。
    pub(super) fn bump_iteration(&mut self) -> AppResult<()> {
        self.iteration += 1;
        if self.iteration > self.limits.max_iterations {
            return Err(AppError::Storage(format!(
                "脚本执行超过最大迭代次数 {}",
                self.limits.max_iterations
            )));
        }
        Ok(())
    }

    /// 整体超时检查（timeout_ms）。
    pub(super) fn check_timeout(&mut self) -> AppResult<()> {
        if self.limits.timeout_ms > 0
            && self.started_at.elapsed().as_millis() as u64 >= self.limits.timeout_ms
        {
            return Err(AppError::Storage(format!(
                "脚本执行超时（{}ms）",
                self.limits.timeout_ms
            )));
        }
        Ok(())
    }

    /// 求值单值：字符串做变量替换，其余原样返回。
    pub(super) fn eval_value(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.substitute_vars(s)),
            other => other.clone(),
        }
    }

    /// 写入变量（支持 `$pos` 与 `$pos.position.x` 嵌套路径）。
    pub(super) fn set_var_path(&mut self, raw: &str, value: Value) -> AppResult<()> {
        let path = raw.trim_start_matches('$');
        if path.is_empty() {
            return Ok(());
        }
        if let Some((head, rest)) = path.split_once('.') {
            let obj = self
                .vars
                .entry(head.to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            set_nested(obj, rest, value)?;
        } else {
            self.vars.insert(path.to_owned(), value);
        }
        Ok(())
    }

    /// 读取变量（支持 `$name` 与 `$name.prop` 嵌套路径，缺失返回 null）。
    pub(super) fn get_var(&self, name: &str) -> Value {
        if let Some(v) = self.vars.get(name) {
            return v.clone();
        }
        if let Some((head, rest)) = name.split_once('.') {
            if let Some(v) = self.vars.get(head) {
                return get_nested(v, rest);
            }
        }
        Value::Null
    }

    /// 变量转字符串（缺失 / null → 空串）。
    pub(super) fn var_to_string(&self, name: &str) -> String {
        match self.get_var(name) {
            Value::String(s) => s,
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }

    /// 字符串内变量替换：`$name` / `$name.prop`（仅 ASCII 变量名）。
    ///
    /// 🔴 `$$` = 字面 `$`（转义）。**两级脚本嵌套时必需**：宿主侧引擎会先替换
    ///    自己那层的 `$var`，沙箱里那份 `payload` 又是给**客户机**引擎二次替换的
    ///    字符串 —— 不转义的话，客户机侧的 `$btn.element_id` 会被宿主吃掉
    ///    变成空串（2026-10-13 真机实测：语义点击链断在这一步）。
    pub(super) fn substitute_vars(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(pos) = rest.find('$') {
            // r35: $ 为单字节 ASCII，其字节索引必为字符边界
            out.push_str(&rest[..pos]);
            // r35: $ 为单字节 ASCII，+1 后仍为字符边界
            let tail = &rest[pos + 1..];
            if tail.starts_with('$') {
                // 转义：`$$` → 字面 `$`，不查变量表
                out.push('$');
                rest = &tail[1..];
                continue;
            }
            let name = take_var_name(tail);
            if name.is_empty() {
                out.push('$');
                rest = tail;
            } else {
                out.push_str(&self.var_to_string(name));
                // r35: name 仅含 ASCII（字母/数字/_/.），字节长度即字符边界
                rest = &tail[name.len()..];
            }
        }
        out.push_str(rest);
        out
    }

    /// 构造子动作请求：剔除脚本控制字段并做字符串内变量替换。
    pub(super) fn substitute_step(&self, step: &Value) -> Value {
        let mut out = step.clone();
        if let Some(obj) = out.as_object_mut() {
            // 控制字段不参与子动作反序列化，剔除后统一变量替换
            for key in ["if", "output", "on_error"] {
                obj.remove(key);
            }
        }
        self.substitute_all_strings(&mut out);
        out
    }

    /// 递归替换 JSON 中所有字符串的 `$var`。
    pub(super) fn substitute_all_strings(&self, v: &mut Value) {
        match v {
            Value::String(s) => {
                *s = self.substitute_vars(s);
            }
            Value::Array(arr) => {
                for item in arr.iter_mut() {
                    self.substitute_all_strings(item);
                }
            }
            Value::Object(map) => {
                for item in map.values_mut() {
                    self.substitute_all_strings(item);
                }
            }
            _ => {}
        }
    }
}
