//! 类型与配置：DesktopAutomationConfig / ScriptLimits / ScriptResult / FunctionDef。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ─── 配置（config/system.json → desktop.automation.*）──────────

/// 桌面自动化总配置（R9/R11 参数驱动）。
#[derive(Debug, Clone)]
pub struct DesktopAutomationConfig {
    /// 桌面自动化启用开关
    pub enabled: bool,
    /// OCR 模型目录（空则自动探测）
    pub ocr_models_dir: String,
    /// OCR 置信度阈值（0-1）
    pub ocr_confidence_threshold: f64,
    /// 点击后延迟（毫秒）
    pub click_delay_ms: u64,
    /// A-63 UI 树最大深度
    pub ui_max_depth: Option<usize>,
    /// A-63 UI 树最大节点数
    pub ui_max_nodes: usize,
    /// A-63 UI 树是否合并 OCR 文本区域（截图 + 文本块坐标）
    pub ui_ocr_enabled: bool,
    /// A-63 WebView2 CDP 调试端口（ui_tree source=cdp/auto 穿透 WebView DOM 用）
    pub cdp_port: u16,
    /// 脚本安全上限
    pub script: ScriptLimits,
}

impl Default for DesktopAutomationConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            ocr_models_dir: String::new(),
            ocr_confidence_threshold: 0.7,
            click_delay_ms: 50,
            ui_max_depth: Some(8),
            ui_max_nodes: 500,
            ui_ocr_enabled: true,
            cdp_port: 9222,
            script: ScriptLimits::default(),
        }
    }
}

impl DesktopAutomationConfig {
    /// 从 config/system.json 读取 `desktop.automation.*` 参数（R1/R10）。
    /// 配置项缺失 / 解析失败一律回落默认值，不阻断脚本执行。
    /// 注：参数段由项目经理写入 config/system.json，本函数只做读取与回落。
    pub fn from_system_config() -> Self {
        let mut cfg = Self::default();
        let Ok(catalog) = crate::config::load_config() else {
            return cfg;
        };
        if let Some(v) = catalog.value_bool("desktop.automation.enabled", "value") {
            cfg.enabled = v;
        }
        if let Some(v) = catalog.value_str("desktop.automation.ocr.models_dir", "value") {
            cfg.ocr_models_dir = v;
        }
        if let Some(v) = catalog
            .value_json("desktop.automation.ocr.confidence_threshold", "value")
            .and_then(|v| v.as_f64())
        {
            cfg.ocr_confidence_threshold = v;
        }
        if let Some(v) = catalog.value("desktop.automation.input.click_delay_ms", "value") {
            cfg.click_delay_ms = v.max(0.0) as u64;
        }
        if let Some(v) = catalog.value("desktop.automation.ui.max_depth", "value") {
            cfg.ui_max_depth = Some(v.max(1.0) as usize);
        }
        if let Some(v) = catalog.value("desktop.automation.ui.max_nodes", "value") {
            cfg.ui_max_nodes = v.max(50.0) as usize;
        }
        if let Some(v) = catalog.value("desktop.automation.ui.ocr_enabled", "value") {
            cfg.ui_ocr_enabled = v != 0.0;
        }
        if let Some(v) = catalog.value("desktop.automation.cdp.port", "value") {
            cfg.cdp_port = v.clamp(1024.0, 65535.0) as u16;
        }
        if let Some(v) = catalog.value("desktop.automation.script.max_iterations", "value") {
            cfg.script.max_iterations = v.max(1.0) as usize;
        }
        if let Some(v) = catalog.value("desktop.automation.script.max_depth", "value") {
            cfg.script.max_depth = v.max(1.0) as usize;
        }
        if let Some(v) = catalog.value("desktop.automation.script.timeout_ms", "value") {
            cfg.script.timeout_ms = v.max(0.0) as u64;
        }
        cfg
    }
}

// ─── 脚本安全上限 ──────────────────────────────────────────────

/// 脚本安全上限（来自配置，防死循环 / 递归 / 长跑）。
#[derive(Debug, Clone, Copy)]
pub struct ScriptLimits {
    /// goto 循环 / 步骤执行上限（防死循环）
    pub max_iterations: usize,
    /// 函数递归最大嵌套层数
    pub max_depth: usize,
    /// 脚本整体执行超时（毫秒）
    pub timeout_ms: u64,
}

impl Default for ScriptLimits {
    fn default() -> Self {
        Self {
            max_iterations: 1000,
            max_depth: 10,
            timeout_ms: 300_000,
        }
    }
}

// ─── 执行结果 ──────────────────────────────────────────────────

/// 脚本执行结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScriptResult {
    /// 已执行的步数（results 条数）
    pub steps_executed: usize,
    /// 每步结果 `{step, success, data?, error?}`，函数调用可含 `call` 字段
    pub results: Vec<Value>,
    /// 执行结束时的变量表（调试 / LLM 可见）
    pub variables: Value,
    /// 脚本级错误（on_error=stop 中止 / 迭代超限 / 超时 等）：
    /// 有值时脚本在中途停止，results 保留已执行部分（含失败步骤条目），
    /// 不再整个丢弃（A-63 错误机制完善：LLM 可见部分结果 + 失败原因）。
    pub error: Option<String>,
}

// ─── 函数定义 ──────────────────────────────────────────────────

/// 脚本函数定义。
#[derive(Debug, Clone)]
pub(super) struct FunctionDef {
    /// 参数名列表
    pub(super) params: Vec<String>,
    /// 函数体步骤
    pub(super) body: Vec<Value>,
    /// 函数体标签位置（函数内 goto 使用）
    pub(super) labels: BTreeMap<String, usize>,
}

