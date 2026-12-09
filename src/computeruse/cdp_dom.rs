//! A-63 WebView2 CDP DOM 穿透模块：经 Chrome DevTools Protocol 读取/操作 WebView2 页面 DOM。
//!
//! 背景：WebView2 的 UIA 树只暴露"Web 内容"单节点（R1 实测 15 个外壳元素），无法枚举
//! 聊天输入框（Edit）/消息区（Text）等内部控件；业界统一走 CDP（--remote-debugging-port）。
//! 本模块复用 `browser/cdp.rs` 的会话能力，提供：
//! - `get_dom_tree`：遍历页面可交互元素 + 页面文本，返回 `cdp:N` 元素 ID 列表
//! - `dom_click` / `dom_set_value`：按 `cdp:N` 对元素执行点击 / 赋值（触发 input/change）
//! - `cdp_available`：探测调试端口是否可达

use crate::common::{AppError, AppResult};

/// 元素引用全局数组名（同一 realm 内跨 evaluate 保存 DOM 引用）。
const ELS_GLOBAL: &str = "__llmflowCdpEls";

/// 复用 tokio runtime（CDP 客户端为 async，桌面 handler 为同步，需 block_on）。
/// R35：构建失败不 panic，返回 Err 由调用方传播（错误对 LLM 可见）。
fn runtime() -> AppResult<&'static tokio::runtime::Runtime> {
    static RT: std::sync::OnceLock<Result<tokio::runtime::Runtime, String>> =
        std::sync::OnceLock::new();
    let entry = RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .build()
            .map_err(|e| e.to_string())
    });
    match entry {
        Ok(rt) => Ok(rt),
        Err(e) => Err(AppError::Storage(format!("cdp_dom runtime 构建失败: {e}"))),
    }
}

/// 探测指定 CDP 端口是否可达且存在页面目标（失败视为不可用，不抛错）。
pub fn cdp_available(port: u16) -> bool {
    match runtime() {
        Ok(rt) => rt.block_on(cdp_available_async(port)),
        Err(_) => false,
    }
}

/// async 版端口探测（供 get_dom_tree 内部 await，避免嵌套 block_on panic）。
async fn cdp_available_async(port: u16) -> bool {
    match super::browser::cdp::CdpSession::list_pages(port).await {
        Ok(v) => v.get("count").and_then(|c| c.as_u64()).unwrap_or(0) > 0,
        Err(_) => false,
    }
}

/// 获取 WebView2 页面 DOM 树（可交互元素 + 页面文本）。
/// 返回 `{ cdp_available, count, elements, page_text }`；端口不可达时返回可用=false。
pub fn get_dom_tree(port: u16) -> AppResult<serde_json::Value> {
    runtime()?.block_on(async {
        if !cdp_available_async(port).await {
            return Ok(serde_json::json!({
                "cdp_available": false,
                "error": format!("CDP 调试端口 {port} 不可达（WebView2 未开启 --remote-debugging-port）"),
                "count": 0,
                "elements": [],
                "page_text": "",
            }));
        }
        let mut session = super::browser::cdp::CdpSession::connect(port)
            .await
            .map_err(|e| AppError::Network {
                message: format!("连接 WebView2 CDP 失败：{e}"),
                retryable: true,
            })?;
        let value = session.evaluate(DOM_TREE_JS).await?;
        let mut out = value
            .as_object()
            .cloned()
            .unwrap_or_else(serde_json::Map::new);
        out.insert("cdp_available".to_owned(), serde_json::json!(true));
        Ok(serde_json::Value::Object(out))
    })
}

/// 按 `cdp:N` 点击元素（scrollIntoView + el.click()，Dioxus 监听 click 事件）。
pub fn dom_click(port: u16, index: usize) -> AppResult<bool> {
    runtime()?.block_on(async {
        let mut session = super::browser::cdp::CdpSession::connect(port).await?;
        let expr = format!(
            "(() => {{ const el = window.{ELS_GLOBAL} && window.{ELS_GLOBAL}[{index}]; \
             if (!el) return false; el.scrollIntoView({{block:'center'}}); el.click(); return true; }})()"
        );
        let value = session.evaluate(&expr).await?;
        Ok(value.as_bool().unwrap_or(false))
    })
}

/// 按 `cdp:N` 赋值元素（focus + value + input/change 事件，兼容 Dioxus 受控输入）。
pub fn dom_set_value(port: u16, index: usize, text: &str) -> AppResult<bool> {
    runtime()?.block_on(async {
        let mut session = super::browser::cdp::CdpSession::connect(port).await?;
        let text_json = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_owned());
        let expr = format!(
            "(() => {{ const el = window.{ELS_GLOBAL} && window.{ELS_GLOBAL}[{index}]; \
             if (!el) return false; el.focus(); el.value = {text_json}; \
             el.dispatchEvent(new Event('input', {{bubbles:true}})); \
             el.dispatchEvent(new Event('change', {{bubbles:true}})); return true; }})()"
        );
        let value = session.evaluate(&expr).await?;
        Ok(value.as_bool().unwrap_or(false))
    })
}

/// 经 CDP 给 WebView2 / Chromium **页面**截图（`Page.captureScreenshot`）。
///
/// 这是 Chromium 系窗口**唯一可信**的取帧路径（方案 §12.2 实测）：
/// - `Page.captureScreenshot` 从**浏览器合成器**取帧，不经 OS、不依赖 DWM，
///   因此不需要窗口可见、不需要它是前台。
/// - `PrintWindow(PW_RENDERFULLCONTENT)` 对 Chromium 只拿到**窗口背景层**，
///   而且会伪装成成功（"有 29 种颜色、0% 全黑"）—— 所以不能拿它兜底。
pub fn capture_page(port: u16) -> AppResult<crate::computeruse::screen_capture::ScreenshotResult> {
    use crate::computeruse::screen_capture::ScreenshotResult;

    runtime()?.block_on(async {
        let mut session = super::browser::cdp::CdpSession::connect(port)
            .await
            .map_err(|e| AppError::Network {
                message: format!("连接 WebView2 CDP 失败（端口 {port}）：{e}"),
                retryable: true,
            })?;
        let value = session.screenshot(None, false).await?;
        let base64 = value
            .get("base64")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned();
        if base64.is_empty() {
            return Err(AppError::Storage(format!(
                "[capture_empty] CDP 返回了空截图（端口 {port}）—— 页面可能还没渲染完，或目标不是 page"
            )));
        }
        Ok(ScreenshotResult {
            format: "png".to_owned(),
            base64,
            width: value
                .get("viewport_width")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            height: value
                .get("viewport_height")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            channel: "cdp".to_owned(),
        })
    })
}

/// DOM 树采集 JS：遍历可交互元素（可见过滤），生成 `cdp:N` 元素列表 + 页面文本。
/// 元素引用写入全局数组 `window.__llmflowCdpEls` 供 dom_click/dom_set_value 复用。
const DOM_TREE_JS: &str = r#"(function(){
  if (!window.__llmflowCdpEls) { window.__llmflowCdpEls = []; }
  var SEL = 'a,button,input,textarea,select,[role],[contenteditable],[tabindex]';
  function collectEls(root, sel, acc){
    var list = root.querySelectorAll(sel);
    for (var i=0;i<list.length;i++){ acc.push(list[i]); }
    var all = root.querySelectorAll('*');
    for (var j=0;j<all.length;j++){
      if (all[j].shadowRoot){ collectEls(all[j].shadowRoot, sel, acc); }
    }
  }
  var raw = [];
  collectEls(document, SEL, raw);
  var els = raw.filter(function(e){ return e.offsetParent !== null || e === document.activeElement; });
  window.__llmflowCdpEls = els;
  const out = els.map(function(e, i){
    const t = e.tagName.toLowerCase();
    const r = e.getBoundingClientRect();
    let text = (e.innerText || e.value || e.placeholder ||
      e.getAttribute('aria-label') || e.textContent || '').trim();
    if (text.length > 80) { text = text.slice(0, 80); }
    let role = e.getAttribute('role') || '';
    if (!role) {
      if (t === 'button') { role = 'button'; }
      else if (t === 'a') { role = 'link'; }
      else if (t === 'input') { role = 'textbox'; }
      else if (t === 'textarea') { role = 'textbox'; }
      else if (t === 'select') { role = 'combobox'; }
    }
    let val = e.value || '';
    if (val.length > 80) { val = val.slice(0, 80); }
    return {
      element_id: 'cdp:' + i,
      tag: t,
      role: role,
      element_type: e.type || '',
      name: text,
      placeholder: e.placeholder || '',
      value: val,
      x: Math.round(r.x), y: Math.round(r.y),
      width: Math.round(r.width), height: Math.round(r.height),
      enabled: !e.disabled && !e.readOnly,
      visible: e.offsetParent !== null
    };
  }).filter(function(e){ return e.width > 0 && e.height > 0; });
  return {
    count: out.length,
    elements: out,
    page_text: (document.body && document.body.innerText || '').slice(0, 3000)
  };
})()"#;
