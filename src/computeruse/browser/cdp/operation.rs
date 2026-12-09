use super::*;

/// 连接外置浏览器并执行一次 CDP 操作（R3 统一入口）。
///
/// `port=0` 时走**自动档**：占一个 profile 槽位（[`claim_profile_slot`]）→
/// 该 profile 的浏览器还活着就直接复用它（端口从 profile 里的标记文件读）→
/// 否则探测一个空闲端口（`9222` 起，被占用就顺延）并拉起浏览器。
/// 显式传 `port` 时按调用方的意思连那个端口（profile 仍用本程序的固定目录）。
///
/// `target_id` 指定标签页（None=第一个 page；ListPages 返回后可切换）。
pub async fn run_cdp_operation(
    port: u16,
    browser_path: &str,
    target_id: Option<String>,
    op: CdpOp,
) -> AppResult<Value> {
    let port = ensure_browser_port(port, browser_path).await?;
    // ListPages 不需连接 WebSocket，直接读 /json/list。
    if matches!(op, CdpOp::ListPages) {
        return CdpSession::list_pages(port).await;
    }
    let mut session = CdpSession::connect_target(port, target_id.as_deref()).await?;
    match op {
        CdpOp::Navigate(..) | CdpOp::Eval(..) | CdpOp::Snapshot(..) | CdpOp::Wait(..) => cdp_op_a(&mut session, op).await,
        CdpOp::Click(..) | CdpOp::Type(..) | CdpOp::Press(..) | CdpOp::Query(..) | CdpOp::Assert(..) => cdp_op_b(&mut session, op).await,
        CdpOp::ListPages | CdpOp::ListFrames | CdpOp::Mock(..) | CdpOp::Select(..) | CdpOp::Reload | CdpOp::Back | CdpOp::Forward | CdpOp::Hover(..) | CdpOp::DblClick(..) => cdp_op_c(&mut session, op).await,
        CdpOp::Scroll(..) | CdpOp::Focus(..) | CdpOp::GetCookies | CdpOp::SetCookie(..) | CdpOp::ClearCookies | CdpOp::StorageGet => cdp_op_d(&mut session, op).await,
        CdpOp::StorageSet(..) | CdpOp::StorageClear | CdpOp::Viewport(..) | CdpOp::UserAgent(..) | CdpOp::WaitRequest(..) | CdpOp::WaitResponse(..) | CdpOp::NewPage(..) | CdpOp::ClosePage(..) => cdp_op_e(&mut session, op, port).await,
        CdpOp::Title | CdpOp::Url | CdpOp::Content | CdpOp::WaitLoad | CdpOp::KeyboardType(..) | CdpOp::Screenshot(..) | CdpOp::Upload(..) | CdpOp::SetDownload(..) | CdpOp::WaitUrl(..) | CdpOp::WaitFunction(..) => cdp_op_f(&mut session, op).await,
        CdpOp::Check(..) | CdpOp::Clear(..) | CdpOp::DialogHandle(..) | CdpOp::WaitPopup(..) | CdpOp::DragTo(..) | CdpOp::LocatorCount(..) | CdpOp::BoundingBox(..) => cdp_op_g(&mut session, op).await,
        CdpOp::GetAttribute(..) | CdpOp::GetText(..) | CdpOp::GetValue(..) | CdpOp::IsVisible(..) | CdpOp::NetworkCapture(..) | CdpOp::ConsoleCapture(..) | CdpOp::PageErrorCapture(..) => cdp_op_h(&mut session, op).await,
        CdpOp::SetContent(..) | CdpOp::ScrollIntoView(..) | CdpOp::EmulateMedia(..) | CdpOp::SetGeolocation(..) | CdpOp::SetExtraHeaders(..) | CdpOp::SetOffline(..) | CdpOp::SetHttpAuth(..) | CdpOp::LocatorEvaluate(..) | CdpOp::StorageStateSave | CdpOp::ExpectDownload(..) | CdpOp::EmulateDevice(..) | CdpOp::SetTimezone(..) | CdpOp::SetLocale(..) | CdpOp::Tap(..) => cdp_op_i(&mut session, op).await,
    }
}

/// 解析并确保一个可用的浏览器调试端口（`port=0` 走自动档；语义见 [`run_cdp_operation`]）。
async fn ensure_browser_port(port: u16, browser_path: &str) -> AppResult<u16> {
    let auto = port == 0;
    let target = if auto {
        instance_browser_target().await?
    } else {
        // 显式端口：调用方要的是"那个端口上的浏览器"，这里不参与槽位仲裁
        // （不需要新建浏览器身份），profile 沿用本程序的固定目录。
        BrowserTarget {
            port,
            user_data: browser_user_data_dir(),
            slot: 0,
        }
    };
    let port = target.port;

    if !port_ready(port).await {
        let launched = launch_browser(&target, browser_path).await?;
        if !launched {
            if auto {
                // 下次调用重新解析：最可能是这个端口在被选中的瞬间被别的实例抢走了，
                // 抱着一个连不上的端口反复失败没有任何意义。
                forget_browser_target().await;
            }
            return Err(AppError::Network {
                message: format!(
                    "端口 {port} 上未发现可用的浏览器调试端口，且自动拉起失败（profile: {}）。\
                     可能原因：该端口刚被别的程序占用、profile 已被另一个浏览器持有、\
                     或未安装 Edge/Chrome（可在配置中设置 browser_path）。",
                    target.user_data.display()
                ),
                retryable: true,
            });
        }
    }
    Ok(port)
}

/// 执行组 A：导航 / JS 求值 / 快照 / 等待元素。
async fn cdp_op_a(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::Navigate(url, wait_until) => {
            if wait_until == "load" || wait_until.is_empty() {
                session.navigate(&url).await?;
            } else {
                session.navigate_wait(&url, &wait_until).await?;
            }
            let text = session.evaluate_text(None).await?;
            Ok(json!({ "url": url, "text": text }))
        }
        CdpOp::Eval(expr, frame, frame_id) => {
            if let Some(fid) = frame_id.as_deref() {
                // 跨域 iframe：在指定 frame 的 execution context 执行
                session.evaluate_in_frame(fid, &expr).await
            } else if let Some(f) = frame.as_deref() {
                let root = frame_root(Some(f));
                // 同源 iframe：doc 指向 iframe 内 document
                session
                    .evaluate(&format!("(() => {{ {root} return ({expr}); }})()"))
                    .await
            } else {
                session.evaluate(&expr).await
            }
        }
        CdpOp::Snapshot(frame) => session.snapshot(frame.as_deref()).await,
        CdpOp::Wait(selector, timeout_ms, frame) => {
            let found = session
                .wait_for_selector(&selector, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "found": found, "selector": selector }))
        }
        _ => unreachable!("cdp_op_a: 非本组 CdpOp"),
    }
}

/// 执行组 B：点击 / 输入 / 按键 / 查询 / 断言。
async fn cdp_op_b(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::Click(selector, timeout_ms, frame, opts, loc) => {
            let hit = if opts.is_default() {
                session
                    .click(&selector, timeout_ms, frame.as_deref(), loc)
                    .await?
            } else {
                session
                    .click_with_options(&selector, timeout_ms, frame.as_deref(), &opts)
                    .await?
            };
            Ok(json!({ "clicked": hit, "selector": selector }))
        }
        CdpOp::Type(selector, text, timeout_ms, frame) => {
            let hit = session
                .type_text(&selector, &text, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "typed": hit, "selector": selector }))
        }
        CdpOp::Press(key) => {
            let sent = session.press_key(&key, 5_000).await?;
            Ok(json!({ "pressed": sent, "key": key }))
        }
        CdpOp::Query(by, frame) => session.query(&by, frame.as_deref()).await,
        CdpOp::Assert(assertion, frame, timeout_ms, retry_interval_ms) => {
            session
                .assert_web_with_retry(&assertion, frame.as_deref(), timeout_ms, retry_interval_ms)
                .await
        }
        _ => unreachable!("cdp_op_b: 非本组 CdpOp"),
    }
}

/// 执行组 C：标签页/frame 列举 / mock / 选择 / 前进后退 / 悬停 / 双击。
async fn cdp_op_c(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::ListPages => unreachable!("已在前面处理"),
        CdpOp::ListFrames => session.get_frame_tree().await,
        CdpOp::Mock(url, rules, duration_ms) => session.run_mock(&url, &rules, duration_ms).await,
        CdpOp::Select(selector, value, timeout_ms, frame) => {
            let hit = session
                .select_option(&selector, &value, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "selected": hit, "selector": selector, "value": value }))
        }
        CdpOp::Reload => {
            session.reload().await?;
            let text = session.evaluate_text(None).await?;
            Ok(json!({ "reloaded": true, "text": text }))
        }
        CdpOp::Back => {
            let went = session.go_back().await?;
            Ok(json!({ "went_back": went }))
        }
        CdpOp::Forward => {
            let went = session.go_forward().await?;
            Ok(json!({ "went_forward": went }))
        }
        CdpOp::Hover(selector, timeout_ms, frame, opts) => {
            let hit = session
                .hover(&selector, timeout_ms, frame.as_deref(), &opts)
                .await?;
            Ok(json!({ "hovered": hit, "selector": selector }))
        }
        CdpOp::DblClick(selector, timeout_ms, frame, opts) => {
            let hit = session
                .dblclick(&selector, timeout_ms, frame.as_deref(), &opts)
                .await?;
            Ok(json!({ "double_clicked": hit, "selector": selector }))
        }
        _ => unreachable!("cdp_op_c: 非本组 CdpOp"),
    }
}

/// 执行组 D：滚动 / 聚焦 / Cookie / storage 读取。
async fn cdp_op_d(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::Scroll(dx, dy) => {
            let sent = session.scroll_wheel(dx, dy).await?;
            Ok(json!({ "scrolled": sent, "delta_x": dx, "delta_y": dy }))
        }
        CdpOp::Focus(selector, focus, frame) => {
            let hit = session
                .focus_element(&selector, focus, frame.as_deref())
                .await?;
            Ok(json!({ "focused": hit, "selector": selector, "focus": focus }))
        }
        CdpOp::GetCookies => session.get_cookies().await,
        CdpOp::SetCookie(name, value, url, domain, path) => {
            let ok = session
                .set_cookie(
                    &name,
                    &value,
                    url.as_deref(),
                    domain.as_deref(),
                    path.as_deref(),
                )
                .await?;
            Ok(json!({ "set": ok, "name": name }))
        }
        CdpOp::ClearCookies => {
            let ok = session.clear_cookies().await?;
            Ok(json!({ "cleared": ok }))
        }
        CdpOp::StorageGet => session.local_storage_get().await,
        _ => unreachable!("cdp_op_d: 非本组 CdpOp"),
    }
}

/// 执行组 E：storage 写入 / viewport / UA / 请求响应等待 / 标签页新建关闭。
async fn cdp_op_e(session: &mut CdpSession, op: CdpOp, port: u16) -> AppResult<Value> {
    match op {
        CdpOp::StorageSet(key, value) => {
            let ok = session.local_storage_set(&key, &value).await?;
            Ok(json!({ "set": ok, "key": key }))
        }
        CdpOp::StorageClear => {
            let ok = session.local_storage_clear().await?;
            Ok(json!({ "cleared": ok }))
        }
        CdpOp::Viewport(width, height, dsf, mobile) => {
            let ok = session.set_viewport(width, height, dsf, mobile).await?;
            Ok(json!({ "set": ok, "width": width, "height": height, "mobile": mobile }))
        }
        CdpOp::UserAgent(ua) => {
            let ok = session.set_user_agent(&ua).await?;
            Ok(json!({ "set": ok, "user_agent": ua }))
        }
        CdpOp::WaitRequest(pattern, timeout_ms) => {
            session.wait_for_request(&pattern, timeout_ms).await
        }
        CdpOp::WaitResponse(pattern, timeout_ms) => {
            session.wait_for_response(&pattern, timeout_ms).await
        }
        CdpOp::NewPage(url) => {
            let target_id = session.create_target(&url).await?;
            // 新页成为这个端口的"当前页"：建完标签页后**紧接着**的操作（缺省 target_id）
            // 应当落在它身上，而不是回到上一张页。
            remember_target(port, &target_id);
            Ok(json!({ "target_id": target_id, "url": url }))
        }
        CdpOp::ClosePage(target_id) => {
            let ok = session.close_target(&target_id).await?;
            Ok(json!({ "closed": ok, "target_id": target_id }))
        }
        _ => unreachable!("cdp_op_e: 非本组 CdpOp"),
    }
}

/// 执行组 F：页面信息 / 键盘 / 截图 / 上传下载 / URL 与函数等待。
async fn cdp_op_f(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::Title => {
            let title = session.page_title().await?;
            Ok(json!({ "title": title }))
        }
        CdpOp::Url => {
            let url = session.page_url().await?;
            Ok(json!({ "url": url }))
        }
        CdpOp::Content => {
            let html = session.page_content().await?;
            Ok(json!({ "html": html }))
        }
        CdpOp::WaitLoad => {
            let ok = session.wait_load_state().await?;
            Ok(json!({ "loaded": ok }))
        }
        CdpOp::KeyboardType(text) => {
            let ok = session.insert_text(&text).await?;
            Ok(json!({ "typed": ok }))
        }
        CdpOp::Screenshot(selector, full_page) => {
            session.screenshot(selector.as_deref(), full_page).await
        }
        CdpOp::Upload(selector, file_paths) => {
            let ok = session.upload_file(&selector, &file_paths).await?;
            Ok(json!({ "uploaded": ok, "selector": selector, "files": file_paths }))
        }
        CdpOp::SetDownload(download_path) => {
            let ok = session.set_download_behavior(&download_path).await?;
            Ok(json!({ "set": ok, "download_path": download_path }))
        }
        CdpOp::WaitUrl(pattern, timeout_ms) => session.wait_for_url(&pattern, timeout_ms).await,
        CdpOp::WaitFunction(expression, timeout_ms) => {
            session.wait_for_function(&expression, timeout_ms).await
        }
        _ => unreachable!("cdp_op_f: 非本组 CdpOp"),
    }
}

/// 执行组 G：勾选 / 清空 / 对话框 / 弹窗 / 拖拽 / 定位器计数与包围盒。
async fn cdp_op_g(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::Check(selector, check, timeout_ms, frame) => {
            let hit = session
                .check_element(&selector, check, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "checked": hit, "check": check, "selector": selector }))
        }
        CdpOp::Clear(selector, timeout_ms, frame) => {
            let hit = session
                .clear_element(&selector, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "cleared": hit, "selector": selector }))
        }
        CdpOp::DialogHandle(dialog_action, prompt_text) => {
            session.handle_dialog_action(&dialog_action, prompt_text.as_deref()).await
        }
        CdpOp::WaitPopup(pattern, timeout_ms) => {
            session.wait_for_popup(pattern.as_deref(), timeout_ms).await
        }
        CdpOp::DragTo(source, target, timeout_ms, frame) => {
            let dragged = session
                .drag_to(&source, &target, timeout_ms, frame.as_deref())
                .await?;
            Ok(json!({ "dragged": dragged, "source": source, "target": target }))
        }
        CdpOp::LocatorCount(selector, frame) => {
            let value = session.locator_count(&selector, frame.as_deref()).await?;
            Ok(value)
        }
        CdpOp::BoundingBox(selector, frame, loc) => {
            let value = session
                .bounding_box(&selector, loc, frame.as_deref())
                .await?;
            Ok(value)
        }
        _ => unreachable!("cdp_op_g: 非本组 CdpOp"),
    }
}

/// 执行组 H：元素取值 / 可见性 / 网络、控制台、页面错误抓取。
async fn cdp_op_h(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::GetAttribute(selector, attribute, frame, loc) => {
            let value = session
                .get_attribute(&selector, &attribute, loc, frame.as_deref())
                .await?;
            Ok(value)
        }
        CdpOp::GetText(selector, text_kind, frame, loc) => {
            let value = session
                .get_text(&selector, &text_kind, loc, frame.as_deref())
                .await?;
            Ok(value)
        }
        CdpOp::GetValue(selector, frame, loc) => {
            let value = session.get_value(&selector, loc, frame.as_deref()).await?;
            Ok(value)
        }
        CdpOp::IsVisible(selector, frame, loc) => {
            let value = session.is_visible(&selector, loc, frame.as_deref()).await?;
            Ok(value)
        }
        CdpOp::NetworkCapture(kind, pattern, duration_ms) => {
            let value = session
                .capture_network(&kind, pattern.as_deref(), duration_ms)
                .await?;
            Ok(value)
        }
        CdpOp::ConsoleCapture(level, pattern, duration_ms) => {
            let value = session
                .capture_console(&level, pattern.as_deref(), duration_ms)
                .await?;
            Ok(value)
        }
        CdpOp::PageErrorCapture(pattern, duration_ms) => {
            let value = session
                .capture_page_error(pattern.as_deref(), duration_ms)
                .await?;
            Ok(value)
        }
        _ => unreachable!("cdp_op_h: 非本组 CdpOp"),
    }
}

/// 执行组 I：设置内容 / 滚动到可见 / 媒体地理认证模拟 / 定位器求值 / 下载等待 / 设备时区 locale / tap。
async fn cdp_op_i(session: &mut CdpSession, op: CdpOp) -> AppResult<Value> {
    match op {
        CdpOp::SetContent(html) => session.set_content(&html).await,
        CdpOp::ScrollIntoView(selector, frame, loc) => {
            let value = session
                .scroll_into_view(&selector, loc, frame.as_deref())
                .await?;
            Ok(value)
        }
        CdpOp::EmulateMedia(color_scheme, media) => {
            session
                .emulate_media(color_scheme.as_deref(), media.as_deref())
                .await
        }
        CdpOp::SetGeolocation(lat, lng, accuracy) => {
            session.set_geolocation(lat, lng, accuracy).await
        }
        CdpOp::SetExtraHeaders(headers) => session.set_extra_headers(&headers).await,
        CdpOp::SetOffline(offline) => session.set_offline(offline).await,
        CdpOp::SetHttpAuth(user, pass) => session.set_http_auth(&user, &pass).await,
        CdpOp::LocatorEvaluate(selector, expression, frame, loc) => {
            session
                .locator_evaluate(&selector, &expression, loc, frame.as_deref())
                .await
        }
        CdpOp::StorageStateSave => session.storage_state_save().await,
        CdpOp::ExpectDownload(selector, timeout_ms) => {
            session
                .expect_download(selector.as_deref(), timeout_ms)
                .await
        }
        CdpOp::EmulateDevice(device) => session.emulate_device(&device).await,
        CdpOp::SetTimezone(tz) => session.set_timezone(&tz).await,
        CdpOp::SetLocale(locale) => session.set_locale(&locale).await,
        CdpOp::Tap(selector, timeout_ms, frame, loc) => {
            let hit = session
                .tap(&selector, timeout_ms, frame.as_deref(), loc)
                .await?;
            Ok(json!({ "tapped": hit, "selector": selector }))
        }
        _ => unreachable!("cdp_op_i: 非本组 CdpOp"),
    }
}
