use super::*;
use serde_json::Value;

impl DesktopAutomation {
    // ─── 脚本执行 ────────────────────────────────────────────────

    // ─── A-63 UI 元素树 ─────────────────────────────────────────

    pub(super) fn handle_ui_tree(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        // 读配置：max_depth 默认 + max_nodes 上限 + OCR 开关 + CDP 端口
        let config = super::super::script_engine::DesktopAutomationConfig::from_system_config();
        let depth = request.max_depth.or(config.ui_max_depth);
        let source = request.source.as_deref().unwrap_or("auto");
        // 读取端端口：调用级覆盖优先，否则回落全局配置
        let cdp_port = request.cdp_port.unwrap_or(config.cdp_port);

        // source=cdp：仅返回 WebView2 页面 DOM 树（穿透 WebView2 内部控件）
        if source == "cdp" {
            return Self::ui_tree_cdp_dom(cdp_port);
        }

        let result = super::super::uia::get_ui_tree(
            request.hwnd,
            request.window.as_deref().or(request.keyword.as_deref()),
            depth,
            config.ui_max_nodes,
            config.ui_ocr_enabled,
        )?;

        // source=auto：UIA 树 + OCR 基础上，附加 WebView2 CDP DOM（端口可达时）
        let mut value = serde_json::to_value(&result).unwrap_or_default();
        if source == "auto" {
            Self::ui_tree_attach_dom(&mut value, cdp_port)?;
        }
        // A-63：压缩工具结果（OCR 文本区域过滤噪声+精简字段、DOM 列表精简字段），
        // 避免超大结果触发外部化存档，导致 LLM 打转读文件。
        Self::ui_tree_slim(&mut value);

        Ok(DesktopResponse {
            success: true,
            data: Some(value),
            error: None,
        })
    }

    /// `ui_text`：取窗口里的**结构化文字**（UIA TextPattern / CDP DOM）。
    ///
    /// 🔴 为什么要有这条：读界面文字原来**只有 OCR 一条路**（截图 → 识别）——
    ///    慢、有识别误差，还把「控件里写的字」和「像素里的字」混在一起。
    ///    这里取的是**控件 / 文档里的原文**（TextPattern / DOM innerText）。
    /// 🔴 取不到就**明说**（source=none），**不静默拿 OCR 冒充**。
    pub(super) fn handle_ui_text(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let config = super::super::script_engine::DesktopAutomationConfig::from_system_config();
        let source = request.source.as_deref().unwrap_or("auto");
        let cdp_port = request.cdp_port.unwrap_or(config.cdp_port);
        let max_chars = request.max_chars.unwrap_or(8000).clamp(1, 100_000);

        if source == "cdp" {
            let (text, available) = Self::ui_text_cdp(cdp_port, max_chars);
            return Self::ui_text_response(text, "cdp_dom", available, None, max_chars);
        }

        let depth = request.max_depth.or(config.ui_max_depth);
        let tree = super::super::uia::get_ui_tree(
            request.hwnd,
            request.window.as_deref().or(request.keyword.as_deref()),
            depth,
            config.ui_max_nodes,
            false, // ui_text 不做 OCR（OCR 是另一条路，别混在一起）
        )?;
        let mut text = super::super::uia::collect_window_text(&tree.tree, max_chars);
        let mut used = if text.is_empty() { "none" } else { "uia_text" };

        // auto：UIA 取不到（Chromium/Electron 这类应用）⇒ 退到 CDP DOM。
        if source == "auto" && text.is_empty() {
            let (dom_text, available) = Self::ui_text_cdp(cdp_port, max_chars);
            if available && !dom_text.trim().is_empty() {
                text = dom_text;
                used = "cdp_dom";
            }
        }

        Self::ui_text_response(
            text,
            used,
            true,
            Some((
                tree.window_hwnd,
                tree.window_title.clone(),
                tree.element_count,
            )),
            max_chars,
        )
    }

    /// 取 CDP 页面的正文（`document.body.innerText`）；端口不可达返回 (空串, false)。
    fn ui_text_cdp(cdp_port: u16, max_chars: usize) -> (String, bool) {
        match super::super::cdp_dom::get_dom_tree(cdp_port) {
            Ok(dom) => {
                let available = dom
                    .get("cdp_available")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let text = dom
                    .get("page_text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(max_chars)
                    .collect();
                (text, available)
            }
            Err(_) => (String::new(), false),
        }
    }

    /// `handle_ui_text` 的统一响应（含「取不到就明说」的提示语）。
    fn ui_text_response(
        text: String,
        source: &str,
        available: bool,
        window: Option<(u64, String, usize)>,
        max_chars: usize,
    ) -> AppResult<DesktopResponse> {
        let empty = text.trim().is_empty();
        let note = if empty {
            "该窗口没有可读的结构化文字（UIA 与 CDP 都取不到）——改用 computer_ocr（像素识别，精度较低但能覆盖没有无障碍树的界面）。"
        } else {
            "文字来自控件 / 文档里的原文（UIA TextPattern 或 DOM innerText），不是 OCR 识别结果。"
        };
        let mut data = serde_json::json!({
            "source": if empty { "none" } else { source },
            "text": text,
            "chars": text.chars().count(),
            "max_chars": max_chars,
            "available": available,
            "note": note,
        });
        if let Some((hwnd, title, count)) = window {
            if let Some(obj) = data.as_object_mut() {
                obj.insert("window_hwnd".to_owned(), serde_json::json!(hwnd));
                obj.insert("window_title".to_owned(), serde_json::json!(title));
                obj.insert("element_count".to_owned(), serde_json::json!(count));
            }
        }
        Ok(DesktopResponse {
            success: true,
            data: Some(data),
            error: None,
        })
    }

    /// `handle_ui_tree` 的 `source=cdp` 分支：仅返回 WebView2 页面 DOM 树。
    fn ui_tree_cdp_dom(cdp_port: u16) -> AppResult<DesktopResponse> {
        let mut dom = super::super::cdp_dom::get_dom_tree(cdp_port)?;
        if let Some(arr) = dom.get_mut("elements").and_then(|v| v.as_array_mut()) {
            Self::slim_elements(arr);
        }
        if let Some(obj) = dom.as_object_mut() {
            let summary = Self::build_ui_summary(obj);
            if let Some(s) = summary {
                obj.insert("summary".to_owned(), Value::String(s));
            }
        }
        Ok(DesktopResponse {
            success: true,
            data: Some(dom),
            error: None,
        })
    }

    /// `handle_ui_tree` 的 `source=auto` 分支：附加 WebView2 CDP DOM（端口可达时）。
    fn ui_tree_attach_dom(value: &mut Value, cdp_port: u16) -> AppResult<()> {
        let dom = super::super::cdp_dom::get_dom_tree(cdp_port)?;
        let cdp_available = dom
            .get("cdp_available")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if let Some(obj) = value.as_object_mut() {
            obj.insert("cdp_available".to_owned(), serde_json::json!(cdp_available));
            obj.insert(
                "web_dom".to_owned(),
                if cdp_available {
                    dom.get("elements").cloned().unwrap_or_default()
                } else {
                    serde_json::Value::Null
                },
            );
            obj.insert(
                "web_text".to_owned(),
                if cdp_available {
                    dom.get("page_text").cloned().unwrap_or_default()
                } else {
                    serde_json::Value::Null
                },
            );
        }
        Ok(())
    }

    /// `handle_ui_tree` 的结果压缩：OCR 文本区域过滤噪声 + DOM 列表精简字段 + 摘要。
    fn ui_tree_slim(value: &mut Value) {
        if let Some(obj) = value.as_object_mut() {
            if let Some(arr) = obj.get_mut("text_overlays").and_then(|v| v.as_array_mut()) {
                Self::slim_text_overlays(arr);
            }
            if let Some(arr) = obj.get_mut("web_dom").and_then(|v| v.as_array_mut()) {
                Self::slim_elements(arr);
            }
            if let Some(s) = Self::build_ui_summary(obj) {
                obj.insert("summary".to_owned(), Value::String(s));
            }
        }
    }

    /// 压缩 OCR 文本区域：过滤噪声（空/纯符号/单字符）+ 精简字段（text/x/y/width/height）+ 限条数。
    pub(super) fn slim_text_overlays(arr: &mut Vec<Value>) {
        let keep = ["text", "x", "y", "width", "height"];
        let noise = ['□', '×', '·', '-', '_', '─', '—'];
        let mut slim = Vec::new();
        for item in arr.iter().take(80) {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let text = obj.get("text").and_then(|t| t.as_str()).unwrap_or("");
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let meaningful = trimmed
                .chars()
                .filter(|c| {
                    !c.is_whitespace()
                        && !noise.contains(c)
                        && !"，。、；：？！“”‘’（）【】《》…—".contains(*c)
                })
                .count();
            if meaningful < 2 {
                continue;
            }
            let mut slim_obj = serde_json::Map::new();
            for k in keep {
                if let Some(fv) = obj.get(k) {
                    slim_obj.insert(k.to_owned(), fv.clone());
                }
            }
            slim.push(Value::Object(slim_obj));
        }
        *arr = slim;
    }

    /// 压缩 DOM 元素列表：精简字段，保留定位所需关键字段（element_id/name/role/坐标等）。
    pub(super) fn slim_elements(arr: &mut Vec<Value>) {
        let keep = [
            "element_id",
            "name",
            "role",
            "tag",
            "enabled",
            "placeholder",
            "x",
            "y",
            "width",
            "height",
        ];
        let slim = arr
            .iter()
            .filter_map(|item| {
                let obj = item.as_object()?;
                let mut slim_obj = serde_json::Map::new();
                for k in keep {
                    if let Some(fv) = obj.get(k) {
                        slim_obj.insert(k.to_owned(), fv.clone());
                    }
                }
                Some(Value::Object(slim_obj))
            })
            .collect();
        *arr = slim;
    }

    /// 构造 ui_tree 结果摘要（放结果最前；即使结果被外部化存档，head 摘要预览也包含
    /// element_count/角色列表/可输入框/cdp 元素样本等关键字段，避免 LLM 因中间字段被省略而打转读存档文件）。
    pub(super) fn build_ui_summary(obj: &serde_json::Map<String, Value>) -> Option<String> {
        let mut parts: Vec<String> = Vec::new();
        if let Some(ec) = obj.get("element_count").and_then(|v| v.as_u64()) {
            parts.push(format!("element_count={ec}"));
        }
        if let Some(ca) = obj.get("cdp_available") {
            parts.push(format!("cdp_available={ca}"));
        }
        if let Some(tree) = obj.get("tree").and_then(|v| v.as_array()) {
            let mut roles: Vec<String> = Vec::new();
            Self::collect_roles(tree, &mut roles);
            roles.truncate(10);
            if !roles.is_empty() {
                parts.push(format!("uia_roles=[{}]", roles.join(",")));
            }
        }
        if let Some(s) = Self::dom_summary_part(obj) {
            parts.push(s);
        }
        if let Some(wt) = obj.get("web_text").and_then(|v| v.as_str()) {
            parts.push(format!("web_text_chars={}", wt.chars().count()));
        }
        if parts.is_empty() {
            return None;
        }
        Some(parts.join(", "))
    }

    /// DOM 部分摘要：web_dom_count + 可输入框 element_id 列表（inputs）+ cdp 元素样本。
    pub(super) fn dom_summary_part(obj: &serde_json::Map<String, Value>) -> Option<String> {
        let dom = obj
            .get("web_dom")
            .and_then(|v| v.as_array())
            .or_else(|| obj.get("elements").and_then(|v| v.as_array()))?;
        let mut parts = vec![format!("web_dom_count={}", dom.len())];
        // 可输入框（role=textbox/Edit 或 tag=textarea/input，enabled）→ LLM 直接拿 element_id 操作
        let inputs = Self::dom_input_ids(dom);
        if !inputs.is_empty() {
            parts.push(format!("inputs=[{}]", inputs.join(", ")));
        }
        let samples: Vec<String> = dom
            .iter()
            .take(5)
            .filter_map(|e| {
                let o = e.as_object()?;
                let id = o.get("element_id").and_then(|v| v.as_str()).unwrap_or("?");
                let role = o.get("role").and_then(|v| v.as_str()).unwrap_or("?");
                let name = o
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .chars()
                    .take(16)
                    .collect::<String>();
                Some(format!("{id}({role}:{name})"))
            })
            .collect();
        if !samples.is_empty() {
            parts.push(format!("cdp_samples=[{}]", samples.join(", ")));
        }
        Some(parts.join(", "))
    }

    /// `dom_summary_part` 的可输入框列表：`element_id(role)`，最多 8 条。
    pub(super) fn dom_input_ids(dom: &[Value]) -> Vec<String> {
        dom.iter()
            .filter(|e| {
                let Some(o) = e.as_object() else { return false };
                let enabled = o.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
                let r = o
                    .get("role")
                    .and_then(|v| v.as_str())
                    .or_else(|| o.get("tag").and_then(|v| v.as_str()))
                    .unwrap_or("");
                enabled && matches!(r, "textbox" | "Edit" | "textarea" | "input")
            })
            .filter_map(|e| {
                let o = e.as_object()?;
                let id = o.get("element_id").and_then(|v| v.as_str()).unwrap_or("?");
                let role = o.get("role").and_then(|v| v.as_str()).unwrap_or("");
                Some(format!("{id}({role})"))
            })
            .take(8)
            .collect()
    }

    /// 递归收集 UIA 树的去重角色列表。
    pub(super) fn collect_roles(tree: &[Value], out: &mut Vec<String>) {
        for e in tree {
            let Some(obj) = e.as_object() else { continue };
            match obj.get("role").and_then(|v| v.as_str()) {
                Some(role) if !out.iter().any(|r| r == role) => out.push(role.to_owned()),
                _ => {}
            }
            if let Some(children) = obj.get("children").and_then(|v| v.as_array()) {
                Self::collect_roles(children, out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::uia::{collect_window_text, UiElement};

    fn elem(text: &str) -> UiElement {
        UiElement {
            element_id: "0".to_owned(),
            name: String::new(),
            role: "Document".to_owned(),
            control_type: 50030,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            enabled: true,
            offscreen: false,
            automation_id: String::new(),
            text: text.to_owned(),
            children: Vec::new(),
        }
    }

    /// 文本汇总：去重（保序）+ 限长。
    #[test]
    fn window_text_is_deduped_and_bounded() {
        let mut root = elem("A");
        root.children = vec![elem("B"), elem("A"), elem("C")];
        assert_eq!(collect_window_text(std::slice::from_ref(&root), 1000), "A\nB\nC");
        assert_eq!(collect_window_text(&[root], 3), "A\nB");
    }

    /// 取不到文字时必须**明说**（source=none + 指向 OCR），不许静默返回空串。
    #[test]
    fn empty_text_says_so_and_points_to_ocr() {
        let response = super::DesktopAutomation::ui_text_response(
            String::new(),
            "uia_text",
            true,
            None,
            100,
        )
        .expect("应成功返回");
        let data = response.data.expect("应有 data");
        assert_eq!(data.get("source").and_then(|v| v.as_str()), Some("none"));
        let note = data.get("note").and_then(|v| v.as_str()).unwrap_or_default();
        assert!(note.contains("computer_ocr"), "提示语要指向 OCR 兜底: {note}");
    }
}
