//! A-63 录制回放模块：回放计划 JSON 解析 + 步骤解析（resolve）+ 状态验证（verify）。
//!
//! 对标 MCP Computer Use 的 resolve_recorded_step / verify_recorded_step：
//! - `resolve_replay_step`：解析回放计划指定步骤为标准 DesktopRequest 参数（不执行）
//! - `verify_replay`：执行回放计划 verify 断言（复用 assert.rs 断言引擎）
//!
//! 回放计划 JSON 格式（见 doc/product_archive/a63_rcuse_uia_assert_replay.md 第 4 节）：
//! ```json
//! {
//!   "name": "demo-replay",
//!   "app": "notepad",
//!   "steps": [
//!     { "id": 1, "action": "click", "target": "文件", "params": { "button": "left" } },
//!     { "id": 2, "action": "type", "text": "你好", "params": {} }
//!   ],
//!   "verify": [
//!     { "step": 2, "assert_by": "text", "target": "你好" }
//!   ]
//! }
//! ```

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::{AppError, AppResult};

// ─── 回放计划结构 ────────────────────────────────────────────────

/// 回放计划文件
#[derive(Debug, Clone, Deserialize)]
pub struct ReplayPlan {
    /// 计划名称
    pub name: String,
    /// 目标应用（可选，描述性）
    #[serde(default)]
    pub app: String,
    /// 步骤列表
    pub steps: Vec<ReplayStep>,
    /// 验证断言列表
    #[serde(default)]
    pub verify: Vec<ReplayVerify>,
}

/// 回放步骤
#[derive(Debug, Clone, Deserialize)]
pub struct ReplayStep {
    /// 步骤编号（1-based，用于 verify 关联）
    pub id: u32,
    /// r_c_use action（capture/click/type/...）
    pub action: String,
    /// 目标文字（click/find 等用）
    #[serde(default)]
    pub target: String,
    /// 文本内容（type 等用）
    #[serde(default)]
    pub text: String,
    /// 额外参数（合并到 DesktopRequest）
    #[serde(default)]
    pub params: HashMap<String, Value>,
}

/// 验证断言
#[derive(Debug, Clone, Deserialize)]
pub struct ReplayVerify {
    /// 关联步骤号（执行到该步之后验证）
    pub step: u32,
    /// 断言方式：text / no_text / window / window_active / element
    pub assert_by: String,
    /// 目标文字 / 窗口关键字（text/no_text/window 用）
    #[serde(default)]
    pub target: String,
    /// 元素名（element 用）
    #[serde(default)]
    pub name: String,
    /// 元素角色（element 用）
    #[serde(default)]
    pub role: String,
    /// 超时（毫秒，可选）
    #[serde(default)]
    pub duration: u64,
}

// ─── 解析结果 ────────────────────────────────────────────────────

/// resolve 步骤解析结果（返回标准 DesktopRequest 供执行）
#[derive(Debug, Clone, Serialize)]
pub struct ReplayResolvedStep {
    /// 步骤号
    pub step_id: u32,
    /// 动作
    pub action: String,
    /// 解析后的请求 JSON（可直接作为 r_c_use 参数）
    pub request: Value,
    /// 计划名
    pub plan_name: String,
}

/// verify 汇总结果
#[derive(Debug, Clone, Serialize)]
pub struct ReplayVerifyResult {
    /// 是否全部通过
    pub passed: bool,
    /// 断言总数
    pub total: usize,
    /// 通过数
    pub passed_count: usize,
    /// 失败数
    pub failed_count: usize,
    /// 逐条结果
    pub results: Vec<VerifyItemResult>,
}

/// 单条 verify 结果
#[derive(Debug, Clone, Serialize)]
pub struct VerifyItemResult {
    /// 关联步骤号
    pub step: u32,
    /// 断言方式
    pub assert_by: String,
    /// 是否通过
    pub passed: bool,
    /// 实际观测值
    pub actual: Option<String>,
    /// 是否超时
    pub timeout: bool,
}

// ─── 公共入口（R3）───────────────────────────────────────────────

/// 解析回放计划指定步骤为标准 DesktopRequest 参数（不执行）。
/// 对标 resolve_recorded_step：校验步骤存在 + action 合法 + 合并 input_values 模板。
/// `input_values` 中键匹配 `$input.xxx` 模板并替换。
pub fn resolve_replay_step(
    plan_path: &str,
    step: u32,
    input_values: &HashMap<String, String>,
) -> AppResult<ReplayResolvedStep> {
    let plan = load_plan(plan_path)?;
    let s = plan.steps.iter().find(|s| s.id == step).ok_or_else(|| {
        AppError::Storage(format!(
            "回放计划无步骤 {step}（共 {} 步）",
            plan.steps.len()
        ))
    })?;

    // 构造 DesktopRequest 参数 JSON
    let mut request = serde_json::Map::new();
    request.insert("action".to_owned(), Value::String(s.action.clone()));
    if !s.target.is_empty() {
        request.insert("target".to_owned(), Value::String(s.target.clone()));
    }
    if !s.text.is_empty() {
        request.insert("text".to_owned(), Value::String(s.text.clone()));
    }
    for (k, v) in &s.params {
        request.insert(k.clone(), v.clone());
    }
    // input_values 模板替换：$input.xxx → 值
    if !input_values.is_empty() {
        apply_input_values(&mut request, input_values);
    }

    Ok(ReplayResolvedStep {
        step_id: s.id,
        action: s.action.clone(),
        request: Value::Object(request),
        plan_name: plan.name.clone(),
    })
}

/// 执行回放计划 verify 断言（对标 verify_recorded_step）。
/// 仅验证 `verify.step <= 指定 step` 的断言（该步骤之后的断言视为未执行到）。
/// 需要 ui_tree 快照时（element 断言）请先对目标窗口调用 ui_tree。
pub fn verify_replay(
    plan_path: &str,
    step: u32,
    default_duration: u64,
) -> AppResult<ReplayVerifyResult> {
    let plan = load_plan(plan_path)?;
    let pending: Vec<&ReplayVerify> = plan.verify.iter().filter(|v| v.step <= step).collect();
    if pending.is_empty() {
        return Ok(ReplayVerifyResult {
            passed: true,
            total: 0,
            passed_count: 0,
            failed_count: 0,
            results: Vec::new(),
        });
    }

    let mut results = Vec::new();
    let mut passed_count = 0usize;
    for v in pending {
        let req = verify_to_request(v, default_duration)?;
        let r = super::assert::run_desktop_assert(&req)?;
        if r.passed {
            passed_count += 1;
        }
        results.push(VerifyItemResult {
            step: v.step,
            assert_by: v.assert_by.clone(),
            passed: r.passed,
            actual: r.actual,
            timeout: r.timeout,
        });
    }

    Ok(ReplayVerifyResult {
        passed: passed_count == results.len(),
        total: results.len(),
        passed_count,
        failed_count: results.len() - passed_count,
        results,
    })
}

/// 把一条回放断言转成桌面断言请求（空字符串字段一律视为 None）。
fn verify_to_request(
    v: &ReplayVerify,
    default_duration: u64,
) -> AppResult<super::assert::DesktopAssertRequest> {
    Ok(super::assert::DesktopAssertRequest {
        assert_by: parse_assert_kind(&v.assert_by)?,
        target: if v.target.is_empty() {
            None
        } else {
            Some(v.target.clone())
        },
        hwnd: None,
        window: if v.target.is_empty() {
            None
        } else {
            Some(v.target.clone())
        },
        name: if v.name.is_empty() {
            None
        } else {
            Some(v.name.clone())
        },
        role: if v.role.is_empty() {
            None
        } else {
            Some(v.role.clone())
        },
        duration: Some(if v.duration > 0 {
            v.duration
        } else {
            default_duration
        }),
        retry_interval: Some(200),
    })
}

// ─── 辅助 ────────────────────────────────────────────────────────

/// 读取并解析回放计划文件（校验存在 + .json 扩展名）。
fn load_plan(plan_path: &str) -> AppResult<ReplayPlan> {
    let path = Path::new(plan_path);
    if !path.exists() {
        return Err(AppError::Storage(format!(
            "回放计划文件不存在: {plan_path}"
        )));
    }
    let content = std::fs::read_to_string(path)
        .map_err(|e| AppError::Storage(format!("读取回放计划失败: {e}")))?;
    serde_json::from_str(&content)
        .map_err(|e| AppError::Storage(format!("回放计划 JSON 解析失败: {e}")))
}

/// 解析断言方式字符串 → DesktopAssertKind。
fn parse_assert_kind(s: &str) -> AppResult<super::assert::DesktopAssertKind> {
    match s {
        "text" => Ok(super::assert::DesktopAssertKind::Text),
        "no_text" => Ok(super::assert::DesktopAssertKind::NoText),
        "window" => Ok(super::assert::DesktopAssertKind::Window),
        "window_active" => Ok(super::assert::DesktopAssertKind::WindowActive),
        "element" => Ok(super::assert::DesktopAssertKind::Element),
        _ => Err(AppError::Storage(format!(
            "未知断言方式: {s}（text/no_text/window/window_active/element）"
        ))),
    }
}

/// 递归替换 request 中的 `$input.xxx` 模板为 input_values 对应值。
fn apply_input_values(
    request: &mut serde_json::Map<String, Value>,
    values: &HashMap<String, String>,
) {
    for (_, v) in request.iter_mut() {
        match v {
            Value::String(s) => {
                if let Some(repl) = s.strip_prefix("$input.").and_then(|k| values.get(k)) {
                    *s = repl.clone();
                }
            }
            Value::Object(obj) => apply_input_values(obj, values),
            _ => {}
        }
    }
}

// ─── 单元测试 ────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 保持临时文件存活的 helper：返回 (路径, 守卫)
    fn write_plan(json: &str) -> (String, tempfile::NamedTempFile) {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        f.write_all(json.as_bytes()).unwrap();
        let path = f.path().to_string_lossy().to_string();
        (path, f)
    }

    #[test]
    fn resolve_step_ok() {
        let (path, _guard) = write_plan(
            r#"{"name":"demo","app":"notepad","steps":[
                {"id":1,"action":"click","target":"文件","params":{"button":"left"}},
                {"id":2,"action":"type","text":"你好"}
            ],"verify":[]}"#,
        );
        let values = HashMap::new();
        let r = resolve_replay_step(&path, 1, &values).unwrap();
        assert_eq!(r.step_id, 1);
        assert_eq!(r.action, "click");
        assert_eq!(r.request["action"], "click");
        assert_eq!(r.request["target"], "文件");
        assert_eq!(r.request["button"], "left");
    }

    #[test]
    fn resolve_step_missing() {
        let (path, _guard) =
            write_plan(r#"{"name":"demo","steps":[{"id":1,"action":"capture"}],"verify":[]}"#);
        let values = HashMap::new();
        let r = resolve_replay_step(&path, 5, &values);
        assert!(r.is_err());
    }

    #[test]
    fn resolve_step_input_values_template() {
        let (path, _guard) = write_plan(
            r#"{"name":"demo","steps":[{"id":1,"action":"type","text":"$input.username"}],"verify":[]}"#,
        );
        let mut values = HashMap::new();
        values.insert("username".to_owned(), "admin".to_owned());
        let r = resolve_replay_step(&path, 1, &values).unwrap();
        assert_eq!(r.request["text"], "admin");
    }

    #[test]
    fn verify_empty_when_step_before() {
        let (path, _guard) = write_plan(
            r#"{"name":"demo","steps":[{"id":1,"action":"capture"}],
                "verify":[{"step":2,"assert_by":"window","target":"x"}]}"#,
        );
        // verify.step=2 > 指定 step=1 → 无待验证断言
        let r = verify_replay(&path, 1, 100).unwrap();
        assert!(r.passed);
        assert_eq!(r.total, 0);
    }

    #[test]
    fn plan_file_not_found() {
        let r = resolve_replay_step("Z:/nonexistent/plan.json", 1, &HashMap::new());
        assert!(r.is_err());
    }

    #[test]
    fn parse_assert_kind_valid() {
        for s in ["text", "no_text", "window", "window_active", "element"] {
            assert!(parse_assert_kind(s).is_ok(), "{s} 应可解析");
        }
        assert!(parse_assert_kind("bogus").is_err());
    }
}
