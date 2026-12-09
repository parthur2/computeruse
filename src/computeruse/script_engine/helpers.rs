//! 自由辅助函数：函数体标签扫描 / 变量名提取 / 嵌套路径读写。

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::common::AppResult;

use super::flow::step_is;

// ─── 自由辅助函数 ──────────────────────────────────────────────

/// 扫描函数体标签位置（函数内 goto 使用）。
/// 注意：goto 步骤的 `label` 字段是跳转目标而非标签定义，必须排除。
pub(super) fn build_labels(body: &[Value]) -> BTreeMap<String, usize> {
    let mut labels = BTreeMap::new();
    for (i, step) in body.iter().enumerate() {
        if let Some(name) = step.get("label").and_then(Value::as_str) {
            if !step_is(step, "goto") {
                labels.insert(name.to_owned(), i);
            }
        }
    }
    labels
}

/// 提取变量名（`$name` 或 `$name.prop.prop`，仅 ASCII 标识符，返回字节切片）。
pub(super) fn take_var_name(s: &str) -> &str {
    let chars: Vec<char> = s.chars().collect();
    let mut end = 0usize;
    let mut expect_ident = true;
    for (i, &c) in chars.iter().enumerate() {
        if expect_ident {
            if c.is_ascii_alphabetic() || c == '_' {
                end = i + 1;
                expect_ident = false;
            } else {
                break;
            }
        } else if c.is_ascii_alphanumeric() || c == '_' {
            end = i + 1;
        } else if c == '.' {
            end = i + 1;
            expect_ident = true;
        } else {
            break;
        }
    }
    // 去除尾部点（如 "$a." 只取 "a"）；前缀均为 ASCII，字节索引安全（R35.1）
    if end > 0 && s.as_bytes()[end - 1] == b'.' {
        end -= 1;
    }
    // r35: end 仅在 ASCII 字符（字母/数字/_/.）处递增，遇非 ASCII 即 break，必为字符边界
    &s[..end]
}

/// 写嵌套 JSON 路径（`obj.pos.x = value`）。
pub(super) fn set_nested(obj: &mut Value, path: &str, value: Value) -> AppResult<()> {
    let parts: Vec<&str> = path.split('.').collect();
    let last = parts.len() - 1;
    let mut current = obj;
    for (i, part) in parts.iter().enumerate() {
        if !current.is_object() {
            *current = Value::Object(Map::new());
        }
        if i == last {
            current
                .as_object_mut()
                .unwrap()
                .insert(part.to_string(), value);
            return Ok(());
        }
        // 块作用域内取下一层引用，避免跨迭代持有可变借用
        current = {
            let map = current.as_object_mut().unwrap();
            map.entry(part.to_string())
                .or_insert_with(|| Value::Object(Map::new()))
        };
    }
    Ok(())
}

/// 读嵌套 JSON 路径（`v.pos.x`），缺失返回 null。
pub(super) fn get_nested(v: &Value, path: &str) -> Value {
    let mut current = v;
    for part in path.split('.') {
        match current.get(part) {
            Some(next) => current = next,
            None => return Value::Null,
        }
    }
    current.clone()
}

