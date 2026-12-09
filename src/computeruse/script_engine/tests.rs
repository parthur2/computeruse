use super::*;

/// 解析 JSONL 脚本为步骤数组。
fn script(json: &str) -> Vec<Value> {
    serde_json::from_str(json).expect("script json 解析失败")
}

/// 🔴 `$$` = 字面 `$`。两级脚本嵌套必需：宿主侧引擎不能把「留给客户机侧
/// 替换」的 `$var` 吃掉（2026-10-13 真机实测：语义点击链断在这一步）。
#[test]
fn se12_dollar_escape_survives_host_side_substitution() {
    let steps = script(
        r#"[
            {"action":"set_var","name":"payload","value":"{\"id\":\"$$btn.element_id\"}"},
            {"action":"set_var","name":"noescape","value":"$btn.element_id"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(
        result.variables["payload"], "{\"id\":\"$btn.element_id\"}",
        "$$ 必须还原成字面 $ 并原样传给下一级引擎"
    );
    assert_eq!(
        result.variables["noescape"], "",
        "不转义的 $var 在本级查不到变量时替换成空串（两级脚本的陷阱本身）"
    );
}

#[test]
fn se01_sequential_steps_ordered() {
    let steps = script(
        r#"[
            {"action":"wait","duration":1},
            {"action":"wait","duration":1},
            {"action":"wait","duration":1}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(result.steps_executed, 3);
    assert_eq!(result.results.len(), 3);
    for (i, entry) in result.results.iter().enumerate() {
        assert_eq!(entry["step"], (i + 1) as i64, "步骤顺序应正确");
        assert!(entry["success"].as_bool().unwrap_or(false));
    }
}

#[test]
fn se02_variables_set_increment_reference() {
    let steps = script(
        r#"[
            {"action":"set_var","name":"count","value":0},
            {"action":"increment","name":"count"},
            {"action":"increment","name":"count"},
            {"action":"set_var","name":"pos.x","value":5},
            {"action":"set_var","name":"msg","value":"count is $count"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(result.variables["count"], 2, "count 应累加到 2");
    assert_eq!(result.variables["pos"]["x"], 5, "属性访问写入应生效");
    assert_eq!(result.variables["msg"], "count is 2", "字符串内替换应生效");
}

#[test]
fn se03_condition_operators_and_logic() {
    let steps = script(
        r#"[
            {"action":"set_var","name":"n","value":5},
            {"action":"set_var","name":"flag","value":1},
            {"action":"wait","duration":1,"if":"1 < 2"},
            {"action":"wait","duration":1,"if":"3 <= 2"},
            {"action":"wait","duration":1,"if":"$n == 5"},
            {"action":"wait","duration":1,"if":"$n != 5"},
            {"action":"wait","duration":1,"if":"$n > 3 && $flag == 1"},
            {"action":"wait","duration":1,"if":"$n > 10 || $flag == 1"},
            {"action":"wait","duration":1,"if":"!false"},
            {"action":"wait","duration":1,"if":"(1 < 2) && (3 >= 3)"},
            {"action":"wait","duration":1,"if":"5 =="},
            {"action":"wait","duration":1,"if":"$missing_var == 42"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    // 期望执行 6 个条件为真的 wait；求值失败（5 ==）视为 false
    assert_eq!(result.results.len(), 6, "条件为真的步骤数应正确");
    for entry in &result.results {
        assert!(entry["success"].as_bool().unwrap_or(false));
    }
}

#[test]
fn se04_loop_with_counter() {
    let steps = script(
        r#"[
            {"action":"set_var","name":"i","value":0},
            {"label":"loop"},
            {"action":"wait","duration":1},
            {"action":"increment","name":"i"},
            {"action":"goto","label":"loop","if":"$i < 3"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(result.variables["i"], 3, "循环退出时计数器应为 3");
    assert_eq!(result.results.len(), 3, "wait 应执行 3 次");
}

#[test]
fn se05_infinite_loop_protected() {
    let steps = script(
        r#"[
        {"label":"loop"},
        {"goto":"loop"}
    ]"#,
    );
    let limits = ScriptLimits {
        max_iterations: 10,
        ..ScriptLimits::default()
    };
    let result = execute_script(&steps, &limits);
    assert!(result.is_ok(), "应返回部分结果 + error 字段，而非整体 Err");
    let err = result.unwrap().error.expect("error 字段应记录迭代上限");
    assert!(err.contains("最大迭代次数"), "错误信息应含迭代上限: {err}");
}

#[test]
fn se06_function_define_call_return() {
    let steps = script(
        r#"[
            {"define":"greet","params":["name"],"body":[
                {"action":"wait","duration":1},
                {"return":"$name"}
            ]},
            {"call":"greet","args":{"name":"张三"},"output":"$greeting"},
            {"action":"wait","duration":1,"if":"$greeting == 张三"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(
        result.variables["greeting"], "张三",
        "返回值应由 output 写入"
    );
    // call 记录 1 条 + 顶层 wait 1 条；函数体内 wait 不进入顶层 results
    assert_eq!(result.results.len(), 2);
    assert_eq!(result.results[0]["call"], "greet");
}

#[test]
fn se07_recursion_depth_exceeded() {
    let steps = script(
        r#"[
        {"define":"recur","params":[],"body":[
            {"call":"recur","args":{}}
        ]},
        {"call":"recur","args":{}}
    ]"#,
    );
    let limits = ScriptLimits {
        max_depth: 5,
        ..ScriptLimits::default()
    };
    let result = execute_script(&steps, &limits);
    assert!(result.is_ok(), "应返回部分结果 + error 字段，而非整体 Err");
    let err = result.unwrap().error.expect("error 字段应记录递归深度超限");
    assert!(err.contains("深度"), "错误信息应含深度上限: {err}");
}

#[test]
fn se08_error_handling_stop_continue_retry() {
    // stop（默认）：当前步失败即停止，返回部分结果 + error 字段
    let steps = script(
        r#"[
        {"action":"click"},
        {"action":"wait","duration":1}
    ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default());
    assert!(result.is_ok(), "应返回部分结果 + error 字段");
    let result = result.unwrap();
    let err = result.error.expect("stop 中止时 error 字段应有值");
    assert!(
        err.contains("缺少 x/y 或 target"),
        "click 缺参应报错: {err}"
    );
    // 部分结果保留：失败步骤条目计入 results
    assert!(!result.results.is_empty(), "results 应保留失败步骤条目");

    // continue：失败记录结果后继续下一步
    let steps = script(
        r#"[
        {"action":"click","on_error":"continue"},
        {"action":"wait","duration":1}
    ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(result.results.len(), 2);
    assert!(result.error.is_none(), "continue 模式无脚本级错误");
    assert!(!result.results[0]["success"].as_bool().unwrap_or(true));
    assert!(result.results[0]["error"].as_str().is_some());
    assert!(result.results[1]["success"].as_bool().unwrap_or(false));

    assert_retry_exhausted_stops();
}

/// retry:N：失败重试 N 次（间隔 500ms）后仍失败 → stop（部分结果 + error 字段）。
fn assert_retry_exhausted_stops() {
    let steps = script(
        r#"[
        {"action":"click","on_error":"retry:1"},
        {"action":"wait","duration":1}
    ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default());
    assert!(result.is_ok(), "应返回部分结果 + error 字段");
    let err = result
        .unwrap()
        .error
        .expect("retry 后仍失败时 error 字段应有值");
    assert!(
        err.contains("缺少 x/y 或 target"),
        "重试后仍应报缺参: {err}"
    );
}

#[test]
fn se09_timeout_triggered() {
    let steps = script(
        r#"[
        {"label":"loop"},
        {"action":"wait","duration":20},
        {"goto":"loop"}
    ]"#,
    );
    let limits = ScriptLimits {
        max_iterations: 1000,
        timeout_ms: 50,
        ..ScriptLimits::default()
    };
    let result = execute_script(&steps, &limits);
    assert!(result.is_ok(), "应返回部分结果 + error 字段，而非整体 Err");
    let err = result.unwrap().error.expect("error 字段应记录超时");
    assert!(err.contains("超时"), "错误信息应含超时: {err}");
}

#[test]
fn se10_output_writes_subaction_result() {
    let steps = script(
        r#"[
            {"action":"find_window","keyword":"__llmflow_nonexistent_window_12345__","output":"$win"},
            {"action":"wait","duration":1,"if":"$win.found == false"}
        ]"#,
    );
    let result = execute_script(&steps, &ScriptLimits::default()).expect("执行成功");
    assert_eq!(
        result.variables["win"]["found"], false,
        "子动作返回对象应写入 $win"
    );
    // 条件成立（$win.found == false）则 wait 执行 → 2 条结果
    assert_eq!(result.results.len(), 2);
}
