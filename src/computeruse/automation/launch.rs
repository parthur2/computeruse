//! `launch_app` —— 启动本地桌面程序（画图 / 浏览器 / 聊天客户端…）。
//!
//! 🔴 **stdout / stderr 必须重定向到 null**：sidecar 的 stdout 是 NDJSON 协议通道，
//!    被启动程序的任何输出（哪怕是它自己打的日志）都会混进协议帧 ⇒
//!    宿主解帧整体错位 —— 与「宿主把 sidecar 的 stderr 并进 stdout」是同一类故障。
//! 🔴 **不等待退出**：启动即返回 pid；模型用 `assert` / `list_windows` 观察它有没有起来。

use std::process::{Command, Stdio};

use serde::Deserialize;

use super::*;
use crate::common::AppError;

/// 启动结果（回给模型）。
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LaunchResult {
    /// 进程 id
    pub pid: u32,
    /// 实际启动的程序名 / 路径
    pub exe: String,
    /// 是否成功启动
    pub started: bool,
}

/// 按 Windows 命令行习惯切分一整串参数（尊重双引号）。
///
/// 🔴 不能简单 `split_whitespace`：路径里带空格（`C:\Program Files\...`）会被切坏。
pub fn split_command_line(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has_token = false;
    for ch in raw.chars() {
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                has_token = true;
            }
            c if c.is_whitespace() && !in_quotes => {
                if has_token {
                    out.push(std::mem::take(&mut cur));
                    has_token = false;
                }
            }
            c => {
                cur.push(c);
                has_token = true;
            }
        }
    }
    if has_token {
        out.push(cur);
    }
    out
}

/// 命令行参数：接受数组 `["--a","b"]`，也接受一整串 `"--a b"`。
///
/// 模型两种写法都出现过；只认一种的话另一种会**整条请求反序列化失败**。
pub(super) fn deserialize_args<'de, D>(deserializer: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Raw {
        One(String),
        Many(Vec<String>),
    }
    Ok(match Option::<Raw>::deserialize(deserializer)? {
        None => None,
        Some(Raw::Many(items)) => Some(items),
        Some(Raw::One(text)) => Some(split_command_line(&text)),
    })
}

/// 启动一个本地程序。
///
/// exe：程序名（走系统 PATH）或完整路径；args：命令行参数；
/// workdir：工作目录（None = 继承 sidecar 当前目录）；
/// envs：追加/覆盖的环境变量（父环境 ∪ 这里的覆盖项）。
pub fn launch_app(
    exe: &str,
    args: &[String],
    workdir: Option<&str>,
    envs: &[(String, String)],
) -> AppResult<LaunchResult> {
    let exe = exe.trim();
    if exe.is_empty() {
        return Err(AppError::Storage(
            "[missing_exe] 缺少 exe 参数（要启动的程序名或完整路径）".to_owned(),
        ));
    }

    let mut cmd = Command::new(exe);
    cmd.args(args.iter().filter(|a| !a.trim().is_empty()));
    // 🔴 三个流全丢 null：stdout 是协议通道，被子程序继承就会互相污染。
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(dir) = workdir.map(str::trim).filter(|d| !d.is_empty()) {
        cmd.current_dir(dir);
    }
    // 环境变量 = 父环境 ∪ 调用方给的覆盖项（同名以调用方为准）。
    // 🔴 用来把 `--remote-debugging-port=N` 之类的开关传给被测程序：
    //    Chromium/Electron 应用只有带了这个端口，computer_ui_text source=cdp
    //    才读得到它的 DOM 全文（不然只能靠 OCR 猜像素）。
    for (key, value) in envs {
        cmd.env(key, value);
    }

    let child = cmd.spawn().map_err(|e| {
        AppError::Storage(format!(
            "[launch_failed] 启动 {exe} 失败：{e}（程序名要在系统 PATH 里，或直接给完整路径，如 C:\\Windows\\System32\\mspaint.exe）"
        ))
    })?;
    Ok(LaunchResult {
        pid: child.id(),
        exe: exe.to_owned(),
        started: true,
    })
}

impl DesktopAutomation {
    /// 启动本地桌面程序：起进程 → 返回 pid（不等它就绪）。
    ///
    /// 工作目录缺省用宿主注入的 `project_root`（模型给 `workdir` 则用模型的）；
    /// 目录不存在就退回继承当前目录，避免整个启动动作因路径问题失败。
    pub(super) fn handle_launch_app(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let exe = request
            .exe
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                AppError::Storage(
                    "[missing_exe] computer_launch 需要 exe（程序名或完整路径，如 mspaint.exe）"
                        .to_owned(),
                )
            })?;
        let args = request.args.clone().unwrap_or_default();
        let workdir = request
            .workdir
            .clone()
            .or_else(|| request.project_root.clone())
            .filter(|dir| std::path::Path::new(dir).is_dir());
        let envs = super::helpers::parse_env_pairs(&request.envs.clone().unwrap_or_default());

        let result = launch_app(exe, &args, workdir.as_deref(), &envs)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 引号感知的切分：带空格的路径必须是一个参数。
    #[test]
    fn split_command_line_respects_quotes() {
        assert_eq!(split_command_line("a b c"), vec!["a", "b", "c"]);
        assert_eq!(
            split_command_line(r#""C:\Program Files\App\a.exe" --flag"#),
            vec!["C:\\Program Files\\App\\a.exe", "--flag"]
        );
        assert_eq!(split_command_line("  "), Vec::<String>::new());
    }

    /// 空 exe 必须报错（不能去启动空字符串）。
    #[test]
    fn empty_exe_is_rejected() {
        assert!(launch_app("  ", &[], None, &[]).is_err());
    }

    /// 环境变量：格式对的进、格式错的忽略（宁少不多）。
    /// 🔴 键去掉首尾空白，**值原样保留** —— 与 `isolation_launch` 的既有口径一致
    ///    （值里可能刻意带空格，不能顺手 trim 掉）。
    #[test]
    fn env_pairs_are_parsed_and_bad_ones_dropped() {
        let items = vec![
            "A=1".to_owned(),
            " B =2".to_owned(),
            "NOEQUALS".to_owned(),
            "=3".to_owned(),
            String::new(),
        ];
        assert_eq!(
            super::super::helpers::parse_env_pairs(&items),
            vec![("A".to_owned(), "1".to_owned()), ("B".to_owned(), "2".to_owned())]
        );
    }

    /// 数组与整串两种写法都要落成同一份参数（模型两种都写过）。
    #[test]
    fn args_accept_array_or_single_string() {
        #[derive(serde::Deserialize)]
        struct Probe {
            #[serde(default, deserialize_with = "super::deserialize_args")]
            args: Option<Vec<String>>,
        }
        let array: Probe = serde_json::from_str(r#"{"args":["--a","b c"]}"#).unwrap();
        assert_eq!(array.args, Some(vec!["--a".to_owned(), "b c".to_owned()]));
        let text: Probe = serde_json::from_str(r#"{"args":"--a b"}"#).unwrap();
        assert_eq!(text.args, Some(vec!["--a".to_owned(), "b".to_owned()]));
        let missing: Probe = serde_json::from_str("{}").unwrap();
        assert_eq!(missing.args, None);
    }
}
