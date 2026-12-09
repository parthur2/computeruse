//! `CdpSession` 的响应/事件读取辅助（从 `session.rs` 拆出，逻辑不变）。

use super::super::*;

impl CdpSession {
    /// `send_command` 的响应等待循环（超时/报错/事件跳过）。
    pub(super) async fn await_response(&mut self, method: &str, id: u32) -> AppResult<Value> {
        let deadline = std::time::Instant::now() + Duration::from_millis(CDP_TIMEOUT_MS);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(AppError::Network {
                    message: format!("CDP 等待 {method} 响应超时"),
                    retryable: true,
                });
            }
            let message = tokio::time::timeout(remaining, self.ws.next())
                .await
                .map_err(|_| AppError::Network {
                    message: format!("CDP 等待 {method} 响应超时"),
                    retryable: true,
                })?
                .ok_or_else(|| AppError::Network {
                    message: "CDP 连接已关闭".to_owned(),
                    retryable: true,
                })?;
            let Message::Text(text) = message.map_err(|error| AppError::Network {
                message: format!("CDP 读取失败：{error}"),
                retryable: true,
            })?
            else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            if value.get("id").and_then(Value::as_u64) == Some(id as u64) {
                if let Some(error) = value.get("error") {
                    return Err(AppError::Network {
                        message: format!("CDP {method} 报错：{error}"),
                        retryable: false,
                    });
                }
                return Ok(value.get("result").cloned().unwrap_or(Value::Null));
            }
            // 其余为事件或其它响应；处理对话框事件（自动应答）后继续读。
            self.on_dialog_event(&value).await;
        }
    }

    /// `capture_network` 的事件收集循环。
    pub(super) async fn collect_network_events(
        &mut self,
        kind: &str,
        pattern: Option<&str>,
        event_method: &str,
        url_field: &str,
        duration_ms: u64,
    ) -> Vec<Value> {
        let mut events: Vec<Value> = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_millis(duration_ms.max(100));
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = self.read_one(remaining).await else {
                break;
            };
            if event.get("method").and_then(Value::as_str) != Some(event_method) {
                continue;
            }
            let url = event
                .pointer(url_field)
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(p) = pattern {
                if !url.contains(p) {
                    continue;
                }
            }
            let mut entry = json!({ "url": url });
            if kind == "request" {
                entry["method"] = json!(event
                    .pointer("/params/request/method")
                    .and_then(Value::as_str)
                    .unwrap_or(""));
            } else {
                entry["status"] = json!(event
                    .pointer("/params/response/status")
                    .and_then(Value::as_i64)
                    .unwrap_or(0));
            }
            events.push(entry);
        }
        events
    }
}
