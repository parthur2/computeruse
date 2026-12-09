//! CLI 执行流：顺序跑完所有脚本，按最严重的一档退码。
//!
//! ## 退出码（与 `doc/computeruse-two-modes-and-script-tool-2026-09-29.md` §3.4 一致）
//!
//! | 码 | 含义 |
//! |---|---|
//! | `0` | 所有脚本都执行完且**没有失败步骤**（每个脚本的 `error` 都是 `None`） |
//! | `1` | **脚本内容**层面有失败（`on_error=stop` 中止 / 迭代超限 / 超时） |
//! | `2` | **参数或加载**层面失败（未知参数 / 文件读不到 / 不是 UTF-8 / 某行不是 JSON） |
//!
//! 一个脚本失败**不中止后续脚本**（`-script` 可重复的意义就是批处理）；
//! 全部跑完后取最严重的一档（`2 > 1 > 0`）。
//!
//! ## 失败标记为什么在这层不出现
//!
//! `[script_load_failed]` / `[script_spawn_failed]` / `[script_timeout]` 由**宿主**产生
//! （`computeruse-two-modes-and-script-tool-2026-09-29.md` §4.4）。CLI 的读者是**程序**：
//! 结构化字段（`stage` / `ok` / `error`）+ 退出码已经够它判，给模型看的文案在宿主侧组装。
//! 在这里声明标记常量还会被宿主那条「sidecar 声明过的标记必须在
//! `DESKTOP_FAIL_MARKERS` 里」的守卫拦住（那张表是给 `builtin.desktop.use` 用的）。

use serde_json::{Value, json};

use super::args::CliArgs;
use super::script_file::load_steps;
use crate::computeruse::{browser, hidden_desktop, isolation_id, script_engine};

/// 退出码：全部成功。
const EXIT_OK: i32 = 0;
/// 退出码：脚本内容层面有失败。
const EXIT_SCRIPT_FAILED: i32 = 1;
/// 退出码：参数或加载失败。
const EXIT_LOAD_FAILED: i32 = 2;

/// 把命令行里的**进程级上下文**落地。必须在任何桌面动作之前调
/// （尤其 `parent_guard::spawn()` 之前 —— 闸在 spawn 时读那个环境变量）。
pub fn apply_process_context(args: &CliArgs) {
    if let Some(pid) = args.parent_pid {
        // 与宿主侧 `client.rs` 注入的是同一个变量：交给同一个入口，避免两处读法
        std::env::set_var(crate::computeruse::parent_guard::PARENT_PID_ENV, pid.to_string());
    }
    // 隔离 id：`--id` 优先，缺省用 pid 派生（不用随机 uuid —— 无主累积，见 isolation_id 模块头）
    let id = args.id.clone().unwrap_or_else(isolation_id::pid_id);
    isolation_id::configure(Some(id), args.desktop_tag.clone());
    if let Some(port) = args.cdp_port {
        browser::cdp::set_base_port(port);
    }
}

/// 顺序执行全部脚本，返回退出码。
pub fn run(args: &CliArgs) -> i32 {
    let context = context_json();
    if !args.quiet {
        eprintln!(
            "[computeruse] CLI 模式：{} 个脚本，隔离上下文 {}",
            args.scripts.len(),
            context
        );
    }
    args.scripts
        .iter()
        .map(|path| run_one(path, args, &context))
        .max()
        .unwrap_or(EXIT_OK)
}

/// 跑一个脚本。返回它自己的 `0 / 1 / 2`（调用方取最大值）。
fn run_one(path: &str, args: &CliArgs, context: &Value) -> i32 {
    // `-project-root`：逐**步骤**覆盖 —— 脚本引擎每一行自己反序列化，不继承外层参数。
    // 覆盖而不是「有就留着」是同一条安全口径：脚本文件是模型写的，不能让它挑落盘目录。
    let steps = match load_steps(path) {
        Ok(steps) => with_project_root(steps, args.project_root.as_deref()),
        Err(err) => return report_failure(path, "load", EXIT_LOAD_FAILED, &err.message(), args, context),
    };

    // 安全上限与常驻模式走同一个来源（`config/system.json`），不另立一套
    let limits = script_engine::DesktopAutomationConfig::from_system_config().script;
    match script_engine::execute_script(&steps, &limits) {
        Ok(result) => {
            let ok = result.error.is_none();
            if args.json {
                println!(
                    "{}",
                    json!({
                        "script": path,
                        "stage": "run",
                        "ok": ok,
                        "steps_executed": result.steps_executed,
                        "results": result.results,
                        "variables": result.variables,
                        "error": result.error,
                        "context": context,
                    })
                );
            } else {
                println!(
                    "脚本 {path}：{}（执行 {} 步）",
                    if ok { "成功" } else { "有失败步骤" },
                    result.steps_executed
                );
                if let Some(error) = result.error.as_deref() {
                    println!("  错误：{error}");
                }
            }
            if ok { EXIT_OK } else { EXIT_SCRIPT_FAILED }
        }
        Err(err) => report_failure(path, "run", EXIT_SCRIPT_FAILED, &err.to_string(), args, context),
    }
}

/// 把 `-project-root` 盖到每个步骤上（没有给这个参数就原样返回）。
fn with_project_root(steps: Vec<Value>, project_root: Option<&str>) -> Vec<Value> {
    let Some(root) = project_root.map(str::trim).filter(|s| !s.is_empty()) else {
        return steps;
    };
    crate::computeruse::automation::with_project_root(&steps, Some(root))
}

/// 打印一条失败并返回该失败对应的退出码。
fn report_failure(
    path: &str,
    stage: &str,
    code: i32,
    message: &str,
    args: &CliArgs,
    context: &Value,
) -> i32 {
    if args.json {
        println!(
            "{}",
            json!({
                "script": path,
                "stage": stage,
                "ok": false,
                "steps_executed": 0,
                "error": message,
                "context": context,
            })
        );
    } else {
        println!("脚本 {path}：失败（{stage} 阶段）");
        println!("  错误：{message}");
    }
    code
}

/// 本次运行的隔离上下文（每个脚本的结果都带上它，让证据自带"这是哪个隔离环境"）。
fn context_json() -> Value {
    json!({
        "session_id": isolation_id::current(),
        "desktop_tag": hidden_desktop::default_tag(),
        "webview_profile": isolation_id::webview_profile(),
        "cdp_base_port": browser::cdp::base_port(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computeruse::isolation_id;

    #[test]
    fn context_reports_derived_tag_and_profile() {
        let _guard = isolation_id::SLOT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        isolation_id::configure(Some("01a0d6ab-x".to_owned()), None);
        let ctx = context_json();
        assert_eq!(ctx["session_id"], "01a0d6ab-x");
        assert_eq!(ctx["desktop_tag"], "MemoTest-01a0d6ab");
        assert_eq!(ctx["webview_profile"], "memochat-wv-01a0d6ab");
        isolation_id::clear();
        // 清空后回到"没设过"的形态（既有行为）
        let ctx = context_json();
        assert_eq!(ctx["desktop_tag"], "MemoTest");
        assert!(ctx["webview_profile"].is_null());
    }

    /// 这里**刻意不碰** `--cdp-port` 那个进程级基准：它是个全局原子量，
    /// 在同进程里改它会与 `cdp` 自己的端口测试抢跑（那边断言基准是 9222）。
    /// 端口覆盖的落点由 `tests/cli_mode.rs` 在**独立进程**里验（`--json` 的
    /// `context.cdp_base_port` 就是证据）。
    #[test]
    fn process_context_applies_parent_pid_and_isolation_id() {
        let _guard = isolation_id::SLOT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let args = CliArgs {
            parent_pid: Some(4242),
            ..CliArgs::default()
        };
        apply_process_context(&args);
        assert_eq!(std::env::var("COMPUTERUSE_PARENT_PID").as_deref(), Ok("4242"));
        assert_eq!(isolation_id::current(), Some(isolation_id::pid_id()));
        // 还原，避免影响同进程的其它测试
        std::env::remove_var("COMPUTERUSE_PARENT_PID");
        isolation_id::clear();
    }
}
