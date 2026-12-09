//! 脚本文件加载：`.cu`（就是 JSONL，一行一个步骤对象）。
//!
//! ## 不发明新格式
//!
//! 每行反序列化成 [`Value`] 后**原样喂给** `script_engine::execute_script`，
//! 语法（`set_var` / `if` / `label` / `goto` / `define` / `call` / `on_error` …）
//! 与常驻模式的 `run_script` **逐字一致**。多做一层"带头元信息的格式"就多一份解析器，
//! "引擎吃 `Vec<Value>`"这条唯一真值源会被打破 —— 要元信息（超时、tag）走命令行参数。
//!
//! `.cu` 只是约定扩展名，**不校验**：`-script=foo.jsonl` 同样认，文件名不参与语义。
//!
//! ## 换行与 BOM
//!
//! 收 `LF` / `CRLF` / 孤立 `CR`，带不带 BOM 都收。读进来先归一再按行切
//! （**只归一视图，不写回** —— 本模块只读文件）。
//! 宿主侧那份唯一的换行入口是 `src-tauri/src/mcp/builtin/line_ending.rs`，
//! 但 sidecar 是**独立 crate**，够不着它；这里的三行归一不构成"第二份换行表"，
//! 因为它不做风格判定、不做落盘还原。

use serde_json::Value;

/// 加载失败。三种原因分开，因为它们对用户是**三件不同的事**（路径错 / 编码错 / 语法错）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// 读盘失败（不存在、权限、被占用…）。`detail` 原样带系统给的原因。
    ReadFailed { path: String, detail: String },
    /// 内容不是 UTF-8。
    NotUtf8 { path: String },
    /// 某一行不是合法 JSON 对象。`line` 是**文件里的行号**（1 起）。
    BadLine {
        path: String,
        line: usize,
        detail: String,
    },
}

impl LoadError {
    /// 给用户看的一句话（带行号 / 系统原因，不吞细节）。
    pub fn message(&self) -> String {
        match self {
            Self::ReadFailed { path, detail } => format!("读取脚本文件失败：{path} —— {detail}"),
            Self::NotUtf8 { path } => format!("脚本文件不是 UTF-8：{path}"),
            Self::BadLine {
                path,
                line,
                detail,
            } => format!("脚本文件 {path} 第 {line} 行不是合法 JSON：{detail}"),
        }
    }
}

/// 读文件 → 归一换行 → 逐行解析。
pub fn load_steps(path: &str) -> Result<Vec<Value>, LoadError> {
    let bytes = std::fs::read(path).map_err(|e| LoadError::ReadFailed {
        path: path.to_owned(),
        detail: e.to_string(),
    })?;
    let text = String::from_utf8(bytes).map_err(|_| LoadError::NotUtf8 {
        path: path.to_owned(),
    })?;
    parse_text(&text).map_err(|(line, detail)| LoadError::BadLine {
        path: path.to_owned(),
        line,
        detail,
    })
}

/// 逐行解析纯文本。`Err((行号, 原因))`，行号是**文件里的真实行号**（1 起）。
///
/// 跳过：空行 / 纯空白行 / `//` 开头（含前置空白）的注释行。
/// 行号按**原始行**计，不因跳过的行而错位 —— 报错要能直接定位到编辑器的那一行。
pub fn parse_text(text: &str) -> Result<Vec<Value>, (usize, String)> {
    let normalized = normalize(text);
    let mut steps = Vec::new();
    for (idx, raw) in normalized.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let value: Value = serde_json::from_str(line)
            .map_err(|e| (line_no, e.to_string()))?;
        if !value.is_object() {
            return Err((line_no, "步骤必须是 JSON 对象".to_owned()));
        }
        steps.push(value);
    }
    Ok(steps)
}

/// 视图归一：去 BOM、`CRLF`/孤立 `CR` → `LF`。**不写回**。
fn normalize(text: &str) -> String {
    let trimmed = text.strip_prefix('\u{feff}').unwrap_or(text);
    trimmed.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_blank_and_comment_lines_without_shifting_line_numbers() {
        let text = "// 头部注释\n\n{\"action\":\"wait\"}\n   \n  // 缩进注释\n{\"action\":\"assert\"}\n";
        let steps = parse_text(text).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["action"], "wait");
        assert_eq!(steps[1]["action"], "assert");
    }

    #[test]
    fn bad_line_reports_the_real_file_line_number() {
        let text = "{\"action\":\"wait\"}\n// 注释\n{ 坏 }\n";
        let (line, _detail) = parse_text(text).unwrap_err();
        assert_eq!(line, 3, "跳过注释不能让行号错位");
    }

    #[test]
    fn accepts_bom_and_crlf_and_lone_cr() {
        let text = "\u{feff}{\"action\":\"wait\"}\r\n{\"action\":\"wait\"}\r{\"action\":\"wait\"}";
        assert_eq!(parse_text(text).unwrap().len(), 3);
    }

    #[test]
    fn rejects_non_object_steps() {
        let (line, detail) = parse_text("[1,2,3]\n").unwrap_err();
        assert_eq!(line, 1);
        assert!(detail.contains("对象"), "{detail}");
    }

    #[test]
    fn empty_file_is_zero_steps_not_an_error() {
        assert!(parse_text("\n\n// 只有注释\n").unwrap().is_empty());
    }

    #[test]
    fn missing_file_reports_read_failure_not_panic() {
        let err = load_steps("这个路径不存在.cu").unwrap_err();
        assert!(matches!(err, LoadError::ReadFailed { .. }), "{err:?}");
        assert!(err.message().contains("读取脚本文件失败"), "{}", err.message());
    }
}
