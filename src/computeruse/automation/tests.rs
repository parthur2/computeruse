use super::*;
use serde_json::Value;
use crate::common::AppError;

#[test]
fn test_deserialize_request() {
    let json = r#"{"action": "capture"}"#;
    let request: DesktopRequest = serde_json::from_str(json).unwrap();
    assert!(matches!(request.action, DesktopAction::Capture));
}

#[test]
fn test_deserialize_click_with_target() {
    let json = r#"{"action": "click", "target": "登录"}"#;
    let request: DesktopRequest = serde_json::from_str(json).unwrap();
    assert!(matches!(request.action, DesktopAction::Click));
    assert_eq!(request.target.as_deref(), Some("登录"));
}

#[test]
fn test_deserialize_click_with_coordinates() {
    let json = r#"{"action": "click", "x": 100, "y": 200, "button": "right"}"#;
    let request: DesktopRequest = serde_json::from_str(json).unwrap();
    assert_eq!(request.x, Some(100));
    assert_eq!(request.y, Some(200));
    assert_eq!(request.button.as_deref(), Some("right"));
}

#[test]
fn test_deserialize_key_with_modifiers() {
    let json = r#"{"action": "key", "key": "c", "modifiers": ["ctrl"]}"#;
    let request: DesktopRequest = serde_json::from_str(json).unwrap();
    assert_eq!(request.key.as_deref(), Some("c"));
    assert_eq!(request.modifiers, Some(vec!["ctrl".to_owned()]));
}

#[test]
fn test_deserialize_script() {
    let json = r#"{
        "action": "run_script",
        "steps": [
            {"action": "click", "target": "登录"},
            {"action": "type", "text": "admin"}
        ]
    }"#;
    let request: DesktopRequest = serde_json::from_str(json).unwrap();
    assert!(matches!(request.action, DesktopAction::RunScript));
    assert!(request.steps.is_some());
    assert_eq!(request.steps.unwrap().len(), 2);
}

#[test]
fn test_deserialize_browser_check_uncheck_clear() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_check\",\"selector\":\"#cb\"}").unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserCheck));
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_uncheck\",\"selector\":\"#cb\"}").unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserUncheck));
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_clear\",\"selector\":\"#in\"}").unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserClear));
}

#[test]
fn test_deserialize_browser_dialog_and_popup() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_dialog\",\"dialog_action\":\"accept\",\"text\":\"yes\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserDialog));
    assert_eq!(r.dialog_action.as_deref(), Some("accept"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_wait_popup\",\"target\":\"newtab\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserWaitPopup));
}

#[test]
fn test_deserialize_browser_dragto() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_dragto\",\"selector\":\"#src\",\"target\":\"#dst\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserDragto));
    assert_eq!(r.selector.as_deref(), Some("#src"));
    assert_eq!(r.target.as_deref(), Some("#dst"));
}

#[test]
fn test_browser_check_missing_selector_errors() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_check\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_dialog_missing_action_errors() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_dialog\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_dragto_missing_target_errors() {
    let r: DesktopRequest =
        serde_json::from_str("{\"action\":\"browser_dragto\",\"selector\":\"#src\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_deserialize_locator_count_and_bbox() {
    let r: DesktopRequest =
        serde_json::from_str("{\"action\":\"browser_locator_count\",\"selector\":\".item\"}")
            .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserLocatorCount));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_bounding_box\",\"selector\":\".btn\",\"index\":2,\"strict\":true}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserBoundingBox));
    assert_eq!(r.index, Some(2));
    assert!(r.strict);
}

#[test]
fn test_deserialize_element_ops() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_get_attribute\",\"selector\":\"a\",\"assert_name\":\"href\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserGetAttribute));
    assert_eq!(r.assert_name.as_deref(), Some("href"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_get_text\",\"selector\":\"h1\",\"assert_name\":\"text\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserGetText));
    let r: DesktopRequest =
        serde_json::from_str("{\"action\":\"browser_get_value\",\"selector\":\"#in\"}").unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserGetValue));
    let r: DesktopRequest =
        serde_json::from_str("{\"action\":\"browser_is_visible\",\"selector\":\"#el\"}").unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserIsVisible));
}

#[test]
fn test_deserialize_network_capture() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_network_capture\",\"target\":\"response\",\"query_name\":\"/api/\",\"duration\":2000}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserNetworkCapture));
    assert_eq!(r.target.as_deref(), Some("response"));
    assert_eq!(r.query_name.as_deref(), Some("/api/"));
}

#[test]
fn test_deserialize_navigate_wait_until() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_navigate\",\"url\":\"https://x.test\",\"wait_until\":\"networkidle\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserNavigate));
    assert_eq!(r.wait_until.as_deref(), Some("networkidle"));
}

#[test]
fn test_browser_get_attribute_missing_name_errors() {
    let r: DesktopRequest =
        serde_json::from_str("{\"action\":\"browser_get_attribute\",\"selector\":\"a\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_locator_count_missing_selector_errors() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_locator_count\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_deserialize_console_and_page_error_capture() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_console_capture\",\"target\":\"error\",\"query_name\":\"failed\",\"duration\":2000}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserConsoleCapture));
    assert_eq!(r.target.as_deref(), Some("error"));
    assert_eq!(r.query_name.as_deref(), Some("failed"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_page_error_capture\",\"query_name\":\"TypeError\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserPageErrorCapture));
}

#[test]
fn test_deserialize_set_content_and_scroll_into_view() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_content\",\"text\":\"<h1>hi</h1>\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetContent));
    assert_eq!(r.text.as_deref(), Some("<h1>hi</h1>"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_scroll_into_view\",\"selector\":\"#el\",\"index\":1,\"strict\":true}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserScrollIntoView));
    assert_eq!(r.index, Some(1));
    assert!(r.strict);
}

#[test]
fn test_deserialize_upload_multi_file() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_upload\",\"selector\":\"#f\",\"file_paths\":[\"a.png\",\"b.png\"]}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserUpload));
    assert_eq!(r.file_paths.as_deref().map(|v| v.len()), Some(2));
}

#[test]
fn test_browser_set_content_missing_text_errors() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_set_content\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_scroll_into_view_missing_selector_errors() {
    let r: DesktopRequest = serde_json::from_str("{\"action\":\"browser_scroll_into_view\"}").unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_deserialize_emulate_media() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_emulate_media\",\"query_name\":\"dark\",\"target\":\"screen\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserEmulateMedia));
    assert_eq!(r.query_name.as_deref(), Some("dark"));
    assert_eq!(r.target.as_deref(), Some("screen"));
}

#[test]
fn test_deserialize_set_geolocation() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_geolocation\",\"x\":39908600,\"y\":116397500,\"duration\":50}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetGeolocation));
    assert_eq!(r.x, Some(39908600));
    assert_eq!(r.y, Some(116397500));
}

#[test]
fn test_deserialize_set_extra_headers() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_extra_headers\",\"text\":\"{\\\"Authorization\\\":\\\"Bearer xxx\\\"}\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetExtraHeaders));
}

#[test]
fn test_deserialize_set_offline_and_http_auth() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_offline\",\"target\":\"on\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetOffline));
    assert_eq!(r.target.as_deref(), Some("on"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_http_auth\",\"query_name\":\"admin\",\"text\":\"secret\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetHttpAuth));
    assert_eq!(r.query_name.as_deref(), Some("admin"));
}

#[test]
fn test_deserialize_locator_evaluate_and_storage_state() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_locator_evaluate\",\"selector\":\"#el\",\"expression\":\"el.innerText\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserLocatorEvaluate));
    assert_eq!(r.expression.as_deref(), Some("el.innerText"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_storage_state_save\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserStorageStateSave));
}

#[test]
fn test_deserialize_expect_download() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_expect_download\",\"selector\":\"#dl-btn\",\"duration\":15000}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserExpectDownload));
    assert_eq!(r.selector.as_deref(), Some("#dl-btn"));
}

#[test]
fn test_browser_set_http_auth_missing_username_errors() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_http_auth\",\"text\":\"secret\"}",
    )
    .unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_locator_evaluate_missing_expression_errors() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_locator_evaluate\",\"selector\":\"#el\"}",
    )
    .unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_deserialize_emulate_device_and_timezone_locale() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_emulate_device\",\"query_name\":\"iPhone 14\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserEmulateDevice));
    assert_eq!(r.query_name.as_deref(), Some("iPhone 14"));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_timezone\",\"query_name\":\"Asia/Shanghai\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetTimezone));
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_set_locale\",\"query_name\":\"zh-CN\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserSetLocale));
}

#[test]
fn test_deserialize_tap() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_tap\",\"selector\":\"#btn\",\"index\":0}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserTap));
    assert_eq!(r.selector.as_deref(), Some("#btn"));
    assert_eq!(r.index, Some(0));
}

#[test]
fn test_browser_emulate_device_missing_name_errors() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_emulate_device\"}",
    )
    .unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_browser_tap_missing_selector_errors() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_tap\"}",
    )
    .unwrap();
    let resp = DesktopAutomation::execute(r);
    assert!(resp.is_err());
}

#[test]
fn test_deserialize_query_by_testid() {
    let r: DesktopRequest = serde_json::from_str(
        "{\"action\":\"browser_query\",\"query_by\":\"testid\",\"selector\":\"submit-btn\"}",
    )
    .unwrap();
    assert!(matches!(r.action, DesktopAction::BrowserQuery));
    assert_eq!(r.query_by.as_deref(), Some("testid"));
    assert_eq!(r.selector.as_deref(), Some("submit-btn"));
}

// ── 响应信封（v1.8.4）───────────────────────────────────────────────

/// 🔴 线上响应必须**恰好一层**信封：负载直接躺在 `data` 里。
///
/// 守的是 v1.8.4 修掉的那个缺陷：`main.rs` 曾把 `DesktopResponse`
/// （自带 success/data/error）再包一层，于是成功响应成了
/// `{"data":{"data":<真实负载>,…},…}`。宿主侧 `client.rs` 只剥一层，
/// 模型拿到的工具结果是"一个 success 套着一个 success"。
/// `assert!` 里那条 `data` 不含 `success` 的断言就是本测试的全部意义 ——
/// 一旦有人"顺手"在外层又包一次，这里立刻红。
#[test]
fn response_envelope_is_exactly_one_layer() {
    let payload = serde_json::json!({"count": 1, "pages": [{"url": "https://a.example/"}]});
    let value = encode_response(Ok(DesktopResponse {
        success: true,
        data: Some(payload.clone()),
        error: None,
    }));

    assert_eq!(value["success"], serde_json::json!(true));
    assert_eq!(value["error"], Value::Null);
    assert_eq!(
        value["data"], payload,
        "真实负载要直接躺在 data 里，不能被再包一层"
    );
    assert!(
        value["data"].get("success").is_none() && value["data"].get("data").is_none(),
        "data 里不允许再出现 success/data（双层信封回归）：{value}"
    );
}

/// `Err` 与成功走同一个构造点 ⇒ 形状必然一致（都是单层，`data` 为 null）。
#[test]
fn error_response_has_the_same_single_layer_shape() {
    let value = encode_response(Err(AppError::Storage("browser_eval 缺少 expression".into())));

    assert_eq!(value["success"], serde_json::json!(false));
    assert_eq!(value["data"], Value::Null);
    let error = value["error"].as_str().unwrap_or_default();
    assert!(
        error.contains("缺少 expression"),
        "错误文案要原样透出，实际 {error}"
    );
    assert!(
        value.get("data").is_some() && value.get("error").is_some(),
        "三个字段一个都不能少：{value}"
    );
}

/// 没数据的成功响应（`data: None`）也要是合法的单层信封，
/// 不能退化成 `{"success":true}`（宿主侧读 `data` 会拿到 null 而不是报错）。
#[test]
fn success_without_payload_keeps_null_data() {
    let value = encode_response(Ok(DesktopResponse {
        success: true,
        data: None,
        error: None,
    }));
    assert_eq!(value["success"], serde_json::json!(true));
    assert_eq!(value["data"], Value::Null);
}

/// `main.rs` 是 **bin**，`cargo test --lib` **不编译它** ——
/// 所以"线上循环有没有多包一层"靠上面那些断言抓不到（改坏了也全绿）。
/// 这里读源码兜住：它必须调用共享的 [`encode_response`]，
/// 且不得再出现"把 `execute` 的结果直接当作 `data` 值"的写法。
#[test]
fn main_goes_through_the_shared_encoder() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs");
    let source = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("读不到 {}: {error}", path.display()));

    assert!(
        source.contains("encode_response"),
        "main.rs 必须用 encode_response 构造响应信封，否则双层信封会回来"
    );
    assert!(
        !source.contains("\"data\": val"),
        "main.rs 里出现了 `\"data\": val` —— 那是把携带 success/data/error 的 \
         DesktopResponse 又包了一层，正是 v1.8.4 修掉的缺陷"
    );
}
