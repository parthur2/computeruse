use super::*;

impl CdpSession {
    /// 等待特定请求（Network.requestWillBeSent 匹配 URL 子串，timeout_ms 内）。
    pub async fn wait_for_request(
        &mut self,
        url_substr: &str,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        self.send_command("Network.enable", json!({})).await?;
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = self.read_one(remaining).await else {
                break;
            };
            if event.get("method").and_then(Value::as_str) != Some("Network.requestWillBeSent") {
                continue;
            }
            let req_url = event
                .pointer("/params/request/url")
                .and_then(Value::as_str)
                .unwrap_or("");
            if req_url.contains(url_substr) {
                return Ok(json!({
                    "found": true,
                    "url": req_url,
                    "method": event.pointer("/params/request/method").and_then(Value::as_str).unwrap_or(""),
                }));
            }
        }
        Ok(json!({ "found": false, "pattern": url_substr }))
    }

    /// 等待特定响应（Network.responseReceived 匹配 URL 子串，timeout_ms 内）。
    pub async fn wait_for_response(
        &mut self,
        url_substr: &str,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        self.send_command("Network.enable", json!({})).await?;
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = self.read_one(remaining).await else {
                break;
            };
            if event.get("method").and_then(Value::as_str) != Some("Network.responseReceived") {
                continue;
            }
            let resp_url = event
                .pointer("/params/response/url")
                .and_then(Value::as_str)
                .unwrap_or("");
            if resp_url.contains(url_substr) {
                return Ok(json!({
                    "found": true,
                    "url": resp_url,
                    "status": event.pointer("/params/response/status").and_then(Value::as_i64).unwrap_or(0),
                }));
            }
        }
        Ok(json!({ "found": false, "pattern": url_substr }))
    }

    /// 新建标签页（Target.createTarget），返回 targetId。
    pub async fn create_target(&mut self, url: &str) -> AppResult<String> {
        let result = self
            .send_command("Target.createTarget", json!({ "url": url }))
            .await?;
        Ok(result
            .get("targetId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned())
    }

    /// 关闭标签页（Target.closeTarget）。
    pub async fn close_target(&mut self, target_id: &str) -> AppResult<bool> {
        let result = self
            .send_command("Target.closeTarget", json!({ "targetId": target_id }))
            .await?;
        Ok(result
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// 获取页面标题（document.title）。
    pub async fn page_title(&mut self) -> AppResult<String> {
        let v = self.evaluate("document.title").await?;
        Ok(v.as_str().unwrap_or_default().to_owned())
    }

    /// 获取当前 URL（location.href）。
    pub async fn page_url(&mut self) -> AppResult<String> {
        let v = self.evaluate("location.href").await?;
        Ok(v.as_str().unwrap_or_default().to_owned())
    }

    /// 获取页面 HTML（document.documentElement.outerHTML）。
    pub async fn page_content(&mut self) -> AppResult<String> {
        let v = self
            .evaluate("document.documentElement ? document.documentElement.outerHTML : ''")
            .await?;
        Ok(v.as_str().unwrap_or_default().to_owned())
    }

    /// 等待页面加载完成（Page.loadEventFired）。
    pub async fn wait_load_state(&mut self) -> AppResult<bool> {
        self.wait_event("Page.loadEventFired").await?;
        Ok(true)
    }

    /// 逐键输入到当前聚焦元素（Input.insertText，触发逐字符输入行为）。
    pub async fn insert_text(&mut self, text: &str) -> AppResult<bool> {
        self.send_command("Input.insertText", json!({ "text": text }))
            .await?;
        Ok(true)
    }

    /// 网页截图（Page.captureScreenshot）：selector 指定则元素截图，full_page 全页截图。
    pub async fn screenshot(
        &mut self,
        selector: Option<&str>,
        full_page: bool,
    ) -> AppResult<Value> {
        let mut params = json!({ "format": "png" });
        if full_page {
            params["captureBeyondViewport"] = json!(true);
        }
        if let Some(sel) = selector {
            if let Some(clip) = self.screenshot_clip(sel).await? {
                params["clip"] = clip;
            }
        }
        let result = self.send_command("Page.captureScreenshot", params).await?;
        let base64 = result
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        // 附带视口尺寸（便于 LLM 判断图片大小）
        let size = self
            .evaluate("(() => ({ w: window.innerWidth, h: window.innerHeight }))()")
            .await
            .ok();
        let (vw, vh) = (
            size.as_ref()
                .and_then(|v| v.get("w"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
            size.as_ref()
                .and_then(|v| v.get("h"))
                .and_then(Value::as_i64)
                .unwrap_or(0),
        );
        Ok(
            json!({ "format": "png", "base64": base64, "viewport_width": vw, "viewport_height": vh }),
        )
    }

    /// selector 存在时计算截图裁剪区域（元素 bounding rect）；取不到四项坐标返回 None。
    async fn screenshot_clip(&mut self, sel: &str) -> AppResult<Option<Value>> {
        let root = frame_root(None);
        let rect = self
            .evaluate(&format!(
                "(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return null; \
                 const r = el.getBoundingClientRect(); \
                 return {{x: r.x, y: r.y, width: r.width, height: r.height}}; }})()",
                root = root,
                sel = serde_json::to_string(sel).unwrap_or_default()
            ))
            .await?;
        let (Some(x), Some(y), Some(w), Some(h)) = (
            rect.get("x").and_then(Value::as_f64),
            rect.get("y").and_then(Value::as_f64),
            rect.get("width").and_then(Value::as_f64),
            rect.get("height").and_then(Value::as_f64),
        ) else {
            return Ok(None);
        };
        Ok(Some(
            json!({ "x": x, "y": y, "width": w, "height": h, "scale": 1 }),
        ))
    }

    /// 上传文件到 input[type=file]（DOM.setFileInputFiles）。
    pub async fn upload_file(&mut self, selector: &str, file_paths: &[String]) -> AppResult<bool> {
        let doc = self
            .send_command(
                "DOM.getDocument",
                json!({ "depth": -1, "pierce": true }),
            )
            .await?;
        let root_id = doc
            .pointer("/root/nodeId")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let node = self
            .send_command(
                "DOM.querySelector",
                json!({ "nodeId": root_id, "selector": selector }),
            )
            .await?;
        let node_id = node.get("nodeId").and_then(Value::as_i64).unwrap_or(0);
        if node_id == 0 {
            return Ok(false);
        }
        self.send_command(
            "DOM.setFileInputFiles",
            json!({ "nodeId": node_id, "files": file_paths }),
        )
        .await?;
        Ok(true)
    }

    /// 设置下载行为（Browser.setDownloadBehavior，下载到指定目录）。
    pub async fn set_download_behavior(&mut self, download_path: &str) -> AppResult<bool> {
        self.send_command(
            "Browser.setDownloadBehavior",
            json!({ "behavior": "allow", "downloadPath": download_path, "eventsEnabled": true }),
        )
        .await?;
        Ok(true)
    }

    /// 等待 URL 变为包含指定子串（轮询 location.href）。
    pub async fn wait_for_url(&mut self, substr: &str, timeout_ms: u64) -> AppResult<Value> {
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let url = self.page_url().await.unwrap_or_default();
            if url.contains(substr) {
                return Ok(json!({ "found": true, "url": url }));
            }
            if std::time::Instant::now() >= deadline {
                return Ok(json!({ "found": false, "pattern": substr, "url": url }));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// 等待 JS 条件为真（轮询执行表达式，返回布尔）。
    pub async fn wait_for_function(
        &mut self,
        expression: &str,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let ok = self
                .evaluate(&format!("(() => {{ try {{ return Boolean({expression}); }} catch (e) {{ return false; }} }})()"))
                .await
                .unwrap_or(Value::Bool(false))
                .as_bool()
                .unwrap_or(false);
            if ok {
                return Ok(json!({ "found": true }));
            }
            if std::time::Instant::now() >= deadline {
                return Ok(json!({ "found": false, "expression": expression }));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// 按键/组合键（Input.dispatchKeyEvent，触发浏览器默认行为）。
    /// `key` 支持单键（enter/tab/escape/方向键/字母）或组合键（"Ctrl+A"、"Ctrl+Shift+Enter"）。
    pub async fn press_key(&mut self, key: &str, timeout_ms: u64) -> AppResult<bool> {
        let mut modifiers = 0u32;
        let mut main_key = key.trim();
        // 拆组合键："Ctrl+Shift+Enter" → 修饰键 + 主键
        if main_key.contains('+') {
            let parts: Vec<&str> = main_key.split('+').collect();
            for part in parts.iter().take(parts.len() - 1) {
                modifiers |= match part.trim().to_ascii_lowercase().as_str() {
                    "alt" => 1,
                    "ctrl" | "control" => 2,
                    "meta" | "win" | "cmd" | "super" => 4,
                    "shift" => 8,
                    _ => 0,
                };
            }
            main_key = parts.last().unwrap_or(&"").trim();
        }
        // CDP 键盘事件需要 key 的标准名（KeyboardEvent.key 值），未映射时原样传。
        let key_name = normalize_cdp_key(main_key);
        self.send_command(
            "Input.dispatchKeyEvent",
            json!({ "type": "rawKeyDown", "key": key_name, "modifiers": modifiers }),
        )
        .await?;
        self.send_command(
            "Input.dispatchKeyEvent",
            json!({ "type": "keyUp", "key": key_name, "modifiers": modifiers }),
        )
        .await?;
        let _ = timeout_ms; // 预留：未来可等待页面响应
        Ok(true)
    }

    /// 语义化定位：按文本/角色/placeholder/css 查找元素，返回匹配列表（text+selector+位置）。
    pub async fn query(&mut self, by: &QueryBy, frame: Option<&str>) -> AppResult<Value> {
        let value = self.evaluate(&query_expression(by, frame)).await?;
        let elements = value.as_array().cloned().unwrap_or_default();
        Ok(json!({ "count": elements.len(), "elements": elements }))
    }

    /// 断言：验证元素状态/文本/值/数量/URL，返回 {passed, actual}。
    pub async fn assert_web(
        &mut self,
        assertion: &Assertion,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        self.evaluate(&assert_expression(assertion, frame)).await
    }

    /// 断言带自动重试（对应 Playwright `expect()` 的自动重试机制）。
    /// 轮询执行断言，直到 passed=true 或超时（timeout_ms 内每 retry_interval_ms 重试）。
    pub async fn assert_web_with_retry(
        &mut self,
        assertion: &Assertion,
        frame: Option<&str>,
        timeout_ms: u64,
        retry_interval_ms: u64,
    ) -> AppResult<Value> {
        let expr = assert_expression(assertion, frame);
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        let mut last_result: Option<Value> = None;
        loop {
            let result = self.evaluate(&expr).await?;
            let passed = result
                .get("passed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if passed {
                return Ok(result);
            }
            if std::time::Instant::now() >= deadline {
                return Ok(json!({
                    "passed": false,
                    "actual": last_result.unwrap_or(result).get("actual").cloned().unwrap_or(Value::Null),
                    "timeout": true,
                    "timeout_ms": timeout_ms,
                }));
            }
            last_result = Some(result);
            tokio::time::sleep(Duration::from_millis(retry_interval_ms.max(50))).await;
        }
    }

    /// 发送命令但不等待响应（fire-and-forget，mock 事件循环内回复用）。
    pub(super) async fn send_async(&mut self, method: &str, params: Value) -> AppResult<()> {
        let id = self.next_id;
        self.next_id += 1;
        self.ws
            .send(Message::Text(
                json!({ "id": id, "method": method, "params": params }).to_string(),
            ))
            .await
            .map_err(|error| AppError::Network {
                message: format!("CDP 发送 {method} 失败：{error}"),
                retryable: true,
            })?;
        Ok(())
    }

    /// 读取一条 CDP 消息并解析为 JSON（timeout 内；超时/关闭返回 Err）。
    pub(super) async fn read_one(&mut self, timeout: Duration) -> AppResult<Value> {
        let message = tokio::time::timeout(timeout, self.ws.next())
            .await
            .map_err(|_| AppError::Network {
                message: "CDP 读取超时".to_owned(),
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
            return Err(AppError::Network {
                message: "CDP 非文本消息".to_owned(),
                retryable: false,
            });
        };
        serde_json::from_str::<Value>(&text).map_err(|_| AppError::Network {
            message: "CDP 消息解析失败".to_owned(),
            retryable: false,
        })
    }

    /// 网络 mock：导航后拦截匹配 URL 的请求，按规则返回假响应（duration_ms 后放行）。
    pub async fn run_mock(
        &mut self,
        url: &str,
        rules: &[MockRule],
        duration_ms: u64,
    ) -> AppResult<Value> {
        self.navigate(url).await?;
        self.send_command(
            "Fetch.enable",
            json!({ "patterns": [{ "urlPattern": "*" }] }),
        )
        .await?;
        let (intercepted, continued) = self.mock_loop(rules, duration_ms).await;
        let _ = self.send_command("Fetch.disable", json!({})).await;
        Ok(json!({
            "intercepted": intercepted,
            "continued": continued,
            "duration_ms": duration_ms,
        }))
    }

    /// mock 事件循环：读事件 → 匹配规则 → 计数，返回 (intercepted, continued)。
    async fn mock_loop(&mut self, rules: &[MockRule], duration_ms: u64) -> (u32, u32) {
        let deadline = std::time::Instant::now() + Duration::from_millis(duration_ms.max(100));
        let mut intercepted = 0u32;
        let mut continued = 0u32;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = self.read_one(remaining).await else {
                break;
            };
            let Some((request_id, req_url, req_method)) = Self::paused_request_target(&event) else {
                continue;
            };
            let rule = rules.iter().find(|r| {
                req_url.contains(&r.pattern)
                    && r.method
                        .as_deref()
                        .is_none_or(|m| m.eq_ignore_ascii_case(&req_method))
            });
            let (i, c) = match rule {
                Some(rule) => self.apply_mock_rule(rule, &request_id).await,
                None => {
                    let _ = self
                        .send_async("Fetch.continueRequest", json!({ "requestId": request_id }))
                        .await;
                    (0, 1)
                }
            };
            intercepted += i;
            continued += c;
        }
        (intercepted, continued)
    }

    /// 解析 `Fetch.requestPaused` 事件为 (requestId, url, method)；非该事件或 id 为空返回 None。
    fn paused_request_target(event: &Value) -> Option<(String, String, String)> {
        if event.get("method").and_then(Value::as_str) != Some("Fetch.requestPaused") {
            return None;
        }
        let request_id = event
            .pointer("/params/requestId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if request_id.is_empty() {
            return None;
        }
        let req_url = event
            .pointer("/params/request/url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let req_method = event
            .pointer("/params/request/method")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        Some((request_id, req_url, req_method))
    }

    /// 按规则处理被拦截的请求，返回 (intercepted, continued) 增量。
    async fn apply_mock_rule(&mut self, rule: &MockRule, request_id: &str) -> (u32, u32) {
        match rule.action.as_deref().unwrap_or("fulfill") {
            "abort" => {
                // 模拟请求失败（对应 Playwright route.abort）
                let _ = self
                    .send_async(
                        "Fetch.failRequest",
                        json!({
                            "requestId": request_id,
                            "errorReason": "Failed",
                        }),
                    )
                    .await;
                (1, 0)
            }
            "continue" => {
                let _ = self
                    .send_async("Fetch.continueRequest", json!({ "requestId": request_id }))
                    .await;
                (0, 1)
            }
            _ => {
                let _ = self
                    .send_async(
                        "Fetch.fulfillRequest",
                        json!({
                            "requestId": request_id,
                            "responseCode": rule.status,
                            "responseHeaders": [{"name": "Content-Type", "value": rule.content_type}],
                            "body": base64::engine::general_purpose::STANDARD.encode(&rule.body),
                        }),
                    )
                    .await;
                (1, 0)
            }
        }
    }

    /// 获取页面 frame 树（frameId/url/name/parentId，供跨域 iframe 定位）。
    pub async fn get_frame_tree(&mut self) -> AppResult<Value> {
        let result = self.send_command("Page.getFrameTree", json!({})).await?;
        fn flatten(tree: &Value, out: &mut Vec<Value>) {
            let frame = &tree["frame"];
            let mut entry = json!({
                "frame_id": frame["id"].as_str().unwrap_or(""),
                "url": frame["url"].as_str().unwrap_or(""),
                "name": frame["name"].as_str().unwrap_or(""),
            });
            if let Some(parent) = frame.get("parentId") {
                entry["parent_id"] = parent.clone();
            }
            out.push(entry);
            if let Some(children) = tree.get("childFrames").and_then(Value::as_array) {
                for child in children {
                    flatten(child, out);
                }
            }
        }
        let mut frames = vec![];
        if let Some(tree) = result.get("frameTree") {
            flatten(tree, &mut frames);
        }
        Ok(json!({ "count": frames.len(), "frames": frames }))
    }

    /// 在指定 frame 的执行上下文执行 JS（跨域 iframe 支持，经 executionContextCreated 定位 contextId）。
    pub async fn evaluate_in_frame(
        &mut self,
        frame_id: &str,
        expression: &str,
    ) -> AppResult<Value> {
        self.send_command("Runtime.enable", json!({})).await?;
        let deadline = std::time::Instant::now() + Duration::from_millis(5_000);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(AppError::Network {
                    message: format!(
                        "在 frame {frame_id} 中未找到执行上下文（跨域 iframe 需已加载）"
                    ),
                    retryable: true,
                });
            }
            let Ok(event) = self.read_one(remaining).await else {
                return Err(AppError::Network {
                    message: "读取 CDP 上下文事件失败".to_owned(),
                    retryable: true,
                });
            };
            if event.get("method").and_then(Value::as_str)
                != Some("Runtime.executionContextCreated")
            {
                continue;
            }
            let ctx_id = event.pointer("/params/context/id").and_then(Value::as_i64);
            let ctx_frame = event
                .pointer("/params/context/auxData/frameId")
                .and_then(Value::as_str);
            if let (Some(ctx_id), Some(ctx_frame)) = (ctx_id, ctx_frame) {
                if ctx_frame == frame_id {
                    return self.evaluate_with_context(ctx_id, expression).await;
                }
            }
        }
    }

    /// 在指定 execution context 执行 JS（跨域 iframe 求值）。
    pub(super) async fn evaluate_with_context(
        &mut self,
        context_id: i64,
        expression: &str,
    ) -> AppResult<Value> {
        let result = self
            .send_command(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "contextId": context_id,
                    "returnByValue": true,
                    "awaitPromise": true
                }),
            )
            .await?;
        if let Some(exception) = result.get("exceptionDetails") {
            return Err(AppError::Network {
                message: format!("页面脚本执行异常：{exception}"),
                retryable: false,
            });
        }
        Ok(result
            .get("result")
            .and_then(|v| v.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }
}
