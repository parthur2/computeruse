use super::*;

// ─── 隔离等级 ────────────────────────────────────────────────────

/// 无感隔离等级。
///
/// ⚠️ **只能从环境变量 / CLI 入参取值，不能走配置文件**：sidecar 的
/// `ConfigCatalog` 是恒返回 `None` 的桩（`stubs.rs`），`from_system_config()`
/// 恒等于 `default()`，配置管道当前是死的（方案 §5.2 G8）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationLevel {
    /// 不隔离：维持既有行为（进程跑在用户桌面上）
    None,
    /// 隐藏桌面：程序跑在 `WinSta0` 下的不可见桌面上，用户零感知
    HiddenDesktop,
}

impl IsolationLevel {
    /// 读取环境变量 `MEMOCHAT_ISOLATION_LEVEL`（缺省 / 无法识别 → `None`，保持向后兼容）。
    pub fn from_env() -> Self {
        std::env::var("MEMOCHAT_ISOLATION_LEVEL")
            .ok()
            .and_then(|v| Self::parse(&v))
            .unwrap_or(Self::None)
    }

    /// 解析等级名（`none` / `hidden_desktop`，大小写与连字符不敏感）。
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().replace('-', "_").as_str() {
            "none" | "" | "off" | "no" => Some(Self::None),
            "hidden_desktop" | "hidden" | "hidden_desktop_isolation" => Some(Self::HiddenDesktop),
            _ => None,
        }
    }

    /// 稳定字串（对外契约：CLI 入参、工具返回、日志留痕都用它）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::HiddenDesktop => "hidden_desktop",
        }
    }

    /// 该等级下是否禁止一切"会打扰用户"的动作（全屏截图 / 真实光标注入）。
    pub fn forbids_user_visible_actions(self) -> bool {
        matches!(self, Self::HiddenDesktop)
    }
}

impl Default for IsolationLevel {
    fn default() -> Self {
        Self::None
    }
}

// ─── 命令行参数引用 ──────────────────────────────────────────────

/// 按 MSVCRT 规则把一个参数引用成可安全拼进命令行的形式。
///
/// 不需要引用（无空白、无引号、非空）时原样返回 —— 拼出来的命令行更好读，
/// 也避免给本来正常的调用加一层引号。
///
/// 规则来自微软的 `Parsing C++ Command-Line Arguments`（目标程序用 MSVCRT 的
/// `CommandLineToArgvW` 解析时适用，Chromium 的命令行解析同源）：
/// - 空白分隔参数 ⇒ 必须整段加引号
/// - 引号前的**反斜杠数量要翻倍**（否则 `\"` 被当成"转义的引号"）
/// - 收尾引号前的反斜杠同样要翻倍（否则它会转义掉收尾引号）
pub(crate) fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => {
                backslashes += 1;
                out.push('\\');
            }
            '"' => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                out.push('\\');
                out.push('"');
                backslashes = 0;
            }
            _ => {
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..backslashes {
        out.push('\\');
    }
    out.push('"');
    out
}
