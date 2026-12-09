//! CLI 模式的**参数面**：解析、用法、以及"到底该走哪条路"的唯一判据。
//!
//! ## 派分规则（唯一判据）
//!
//! | 条件 | 行为 |
//! |---|---|
//! | **argv 为空** | [`Dispatch::Stdio`]：走既有 stdio 服务循环，**逐字不变**（宿主就是这么启动它的） |
//! | 有 ≥1 个 `-script` | [`Dispatch::Cli`]：顺序执行、跑完退出（**不读 stdin**） |
//! | 有参数但**没有** `-script` | [`Dispatch::Usage`]：退 2 + 用法 |
//! | `--help` / `-h` | [`Dispatch::Help`]：印用法，退 0 |
//!
//! 第三条是刻意的：**现在是"静默忽略一切参数"**（`main.rs` 从不看 `env::args()`），
//! 静默忽略正是要消灭的形态 —— 用户敲 `--id=x` 却什么都没发生，比报错难查得多。
//!
//! ## 为什么手写解析、不引 clap
//!
//! 参数一共七个，全是 `key=value` / 开关；手写 ≈ 60 行且零依赖。sidecar 是
//! **共享可执行文件**（`llmflow` 也启动同名程序），多一个依赖就多一份打包与
//! 版本冲突面 —— 本仓口径是"少一层是一层"。

/// CLI 模式解析出来的全部参数。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliArgs {
    /// `-script=<path>`，可重复；按出现顺序依次执行。
    pub scripts: Vec<String>,
    /// `--id=<uuid>` 会话隔离通道；缺省由 pid 派生。
    pub id: Option<String>,
    /// `--desktop-tag=<tag>` 显式覆盖派生的隐藏桌面 tag。
    pub desktop_tag: Option<String>,
    /// `--cdp-port=<N>` 外置浏览器调试端口基准。
    pub cdp_port: Option<u16>,
    /// `--parent-pid=<pid>` 等价于设 `COMPUTERUSE_PARENT_PID`（父进程保护闸）。
    pub parent_pid: Option<u32>,
    /// `--json`：每个脚本的结果以一行 JSON 输出（NDJSON）。
    pub json: bool,
    /// `--quiet`：只出结果，不出进度与上下文。
    pub quiet: bool,
    /// `-project-root=<path>`：脚本步骤里 `capture` 截图的落盘根目录。
    ///
    /// CLI 进程是**独立**的（不读宿主会话），而 `<项目根>/tmp/screenshot/` 必须由
    /// 会话决定 —— 只能从命令行带进来。宿主是两个后端同一口径下发的。
    pub project_root: Option<String>,
    /// `-agent=<path>`：沙箱客户机内的**命令队列**工作目录（`in\` 命令 / `out\` 结果）。
    ///
    /// 协议与宿主侧的 `sandbox_send` 成对，见 [`super::agent`] 模块头。
    pub agent: Option<String>,
    /// `-app=<path>`：`-agent` 模式下，进循环**前**拉起的被测程序（退出时杀掉）。
    pub app: Option<String>,
    /// `-setup-sandbox-reset`：一次性注册容器栈恢复计划任务（必须管理员）。
    pub setup_reset: bool,
}

impl CliArgs {
    /// 除 `scripts` 外**一个参数都没有**（用于判断"无 `-script` 但有别的参数"）。
    fn is_bare(&self) -> bool {
        self.id.is_none()
            && self.desktop_tag.is_none()
            && self.cdp_port.is_none()
            && self.parent_pid.is_none()
            && !self.json
            && !self.quiet
            && self.project_root.is_none()
            && self.agent.is_none()
            && self.app.is_none()
    }
}

/// 解析结果与派分去向。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dispatch {
    /// 无参数 ⇒ 既有 stdio 服务循环。
    Stdio,
    /// `--help`。
    Help,
    /// 走 CLI 执行流。
    Cli(CliArgs),
    /// `-agent=<dir>`：沙箱客户机内的**命令队列**引擎（常驻，不读 stdin）。
    Agent(CliArgs),
    /// `-setup-sandbox-reset`：一次性注册容器栈恢复任务（跑完即退，需要管理员）。
    SetupSandboxReset,
    /// 参数有错（消息给调用方打印，随后印用法并退 2）。
    Usage(String),
}

/// 唯一的派分入口。**纯函数**（不碰环境变量、不碰文件）。
pub fn dispatch(argv: &[String]) -> Dispatch {
    if argv.iter().any(|a| a == "--help" || a == "-h") {
        return Dispatch::Help;
    }
    if argv.iter().any(|a| a == "-setup-sandbox-reset") {
        return Dispatch::SetupSandboxReset;
    }
    if argv.is_empty() {
        return Dispatch::Stdio;
    }
    let args = match parse(argv) {
        Ok(args) => args,
        Err(msg) => return Dispatch::Usage(msg),
    };
    if args.agent.is_some() {
        return Dispatch::Agent(args);
    }
    if args.scripts.is_empty() {
        return if args.is_bare() {
            Dispatch::Stdio
        } else {
            Dispatch::Usage(
                "给了参数但没有 -script：常驻（stdio）模式不读命令行参数，\
                 这些参数会被静默忽略，所以这里直接拒绝。要跑脚本请给 -script=<文件>。"
                    .to_owned(),
            )
        };
    }
    Dispatch::Cli(args)
}

/// 解析 argv（不含程序名）。`Err` 是给用户看的消息。
pub fn parse(argv: &[String]) -> Result<CliArgs, String> {
    let mut out = CliArgs::default();
    let mut i = 0usize;
    while i < argv.len() {
        let (name, inline) = split_flag(&argv[i]);
        match name.as_str() {
            "--json" => out.json = true,
            "--quiet" => out.quiet = true,
            "-setup-sandbox-reset" => out.setup_reset = true,
            "-script" | "--script" => {
                let (value, next) = value_of(argv, i, inline, "-script")?;
                if value.trim().is_empty() {
                    return Err("-script 的路径是空的".to_owned());
                }
                out.scripts.push(value);
                i = next;
                continue; // 已推进到 next
            }
            "--id" | "--desktop-tag" | "--cdp-port" | "--parent-pid" => {
                i = parse_session_flag(&mut out, argv, i, &name, inline)?;
                continue; // 已推进到 next
            }
            "-project-root" | "--project-root" | "-agent" | "--agent" | "-app" | "--app" => {
                i = parse_slot_flag(&mut out, argv, i, &name, inline)?;
                continue; // 已推进到 next
            }
            _ => return Err(format!("无法识别的参数：`{}`", argv[i])),
        }
        i += 1; // 开关型（--json/--quiet）：只吃掉当前这一个
    }
    Ok(out)
}

/// 会话/环境类参数：`--id` / `--desktop-tag` / `--cdp-port` / `--parent-pid`。
/// 返回下一个待处理下标。
fn parse_session_flag(
    out: &mut CliArgs,
    argv: &[String],
    i: usize,
    name: &str,
    inline: Option<String>,
) -> Result<usize, String> {
    let (value, next) = value_of(argv, i, inline, name)?;
    match name {
        "--id" => out.id = Some(value),
        "--desktop-tag" => out.desktop_tag = Some(value),
        "--cdp-port" => out.cdp_port = Some(parse_range(&value, "--cdp-port", 1, u16::MAX)?),
        "--parent-pid" => out.parent_pid = Some(parse_range(&value, "--parent-pid", 1, u32::MAX)?),
        _ => unreachable!("parse_session_flag 只收上面 match 给的四个名字"),
    }
    Ok(next)
}

/// 槽位类（非空路径）参数：`-project-root` / `-agent` / `-app`。
/// 返回下一个待处理下标。
fn parse_slot_flag(
    out: &mut CliArgs,
    argv: &[String],
    i: usize,
    name: &str,
    inline: Option<String>,
) -> Result<usize, String> {
    let (value, next) = value_of(argv, i, inline, name)?;
    if value.trim().is_empty() {
        return Err(format!("{name} 的路径是空的"));
    }
    match name {
        "-project-root" | "--project-root" => out.project_root = Some(value),
        "-agent" | "--agent" => out.agent = Some(value),
        "-app" | "--app" => out.app = Some(value),
        _ => unreachable!("parse_slot_flag 只收上面 match 给的三个名字"),
    }
    Ok(next)
}

/// 把一个数字参数解析成范围内整数（越界 / 非数字都报成人话）。
fn parse_range<T: std::str::FromStr + PartialOrd + std::fmt::Display>(
    raw: &str,
    flag: &str,
    min: T,
    max: T,
) -> Result<T, String> {
    let value: T = raw
        .trim()
        .parse()
        .map_err(|_| format!("{flag} 需要一个整数，拿到 `{raw}`"))?;
    if value < min || value > max {
        return Err(format!("{flag} 的值 `{raw}` 超出范围 {min}..{max}"));
    }
    Ok(value)
}

/// 拆 `--name=value`；没有 `=` 时第二部分为 `None`。
fn split_flag(arg: &str) -> (String, Option<String>) {
    match arg.split_once('=') {
        Some((name, value)) => (name.to_owned(), Some(value.to_owned())),
        None => (arg.to_owned(), None),
    }
}

/// 取一个参数的值：优先 `=` 内联形式，否则吃下一个 argv。
///
/// 返回 `(值, 下一个待处理下标)`。
fn value_of(
    argv: &[String],
    i: usize,
    inline: Option<String>,
    flag: &str,
) -> Result<(String, usize), String> {
    if let Some(value) = inline {
        return Ok((value, i + 1));
    }
    match argv.get(i + 1) {
        Some(value) if !value.starts_with("--") => Ok((value.clone(), i + 2)),
        _ => Err(format!("{flag} 缺少值（写成 {flag}=<值> 或 {flag} <值>）")),
    }
}

/// 用法文本。
pub fn usage() -> String {
    [
        "memoc_cu —— 桌面自动化 Sidecar",
        "",
        "三种模式（同一可执行文件）：",
        "  常驻模式  不带参数启动：从 stdin 读 NDJSON 请求，逐条回响应（宿主用的就是它）",
        "  CLI 模式  带 -script 启动：顺序执行脚本文件，跑完按退出码退出，不读 stdin",
        "  agent 模式 带 -agent 启动：轮询 <dir>/in 里的命令文件，结果写 <dir>/out（沙箱客户机内用）",
        "",
        "用法：memoc_cu -script=<文件> [...选项]  |  memoc_cu -agent=<目录> [选项]",
        "",
        "选项：",
        "  -script=<path>        脚本文件（JSONL：一行一个步骤；空行与 // 开头跳过）。可重复，按序执行",
        "  --id=<uuid>           隔离通道：派生隐藏桌面 tag 与 WebView2 profile 名。缺省用本进程 pid 派生",
        "  --desktop-tag=<tag>   显式覆盖派生的桌面 tag（优先于 --id 的派生结果）",
        "  --cdp-port=<N>        外置浏览器调试端口基准（缺省 9222，被占用时顺延）",
        "  --parent-pid=<pid>    等价于设 COMPUTERUSE_PARENT_PID：父进程保护闸据此保护该 pid",
        "  --json                每个脚本的结果输出成一行 JSON（NDJSON）",
        "  --quiet               只出结果，不出进度与隔离上下文",
        "  -project-root=<path>  脚本/agent 步骤里 capture 的截图落盘根目录（缺省落到系统临时目录）",
        "  -agent=<dir>          agent 模式：命令队列工作目录（in\\ 命令 / out\\ 结果 / in\\stop 退出）",
        "  -app=<path>           agent 模式：进循环前拉起的被测程序（agent 退出时杀掉）",
        "  -setup-sandbox-reset  一次性注册沙箱容器栈恢复计划任务（必须管理员；注册后 sandbox_reset 恢复全自动无 UAC）",
        "  -h, --help            印这份用法",
        "",
        "退出码：0 = 全部脚本无失败步骤；1 = 脚本内容层面有失败；2 = 参数或加载失败。",
        "多个脚本时取最严重的一档（2 > 1 > 0）；一个脚本失败不中止后续脚本。",
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn empty_argv_keeps_the_stdio_loop() {
        // 🔴 不变式：宿主不带参数启动它，这条路必须逐字不变
        assert_eq!(dispatch(&[]), Dispatch::Stdio);
    }

    #[test]
    fn scripts_make_it_a_cli_run_and_repeat_in_order() {
        let d = dispatch(&argv(&["-script=a.cu", "--script=b.cu", "-script", "c.cu"]));
        match d {
            Dispatch::Cli(args) => assert_eq!(args.scripts, vec!["a.cu", "b.cu", "c.cu"]),
            other => panic!("应为 Cli，拿到 {other:?}"),
        }
    }

    #[test]
    fn args_without_script_are_refused_not_ignored() {
        // 现在是"静默忽略一切参数"，这条守的是"不许再静默忽略"
        match dispatch(&argv(&["--id=abc"])) {
            Dispatch::Usage(msg) => assert!(msg.contains("没有 -script"), "{msg}"),
            other => panic!("应为 Usage，拿到 {other:?}"),
        }
    }

    #[test]
    fn help_wins_over_everything_else() {
        assert_eq!(dispatch(&argv(&["-script=a.cu", "--help"])), Dispatch::Help);
        assert_eq!(dispatch(&argv(&["-h"])), Dispatch::Help);
    }

    #[test]
    fn setup_sandbox_reset_flag_dispatches_to_setup_mode() {
        assert_eq!(
            dispatch(&argv(&["-setup-sandbox-reset"])),
            Dispatch::SetupSandboxReset
        );
        // 与其他参数混用时仍进 setup 模式（一次性注册是幂等的单发动作）
        assert_eq!(
            dispatch(&argv(&["-setup-sandbox-reset", "--json"])),
            Dispatch::SetupSandboxReset
        );
    }

    #[test]
    fn unknown_flag_and_missing_value_are_errors() {
        assert!(matches!(dispatch(&argv(&["--nope=1"])), Dispatch::Usage(_)));
        assert!(matches!(dispatch(&argv(&["-script"])), Dispatch::Usage(_)));
        assert!(matches!(dispatch(&argv(&["-script="])), Dispatch::Usage(_)));
    }

    #[test]
    fn numbers_are_range_checked() {
        let ok = parse(&argv(&["-script=a.cu", "--cdp-port=9300", "--parent-pid=42"])).unwrap();
        assert_eq!(ok.cdp_port, Some(9300));
        assert_eq!(ok.parent_pid, Some(42));

        assert!(parse(&argv(&["-script=a.cu", "--cdp-port=0"])).is_err());
        assert!(parse(&argv(&["-script=a.cu", "--cdp-port=70000"])).is_err());
        assert!(parse(&argv(&["-script=a.cu", "--parent-pid=abc"])).is_err());
    }

    #[test]
    fn flags_can_be_bare_switches() {
        let args = parse(&argv(&["-script=a.cu", "--json", "--quiet"])).unwrap();
        assert!(args.json && args.quiet);
    }

    #[test]
    fn inline_and_spaced_value_forms_both_work() {
        let args = parse(&argv(&["--id=inline", "-script=a.cu"])).unwrap();
        assert_eq!(args.id.as_deref(), Some("inline"));
        // 空格形式的取值必须真的吃掉下一个 argv（否则那个值会被当成未知参数）
        let args = parse(&argv(&["-script=a.cu", "--id", "spaced"])).unwrap();
        assert_eq!(args.id.as_deref(), Some("spaced"));
    }

    #[test]
    fn usage_documents_both_modes_and_exit_codes() {
        let text = usage();
        for needle in ["常驻模式", "CLI 模式", "退出码", "-script=<path>"] {
            assert!(text.contains(needle), "用法里缺 `{needle}`");
        }
    }
}
