use super::*;
use crate::common::AppError;
use serde_json::{Value, json};

impl DesktopAutomation {
    // ─── A-63 元素交互路由（方案 §6.6，唯一定义处）─────────────
    //
    // | # | 条件 | 通道 | 碰光标 | 需要窗口可见 |
    // |---|---|---|---|---|
    // | 1 | `element_id` 带 `cdp:` 前缀 | CDP DOM 点击 | ✗ | ✗ |
    // | 2 | 控件支持 `InvokePattern` / `LegacyIAccessible` | UIA 直调 | ✗ | ✗ |
    // | 3 | 控件支持 `ValuePattern` | UIA `SetValue` | ✗ | ✗ |
    // | 4 | 目标窗口在**隐藏桌面**上 | `PostMessage` 定向投递 | ✗ | ✗ |
    // | 5 | 目标窗口在用户桌面 | 全局注入（enigo）**现状不变** | **✓ 会抢** | ✓ |
    //
    // 第 4 与第 5 是**按目标桌面二选一**，不是"能用就用"：
    // 用户桌面上的既有链路（全局注入）已经过验证，为了一个没人要求的好处去换掉它，
    // 只会让既有回归测试的行为发生变化。隐藏桌面上全局注入结构性失效，所以第 5 条
    // 在那里根本走不通 —— 第 4 条是补上这个缺口，不是替换既有通道。
    //
    // ⚠️ 判据只看 `element_id`，不看坐标：坐标点击（`handle_click`）应当被输入闸直接拒绝，
    // 而不是被偷偷改成消息投递 —— 那样会让"到底点到了哪里"变得不可预测。

    /// 目标窗口是不是在隐藏桌面上（决定走第 4 还是第 5 通道）。
    pub(super) fn target_window_is_isolated() -> bool {
        super::super::uia::snapshot_hwnd()
            .ok()
            .map(|h| super::super::hidden_desktop::owner_of(h as isize).is_some())
            .unwrap_or(false)
    }

    /// `element_find`：语义定位 —— 在最近一次 `ui_tree` 快照里按可见文字（+可选角色）
    /// 找元素，返回 `element_id`（给 `element_click` / `element_set_value` 用）。
    ///
    /// 为什么它存在：`element_click` 只认 `element_id`，而 `ui_tree` 返回的是整棵树 ——
    /// 调用方（模型或脚本）得自己扫 JSON 才能拿到 id，凭空多花一轮上下文。
    /// 判据 = `name` 包含匹配（UIA 的 Name 就是屏幕上的可见文字）；多命中时全部列出
    /// （按 element_id 排序，近似树序），选择权留给调用方，本侧不猜。
    /// 快照为空 / 0 命中 = `Err`（脚本里配合 `on_error: retry:N` 就是「等元素出现」）。
    pub(super) fn handle_element_find(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let keyword = request
            .keyword
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Storage(
                    "[missing_keyword] element_find 需要 `keyword` = 元素可见文字（包含匹配）；`role` 可选过滤角色".to_owned(),
                )
            })?;
        let role = request
            .role
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut hits = matching_hits(keyword, role)?;
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        if hits.is_empty() {
            return Err(AppError::Storage(format!(
                "[element_not_found] 快照里没有 name 含「{keyword}」{}的元素 —— 没跑过 ui_tree 就先跑，元素还没出现就配 on_error 重试",
                role.map_or_else(String::new, |r| format!("、role={r}"))
            )));
        }
        let matches: Vec<Value> = hits
            .iter()
            .map(|(id, el)| {
                json!({
                    "element_id": id, "role": el.role, "name": el.name,
                    "enabled": el.enabled, "offscreen": el.offscreen,
                    "center": el.center(),
                })
            })
            .collect();
        // 🔴 顶层也带一个 `element_id` = 首个命中：脚本引擎的变量替换**不支持
        //    数组下标**（`get_nested` 只拆 `.prop`，`$btn.matches[0].element_id`
        //    恒为 Null → 上一行点击拿到空 id）。「找到就用第一个」是调用方的
        //    默认意图，多命中时仍看 `matches` 全量自己挑。
        let first_id = hits.first().map_or(Value::Null, |(id, _)| Value::from(id.clone()));
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "count": matches.len(),
                "element_id": first_id,
                "matches": matches,
            })),
            error: None,
        })
    }

    pub(super) fn handle_element_click(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let element_id = request
            .element_id
            .as_deref()
            .ok_or_else(|| AppError::Storage("element_click 缺少 element_id".to_owned()))?;
        // 通道 1：cdp: 前缀 → WebView2 DOM 元素，走 CDP DOM 点击
        if let Some(resp) = Self::element_click_cdp(request, element_id)? {
            return Ok(resp);
        }
        let element = super::super::uia::find_element_by_id(element_id)?;
        if !element.enabled {
            return Err(AppError::Storage(format!(
                "元素 {element_id}（{}）不可用",
                element.role
            )));
        }
        if element.offscreen {
            return Err(AppError::Storage(format!(
                "元素 {element_id}（{}）在屏幕外",
                element.role
            )));
        }
        let (cx, cy) = element.center();
        let button = match request.button.as_deref() {
            Some("right") => super::super::input_control::MouseButton::Right,
            Some("middle") => super::super::input_control::MouseButton::Middle,
            _ => super::super::input_control::MouseButton::Left,
        };

        // 通道 2（+3）：UIA 直调 —— 不移动光标、不需要前台焦点。
        if let Some(resp) = Self::element_click_uia(element_id, &element, cx, cy)? {
            return Ok(resp);
        }

        Self::element_click_dispatch(element_id, &element, cx, cy, button, request.double)
    }

    /// `handle_element_click` 的通道 1（cdp: 前缀）：命中则返回响应，否则 `None`。
    fn element_click_cdp(
        request: &DesktopRequest,
        element_id: &str,
    ) -> AppResult<Option<DesktopResponse>> {
        let Some(index_str) = element_id.strip_prefix("cdp:") else {
            return Ok(None);
        };
        let index: usize = index_str
            .parse()
            .map_err(|_| AppError::Storage(format!("无效的 cdp 元素 ID: {element_id}")))?;
        let config = super::super::script_engine::DesktopAutomationConfig::from_system_config();
        let clicked = super::super::cdp_dom::dom_click(request.cdp_port.unwrap_or(config.cdp_port), index)?;
        Ok(Some(DesktopResponse {
            success: clicked,
            data: Some(serde_json::json!({
                "element_id": element_id,
                "channel": "cdp",
                "clicked": clicked,
            })),
            error: if clicked {
                None
            } else {
                Some(format!(
                    "CDP 元素 {element_id} 不存在或不可点击，请重新 ui_tree"
                ))
            },
        }))
    }

    /// `handle_element_click` 的通道 2（UIA 直调）：命中则返回响应，否则 `None`。
    fn element_click_uia(
        element_id: &str,
        element: &super::super::uia::UiElement,
        cx: i32,
        cy: i32,
    ) -> AppResult<Option<DesktopResponse>> {
        match super::super::uia::invoke_element(element_id) {
            Ok(()) => Ok(Some(DesktopResponse {
                success: true,
                data: Some(serde_json::json!({
                    "element_id": element_id,
                    "role": element.role,
                    "name": element.name,
                    "channel": "uia_invoke",
                    "clicked_at": {"x": cx, "y": cy},
                })),
                error: None,
            })),
            // 控件压根没有直调通道 → 按桌面选 4 或 5；别的错误原样上报，不吞。
            Err(e) if super::super::uia::is_missing_pattern(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `handle_element_click` 的通道 4/5：按目标桌面二选一。
    fn element_click_dispatch(
        element_id: &str,
        element: &super::super::uia::UiElement,
        cx: i32,
        cy: i32,
        button: super::super::input_control::MouseButton,
        double: bool,
    ) -> AppResult<DesktopResponse> {
        // 通道 4：隐藏桌面上唯一可用的点击通道
        if Self::target_window_is_isolated() {
            let hwnd = super::super::uia::snapshot_hwnd()?;
            super::super::direct_message::post_mouse_click(hwnd, cx, cy, button, double)?;
            return Ok(DesktopResponse {
                success: true,
                data: Some(serde_json::json!({
                    "element_id": element_id,
                    "role": element.role,
                    "name": element.name,
                    "channel": "post_message",
                    "clicked_at": {"x": cx, "y": cy},
                })),
                error: None,
            });
        }

        // 通道 5：用户桌面，保持既有行为（全局注入）
        super::super::input_control::mouse_click(cx, cy, button, double)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "element_id": element_id,
                "role": element.role,
                "name": element.name,
                "channel": "send_input",
                "clicked_at": {"x": cx, "y": cy},
            })),
            error: None,
        })
    }

    pub(super) fn handle_element_set_value(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let element_id = request
            .element_id
            .as_deref()
            .ok_or_else(|| AppError::Storage("element_set_value 缺少 element_id".to_owned()))?;
        let text = request
            .text
            .as_deref()
            .ok_or_else(|| AppError::Storage("element_set_value 缺少 text".to_owned()))?;
        // cdp: 前缀 → WebView2 DOM 元素，走 CDP DOM 赋值（触发 input/change）
        if let Some(resp) = Self::element_set_value_cdp(request, element_id, text)? {
            return Ok(resp);
        }
        let element = super::super::uia::find_element_by_id(element_id)?;

        // 通道 3：UIA ValuePattern 直调写值 —— 不碰光标键盘，隐藏桌面上也成立。
        if let Some(resp) = Self::element_set_value_uia(element_id, text, &element)? {
            return Ok(resp);
        }

        Self::element_set_value_fallback(element_id, text, &element)
    }

    /// `handle_element_set_value` 的 cdp: 分支：命中则返回响应，否则 `None`。
    fn element_set_value_cdp(
        request: &DesktopRequest,
        element_id: &str,
        text: &str,
    ) -> AppResult<Option<DesktopResponse>> {
        let Some(index_str) = element_id.strip_prefix("cdp:") else {
            return Ok(None);
        };
        let index: usize = index_str
            .parse()
            .map_err(|_| AppError::Storage(format!("无效的 cdp 元素 ID: {element_id}")))?;
        let config = super::super::script_engine::DesktopAutomationConfig::from_system_config();
        let ok = super::super::cdp_dom::dom_set_value(request.cdp_port.unwrap_or(config.cdp_port), index, text)?;
        Ok(Some(DesktopResponse {
            success: ok,
            data: Some(serde_json::json!({
                "element_id": element_id,
                "channel": "cdp",
                "set_value": text,
                "applied": ok,
            })),
            error: if ok {
                None
            } else {
                Some(format!(
                    "CDP 元素 {element_id} 不存在或不可写，请重新 ui_tree"
                ))
            },
        }))
    }

    /// `handle_element_set_value` 的通道 3（UIA ValuePattern）：命中则返回响应，否则 `None`。
    fn element_set_value_uia(
        element_id: &str,
        text: &str,
        element: &super::super::uia::UiElement,
    ) -> AppResult<Option<DesktopResponse>> {
        match super::super::uia::set_value_element(element_id, text) {
            Ok(()) => Ok(Some(DesktopResponse {
                success: true,
                data: Some(serde_json::json!({
                    "element_id": element_id,
                    "role": element.role,
                    "set_value": text,
                    "channel": "uia_value",
                })),
                error: None,
            })),
            // 控件不支持 ValuePattern（自绘 / 只读）→ 落到兜底；其它错误原样上报。
            Err(e) if super::super::uia::is_missing_pattern(&e) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `handle_element_set_value` 的全局注入兜底路径。
    fn element_set_value_fallback(
        element_id: &str,
        text: &str,
        element: &super::super::uia::UiElement,
    ) -> AppResult<DesktopResponse> {
        // 兜底：点击元素中心聚焦 → 全选 → 输入。
        // ⚠️ 这条路径全是全局注入，目标在隐藏桌面上时会被输入闸拒掉
        // （`[isolation_violation]`），这是有意的 —— 与其偷偷打到用户桌面上，不如报错。
        let (cx, cy) = element.center();
        super::super::input_control::mouse_click(cx, cy, super::super::input_control::MouseButton::Left, false)?;
        // Ctrl+A 全选清空旧内容，再输入新文本
        let _ = super::super::input_control::press_key("a", &["ctrl".to_owned()]);
        super::super::input_control::type_text(text)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::json!({
                "element_id": element_id,
                "role": element.role,
                "set_value": text,
                "channel": "send_input",
            })),
            error: None,
        })
    }

    // ─── A-63 桌面断言 ─────────────────────────────────────────

    pub(super) fn handle_assert(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let assert_by = match request.assert_by.as_deref() {
            Some("text") => super::super::assert::DesktopAssertKind::Text,
            Some("no_text") => super::super::assert::DesktopAssertKind::NoText,
            Some("window") => super::super::assert::DesktopAssertKind::Window,
            Some("window_active") => super::super::assert::DesktopAssertKind::WindowActive,
            Some("element") => super::super::assert::DesktopAssertKind::Element,
            other => {
                return Err(AppError::Storage(format!(
                    "assert 未知 assert_by: {}（text/no_text/window/window_active/element）",
                    other.unwrap_or("")
                )));
            }
        };
        let req = super::super::assert::DesktopAssertRequest {
            assert_by,
            target: request.target.clone().or_else(|| request.text.clone()),
            hwnd: request.hwnd,
            window: request.window.clone().or_else(|| request.keyword.clone()),
            name: request.name.clone(),
            role: request.role.clone(),
            duration: request.duration,
            retry_interval: request.retry_interval,
        };
        let result = super::super::assert::run_desktop_assert(&req)?;
        Ok(DesktopResponse {
            success: result.passed,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: if result.passed {
                None
            } else {
                Some(format!(
                    "断言未通过: {}",
                    result.actual.clone().unwrap_or_default()
                ))
            },
        })
    }

    // ─── A-63 录制回放 ─────────────────────────────────────────

    pub(super) fn handle_replay_resolve(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let plan_path = request
            .plan_path
            .as_deref()
            .ok_or_else(|| AppError::Storage("replay_resolve 缺少 plan_path".to_owned()))?;
        let step = request
            .step
            .ok_or_else(|| AppError::Storage("replay_resolve 缺少 step".to_owned()))?;
        let input_values = request
            .input_values
            .clone()
            .map(serde_json::from_value::<std::collections::HashMap<String, String>>)
            .transpose()
            .map_err(|e| AppError::Storage(format!("input_values 解析失败: {e}")))?
            .unwrap_or_default();
        let result = super::super::replay::resolve_replay_step(plan_path, step, &input_values)?;
        Ok(DesktopResponse {
            success: true,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: None,
        })
    }

    pub(super) fn handle_replay_verify(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let plan_path = request
            .plan_path
            .as_deref()
            .ok_or_else(|| AppError::Storage("replay_verify 缺少 plan_path".to_owned()))?;
        let step = request
            .step
            .ok_or_else(|| AppError::Storage("replay_verify 缺少 step".to_owned()))?;
        let result =
            super::super::replay::verify_replay(plan_path, step, request.duration.unwrap_or(5_000))?;
        Ok(DesktopResponse {
            success: result.passed,
            data: Some(serde_json::to_value(&result).unwrap_or_default()),
            error: if result.passed {
                None
            } else {
                Some(format!(
                    "回放验证未通过: {}/{} 断言失败",
                    result.failed_count, result.total
                ))
            },
        })
    }

    pub(super) fn handle_run_script(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        let steps = request
            .steps
            .as_ref()
            .ok_or_else(|| AppError::Storage("缺少 steps 参数".to_owned()))?;
        // 逐步骤盖 `project_root`（脚本引擎不继承外层参数；宿主那边的resident注入只覆盖内联steps，
        // 而 `desktop.use{action:"run_script"}` 也可以自己带 steps —— 这里是它们的共同兜底）
        let steps = super::helpers::with_project_root(steps, request.project_root.as_deref());

        // 走统一脚本引擎（R3），安全上限从 config/system.json 读取
        let config = super::super::script_engine::DesktopAutomationConfig::from_system_config();
        let result = super::super::script_engine::execute_script(&steps, &config.script)?;

        // A-63：脚本级错误（stop 中止/超时/迭代超限）时 success=false，
        // data 仍返回已执行的部分结果 + error 汇总，LLM 可见全部信息。
        let error = result.error.clone();
        Ok(DesktopResponse {
            success: error.is_none(),
            data: Some(serde_json::json!({
                "steps_executed": result.steps_executed,
                "results": result.results,
                "variables": result.variables,
                "error": error,
            })),
            error,
        })
    }

}

/// `handle_element_find` 的取数段：在最近一次 `ui_tree` 快照里挑命中元素。
///
/// 拆出来只为守住 50 行函数红线 —— 判定口径（`name` 包含匹配 + 可选 role）
/// 一个字没动。返回**克隆**而不是借用：快照 HashMap 是局部量，借它出不了本函数。
fn matching_hits(
    keyword: &str,
    role: Option<&str>,
) -> AppResult<Vec<(String, super::super::uia::UiElement)>> {
    let elements = super::super::uia::snapshot_for_assert()?;
    Ok(elements
        .iter()
        .filter(|(_, el)| el.name.contains(keyword))
        .filter(|(_, el)| role.is_none_or(|r| el.role.eq_ignore_ascii_case(r)))
        .map(|(id, el)| (id.clone(), el.clone()))
        .collect())
}
