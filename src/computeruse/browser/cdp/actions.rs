use super::*;

impl CdpSession {
    /// 向指定 selector 的元素输入文本（auto-wait + focus + 设 value + input/change 事件）。
    pub async fn type_text(
        &mut self,
        selector: &str,
        text: &str,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let root = frame_root(frame);
        let expr = format!(
            "(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return false; \
             el.focus(); el.value = {val}; \
             el.dispatchEvent(new Event('input', {{bubbles: true}})); \
             el.dispatchEvent(new Event('change', {{bubbles: true}})); return true; }})()",
            root = root,
            sel = serde_json::to_string(selector).unwrap_or_default(),
            val = serde_json::to_string(text).unwrap_or_default()
        );
        let value = self.evaluate(&expr).await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 下拉选择（selectOption）：auto-wait + 设置 select 的 value + change 事件。
    pub async fn select_option(
        &mut self,
        selector: &str,
        value: &str,
        timeout_ms: u64,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let root = frame_root(frame);
        let expr = format!(
            "(() => {{ {root} const el = doc.querySelector({sel}); if (!el || el.tagName !== 'SELECT') return false; \
             el.value = {val}; \
             el.dispatchEvent(new Event('change', {{bubbles: true}})); return true; }})()",
            root = root,
            sel = serde_json::to_string(selector).unwrap_or_default(),
            val = serde_json::to_string(value).unwrap_or_default()
        );
        let hit = self.evaluate(&expr).await?.as_bool().unwrap_or(false);
        Ok(hit)
    }

    /// 刷新页面（Page.reload + 等 loadEventFired）。
    pub async fn reload(&mut self) -> AppResult<()> {
        self.send_command("Page.reload", json!({})).await?;
        self.wait_event("Page.loadEventFired").await
    }

    /// 后退/前进（Page.getNavigationHistory + navigateToHistoryEntry）。
    pub(super) async fn go_history(&mut self, forward: bool) -> AppResult<bool> {
        let result = self
            .send_command("Page.getNavigationHistory", json!({}))
            .await?;
        let entries = result
            .get("entries")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let current = result
            .get("currentIndex")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        let target_idx = if forward { current + 1 } else { current - 1 };
        let Some(entry) = entries.get(target_idx.max(0) as usize) else {
            return Ok(false);
        };
        let Some(entry_id) = entry.get("id").and_then(Value::as_i64) else {
            return Ok(false);
        };
        self.send_command(
            "Page.navigateToHistoryEntry",
            json!({ "entryId": entry_id }),
        )
        .await?;
        let _ = self.wait_event("Page.loadEventFired").await;
        Ok(true)
    }

    /// 后退一页。
    pub async fn go_back(&mut self) -> AppResult<bool> {
        self.go_history(false).await
    }

    /// 前进一页。
    pub async fn go_forward(&mut self) -> AppResult<bool> {
        self.go_history(true).await
    }

    /// 悬停元素（Input.dispatchMouseEvent mouseMoved；opts=修饰键/偏移，默认 center no modifier）。
    pub async fn hover(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        opts: &ClickOpts,
    ) -> AppResult<bool> {
        let Some((x, y)) = self.element_point(selector, timeout_ms, frame, opts).await? else {
            return Ok(false);
        };
        let modifiers = cdp_modifier_bits(&opts.modifiers);
        self.send_command(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseMoved", "x": x, "y": y, "modifiers": modifiers }),
        )
        .await?;
        Ok(true)
    }

    /// 双击元素（Input.dispatchMouseEvent clickCount=2；opts=button/modifiers/offset）。
    pub async fn dblclick(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        opts: &ClickOpts,
    ) -> AppResult<bool> {
        let Some((x, y)) = self.element_point(selector, timeout_ms, frame, opts).await? else {
            return Ok(false);
        };
        let button = match opts.button.as_deref().unwrap_or("left") {
            "right" => "right",
            "middle" => "middle",
            _ => "left",
        };
        let modifiers = cdp_modifier_bits(&opts.modifiers);
        for event in [
            json!({ "type": "mouseMoved", "x": x, "y": y }),
            json!({ "type": "mousePressed", "x": x, "y": y, "button": button, "clickCount": 2, "modifiers": modifiers }),
            json!({ "type": "mouseReleased", "x": x, "y": y, "button": button, "clickCount": 2, "modifiers": modifiers }),
        ] {
            self.send_command("Input.dispatchMouseEvent", event).await?;
        }
        Ok(true)
    }

    /// 计算元素内点击/悬停点（offset 相对左上角，缺省 center；穿透 shadow DOM）。
    pub(super) async fn element_point(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        opts: &ClickOpts,
    ) -> AppResult<Option<(f64, f64)>> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(None);
        }
        let root = frame_root(frame);
        let expr = format!(
            "(() => {{ {root} const el = deepQ(doc, {sel}); if (!el) return null; \
             el.scrollIntoView({{block: 'center'}}); \
             const r = el.getBoundingClientRect(); \
             return {{x: r.x, y: r.y, w: r.width, h: r.height}}; }})()",
            root = root,
            sel = serde_json::to_string(selector).unwrap_or_default()
        );
        let rect = self.evaluate(&expr).await?;
        if rect.is_null() {
            return Ok(None);
        }
        let (x0, y0, w, h) = (
            rect.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            rect.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            rect.get("w").and_then(Value::as_f64).unwrap_or(0.0),
            rect.get("h").and_then(Value::as_f64).unwrap_or(0.0),
        );
        let (dx, dy) = opts.offset.unwrap_or((0, 0));
        let x = if w > 0.0 {
            (x0 + dx.max(0) as f64).min(x0 + w - 1.0)
        } else {
            x0
        };
        let y = if h > 0.0 {
            (y0 + dy.max(0) as f64).min(y0 + h - 1.0)
        } else {
            y0
        };
        Ok(Some((x, y)))
    }

    /// 滚动元素进入视口（locator.resolve + scrollIntoView）。
    pub async fn scroll_into_view(
        &mut self,
        selector: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let value = self
            .evaluate(&scroll_into_view_expression(selector, &loc, frame))
            .await?;
        Ok(value)
    }

    /// 渲染 HTML 内容到当前页（Page.navigate about:blank + Runtime.evaluate document.write）。
    pub async fn set_content(&mut self, html: &str) -> AppResult<Value> {
        let _ = self
            .send_command("Page.navigate", json!({ "url": "about:blank" }))
            .await;
        let _ = self.wait_event("Page.loadEventFired").await;
        let expr = format!(
            "(() => {{ document.open(); document.write({html}); document.close(); return true; }})()",
            html = serde_json::to_string(html).unwrap_or_default()
        );
        let value = self.evaluate(&expr).await?;
        Ok(json!({ "set": value.as_bool().unwrap_or(false), "length": html.len() }))
    }

    /// 模拟媒体类型/颜色方案（Emulation.setEmulatedMedia）。
    /// colorScheme: "light" | "dark" | "no-preference"；media: "screen" | "print"。
    pub async fn emulate_media(
        &mut self,
        color_scheme: Option<&str>,
        media: Option<&str>,
    ) -> AppResult<Value> {
        let mut params = json!({});
        if let Some(cs) = color_scheme {
            params["colorScheme"] = json!(cs);
        }
        if let Some(m) = media {
            params["media"] = json!(m);
        }
        self.send_command("Emulation.setEmulatedMedia", params).await?;
        Ok(json!({ "emulated": true, "colorScheme": color_scheme, "media": media }))
    }

    /// 一键设备模拟（查 DEVICE_PRESETS，设 viewport+UA+touch）。
    /// 设备名大小写不敏感子串匹配；匹配后一次性设置 viewport + UA + touch + scale。
    pub async fn emulate_device(&mut self, device: &str) -> AppResult<Value> {
        let device_lower = device.to_lowercase();
        let preset = super::super::DEVICE_PRESETS
            .iter()
            .find(|(name, _)| name.to_lowercase().contains(&device_lower));
        let Some((name, preset)) = preset else {
            return Err(AppError::Storage(format!(
                "未找到设备预设: {}（支持 iPhone/Pixel/iPad/MacBook 等）",
                device
            )));
        };
        let vp = preset.get("viewport").unwrap_or(&Value::Null);
        let w = vp.get("width").and_then(Value::as_i64).unwrap_or(375);
        let h = vp.get("height").and_then(Value::as_i64).unwrap_or(812);
        let ua = preset.get("userAgent").and_then(Value::as_str).unwrap_or("");
        let mobile = preset.get("isMobile").and_then(Value::as_bool).unwrap_or(false);
        let touch = preset.get("hasTouch").and_then(Value::as_bool).unwrap_or(false);
        let scale = preset
            .get("deviceScaleFactor")
            .and_then(Value::as_f64)
            .unwrap_or(1.0);
        self.send_command(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": w, "height": h, "deviceScaleFactor": scale, "mobile": mobile
            }),
        )
        .await?;
        if !ua.is_empty() {
            self.send_command(
                "Emulation.setUserAgentOverride",
                json!({
                    "userAgent": ua,
                    "platform": if mobile { "Android" } else { "Windows" }
                }),
            )
            .await?;
        }
        self.send_command(
            "Input.setTouchEmulationEnabled",
            json!({ "enabled": touch }),
        )
        .await?;
        Ok(json!({
            "device": name,
            "viewport": {"width": w, "height": h},
            "mobile": mobile,
            "touch": touch
        }))
    }

    /// 覆盖时区（Emulation.setTimezoneOverride）。
    /// timezone 为 IANA 时区字符串，如 "Asia/Shanghai"、"America/New_York"。
    pub async fn set_timezone(&mut self, timezone: &str) -> AppResult<Value> {
        self.send_command(
            "Emulation.setTimezoneOverride",
            json!({ "timezoneId": timezone }),
        )
        .await?;
        Ok(json!({ "timezone": timezone }))
    }

    /// 覆盖区域（Emulation.setLocaleOverride）。
    /// locale 为 BCP 47 语言标识，如 "zh-CN"、"en-US"。
    pub async fn set_locale(&mut self, locale: &str) -> AppResult<Value> {
        self.send_command(
            "Emulation.setLocaleOverride",
            json!({ "locale": locale }),
        )
        .await?;
        Ok(json!({ "locale": locale }))
    }

    /// 触摸点击（Input.dispatchTouchEvent touchStart+touchEnd）。
    /// 先 wait_for_selector 等待元素可见，再取中心点发送触摸事件。
    pub async fn tap(
        &mut self,
        selector: &str,
        timeout_ms: u64,
        frame: Option<&str>,
        loc: Option<LocatorSel>,
    ) -> AppResult<bool> {
        if !self.wait_for_selector(selector, timeout_ms, frame).await? {
            return Ok(false);
        }
        let opts = super::ClickOpts::default();
        let Some((x, y)) = self.element_point(selector, timeout_ms, frame, &opts).await? else {
            return Ok(false);
        };
        for event in [
            json!({ "type": "touchStart", "touchPoints": [{ "x": x, "y": y }] }),
            json!({ "type": "touchEnd", "touchPoints": [{ "x": x, "y": y }] }),
        ] {
            self.send_command("Input.dispatchTouchEvent", event).await?;
        }
        let _ = loc; // 预留：未来可扩展 locator 选择逻辑
        Ok(true)
    }

    /// 覆盖地理位置（Emulation.setGeolocationOverride）。
    pub async fn set_geolocation(
        &mut self,
        lat: f64,
        lng: f64,
        accuracy: Option<f64>,
    ) -> AppResult<Value> {
        let mut params = json!({
            "latitude": lat,
            "longitude": lng,
        });
        if let Some(acc) = accuracy {
            params["accuracy"] = json!(acc);
        }
        self.send_command("Emulation.setGeolocationOverride", params).await?;
        Ok(json!({ "set": true, "latitude": lat, "longitude": lng, "accuracy": accuracy }))
    }

    /// 设置额外 HTTP 请求头（Network.setExtraHTTPHeaders）；空 headers 时删除。
    pub async fn set_extra_headers(
        &mut self,
        headers: &[(String, String)],
    ) -> AppResult<Value> {
        if headers.is_empty() {
            self.send_command("Network.deleteExtraHTTPHeaders", json!({})).await?;
            return Ok(json!({ "set": true, "count": 0 }));
        }
        let mut obj = serde_json::Map::new();
        for (k, v) in headers {
            obj.insert(k.clone(), json!(v));
        }
        self.send_command("Network.setExtraHTTPHeaders", json!({ "headers": obj })).await?;
        Ok(json!({ "set": true, "count": headers.len() }))
    }

    /// 切换离线模式（Network.emulateNetworkConditions）。
    pub async fn set_offline(&mut self, offline: bool) -> AppResult<Value> {
        self.send_command("Network.emulateNetworkConditions", json!({
            "offline": offline,
            "latency": 0,
            "downloadThroughput": -1,
            "uploadThroughput": -1,
        })).await?;
        Ok(json!({ "set": true, "offline": offline }))
    }

    /// 设置 HTTP Basic 认证凭据（Authorization: Basic base64(user:pass) 头）。
    pub async fn set_http_auth(&mut self, user: &str, pass: &str) -> AppResult<Value> {
        let credentials = format!("{}:{}", user, pass);
        let encoded = base64::engine::general_purpose::STANDARD.encode(credentials.as_bytes());
        let header_value = format!("Basic {}", encoded);
        let mut obj = serde_json::Map::new();
        obj.insert("Authorization".to_owned(), json!(header_value));
        self.send_command("Network.setExtraHTTPHeaders", json!({ "headers": obj })).await?;
        Ok(json!({ "set": true, "user": user }))
    }

    /// 在定位器匹配元素作用域内执行 JS 表达式（el 绑定到目标元素）。
    /// 对应 Playwright locator.evaluate()。
    pub async fn locator_evaluate(
        &mut self,
        selector: &str,
        expression: &str,
        loc: Option<LocatorSel>,
        frame: Option<&str>,
    ) -> AppResult<Value> {
        let expr = locator_evaluate_expression(selector, expression, &loc, frame);
        self.evaluate(&expr).await
    }

    /// 保存浏览器存储状态（cookies + localStorage → JSON）。
    pub async fn storage_state_save(&mut self) -> AppResult<Value> {
        // 获取所有 cookies
        let cookies_result = self.send_command("Network.getCookies", json!({})).await?;
        let cookies = cookies_result.get("cookies").cloned().unwrap_or(Value::Array(vec![]));
        // 获取 localStorage
        let ls_value = self.evaluate(
            "(() => { const o = {}; for (let i = 0; i < localStorage.length; i++) { const k = localStorage.key(i); o[k] = localStorage.getItem(k); } return o; })()"
        ).await.unwrap_or(Value::Object(serde_json::Map::new()));
        Ok(json!({ "cookies": cookies, "localStorage": ls_value }))
    }

    /// 点击并等待下载完成（Page.setDownloadBehavior + 事件监听）。
    /// 如果 selector 提供则先点击该元素，然后等待下载事件。
    pub async fn expect_download(
        &mut self,
        selector: Option<&str>,
        timeout_ms: u64,
    ) -> AppResult<Value> {
        // 启用下载事件
        self.send_command("Page.setDownloadBehavior", json!({
            "behavior": "allow",
            "downloadPath": "",
            "eventsEnabled": true,
        })).await?;
        // 如果有 selector 则点击
        if let Some(sel) = selector {
            let root = frame_root(None);
            let click_js = format!(
                "(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return false; el.click(); return true; }})()",
                root = root,
                sel = serde_json::to_string(sel).unwrap_or_default()
            );
            let _ = self.evaluate(&click_js).await;
        }
        // 等待下载事件
        let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms.max(100));
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return Ok(json!({ "found": false, "timeout": true }));
            }
            let Ok(event) = self.read_one(remaining).await else {
                return Ok(json!({ "found": false, "timeout": true }));
            };
            if event.get("method").and_then(Value::as_str) == Some("Page.downloadWillBegin") {
                let url = event.pointer("/params/url").and_then(Value::as_str).unwrap_or("").to_owned();
                let suggested = event.pointer("/params/suggestedFilename").and_then(Value::as_str).unwrap_or("").to_owned();
                return Ok(json!({ "found": true, "url": url, "suggestedFilename": suggested }));
            }
            // downloadProgress 事件也可用于跟踪下载进度
            if event.get("method").and_then(Value::as_str) == Some("Page.downloadProgress") {
                let state = event.pointer("/params/state").and_then(Value::as_str).unwrap_or("");
                if state == "completed" {
                    let guid = event.pointer("/params/guid").and_then(Value::as_str).unwrap_or("").to_owned();
                    return Ok(json!({ "found": true, "completed": true, "guid": guid }));
                }
            }
        }
    }

    /// 单条 console 事件 → 日志条目（level / pattern 过滤不通过返回 None）。
    fn console_event_entry(event: &Value, level: &str, pattern: Option<&str>) -> Option<Value> {
        if event.get("method").and_then(Value::as_str) != Some("Runtime.consoleAPICalled") {
            return None;
        }
        let ev_level = event
            .get("params")
            .and_then(|p| p.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("log");
        // level 过滤：error 也匹配 warning（Playwright-style severity grouping）
        if !level_matches(ev_level, level) {
            return None;
        }
        let args: Vec<String> = event
            .get("params")
            .and_then(|p| p.get("args"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| {
                        v.get("value")
                            .and_then(Value::as_str)
                            .or_else(|| v.get("description").and_then(Value::as_str))
                            .map(str::to_owned)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let text = args.join(" ");
        if let Some(p) = pattern {
            if !text.contains(p) {
                return None;
            }
        }
        Some(json!({ "level": ev_level, "text": text }))
    }

    /// 捕获 console 日志（Runtime.consoleAPICalled，level 过滤，pattern=消息子串，duration_ms 窗口）。
    pub async fn capture_console(
        &mut self,
        level: &str,
        pattern: Option<&str>,
        duration_ms: u64,
    ) -> AppResult<Value> {
        let _ = self.send_command("Runtime.enable", json!({})).await;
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
            if let Some(entry) = Self::console_event_entry(&event, level, pattern) {
                events.push(entry);
            }
        }
        Ok(json!({ "count": events.len(), "kind": "console", "events": events }))
    }

    /// 捕获页面 JS 异常（Runtime.exceptionThrown，pattern=消息子串，duration_ms 窗口）。
    pub async fn capture_page_error(
        &mut self,
        pattern: Option<&str>,
        duration_ms: u64,
    ) -> AppResult<Value> {
        let _ = self.send_command("Runtime.enable", json!({})).await;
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
            if event.get("method").and_then(Value::as_str) != Some("Runtime.exceptionThrown") {
                continue;
            }
            let detail = event.pointer("/params/exceptionDetails/exception");
            let text = detail
                .and_then(|d| d.get("description"))
                .and_then(Value::as_str)
                .or_else(|| {
                    event
                        .pointer("/params/exceptionDetails/text")
                        .and_then(Value::as_str)
                })
                .unwrap_or("")
                .to_owned();
            let line = event
                .pointer("/params/exceptionDetails/url")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(p) = pattern {
                if !text.contains(p) {
                    continue;
                }
            }
            events.push(json!({ "text": text, "url": line }));
        }
        Ok(json!({ "count": events.len(), "kind": "pageerror", "events": events }))
    }

    /// 鼠标滚轮滚动（Input.dispatchMouseEvent mouseWheel）。
    pub async fn scroll_wheel(&mut self, delta_x: i32, delta_y: i32) -> AppResult<bool> {
        self.send_command(
            "Input.dispatchMouseEvent",
            json!({ "type": "mouseWheel", "x": 0, "y": 0, "deltaX": delta_x, "deltaY": delta_y }),
        )
        .await?;
        Ok(true)
    }

    /// 聚焦/失焦元素（focus/blur）。
    pub async fn focus_element(
        &mut self,
        selector: &str,
        focus: bool,
        frame: Option<&str>,
    ) -> AppResult<bool> {
        let root = frame_root(frame);
        let method = if focus { "focus" } else { "blur" };
        let expr = format!(
            "(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return false; \
             el.{method}(); return true; }})()",
            root = root,
            sel = serde_json::to_string(selector).unwrap_or_default()
        );
        let value = self.evaluate(&expr).await?;
        Ok(value.as_bool().unwrap_or(false))
    }

    /// 获取全部 cookies（Network.getCookies）。
    pub async fn get_cookies(&mut self) -> AppResult<Value> {
        let result = self.send_command("Network.getCookies", json!({})).await?;
        let cookies = result.get("cookies").cloned().unwrap_or(Value::Null);
        Ok(json!({ "count": cookies.as_array().map(|a| a.len()).unwrap_or(0), "cookies": cookies }))
    }

    /// 设置 cookie（Network.setCookie）。
    pub async fn set_cookie(
        &mut self,
        name: &str,
        value: &str,
        url: Option<&str>,
        domain: Option<&str>,
        path: Option<&str>,
    ) -> AppResult<bool> {
        let mut params = json!({
            "name": name,
            "value": value,
            "path": path.unwrap_or("/"),
        });
        if let Some(u) = url {
            params["url"] = json!(u);
        }
        if let Some(d) = domain {
            params["domain"] = json!(d);
        }
        let result = self.send_command("Network.setCookie", params).await?;
        Ok(result
            .get("success")
            .and_then(Value::as_bool)
            .unwrap_or(false))
    }

    /// 清空 cookies（Network.clearBrowserCookies）。
    pub async fn clear_cookies(&mut self) -> AppResult<bool> {
        self.send_command("Network.clearBrowserCookies", json!({}))
            .await?;
        Ok(true)
    }

    /// 读取 localStorage（全部键值）。
    pub async fn local_storage_get(&mut self) -> AppResult<Value> {
        let value = self
            .evaluate("(() => { const o = {}; for (let i = 0; i < localStorage.length; i++) { const k = localStorage.key(i); o[k] = localStorage.getItem(k); } return o; })()")
            .await?;
        Ok(value)
    }

    /// 写入 localStorage 键值。
    pub async fn local_storage_set(&mut self, key: &str, value: &str) -> AppResult<bool> {
        let expr = format!(
            "(() => {{ localStorage.setItem({k}, {v}); return localStorage.getItem({k}) === {v}; }})()",
            k = serde_json::to_string(key).unwrap_or_default(),
            v = serde_json::to_string(value).unwrap_or_default()
        );
        Ok(self.evaluate(&expr).await?.as_bool().unwrap_or(false))
    }

    /// 清空 localStorage。
    pub async fn local_storage_clear(&mut self) -> AppResult<bool> {
        Ok(self
            .evaluate("(() => { localStorage.clear(); return true; })()")
            .await?
            .as_bool()
            .unwrap_or(false))
    }

    /// 设置视口（Emulation.setDeviceMetricsOverride；width/height=0 恢复默认）。
    pub async fn set_viewport(
        &mut self,
        width: i64,
        height: i64,
        device_scale_factor: f64,
        mobile: bool,
    ) -> AppResult<bool> {
        self.send_command(
            "Emulation.setDeviceMetricsOverride",
            json!({
                "width": width,
                "height": height,
                "deviceScaleFactor": device_scale_factor,
                "mobile": mobile,
            }),
        )
        .await?;
        Ok(true)
    }

    /// 设置 User-Agent（Emulation.setUserAgentOverride）。
    pub async fn set_user_agent(&mut self, user_agent: &str) -> AppResult<bool> {
        self.send_command(
            "Emulation.setUserAgentOverride",
            json!({ "userAgent": user_agent }),
        )
        .await?;
        Ok(true)
    }

}
