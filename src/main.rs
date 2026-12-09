//! cu — Sidecar 进程入口
//!
//! ## 三种模式，同一个可执行文件
//!
//! | 启动方式 | 模式 | 行为 |
//! |---|---|---|
//! | **不带参数** | 常驻 | 从 stdin 读 NDJSON 请求，逐条回响应（宿主用的就是它）。**逐字不变** |
//! | `-script=<文件>...` | CLI | 顺序执行脚本文件，跑完按退出码退出，不读 stdin |
//! | `-agent=<目录>` | agent | 沙箱客户机内：轮询命令队列，结果写映射目录（见 `cli::agent`） |
//!
//! 派分判据只有一处（[`cu::cli::dispatch`]），参数面与用法在
//! `cli::usage()`，设计文档 `doc/computeruse-two-modes-and-script-tool-2026-09-29.md`。
//!
//! ## 🔴 响应信封只有一层
//!
//! 线上响应 = `{"success": bool, "error": string|null, "data": <负载>}`，
//! 由 [`encode_response`] 唯一构造，**本文件不再另包一层**。
//!
//! 历史上这里写成 `json!({ "success": true, "data": DesktopResponse })`，
//! 而 `DesktopResponse` 已经带了同样的三个字段 ⇒ 成功响应成了两层
//! （真实负载埋在 `data.data`），`Err` 分支却只有一层。
//! 宿主侧 `src-tauri/src/computeruse/client.rs` 只剥一层信封，
//! 于是模型看到的工具结果是"一个 success 套着一个 success"。

use std::io::{self, BufRead, Write};

use cu::cli::{self, Dispatch};

fn main() {
    init_process_identity();

    let argv: Vec<String> = std::env::args().skip(1).collect();
    let dispatch = cli::dispatch(&argv);

    // 进程级上下文（隔离 id / 调试端口基准 / `--parent-pid`）必须在下面
    // `parent_guard::spawn()` **之前**落地 —— 闸就是在 spawn 时读那个环境变量的。
    if let Dispatch::Cli(args) | Dispatch::Agent(args) = &dispatch {
        cli::apply_process_context(args);
    }

    eprintln!("[computeruse] sidecar started, PID={}", std::process::id());

    // 父进程守护：父进程消失时即使主循环卡住也能完成隐藏桌面清理（见模块头）。
    // 未设置 COMPUTERUSE_PARENT_PID 时静默跳过。
    cu::computeruse::parent_guard::spawn();

    let code = run_dispatch(&dispatch);

    finish();

    if code != 0 {
        std::process::exit(code);
    }
}

/// `-setup-sandbox-reset`：一次性注册容器栈恢复计划任务（必须管理员）。
fn run_setup_sandbox_reset() -> i32 {
    match cu::computeruse::automation::setup_reset_task() {
        Ok(message) => {
            println!("[computeruse] {message}");
            0
        }
        Err(message) => {
            eprintln!("[computeruse] {message}");
            2
        }
    }
}

/// 进程身份类的一次性初始化：AUMID + 效率模式。
fn init_process_identity() {
    // AUMID：memowgpu 里 sidecar 在 workspace 内，不再走 memochat 的 build.rs
    // 跨 crate 注入，单一来源 = crate 内 compute_aumid 模块（见其模块头）。
    cu::compute_aumid::set_for_current_process();

    // 效率模式：与上面同属「进程身份」类的一次性系统调用。
    // 🔴 只走 stderr —— stdout 是 NDJSON 协议通道，往里写一个字节宿主就解不出帧了。
    #[cfg(windows)]
    match cu::eco_mode::enable_for_current_process() {
        Ok(true) => eprintln!(
            "[computeruse] 效率模式已开启（Idle 优先级 + EcoQoS）；\
             自动化变慢就设 {}=0 后重启宿主",
            cu::eco_mode::ECO_MODE_ENV
        ),
        Ok(false) => eprintln!(
            "[computeruse] 效率模式已按 {} 关闭（正常优先级 + HighQoS）",
            cu::eco_mode::ECO_MODE_ENV
        ),
        Err(err) => eprintln!("[computeruse] 效率模式开启失败（不影响启动）：{err}"),
    }
}

/// 按派分结果跑对应模式，返回进程退出码。
fn run_dispatch(dispatch: &Dispatch) -> i32 {
    match dispatch {
        Dispatch::Cli(args) => cli::run(args),
        Dispatch::Agent(args) => cli::run_agent(args),
        Dispatch::SetupSandboxReset => run_setup_sandbox_reset(),
        Dispatch::Stdio => {
            serve_stdio();
            0
        }
        Dispatch::Help => {
            println!("{}", cli::usage());
            0
        }
        Dispatch::Usage(message) => {
            eprintln!("[computeruse] {message}");
            eprintln!("{}", cli::usage());
            2
        }
    }
}

/// 常驻模式：NDJSON over stdio 服务循环。**这条路径逐字不变**（宿主依赖它）。
fn serve_stdio() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut stdout = stdout.lock();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[computeruse] stdin error: {e}");
                break;
            }
        };

        let response = handle_line(&line);

        writeln!(stdout, "{}", response).ok();
        stdout.flush().ok();
    }
}

/// 🔴 退出前把隐藏桌面收干净（**两条模式共用这一处** —— 不能只写一条路）。
///
/// 不靠 `Drop` 兜底：桌面存在 `REGISTRY` 这个 `static` 里，进程退出时静态量
/// **不会**被析构，于是 `HiddenDesktop::drop` 永远不会跑 —— 结果是
/// 「用户看不到但还活着」的 GUI 进程一直留着（任务管理器里能看到），
/// 而且它们占着内存、句柄和一个不可见桌面。
/// `close_all()` 的顺序是**先杀进程树、再关桌面**（`CloseDesktop` 不杀进程）。
fn finish() {
    cu::computeruse::hidden_desktop::close_all();
    eprintln!("[computeruse] sidecar exited");
}

/// 处理一行请求 JSON，返回响应 JSON。
fn handle_line(line: &str) -> serde_json::Value {
    match serde_json::from_str::<serde_json::Value>(line) {
        Ok(req) => {
            let tool_name = req
                .get("tool_name")
                .and_then(|v| v.as_str())
                .unwrap_or("r_c_use");
            let args = req.get("args").cloned().unwrap_or(serde_json::Value::Null);

            handle_tool(tool_name, args)
        }
        Err(e) => serde_json::json!({
            "success": false,
            "error": format!("JSON 解析失败: {e}"),
            "data": null
        }),
    }
}

/// 按工具名分派一次调用。
fn handle_tool(tool_name: &str, args: serde_json::Value) -> serde_json::Value {
    if tool_name == "r_c_use" {
        use cu::computeruse::automation::{
            DesktopAutomation, DesktopRequest, encode_response,
        };
        match serde_json::from_value::<DesktopRequest>(args) {
            // 成功与失败都走同一个信封构造点（见文件头「响应信封只有一层」）
            Ok(desktop_req) => encode_response(DesktopAutomation::execute(desktop_req)),
            Err(e) => serde_json::json!({
                "success": false,
                "error": format!("参数解析失败: {e}"),
                "data": null
            }),
        }
    } else {
        serde_json::json!({
            "success": false,
            "error": format!("未知工具: {tool_name}"),
            "data": null
        })
    }
}
