//! `CdpSession` 的点击几何与弹窗检测辅助（从 `session.rs` 拆出，逻辑不变）。

use super::super::*;

impl CdpSession {
    /// `click_with_options` 的元素几何：取元素矩形并按 offset 算出点击点（缺省中心）。
    pub(super) async fn click_point(
        &mut self,
        selector: &str,
        frame: Option<&str>,
        opts: &ClickOpts,
    ) -> AppResult<(f64, f64)> {
        let root = frame_root(frame);
        // 取元素左上角 + 尺寸，按 offset 计算点击点（缺省中心）。
        let expr = format!(
            "(() => {{ {root} const el = deepQ(doc, {sel}); if (!el) return null; \
             el.scrollIntoView({{block: 'center'}}); \
             const r = el.getBoundingClientRect(); \
             return {{x: r.x, y: r.y, w: r.width, h: r.height}}; }})()",
            root = root,
            sel = serde_json::to_string(selector).unwrap_or_default()
        );
        let rect = self.evaluate(&expr).await?;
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
        Ok((x, y))
    }

    /// `wait_for_popup` 的单事件解析：命中新 page target 时返回 `(target_id, url)`。
    pub(super) async fn popup_from_event(
        &mut self,
        event: &Value,
        known_ids: &[String],
    ) -> Option<(String, String)> {
        let method = event.get("method").and_then(Value::as_str);
        if method != Some("Target.targetCreated") && method != Some("Target.targetInfoChanged") {
            return None;
        }
        let info = event.pointer("/params/targetInfo");
        if info.and_then(|i| i.get("type")).and_then(Value::as_str) != Some("page") {
            return None;
        }
        let tid = info
            .and_then(|i| i.get("targetId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if tid.is_empty() || known_ids.contains(&tid) {
            return None;
        }
        let url = info
            .and_then(|i| i.get("url"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        // about:blank popups may redirect; poll the real URL briefly.
        let mut final_url = url;
        if final_url.is_empty() || final_url == "about:blank" {
            for _ in 0..25 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                let cur = self.wait_popup_url(&tid).await.unwrap_or_default();
                if !cur.is_empty() && cur != "about:blank" {
                    final_url = cur;
                    break;
                }
            }
        }
        Some((tid, final_url))
    }
}
