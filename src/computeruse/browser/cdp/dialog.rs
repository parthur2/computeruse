use super::*;

/// 解析 `Page.javascriptDialogOpening` 事件参数（type / message）；非对话框事件返回 None。
fn dialog_event_params(value: &Value) -> Option<(String, String)> {
    if value.get("method").and_then(Value::as_str) != Some("Page.javascriptDialogOpening") {
        return None;
    }
    let params = value.get("params").cloned().unwrap_or(Value::Null);
    let dtype = params
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("alert")
        .to_owned();
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    Some((dtype, message))
}

/// 处理 `Page.javascriptDialogOpening` 事件（直接操作 WebSocket，避免 async 递归）：
/// 记录最近对话框，并按当前策略自动应答（auto_dismiss=dismiss / auto_accept=accept / manual=不自动应答）。
pub(super) async fn handle_dialog_event_raw(
    ws: &mut WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    id: u32,
    value: &Value,
) {
    let Some((dtype, message)) = dialog_event_params(value) else {
        return;
    };
    let policy = DIALOG_POLICY.load(std::sync::atomic::Ordering::Relaxed);
    if policy == 2 {
        // manual：仅记录，不自动应答（等待 browser_dialog accept/dismiss）。
        *LAST_DIALOG.lock().unwrap() = Some(json!({
            "type": dtype,
            "message": message,
            "handled": false,
            "policy": dialog_policy_name(),
        }));
        return;
    }
    let action = if policy == 1 { "accept" } else { "dismiss" };
    *LAST_DIALOG.lock().unwrap() = Some(json!({
        "type": dtype,
        "message": message,
        "handled": true,
        "action": action,
        "policy": dialog_policy_name(),
    }));
    // 发送 handleJavaScriptDialog（fire-and-forget；response 由 send_command 循环忽略）。
    let _ = ws
        .send(Message::Text(
            json!({
                "id": id,
                "method": "Page.handleJavaScriptDialog",
                "params": { "accept": action == "accept" },
            })
            .to_string(),
        ))
        .await;
}

