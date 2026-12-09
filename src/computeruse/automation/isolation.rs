use super::*;
use crate::common::AppError;
use serde_json::json;
use serde_json::Value;
use std::sync::Arc;

impl DesktopAutomation {
    // ─── 无感隔离：隐藏桌面的生命周期（方案 §6.8）───────────────
    //
    // 为什么这些动作挂在 `builtin.desktop.use` 这个**已有**工具上、而不是另开一个
    // `builtin.desktop.isolation`：`allowedTools` 是唯一授权来源，新开一个工具意味着
    // 每个显式枚举工具的 Agent YAML 都要跟着改，否则隔离能力会**静默不可用**；
    // 而模型侧的可发现性靠 `action` 命名（`isolation_*`）与工具描述就能达到。
    // 这条取舍记在 `doc/invisible-test-isolation.md` §6.8。

    /// 解析 `isolation` 声明；**缺省是 `hidden_desktop`** —— 会调 `isolation_*` 就是想要隔离。
    pub(super) fn requested_isolation(request: &DesktopRequest) -> super::super::hidden_desktop::IsolationLevel {
        request
            .isolation
            .as_deref()
            .and_then(super::super::hidden_desktop::IsolationLevel::parse)
            .unwrap_or(super::super::hidden_desktop::IsolationLevel::HiddenDesktop)
    }

    /// 探测能力：建一张桌面 → 枚举 → 关掉，把证据带回去。
    ///
    /// 返回的 `success` 恒为 `true`：探测本身成功执行了。"环境是否支持"在 `supported` 里，
    /// 不要把它做成 `Err` —— 那样模型只知道"失败"，不知道"是不支持还是我参数写错了"。
    pub(super) fn handle_isolation_probe(_request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop::{self, HiddenDesktop, IsolationLevel};

        let env_level = IsolationLevel::from_env();
        let mut evidence = serde_json::Map::new();
        let mut supported = false;

        match HiddenDesktop::create("Probe") {
            Ok(d) => {
                supported = true;
                evidence.insert("desktop_full_name".to_owned(), json!(d.full_name()));
                evidence.insert(
                    "window_count_on_fresh_desktop".to_owned(),
                    json!(d.windows().map(|v| v.len()).unwrap_or(0)),
                );
                d.close();
            }
            Err(e) => {
                evidence.insert("error".to_owned(), json!(format!("{e}")));
            }
        }

        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "supported": supported,
                "platform": if cfg!(target_os = "windows") { "windows" } else { "other" },
                "level_from_env": env_level.as_str(),
                "isolation_in_effect": hidden_desktop::isolation_in_effect(),
                "running_desktops": hidden_desktop::all().len(),
                "evidence": evidence,
            })),
            error: None,
        })
    }

    /// 当前隔离状态：等级 + 活着的桌面 + 它们上面的窗口 + 用户桌面基线。
    pub(super) fn handle_isolation_status(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        let desktops: Vec<Value> = hidden_desktop::all()
            .iter()
            .map(|d| {
                let wins = d.windows().unwrap_or_default();
                json!({
                    "desktop": d.name(),
                    "full_name": d.full_name(),
                    "pids": d.pids(),
                    "window_count": wins.len(),
                    "visible_windows": wins.iter().filter(|w| w.visible).map(|w| json!({
                        "hwnd": w.hwnd,
                        "class_name": w.class_name,
                        "title": w.title,
                        "rect": {"x": w.x, "y": w.y, "width": w.width, "height": w.height},
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();

        let base = hidden_desktop::user_desktop_baseline();
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "level_from_env": hidden_desktop::IsolationLevel::from_env().as_str(),
                "level_this_call": Self::requested_isolation(request).as_str(),
                "isolation_in_effect": hidden_desktop::isolation_in_effect(),
                "count": desktops.len(),
                "desktops": desktops,
                "user_desktop": {
                    "foreground_hwnd": base.foreground_hwnd,
                    "cursor": {"x": base.cursor_x, "y": base.cursor_y},
                    "window_count": base.window_count,
                },
            })),
            error: None,
        })
    }

    /// 在隐藏桌面上启动一个程序。用户看不到窗口、抢不到前台、动不了光标。
    pub(super) fn handle_isolation_launch(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        let exe = Self::isolation_launch_exe(request)?;
        let exe_path = std::path::Path::new(exe);

        // 复用已有桌面（传 desktop）或按 tag 复用/新建一张。
        //
        // 🔴 这里刻意**不**每次新建：桌面句柄是按会话限量的资源，而"同一个用例
        // 反复启动被测程序"是常态。每次新建就等于要求模型每次都记得 `isolation_close`。
        let (desktop, reused) = Self::isolation_launch_desktop(request)?;

        let args: Vec<String> = request.args.clone().unwrap_or_default();
        let envs = Self::isolation_launch_envs(request);

        let pid = desktop.launch(exe_path, &args, &envs, None)?;

        let wait_ms = request
            .duration
            .unwrap_or(hidden_desktop::DEFAULT_WAIT_WINDOW_MS);
        // 按 pid 挑，避免复用桌面时把**上一个用例的窗口**当成刚启动的那个
        // （错认不会报错，后续 click / 截图会安静地打到错误的程序上）
        let win = desktop.wait_for_main_window_of(pid, wait_ms);

        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "desktop": desktop.name(),
                "desktop_full_name": desktop.full_name(),
                "desktop_reused": reused,
                "exe": exe,
                "args": args,
                "envs_applied": envs.len(),
                "pid": pid,
                "await_ms": wait_ms,
                "found_window": win.is_some(),
                "window_belongs_to_launched_pid": win.as_ref().map(|w| w.pid == pid),
                "hwnd": win.as_ref().map(|w| w.hwnd),
                "title": win.as_ref().map(|w| w.title.clone()),
                "class_name": win.as_ref().map(|w| w.class_name.clone()),
                "rect": win.as_ref().map(|w| json!({
                    "x": w.x, "y": w.y, "width": w.width, "height": w.height
                })),
                "protocol": "surface=Win32；控制走 ui_tree/element_click/element_set_value；\
                             取帧走 capture(hwnd)；WebView2 页面需在 envs 里带 --remote-debugging-port 后再用 cdp: 元素",
            })),
            error: None,
        })
    }

    /// `handle_isolation_launch` 的 exe 解析与存在性校验。
    fn isolation_launch_exe(request: &DesktopRequest) -> AppResult<&str> {
        let exe = request
            .exe
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Storage(
                    "isolation_launch 缺少 exe（被测程序的绝对路径）。\
                     例：{\"action\":\"isolation_launch\",\"exe\":\"C:\\\\Windows\\\\System32\\\\notepad.exe\"}"
                        .to_owned(),
                )
            })?;
        if !std::path::Path::new(exe).is_file() {
            return Err(AppError::Storage(format!(
                "[path_not_found] exe 不存在或不是文件：{exe}"
            )));
        }
        Ok(exe)
    }

    /// `handle_isolation_launch` 的桌面选择：复用已有桌面或按 tag 复用/新建一张。
    fn isolation_launch_desktop(
        request: &DesktopRequest,
    ) -> AppResult<(Arc<super::super::hidden_desktop::HiddenDesktop>, bool)> {
        use super::super::hidden_desktop;

        Ok(match request
            .desktop
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(name) => match hidden_desktop::get(name) {
                Some(d) => (d, true),
                None => {
                    return Err(AppError::Storage(format!(
                        "[isolation_unavailable] 隐藏桌面 {name} 不存在或已关闭。\
                         不带 desktop 参数调用即按 tag 复用/新建一张。"
                    )))
                }
            },
            None => {
                let tag = hidden_desktop::default_tag();
                let before = hidden_desktop::find_by_tag(&tag).is_some();
                let d = hidden_desktop::create_or_reuse(&tag)?;
                (d, before)
            }
        })
    }

    /// `handle_isolation_launch` 的环境块（首条为自动写入的隔离标记）。
    fn isolation_launch_envs(request: &DesktopRequest) -> Vec<(String, String)> {
        // `KEY=VALUE` 列表 → 环境块。格式不对的条目直接忽略（宁可少传，不要传坏）
        //
        // 🔴 首条是**自动写入**的隔离标记（见 [`ISOLATED_LAUNCH_ENV`]），
        // 调用方的条目排在它后面 ⇒ 同名可覆盖（`child_env_block` 按出现顺序 upsert）。
        // 之所以必须有它：隐藏桌面隔离不了「按 user data folder 单例」的浏览器进程，
        // 被测实例与用户实例会共享 `msedgewebview2.exe`，收尾强杀一颗连带一颗。
        let mut envs: Vec<(String, String)> = vec![(ISOLATED_LAUNCH_ENV.to_owned(), "1".to_owned())];
        // 第二条是**自动派生**的 WebView2 profile 名 —— 只在本进程设过隔离 id
        // （CLI 模式）时存在。排在这里而不是最后：`child_env_block` 按出现顺序
        // upsert（后面的覆盖前面的），所以调用方在 `envs` 里显式给的同名条目仍然赢。
        if let Some(profile) = super::super::isolation_id::webview_profile() {
            envs.push((WEBVIEW_PROFILE_ENV.to_owned(), profile));
        }
        envs.extend(super::helpers::parse_env_pairs(
            &request.envs.clone().unwrap_or_default(),
        ));
        envs
    }

    /// 列出所有活着的隐藏桌面（含窗口）。
    pub(super) fn handle_isolation_list(_request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        let desktops: Vec<Value> = hidden_desktop::all()
            .iter()
            .map(|d| {
                let wins = d.windows().unwrap_or_default();
                json!({
                    "desktop": d.name(),
                    "full_name": d.full_name(),
                    "pids": d.pids(),
                    "windows": wins.iter().map(|w| json!({
                        "hwnd": w.hwnd,
                        "class_name": w.class_name,
                        "title": w.title,
                        "visible": w.visible,
                        "rect": {"x": w.x, "y": w.y, "width": w.width, "height": w.height},
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        let count = desktops.len();
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({ "count": count, "desktops": desktops })),
            error: None,
        })
    }

    /// 关闭隐藏桌面：**先杀进程树、再关桌面**（顺序不可颠倒，见 `hidden_desktop` 模块头）。
    /// 不给 `desktop` 就是全关。
    pub(super) fn handle_isolation_close(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        let (closed, hit) = match request
            .desktop
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(name) => (vec![name.to_owned()], hidden_desktop::close_desktop(name)),
            None => {
                let names: Vec<String> =
                    hidden_desktop::all().iter().map(|d| d.name().to_owned()).collect();
                hidden_desktop::close_all();
                let hit = !names.is_empty();
                (names, hit)
            }
        };
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "closed": closed,
                "hit": hit,
                "still_running": hidden_desktop::all().len(),
            })),
            error: None,
        })
    }

    /// 起无感哨兵（`duration` = 采样间隔毫秒，默认 50）。
    ///
    /// 用途：把"这次测试用户没被影响"从**声称**变成**可验证**。
    /// 典型用法是 `isolation_launch` → `isolation_sentinel_start` → 做被测操作 →
    /// `isolation_sentinel_stop`，报告里 `clean: true` 才算无感成立。
    ///
    /// 🔴 哨兵跑在 **sidecar 自己的进程**里（见 `hidden_desktop::sentinel_start`）：
    /// 判据依赖进程内的隐藏桌面注册表，换一个进程就只能看到空注册表，
    /// 会静默退化成"永远无违规"——那比没有哨兵更坏。
    pub(super) fn handle_isolation_sentinel_start(request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        // 10ms 以下没有意义（还测不准），5s 以上就漏掉短促的抢焦点
        let interval = request.duration.unwrap_or(50).clamp(10, 5_000);
        let baseline = hidden_desktop::sentinel_start(interval).map_err(AppError::Storage)?;

        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "running": true,
                "interval_ms": interval,
                "baseline": {
                    "foreground_hwnd": baseline.foreground_hwnd,
                    "cursor": {"x": baseline.cursor_x, "y": baseline.cursor_y},
                    "window_count": baseline.window_count,
                },
                "protocol": "现在开始做被测操作；结束后调 isolation_sentinel_stop 取报告。\
                             报告里 clean=true 才算「用户无感」成立 —— 不要只看功能是否通过。",
            })),
            error: None,
        })
    }

    /// 停哨兵并返回报告。`clean: false` 表示这次测试**打扰到了用户**。
    ///
    /// 返回 `success: true` 是刻意的：动作成功执行了，结论在 `clean` 里。
    /// 把"有违规"做成 `Err` 会让模型只看到一句失败，反而丢掉 first_violations 里的定位信息。
    pub(super) fn handle_isolation_sentinel_stop(_request: &DesktopRequest) -> AppResult<DesktopResponse> {
        use super::super::hidden_desktop;

        let Some(report) = hidden_desktop::sentinel_stop() else {
            return Ok(DesktopResponse {
                success: true,
                data: Some(json!({
                    "clean": Value::Null,
                    "running": false,
                    "hint": "哨兵没在跑（从没 start 过，或已经 stop 过）。先调 isolation_sentinel_start。",
                })),
                error: None,
            });
        };

        let clean = report.is_clean();
        let violations = report.first_violations.clone();
        let advisories = report.first_advisories.clone();
        Ok(DesktopResponse {
            success: true,
            data: Some(json!({
                "clean": clean,
                "verdict": if clean {
                    "无违规：测试期间用户桌面零变化（前台窗口没被抢、没有窗口建到用户桌面上）"
                } else {
                    "有违规：这次测试打扰到了用户，见 first_violations —— \
                     先修掉它，再看功能用例本身是否通过"
                },
                // 待观察项**不算违规**：它们无法归因到我们（用户自己动鼠标也会产生），
                // 唯一的作用是排查时留个线索。不要把 `clean` 与 `advisories` 混着看。
                "note": "advisories 里的条目无法归因，不影响 clean 的判定",
                "violations": violations,
                "advisories": advisories,
                "report": serde_json::to_value(&report).unwrap_or(Value::Null),
            })),
            error: None,
        })
    }

}
