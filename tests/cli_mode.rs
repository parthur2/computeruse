//! CLI 模式真机测试：**spawn 真的 exe**，验退出码、输出与"无参数时不变式"。
//!
//! 为什么不用 lib 单测代替：这一层的风险全在**进程边界**上 ——
//! 参数到底有没有被 `main` 看见、退出码有没有真的传给 shell、
//! 无参数时 stdio 循环还在不在。这些在 lib 单测里都是假的。

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// 同一个测试二进制里给临时文件起唯一名字（测试是并行跑的）。
fn tmp_script(tag: &str, body: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("cu_cli_{}_{tag}.cu", std::process::id()));
    std::fs::write(&path, body).expect("写临时脚本失败");
    path
}

/// 跑一次 CLI，返回 `(退出码, stdout, stderr)`。
fn run(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_memoc_cu"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("启动 sidecar 失败");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn json_lines(stdout: &str) -> Vec<serde_json::Value> {
    stdout
        .lines()
        .filter(|l| l.trim_start().starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("不是 JSON 行: {l} ({e})")))
        .collect()
}

#[test]
fn help_prints_usage_and_exits_zero() {
    let (code, stdout, _) = run(&["--help"]);
    assert_eq!(code, 0);
    for needle in ["常驻模式", "CLI 模式", "退出码"] {
        assert!(stdout.contains(needle), "用法里缺 `{needle}`");
    }
}

#[test]
fn args_without_script_are_refused_instead_of_ignored() {
    let (code, _stdout, stderr) = run(&["--id=abc"]);
    assert_eq!(code, 2, "给了参数但没 -script 必须拒绝，不能静默忽略");
    assert!(stderr.contains("没有 -script"), "{stderr}");
}

#[test]
fn unknown_flag_is_usage_error() {
    let (code, _stdout, stderr) = run(&["--nope=1"]);
    assert_eq!(code, 2);
    assert!(stderr.contains("无法识别的参数"), "{stderr}");
}

#[test]
fn missing_file_is_a_load_failure() {
    let (code, stdout, _) = run(&["-script=这个文件不存在.cu", "--json"]);
    assert_eq!(code, 2);
    let lines = json_lines(&stdout);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["stage"], "load");
    assert_eq!(lines[0]["ok"], false);
}

#[test]
fn bad_json_line_is_a_load_failure_and_reports_the_line() {
    let path = tmp_script("badjson", "{\"action\":\"wait\"}\n{ 坏 }\n");
    let (code, stdout, _) = run(&["-script", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 2);
    let lines = json_lines(&stdout);
    assert!(
        lines[0]["error"].as_str().unwrap_or_default().contains("第 2 行"),
        "错误里应指出真实行号：{:?}",
        lines[0]["error"]
    );
}

#[test]
fn good_script_runs_and_reports_the_isolation_context() {
    let path = tmp_script("good", "// 注释行\n{\"action\":\"wait\",\"duration\":1}\n");
    let (code, stdout, _) = run(&[
        "-script",
        &path.to_string_lossy(),
        "--id=e2e-id",
        "--cdp-port=9321",
        "--json",
    ]);
    assert_eq!(code, 0, "stdout={stdout}");
    let lines = json_lines(&stdout);
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["ok"], true);
    assert_eq!(lines[0]["steps_executed"], 1);
    let ctx = &lines[0]["context"];
    assert_eq!(ctx["session_id"], "e2e-id");
    // `-` 不进派生串（见 isolation_id::short）：e2e-id → e2eid
    assert_eq!(ctx["desktop_tag"], "MemoTest-e2eid");
    assert_eq!(ctx["webview_profile"], "memochat-wv-e2eid");
    assert_eq!(ctx["cdp_base_port"], 9321, "--cdp-port 必须真的生效");
}

#[test]
fn script_level_failure_exits_one() {
    // 无限 goto 撞 max_iterations ⇒ 脚本级错误（引擎返回 Ok + error 字段）
    let path = tmp_script("loop", "{\"label\":\"loop\"}\n{\"goto\":\"loop\"}\n");
    let (code, stdout, _) = run(&["-script", &path.to_string_lossy(), "--json"]);
    assert_eq!(code, 1, "stdout={stdout}");
    let lines = json_lines(&stdout);
    assert_eq!(lines[0]["stage"], "run");
    assert_eq!(lines[0]["ok"], false);
}

#[test]
fn one_failed_script_does_not_stop_the_next_and_worst_code_wins() {
    let bad = tmp_script("bad2", "{ 坏 }\n");
    let good = tmp_script("good2", "{\"action\":\"wait\",\"duration\":1}\n");
    let (code, stdout, _) = run(&[
        "-script",
        &bad.to_string_lossy(),
        "-script",
        &good.to_string_lossy(),
        "--json",
    ]);
    assert_eq!(code, 2, "最严重的一档应胜出");
    let lines = json_lines(&stdout);
    assert_eq!(lines.len(), 2, "两个脚本都要有结果行：{stdout}");
    assert_eq!(lines[0]["stage"], "load");
    assert_eq!(lines[1]["ok"], true, "第一个失败不能中止后续脚本");
}

#[test]
fn quiet_suppresses_progress_but_keeps_results() {
    let path = tmp_script("quiet", "{\"action\":\"wait\",\"duration\":1}\n");
    let (code, stdout, stderr) = run(&["-script", &path.to_string_lossy(), "--quiet"]);
    assert_eq!(code, 0);
    assert!(stdout.contains("成功"));
    assert!(!stderr.contains("隔离上下文"), "stderr={stderr}");
}

/// 🔴 硬不变式：**不带参数 ⇒ 还是纯 stdio 服务**（宿主就是这么启动它的）。
///
/// 喂一行合法请求看它有没有回响应，再关掉 stdin 看它退不退 —— 两件事都要成立。
/// 这条与 `cli::args::tests::empty_argv_keeps_the_stdio_loop` 是**同一承诺的两面**：
/// 那条验"派分没走错"，这条验"它真的还在服务"。
#[test]
fn no_args_still_serves_ndjson_over_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_memoc_cu"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("启动 sidecar 失败");

    {
        let stdin = child.stdin.as_mut().expect("拿不到 stdin");
        writeln!(stdin, "{}", r#"{"tool_name":"nope","args":{}}"#).unwrap();
        stdin.flush().unwrap();
    }
    // 关掉 stdin ⇒ EOF ⇒ 服务循环正常收尾退出
    drop(child.stdin.take());

    let out = child.wait_with_output().expect("等待 sidecar 退出失败");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("未知工具"),
        "无参数启动必须仍在服务 NDJSON，实际 stdout={stdout}"
    );
    assert_eq!(out.status.code(), Some(0), "EOF 收尾应正常退出");
}
