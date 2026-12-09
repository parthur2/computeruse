//! 条件表达式求值器：递归下降解析 + 求值（`== != < > <= >=` / `&& || !` / 括号）。

use std::collections::BTreeMap;

use serde_json::Value;

use super::helpers::get_nested;

// ─── 条件表达式求值器 ──────────────────────────────────────────

/// 条件表达式 AST。
enum CondExpr {
    /// 裸值（操作数无比较符）
    Value(Value),
    /// 比较运算（op: == != < > <= >=）
    Cmp(String, Value, Value),
    /// 逻辑非
    Not(Box<CondExpr>),
    /// 逻辑与
    And(Box<CondExpr>, Box<CondExpr>),
    /// 逻辑或
    Or(Box<CondExpr>, Box<CondExpr>),
}

/// 条件表达式递归下降解析器（支持 `== != < > <= >=`、`&& || !`、括号）。
pub(super) struct CondParser<'a> {
    chars: Vec<char>,
    pos: usize,
    vars: &'a BTreeMap<String, Value>,
}

impl<'a> CondParser<'a> {
    pub(super) fn new(input: &str, vars: &'a BTreeMap<String, Value>) -> Self {
        Self {
            chars: input.chars().collect(),
            pos: 0,
            vars,
        }
    }

    /// 求值入口：解析失败一律返回 false（不阻塞脚本）。
    pub(super) fn eval_root(&mut self) -> bool {
        self.skip_ws();
        match self.parse_or() {
            Some(expr) => self.eval_expr(&expr),
            None => false,
        }
    }

    fn eval_expr(&self, expr: &CondExpr) -> bool {
        match expr {
            CondExpr::Value(v) => truthy(v),
            CondExpr::Cmp(op, l, r) => match op.as_str() {
                "==" => values_equal(l, r),
                "!=" => !values_equal(l, r),
                "<" => compare(l, r) == Some(std::cmp::Ordering::Less),
                ">" => compare(l, r) == Some(std::cmp::Ordering::Greater),
                "<=" => matches!(
                    compare(l, r),
                    Some(std::cmp::Ordering::Less) | Some(std::cmp::Ordering::Equal)
                ),
                ">=" => matches!(
                    compare(l, r),
                    Some(std::cmp::Ordering::Greater) | Some(std::cmp::Ordering::Equal)
                ),
                _ => false,
            },
            CondExpr::Not(inner) => !self.eval_expr(inner),
            CondExpr::And(l, r) => self.eval_expr(l) && self.eval_expr(r),
            CondExpr::Or(l, r) => self.eval_expr(l) || self.eval_expr(r),
        }
    }

    fn parse_or(&mut self) -> Option<CondExpr> {
        let mut left = self.parse_and()?;
        loop {
            self.skip_ws();
            if self.peek() == Some('|') && self.peek2() == Some('|') {
                self.pos += 2;
                let right = self.parse_and()?;
                left = CondExpr::Or(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        Some(left)
    }

    fn parse_and(&mut self) -> Option<CondExpr> {
        let mut left = self.parse_not()?;
        loop {
            self.skip_ws();
            if self.peek() == Some('&') && self.peek2() == Some('&') {
                self.pos += 2;
                let right = self.parse_not()?;
                left = CondExpr::And(Box::new(left), Box::new(right));
            } else {
                break;
            }
        }
        Some(left)
    }

    fn parse_not(&mut self) -> Option<CondExpr> {
        self.skip_ws();
        if self.peek() == Some('!') {
            self.pos += 1;
            let inner = self.parse_not()?;
            return Some(CondExpr::Not(Box::new(inner)));
        }
        self.parse_comparison()
    }

    fn parse_comparison(&mut self) -> Option<CondExpr> {
        self.skip_ws();
        let left = self.parse_operand()?;
        self.skip_ws();
        match self.try_parse_cmp_op() {
            Some(op) => {
                let right = self.parse_operand()?;
                Some(CondExpr::Cmp(op.to_owned(), left, right))
            }
            None => Some(CondExpr::Value(left)),
        }
    }

    fn try_parse_cmp_op(&mut self) -> Option<&'static str> {
        self.skip_ws();
        let c1 = self.peek()?;
        let c2 = self.peek2();
        match (c1, c2) {
            ('=', Some('=')) => {
                self.pos += 2;
                Some("==")
            }
            ('!', Some('=')) => {
                self.pos += 2;
                Some("!=")
            }
            ('<', Some('=')) => {
                self.pos += 2;
                Some("<=")
            }
            ('>', Some('=')) => {
                self.pos += 2;
                Some(">=")
            }
            ('<', _) => {
                self.pos += 1;
                Some("<")
            }
            ('>', _) => {
                self.pos += 1;
                Some(">")
            }
            _ => None,
        }
    }

    fn parse_operand(&mut self) -> Option<Value> {
        self.skip_ws();
        match self.peek()? {
            '(' => {
                self.pos += 1;
                let expr = self.parse_or()?;
                self.skip_ws();
                if self.peek() == Some(')') {
                    self.pos += 1;
                }
                Some(Value::Bool(self.eval_expr(&expr)))
            }
            '\'' | '"' => self.parse_quoted_string(),
            '$' => self.parse_variable(),
            c if c.is_ascii_digit() || c == '-' => self.parse_number(),
            _ => self.parse_bareword(),
        }
    }

    fn parse_quoted_string(&mut self) -> Option<Value> {
        let quote = self.peek()?;
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.chars.len() {
            let c = self.chars[self.pos];
            if c == quote {
                self.pos += 1;
                return Some(Value::String(out));
            }
            out.push(c);
            self.pos += 1;
        }
        None
    }

    fn parse_variable(&mut self) -> Option<Value> {
        self.pos += 1; // 跳过 $
        let name = self.take_ident();
        if name.is_empty() {
            return None;
        }
        Some(resolve_var(self.vars, &name))
    }

    fn parse_number(&mut self) -> Option<Value> {
        let start = self.pos;
        while self.pos < self.chars.len()
            && (self.chars[self.pos].is_ascii_digit()
                || self.chars[self.pos] == '-'
                || self.chars[self.pos] == '.')
        {
            self.pos += 1;
        }
        // r35: Vec<char> 元素切片非字节截断（R35.1 扫描误报）
        let text: String = self.chars[start..self.pos].iter().collect();
        if let Ok(i) = text.parse::<i64>() {
            return Some(Value::from(i));
        }
        if let Ok(f) = text.parse::<f64>() {
            return Some(Value::from(f));
        }
        None
    }

    fn parse_bareword(&mut self) -> Option<Value> {
        let start = self.pos;
        while self.pos < self.chars.len() {
            let c = self.chars[self.pos];
            if c.is_whitespace()
                || matches!(
                    c,
                    '&' | '|' | '=' | '!' | '<' | '>' | '(' | ')' | '\'' | '"'
                )
            {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        // r35: Vec<char> 元素切片非字节截断（R35.1 扫描误报）
        let text: String = self.chars[start..self.pos].iter().collect();
        match text.as_str() {
            "true" => Some(Value::Bool(true)),
            "false" => Some(Value::Bool(false)),
            "null" => Some(Value::Null),
            _ => Some(Value::String(text)),
        }
    }

    /// 提取标识符（含点号路径，如 `pos.position.x`）。
    fn take_ident(&mut self) -> String {
        let mut out = String::new();
        let mut expect_first = true;
        while self.pos < self.chars.len() {
            let c = self.chars[self.pos];
            if expect_first {
                if c.is_ascii_alphabetic() || c == '_' {
                    out.push(c);
                    self.pos += 1;
                    expect_first = false;
                } else {
                    break;
                }
            } else if c.is_ascii_alphanumeric() || c == '_' {
                out.push(c);
                self.pos += 1;
            } else if c == '.' {
                out.push(c);
                self.pos += 1;
                expect_first = true;
            } else {
                break;
            }
        }
        if out.ends_with('.') {
            out.pop();
        }
        out
    }

    fn skip_ws(&mut self) {
        while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek2(&self) -> Option<char> {
        self.chars.get(self.pos + 1).copied()
    }
}

/// 变量解析（`name` / `name.prop`，缺失返回 null）。
fn resolve_var(vars: &BTreeMap<String, Value>, name: &str) -> Value {
    if let Some(v) = vars.get(name) {
        return v.clone();
    }
    if let Some((head, rest)) = name.split_once('.') {
        if let Some(v) = vars.get(head) {
            return get_nested(v, rest);
        }
    }
    Value::Null
}

/// 值真值判断。
fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

/// 值相等判断（`==` / `!=`）。
fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => numbers_equal(x, y),
        (Value::String(x), Value::String(y)) => x == y,
        _ => false,
    }
}

/// 数值相等（兼容 i64 / u64 / f64 混合）。
fn numbers_equal(x: &serde_json::Number, y: &serde_json::Number) -> bool {
    if let (Some(a), Some(b)) = (x.as_i64(), y.as_i64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (x.as_u64(), y.as_u64()) {
        return a == b;
    }
    if let (Some(a), Some(b)) = (x.as_f64(), y.as_f64()) {
        return a == b;
    }
    false
}

/// 数值 / 字符串大小比较（`<` `>` `<=` `>=`）。
fn compare(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(xi), Some(yi)) = (x.as_i64(), y.as_i64()) {
                return Some(xi.cmp(&yi));
            }
            if let (Some(xf), Some(yf)) = (x.as_f64(), y.as_f64()) {
                return xf.partial_cmp(&yf);
            }
            None
        }
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        _ => None,
    }
}

