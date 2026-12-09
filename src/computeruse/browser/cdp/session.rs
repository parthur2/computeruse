use super::*;

mod interact;
mod response;

impl CdpSession {
    /// 连接指定调试端口的第一个 page target。
    pub async fn connect(port: u16) -> AppResult<Self> {
        Self::connect_target(port, None).await
    }

    /// 连接指定调试端口的目标标签页。
    ///
    /// - `Some(targetId)`：连**指定**标签页；找不到就报错，不静默换一张页。
    /// - `None`：走 [`pick_default_target`] —— 上次用过的那张页优先，其次真实网页，
    ///   浏览器内部页垫底。**不再取"列表里第一个"**，那正是内部页抢走"当前页"的入口。
    ///
    /// 无论走哪条路径，连上之后都会把它记成该端口的"当前页"（[`remember_target`]）。
    pub async fn connect_target(port: u16, target_id: Option<&str>) -> AppResult<Self> {
        let targets = fetch_json(format!("http://127.0.0.1:{port}/json/list")).await?;
        let list = targets.as_array().ok_or_else(|| AppError::Network {
            message: format!("CDP /json/list 返回格式异常（端口 {port}）"),
            retryable: false,
        })?;

        let remembered = remembered_target(port);
        let (tid, ws_url) = match target_id {
            Some(tid) => list
                .iter()
                .find(|t| t.get("id").and_then(Value::as_str) == Some(tid))
                .and_then(target_pair)
                .ok_or_else(|| AppError::Network {
                    message: format!("CDP 找不到标签页 targetId={tid}（可能已关闭）"),
                    retryable: true,
                })?,
            None => pick_default_target(list, remembered.as_deref()).ok_or_else(|| {
                AppError::Network {
                    message: format!("CDP 端口 {port} 没有可用的页面目标，请打开一个网页后重试"),
                    retryable: true,
                }
            })?,
        };
        remember_target(port, &tid);

        let (ws, _) = tokio_tungstenite::connect_async(ws_url)
            .await
            .map_err(|error| AppError::Network {
                message: format!("CDP WebSocket 连接失败：{error}"),
                retryable: true,
            })?;
        let mut session = Self {
            ws,
            next_id: 1,
            port,
        };
        // 启用 Page 域以接收 javascriptDialogOpening 等事件（对话框自动处理依赖此）。
        let _ = session.send_command("Page.enable", json!({})).await;
        Ok(session)
    }

    /// 列出外置浏览器所有标签页（targetId/title/url/type）。
    pub async fn list_pages(port: u16) -> AppResult<Value> {
        let targets = fetch_json(format!("http://127.0.0.1:{port}/json/list")).await?;
        let list = targets.as_array().cloned().unwrap_or_default();
        let pages: Vec<Value> = list
            .into_iter()
            .filter(|t| t.get("type").and_then(Value::as_str) == Some("page"))
            .map(|t| {
                json!({
                    "target_id": t.get("id").and_then(Value::as_str).unwrap_or_default(),
                    "title": t.get("title").and_then(Value::as_str).unwrap_or_default(),
                    "url": t.get("url").and_then(Value::as_str).unwrap_or_default(),
                })
            })
            .collect();
        Ok(json!({ "count": pages.len(), "pages": pages }))
    }

    /// 发送命令并等待对应 id 的响应。
    pub(super) async fn send_command(&mut self, method: &str, params: Value) -> AppResult<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({ "id": id, "method": method, "params": params });
        self.ws
            .send(Message::Text(payload.to_string()))
            .await
            .map_err(|error| AppError::Network {
                message: format!("CDP 发送 {method} 失败：{error}"),
                retryable: true,
            })?;
        self.await_response(method, id).await
    }

    /// 处理 `Page.javascriptDialogOpening` 事件：记录最近对话框，并按当前策略自动应答
    /// （auto_dismiss=dismiss / auto_accept=accept / manual=不自动应答，交由 browser_dialog）。
    pub(super) async fn on_dialog_event(&mut self, value: &Value) {
        let id = self.next_id;
        self.next_id += 1;
        handle_dialog_event_raw(&mut self.ws, id, value).await;
    }

    /// 等待指定方法名的事件（忽略期间其它消息）。
    pub(super) async fn wait_event(&mut self, method: &str) -> AppResult<()> {
        let deadline = std::time::Instant::now() + Duration::from_millis(CDP_TIMEOUT_MS);
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Err(AppError::Network {
                    message: format!("CDP 等待事件 {method} 超时"),
                    retryable: true,
                });
            }
            let message = tokio::time::timeout(remaining, self.ws.next())
                .await
                .map_err(|_| AppError::Network {
                    message: format!("CDP 等待事件 {method} 超时"),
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
            if value.get("method").and_then(Value::as_str) == Some(method) {
                return Ok(());
            }
        }
    }

    /// 导航到 URL 并等待页面加载完成。
    pub async fn navigate(&mut self, url: &str) -> AppResult<()> {
        self.send_command("Page.navigate", json!({ "url": url }))
            .await?;
        self.wait_event("Page.loadEventFired").await
    }

    /// 执行任意 JS 表达式并返回其值（`returnByValue`），读取/控制 DOM。
    pub async fn evaluate(&mut self, expression: &str) -> AppResult<Value> {
        let result = self
            .send_command(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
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

    /// 取 `document.body.innerText`（frame=同源 iframe selector，空=主 frame）。
    pub async fn evaluate_text(&mut self, frame: Option<&str>) -> AppResult<String> {
        let root = frame_root(frame);
        let value = self
            .evaluate(&format!(
                "(() => {{ {root} return doc.body ? doc.body.innerText : ''; }})()"
            ))
            .await?;
        Ok(value.as_str().unwrap_or_default().to_owned())
    }

    /// 可交互元素快照（a/button/input/textarea/select/[role=button] 的 text+selector+位置）。
    /// 返回 `{count, elements}`；frame=同源 iframe selector。
    pub async fn snapshot(&mut self, frame: Option<&str>) -> AppResult<Value> {
        let root = frame_root(frame);
        let js = format!(
            r#"(() => {{ {root}
  const els = Array.from(doc.querySelectorAll(
    'a,button,input,textarea,select,[role="button"],[role="link"],[role="tab"]'
  )).filter(e => e.offsetParent !== null || e === doc.activeElement);
  return els.map((e, i) => {{
    const r = e.getBoundingClientRect();
    const text = (e.innerText || e.value || e.placeholder ||
      e.getAttribute('aria-label') || e.textContent || '').trim().slice(0, 80);
    return {{
      tag: e.tagName.toLowerCase(),
      text,
      href: e.href || '',
      input_type: e.type || '',
      selector: cssPath(e),
      x: Math.round(r.x), y: Math.round(r.y),
      w: Math.round(r.width), h: Math.round(r.height),
    }};
  }}).filter(e => e.w > 0 && e.h > 0);
}})()"#,
            root = root
        );
        let js = format!("(() => {{ {} {} }})()", super::super::CSS_PATH_FN, js);
        let value = self.evaluate(&js).await?;
        let elements = value.as_array().cloned().unwrap_or_default();
        Ok(json!({ "count": elements.len(), "elements": elements }))
    }

    /// 点击指定 selector 的元素（auto-wait：先等元素可见可操作，超时返回 false）。
    /// `loc` 支持 nth/first/last + strict（None=首个匹配，向后兼容）。
    pub async fn click(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        loc: Option<LocatorSel>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let (idx, strict) = loc_args_js(&loc);
        let expr = format!(
            "(() => {{ {}{}{} const els = locSelect(doc, {sel}); \
             const picked = locPick(els, {idx}, {strict}); \
             if (picked.error) return false; \
             const el = picked.el; \
             el.scrollIntoView({{block: 'center'}}); el.click(); return true; }})()",
            frame_root(frame),
            super::super::LOCATOR_SELECT_JS,
            super::super::LOCATOR_PICK_JS,
            sel = serde_json::to_string(selector).unwrap_or_default(),
            idx = idx,
            strict = strict
        );
        let value = self.evaluate(&expr).await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 非默认点击（右键/中键/修饰键/偏移）：CDP `Input.dispatchMouseEvent` 真实鼠标事件。
    pub async fn click_with_options(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        opts: &ClickOpts,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let (x, y) = self.click_point(selector, frame, opts).await?;
        let button = match opts.button.as_deref().unwrap_or("left") {
            "right" => "right",
            "middle" => "middle",
            _ => "left",
        };
        let modifiers = cdp_modifier_bits(&opts.modifiers);
        for event in [
            json!({ "type": "mouseMoved", "x": x, "y": y }),
            json!({ "type": "mousePressed", "x": x, "y": y, "button": button, "clickCount": 1, "modifiers": modifiers }),
            json!({ "type": "mouseReleased", "x": x, "y": y, "button": button, "clickCount": 1, "modifiers": modifiers }),
        ] {
            self.send_command("Input.dispatchMouseEvent", event).await?;
        }
        Ok(true)
    }

    /// 勾选/取消勾选复选框（auto-wait + 设 checked + change 事件）。
    pub async fn check_element(
        &mut self,
        selector: &str,
        check: bool,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let value = self.evaluate(&check_expression(selector, check, frame)).await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 清空输入框内容（auto-wait + 设空 value + input/change 事件）。
    pub async fn clear_element(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let value = self.evaluate(&clear_expression(selector, frame)).await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 元素拖拽到另一元素（HTML5 drag events，auto-wait on source）。
    pub async fn drag_to(
        &mut self,
        source: &str,
        target: &str,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(source, timeout_ms, frame).await? {
            return Ok(false);
        }
        let value = self
            .evaluate(&super::super::dragto_expression(source, target, frame))
            .await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 定位器计数（selector 匹配可见元素数量；穿透 shadow DOM）。
    pub async fn locator_count(
        &mut self,
        selector: &str,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::locator_count_expression(selector, frame))
            .await?;
        Ok(value)
    }

    /// 元素边界框（x/y/width/count；定位器选择）。
    pub async fn bounding_box(
        &mut self,
        selector: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::bounding_box_expression(selector, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 元素属性读取（value/count；定位器选择）。
    pub async fn get_attribute(
        &mut self,
        selector: &str,
        attribute: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::get_attribute_expression(selector, attribute, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 元素文本读取（value/count；text_kind=inner|text）。
    pub async fn get_text(
        &mut self,
        selector: &str,
        text_kind: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::get_text_expression(selector, text_kind, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 输入框值读取（value/count；定位器选择）。
    pub async fn get_value(
        &mut self,
        selector: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::get_value_expression(selector, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 元素可见性查询（visible/count；定位器选择）。
    pub async fn is_visible(
        &mut self,
        selector: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&super::super::is_visible_expression(selector, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 捕获网络请求/响应日志（kind=request|response，pattern=URL 子串过滤，duration_ms 窗口）。
    /// 返回 {count, events:[{url, method?, status?}]}。
    pub async fn capture_network(
        &mut self,
        kind: &str,
        pattern: Option<&str>,
        duration_ms: u64,
    ) -> AppResult<Value> {
        self.send_command("Network.enable", json!({})).await?;
        let event_method = if kind == "request" {
            "Network.requestWillBeSent"
        } else {
            "Network.responseReceived"
        };
        let url_field = if kind == "request" {
            "/params/request/url"
        } else {
            "/params/response/url"
        };
        let events =
            self.collect_network_events(kind, pattern, event_method, url_field, duration_ms)
                .await;
        let _ = self.send_command("Network.disable", json!({})).await;
        Ok(json!({ "count": events.len(), "kind": kind, "events": events }))
    }

    /// 导航并等待指定加载状态（wait_until=load|domcontentloaded|networkidle）。
    /// `load`/`domcontentloaded` wait for the matching CDP event; `networkidle` polls until
    /// no in-flight requests for ~500ms (Playwright networkidle semantics).
    pub async fn navigate_wait(
        &mut self,
        url: &str,
        wait_until: &str,
    ) -> AppResult<()> {
        if wait_until == "networkidle" {
            self.send_command("Network.enable", json!({})).await?;
            let _ = self
                .send_command("Page.navigate", json!({ "url": url }))
                .await;
            // Wait for load to fire first (best-effort), then settle network.
            let _ = self.wait_event("Page.loadEventFired").await;
            let mut quiet = std::time::Instant::now();
            loop {
                let remaining = Duration::from_millis(30_000);
                let Ok(event) = self.read_one(remaining).await else {
                    break;
                };
                let is_req = matches!(
                    event.get("method").and_then(Value::as_str),
                    Some("Network.requestWillBeSent")
                        | Some("Network.responseReceived")
                        | Some("Network.loadingFinished")
                        | Some("Network.loadingFailed")
                );
                if is_req {
                    quiet = std::time::Instant::now();
                    continue;
                }
                if std::time::Instant::now().duration_since(quiet) >= Duration::from_millis(500)
                {
                    break;
                }
            }
            let _ = self.send_command("Network.disable", json!({})).await;
            return Ok(());
        }
        // load / domcontentloaded
        self.send_command("Page.navigate", json!({ "url": url }))
            .await?;
        let event = if wait_until == "domcontentloaded" {
            "Page.domContentEventFired"
        } else {
            "Page.loadEventFired"
        };
        self.wait_event(event).await
    }

    /// 对话框处理（accept/dismiss/auto_accept/auto_dismiss/status）。
    pub async fn handle_dialog_action(
        &mut self,
        action: &str,
        prompt_text: Option<&str>,
    ) -> AppResult<Value> {
        match action {
            "auto_accept" => {
                DIALOG_POLICY.store(1, std::sync::atomic::Ordering::Relaxed);
                Ok(json!({ "policy": "auto_accept", "set": true }))
            }
            "auto_dismiss" => {
                DIALOG_POLICY.store(0, std::sync::atomic::Ordering::Relaxed);
                Ok(json!({ "policy": "auto_dismiss", "set": true }))
            }
            "status" => {
                let last = LAST_DIALOG.lock().unwrap().clone();
                Ok(json!({
                    "policy": dialog_policy_name(),
                    "last_dialog": last,
                }))
            }
            // accept / dismiss：手动处理当前 pending 对话框。
            _ => {
                let accept = action == "accept";
                let mut params = json!({ "accept": accept });
                if accept {
                    if let Some(p) = prompt_text {
                        if !p.is_empty() {
                            params["promptText"] = json!(p);
                        }
                    }
                }
                let _ = self.send_command("Page.handleJavaScriptDialog", params).await;
                let mut last = LAST_DIALOG.lock().unwrap();
                if let Some(v) = last.as_mut() {
                    v["handled"] = json!(true);
                    v["action"] = json!(if accept { "accept" } else { "dismiss" });
                }
                Ok(json!({
                    "handled": true,
                    "action": if accept { "accept" } else { "dismiss" },
                    "prompt_text": prompt_text,
                }))
            }
        }
    }

    /// 等待 a new page/popup target to appear (pattern=URL substring filter, optional).
    pub async fn wait_for_popup(
        &mut self,
        pattern: Option<&str>,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        // Snapshot existing page target ids so we can detect new ones.
        let known = CdpSession::list_pages(self.port).await;
        let mut known_ids: Vec<String> = known
            .as_ref()
            .ok()
            .and_then(|v| v.get("pages").and_then(Value::as_array))
            .map(|arr| {
                arr.iter()
                    .filter_map(|p| p.get("target_id").and_then(Value::as_str).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        self.send_command(
            "Target.setDiscoverTargets",
            json!({ "discover": true }),
        )
        .await?;
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                break;
            }
            let Ok(event) = self.read_one(remaining).await else {
                break;
            };
            if let Some((tid, url)) = self.popup_from_event(&event, &known_ids).await {
                if let Some(p) = pattern {
                    if !url.contains(p) {
                        continue;
                    }
                }
                known_ids.push(tid.clone());
                return Ok(json!({
                    "found": true,
                    "target_id": tid,
                    "url": url,
                }));
            }
        }
        Ok(json!({ "found": false, "pattern": pattern }))
    }

    /// 读取指定 targetId 的当前 URL（via /json/list snapshot）。
    pub(super) async fn wait_popup_url(&mut self, target_id: &str) -> AppResult<String> {
        let targets = fetch_json(format!("http://127.0.0.1:{}/json/list", self.port)).await?;
        Ok(targets
            .as_array()
            .and_then(|list| {
                list.iter()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(target_id))
                    .and_then(|t| t.get("url").and_then(Value::as_str).map(String::from))
            })
            .unwrap_or_default())
    }

    /// 等待 selector 元素出现且可见（timeout_ms 内每 200ms 轮询）。
    pub async fn wait_for_selector(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        let root = frame_root(frame);
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let visible = self
                .evaluate(&format!(
                    "(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return false; \
                     const r = el.getBoundingClientRect(); \
                     return r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'; }})()",
                    root = root,
                    sel = serde_json::to_string(selector).unwrap_or_default()
                ))
                .await?
                .as_bool()
                .unwrap_or(false);
            if visible {
                return Ok(true);
            }
            if std::time::Instant::now() >= deadline {
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

}
