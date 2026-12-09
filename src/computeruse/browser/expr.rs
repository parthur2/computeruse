use super::types::{Assertion, CSS_PATH_FN, LOCATOR_PICK_JS, LOCATOR_SELECT_JS, LocatorSel, QueryBy};

/// Shadow DOM 穿透辅助函数（注入每个 JS 表达式头部）。
/// `deepQ`/`deepQA` 递归遍历所有 open shadowRoot，使 querySelector/querySelectorAll 可定位
/// Web Component 内部元素（closed root 无法穿透，与 Playwright 一致）。
const DEEP_QUERY_HELPERS: &str = r#"function deepQ(root,sel){var r=root.querySelector(sel);if(r)return r;var all=root.querySelectorAll('*');for(var i=0;i<all.length;i++){if(all[i].shadowRoot){var f=deepQ(all[i].shadowRoot,sel);if(f)return f;}}return null;}function deepQA(root,sel){var out=Array.prototype.slice.call(root.querySelectorAll(sel));var all=root.querySelectorAll('*');for(var i=0;i<all.length;i++){if(all[i].shadowRoot){out=out.concat(deepQA(all[i].shadowRoot,sel));}}return out;}function wrapRoot(d){try{return new Proxy(d,{get:function(t,k){if(k==='querySelector')return function(s){return deepQ(t,s);};if(k==='querySelectorAll')return function(s){return deepQA(t,s);};var v=t[k];return typeof v==='function'?v.bind(t):v;}});}catch(e){return d;}}"#;

/// 生成 frame 根文档前缀（同源 iframe 内操作；None=主 frame）。
/// `doc` 经 `wrapRoot` 包装为 Proxy，使后续 querySelector/querySelectorAll 自动穿透 open shadow DOM。
pub fn frame_root(frame: Option<&str>) -> String {
    match frame {
        Some(f) => {
            let f = serde_json::to_string(f).unwrap_or_else(|_| "\"\"".to_owned());
            format!(
                "{h} const doc = wrapRoot((document.querySelector({f}) || {{contentDocument: document}}).contentDocument || document);",
                h = DEEP_QUERY_HELPERS,
                f = f
            )
        }
        None => format!("{h} const doc = wrapRoot(document);", h = DEEP_QUERY_HELPERS),
    }
}

/// 定位器选择参数序列化（index=null 或数字；strict=布尔），供 JS `locPick` 使用。
fn loc_args(loc: &Option<LocatorSel>) -> (String, String) {
    match loc {
        Some(l) => (
            l.index.map(|i| i.to_string()).unwrap_or_else(|| "null".to_owned()),
            if l.strict { "true" } else { "false" }.to_owned(),
        ),
        None => ("null".to_owned(), "false".to_owned()),
    }
}

/// 生成「定位器解析前缀」：在 `doc` 上注入 locSelect/locPick，按 selector+index/strict
/// 解析出目标元素 `el`（命中时），并把匹配数 `count` / 错误信息暴露给后续表达式。
/// 返回的字符串以 `const el = ...; const count = ...; if (LOC_ERR) return ...;` 形式，
/// 调用方在其后追加基于 `el` 的语句。
pub fn locator_resolve_prefix(
    selector: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let root = frame_root(frame);
    let (idx, strict) = loc_args(loc);
    format!(
        "{root} const els = locSelect(doc, {sel}); \
         const picked = locPick(els, {idx}, {strict}); \
         if (picked.error) return {{error: picked.error}}; \
         const el = picked.el; const count = picked.count;",
        root = root,
        sel = serde_json::to_string(selector).unwrap_or_default(),
        idx = idx,
        strict = strict
    )
}

/// 生成定位器计数的 JS 表达式（返回 {count}；穿透 shadow DOM）。
pub fn locator_count_expression(selector: &str, frame: Option<&str>) -> String {
    let root = frame_root(frame);
    format!(
        "(() => {{ {root} return {{ count: locSelect(doc, {sel}).length }}; }})()",
        root = root,
        sel = serde_json::to_string(selector).unwrap_or_default()
    )
}

/// 生成元素边界框的 JS 表达式（返回 {x,y,width,height} 或 {error}）。
pub fn bounding_box_expression(
    selector: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} const r = el.getBoundingClientRect(); \
         return {{ x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height), count }}; }})()",
        prefix = prefix
    )
}

/// 生成元素属性读取的 JS 表达式（返回 {value, count}；value=null 当属性不存在）。
pub fn get_attribute_expression(
    selector: &str,
    attribute: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} return {{ value: el.getAttribute({attr}), count }}; }})()",
        prefix = prefix,
        attr = serde_json::to_string(attribute).unwrap_or_default()
    )
}

/// 生成元素文本读取的 JS 表达式（text_kind=inner→innerText，否则 textContent）。
pub fn get_text_expression(
    selector: &str,
    text_kind: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    let prop = if text_kind == "inner" { "innerText" } else { "textContent" };
    format!(
        "(() => {{ {prefix} return {{ value: (el.{prop} || '').trim(), count }}; }})()",
        prefix = prefix,
        prop = prop
    )
}

/// 生成输入框值读取的 JS 表达式（返回 {value, count}）。
pub fn get_value_expression(
    selector: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} return {{ value: el.value || '', count }}; }})()",
        prefix = prefix
    )
}

/// 生成元素可见性查询的 JS 表达式（返回 {visible, count}）。
pub fn is_visible_expression(
    selector: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} const r = el.getBoundingClientRect(); \
         const vis = r.width > 0 && r.height > 0 && getComputedStyle(el).visibility !== 'hidden'; \
         return {{ visible: vis, count }}; }})()",
        prefix = prefix
    )
}

/// 生成「滚动元素进入视口」的 JS 表达式（返回 {scrolled, count}；对应 scroll_into_view_if_needed）。
pub fn scroll_into_view_expression(
    selector: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} el.scrollIntoView({{block: 'center', inline: 'nearest'}}); \
         return {{ scrolled: true, count }}; }})()",
        prefix = prefix
    )
}

/// 生成「定位器求值」的 JS 表达式：在定位器匹配元素作用域内执行用户表达式（el 绑定到目标元素）。
/// 对应 Playwright locator.evaluate()；expression 内可直接引用 el。
pub fn locator_evaluate_expression(
    selector: &str,
    expression: &str,
    loc: &Option<LocatorSel>,
    frame: Option<&str>,
) -> String {
    let prefix = locator_resolve_prefix(selector, loc, frame);
    format!(
        "(() => {{ {prefix} return (() => {{ {expr} }}).call(el); }})()",
        prefix = prefix,
        expr = expression
    )
}

/// 生成勾选/取消勾选复选框的 JS 表达式（返回布尔）。
pub fn check_expression(selector: &str, check: bool, frame: Option<&str>) -> String {
    let root = frame_root(frame);
    format!(
        "(() => {{ {root} const el = deepQ(doc, {sel}); if (!el) return false; \
         el.focus(); if (el.checked !== {val}) {{ el.click(); }} return el.checked === {val}; }})()",
        root = root,
        sel = serde_json::to_string(selector).unwrap_or_default(),
        val = check
    )
}

/// 生成清空输入框的 JS 表达式（返回布尔）。
pub fn clear_expression(selector: &str, frame: Option<&str>) -> String {
    let root = frame_root(frame);
    format!(
        "(() => {{ {root} const el = deepQ(doc, {sel}); if (!el) return false; \
         el.focus(); el.value = ''; \
         el.dispatchEvent(new Event('input', {{bubbles: true}})); \
         el.dispatchEvent(new Event('change', {{bubbles: true}})); return true; }})()",
        root = root,
        sel = serde_json::to_string(selector).unwrap_or_default()
    )
}

/// 生成元素拖拽的 JS 表达式（HTML5 drag events：dragstart→dragover→drop→dragend，返回布尔）。
pub fn dragto_expression(source: &str, target: &str, frame: Option<&str>) -> String {
    let root = frame_root(frame);
    format!(
        "(() => {{ {root} const s = deepQ(doc, {src}); const t = deepQ(doc, {dst}); \
         if (!s || !t) return false; \
         const dt = new DataTransfer(); \
         s.dispatchEvent(new DragEvent('dragstart', {{bubbles: true, dataTransfer: dt}})); \
         t.dispatchEvent(new DragEvent('dragenter', {{bubbles: true, dataTransfer: dt}})); \
         t.dispatchEvent(new DragEvent('dragover', {{bubbles: true, dataTransfer: dt}})); \
         t.dispatchEvent(new DragEvent('drop', {{bubbles: true, dataTransfer: dt}})); \
         s.dispatchEvent(new DragEvent('dragend', {{bubbles: true, dataTransfer: dt}})); \
         return true; }})()",
        root = root,
        src = serde_json::to_string(source).unwrap_or_default(),
        dst = serde_json::to_string(target).unwrap_or_default()
    )
}

/// 生成语义化定位的 JS 表达式（返回匹配元素数组；frame=同源 iframe selector）。
pub fn query_expression(by: &QueryBy, frame: Option<&str>) -> String {
    let s = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_owned());
    let root = frame_root(frame);
    let wrap = |script: &str| {
        format!(
            "(() => {{ {} {} {} {} {} }})()",
            CSS_PATH_FN, LOCATOR_SELECT_JS, LOCATOR_PICK_JS, root, script
        )
    };
    match by {
        QueryBy::Text(text) => {
            let t = s(text);
            wrap(&format!(
                r#"const target = {t}; const els = Array.from(doc.querySelectorAll('a,button,input,textarea,select,label,[role]')).filter(e => e.offsetParent !== null); const out = []; for (const e of els) {{ const own = Array.from(e.childNodes).filter(n => n.nodeType === 3).map(n => n.textContent).join('').trim(); const full = (e.innerText || '').trim(); const val = (e.value || '').trim(); const aria = (e.getAttribute('aria-label') || '').trim(); if (full === target || own === target || val === target || aria === target) {{ const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (full || val || aria).slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} }} return out;"#
            ))
        }
        QueryBy::Role { role, name } => {
            let role = s(role);
            let name = s(name.as_deref().unwrap_or(""));
            wrap(&format!(
                r#"const role = {role}; const want = {name}; const els = Array.from(doc.querySelectorAll('[role]')).filter(e => e.offsetParent !== null); const out = []; for (const e of els) {{ if (e.getAttribute('role') !== role) continue; const text = (e.innerText || e.getAttribute('aria-label') || '').trim(); if (want && text !== want) continue; const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: text.slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        QueryBy::Placeholder(ph) => {
            let ph = s(ph);
            wrap(&format!(
                r#"const ph = {ph}; const els = Array.from(doc.querySelectorAll('input,textarea')).filter(e => e.offsetParent !== null && (e.getAttribute('placeholder') || '') === ph); const out = []; for (const e of els) {{ const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (e.value || '').slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        QueryBy::Css(sel) => {
            let sel = s(sel);
            wrap(&format!(
                r#"const sel = {sel}; const els = Array.from(doc.querySelectorAll(sel)).filter(e => e.offsetParent !== null); const out = []; for (const e of els) {{ const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (e.innerText || e.value || '').trim().slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        other => query_expression_tail(other, &s, &wrap),
    }
}

/// 结构拆分：前段未覆盖的定位分支组（逻辑与字符串不变）。
fn query_expression_tail(
    by: &QueryBy,
    s: &dyn Fn(&str) -> String,
    wrap: &dyn Fn(&str) -> String,
) -> String {
    match by {
        QueryBy::Label(label) => {
            let label = s(label);
            wrap(&format!(
                r#"const want = {label}; const out = []; for (const e of Array.from(doc.querySelectorAll('input,textarea,select'))) {{ if (e.offsetParent === null && e !== doc.activeElement) continue; let m = null; if (e.id) {{ const l = doc.querySelector('label[for=\'' + CSS.escape(e.id) + '\']'); if (l) m = l; }} else {{ m = e.closest('label'); }} if (m && (m.innerText || '').trim() === want) {{ const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (e.value || '').slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} }} return out;"#
            ))
        }
        QueryBy::AltText(alt) => {
            let alt = s(alt);
            wrap(&format!(
                r#"const want = {alt}; const out = []; for (const e of Array.from(doc.querySelectorAll('img'))) {{ if ((e.getAttribute('alt') || '').trim() !== want.trim()) continue; const r = e.getBoundingClientRect(); out.push({{tag: 'img', text: (e.alt || '').slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        QueryBy::Title(title) => {
            let title = s(title);
            wrap(&format!(
                r#"const want = {title}; const out = []; for (const e of Array.from(doc.querySelectorAll('[title]'))) {{ if ((e.getAttribute('title') || '').trim() !== want.trim()) continue; const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (e.innerText || e.title || '').trim().slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        QueryBy::TestId(testid) => {
            let testid = s(testid);
            wrap(&format!(
                r#"const want = {testid}; const els = Array.from(doc.querySelectorAll('[data-testid]')).filter(e => (e.getAttribute('data-testid') || '').trim() === want.trim() && e.offsetParent !== null); const out = []; for (const e of els) {{ const r = e.getBoundingClientRect(); out.push({{tag: e.tagName.toLowerCase(), text: (e.innerText || e.value || '').trim().slice(0,80), selector: cssPath(e), x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height)}}); }} return out;"#
            ))
        }
        _ => String::new(),
    }
}

/// 生成断言 JS 表达式（返回 {passed, actual}；frame=同源 iframe selector）。
pub fn assert_expression(assertion: &Assertion, frame: Option<&str>) -> String {
    let s = |v: &str| serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_owned());
    let root = frame_root(frame);
    match assertion {
        Assertion::Visible(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const r = el.getBoundingClientRect(); const vis = r.width>0 && r.height>0 && getComputedStyle(el).visibility!=='hidden'; return {{passed: vis, actual: vis ? 'visible' : 'hidden'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Hidden(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:true, actual:'hidden(不存在)'}}; const r = el.getBoundingClientRect(); const vis = r.width>0 && r.height>0 && getComputedStyle(el).visibility!=='hidden'; return {{passed: !vis, actual: vis ? 'visible' : 'hidden'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Text { selector, expected } => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const t = (el.innerText || el.textContent || '').trim(); return {{passed: t.includes({exp}), actual: t.slice(0,80)}}; }})()"#,
            root = root,
            sel = s(selector),
            exp = s(expected)
        ),
        Assertion::Value { selector, expected } => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const v = el.value || ''; return {{passed: v === {exp}, actual: v}}; }})()"#,
            root = root,
            sel = s(selector),
            exp = s(expected)
        ),
        Assertion::Count { selector, expected } => format!(
            r#"(() => {{ {root} const n = doc.querySelectorAll({sel}).length; return {{passed: n === {exp}, actual: n}}; }})()"#,
            root = root,
            sel = s(selector),
            exp = expected
        ),
        Assertion::Url(substr) => format!(
            r#"(() => {{ const u = location.href; return {{passed: u.includes({sub}), actual: u}}; }})()"#,
            sub = s(substr)
        ),
        other => assert_expression_mid(other, &root, &s),
    }
}

/// 结构拆分：前段未覆盖的断言分支组（逻辑与字符串不变）。
fn assert_expression_mid(assertion: &Assertion, root: &str, s: &dyn Fn(&str) -> String) -> String {
    match assertion {
        Assertion::Exists(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); return {{passed: !!el, actual: !!el ? 'exists' : 'not found'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Enabled(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; return {{passed: !el.disabled, actual: el.disabled ? 'disabled' : 'enabled'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Disabled(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; return {{passed: !!el.disabled, actual: el.disabled ? 'disabled' : 'enabled'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Checked(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const c = !!el.checked; return {{passed: c, actual: c ? 'checked' : 'unchecked'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Focused(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const f = doc.activeElement === el; return {{passed: f, actual: f ? 'focused' : 'not focused'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Editable(selector) => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const ed = !el.disabled && !el.readOnly && el.isContentEditable !== false; return {{passed: ed, actual: ed ? 'editable' : 'not editable'}}; }})()"#,
            root = root,
            sel = s(selector)
        ),
        Assertion::Attribute {
            selector,
            name,
            expected,
        } => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const a = (el.getAttribute({name}) || ''); return {{passed: a.includes({exp}), actual: a}}; }})()"#,
            root = root,
            sel = s(selector),
            name = s(name),
            exp = s(expected)
        ),
        other => assert_expression_tail(other, root, s),
    }
}

/// 结构拆分：前段未覆盖的断言分支组（逻辑与字符串不变）。
fn assert_expression_tail(assertion: &Assertion, root: &str, s: &dyn Fn(&str) -> String) -> String {
    match assertion {
        Assertion::Class { selector, expected } => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const c = (el.className || ''); return {{passed: c.includes({exp}), actual: c}}; }})()"#,
            root = root,
            sel = s(selector),
            exp = s(expected)
        ),
        Assertion::Title(substr) => format!(
            r#"(() => {{ const t = document.title || ''; return {{passed: t.includes({sub}), actual: t}}; }})()"#,
            sub = s(substr)
        ),
        Assertion::JsProperty {
            selector,
            property,
            expected,
        } => format!(
            r#"(() => {{ {root} const el = doc.querySelector({sel}); if (!el) return {{passed:false, actual:'元素不存在'}}; const v = String(el[{prop}] ?? ''); return {{passed: v === {exp}, actual: v}}; }})()"#,
            root = root,
            sel = s(selector),
            prop = s(property),
            exp = s(expected)
        ),
        _ => String::new(),
    }
}
