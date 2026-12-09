//! A-34 输入控制模块：使用 enigo crate 实现鼠标/键盘输入模拟。
//!
//! ## 🔴 无感隔离闸（每次注入前必过）
//!
//! 本模块的 7 个 `pub fn` 是**全部**输入出口，所以隔离闸只需要开在这 7 个边界上，
//! 调用点零改动 —— 这是"隔离等级能自由切换"的前提（方案 §6.2）。签名因此**冻结**，
//! 守卫 `input_exports_signature_stable` 会盯着。
//!
//! 判据（哪个出口用哪条）：
//!
//! | 出口 | 判据 | 为什么 |
//! |---|---|---|
//! | `move_mouse` / `mouse_click` / `mouse_drag` | 目标**坐标**是否落在隐藏桌面窗口内 | 鼠标注入按绝对坐标工作 |
//! | `mouse_scroll` | **光标当前位置**是否落在隐藏桌面窗口内 | 它没有坐标入参，滚的是光标底下那个窗口 |
//! | `type_text` / `press_key` | **当前前台窗口**是否属于隐藏桌面 | 按键投递给前台窗口 |
//! | `parse_shortcut` | 无（纯字符串解析，不产生任何副作用） | 这里写明是为了让守卫的 7 项清单保持诚实 |
//!
//! 原则：**宁可失败，不可误伤**。但"没有活的隐藏桌面"时判据一律放行 ——
//! 没人用隔离功能时，行为必须与改造前逐字一致。

use crate::common::{AppError, AppResult};
use enigo::{Keyboard, Mouse};

/// 每字投递间隔（毫秒）的环境变量名。
const TYPE_DELAY_ENV: &str = "MEMOC_CU_TYPE_DELAY_MS";
/// 每字投递间隔缺省值（毫秒）。
///
/// 🔴 为什么不能更小：实测间隔太密时，TSF/IME 类控件（记事本）会**丢掉尾巴上的
///    1~4 个字符**（前缀一字不差 ⇒ 看着像"随机"，实际是尾部被吞）。
///    扫间隔实测的临界点在 12→20ms 之间：12ms 必丢，20ms 起全对 ⇒ 缺省取 25ms（留一档余量）。
///    判据见 `test/scripts/verify_computeruse_type_reliable.py`（两种输入形态都要过）。
const TYPE_DELAY_DEFAULT_MS: u64 = 25;
/// 每字间隔的**实测安全下限**（毫秒）：低于它已知会丢字，守卫单测盯着不许调小。
const TYPE_DELAY_FLOOR_MS: u64 = 20;

/// 输入路由判定。
///
/// 存在的意义是把"该不该注入"变成一个**显式枚举**，而不是散在各 handler 里的
/// `if`。新增出口时枚举会强迫作者回答这个问题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputRouting {
    /// 目标在用户桌面上，允许注入式输入
    Inject,
    /// 目标不在用户桌面上 → 禁止注入（原因用于留痕）
    Forbidden { reason: String },
    /// 目标属于受保护进程（宿主自身及其子进程）→ 禁止注入
    Protected { reason: String },
}

impl InputRouting {
    /// 拿判定结果去挡：`Forbidden` / `Protected` 转成带稳定标记的 `Err`。
    pub fn enforce(&self) -> AppResult<()> {
        match self {
            Self::Inject => Ok(()),
            Self::Forbidden { reason } => Err(isolation_violation(reason)),
            Self::Protected { reason } => Err(protected_violation(reason)),
        }
    }

    /// 是否允许注入。
    pub fn is_inject(&self) -> bool {
        matches!(self, Self::Inject)
    }
}

/// 构造 `[isolation_violation]` 错误。
///
/// ⚠️ 失败信息必须**带下一步真能执行的动作**（仓库既有约定）：这里给的两条
/// （`cdp:` 元素 / UIA 直调）都是模型拿到这条错误后立刻可用的路径，且都不动光标。
fn isolation_violation(reason: &str) -> AppError {
    AppError::Storage(format!(
        "{} {reason}。隐藏桌面上注入式输入结构性失效（非输入桌面的输入队列收不到），\
         请改用不碰真实光标/键盘的通道：① WebView2 页面元素用 ui_tree 返回的 `cdp:<n>` 元素；\
         ② 原生控件用 ui_tree + element_click / element_set_value（走 UIA 直调）。",
        super::hidden_desktop::ISOLATION_VIOLATION_MARKER
    ))
}

/// 构造 `[protected_process]` 错误（自身防护闸）。
///
/// 与隔离闸**分开成两种失败**：前者是"这条路技术上走不通"，后者是"这条路被禁止"——
/// 模型据此换方法而不是原样重试。
fn protected_violation(reason: &str) -> AppError {
    AppError::Storage(format!(
        "{} {reason}。宿主把自己（及其子进程）的 pid 名单传给了 computeruse，\
         这些进程一律不许被操控 —— 动它们等于把宿主界面打死。请换一个目标窗口。",
        super::parent_guard::PROTECTED_MARKER
    ))
}

/// 按坐标判定（鼠标三件套用）。
///
/// ⚠️ 顺序有讲究：**隔离闸在前，自身防护在后**。隔离生效时目标窗口在隐藏桌面上，
/// 而 `WindowFromPoint` 按**调用线程所在桌面**解析 —— 同一坐标在用户桌面上可能正落着
/// 宿主自己的窗口，于是会误报"落在受保护进程上"。隔离的判据更准，先用它短路。
fn route_by_point(x: i32, y: i32) -> InputRouting {
    if super::hidden_desktop::point_hits_isolated_window(x, y) {
        return InputRouting::Forbidden {
            reason: format!("坐标 ({x},{y}) 落在隐藏桌面的窗口内"),
        };
    }
    if super::self_guard::is_denied_point(x, y) {
        return InputRouting::Protected {
            reason: format!("坐标 ({x},{y}) 落在受保护进程的窗口上"),
        };
    }
    InputRouting::Inject
}

/// 按坐标判定，两个点都要过（拖拽用）。
fn route_by_two_points(from: (i32, i32), to: (i32, i32)) -> InputRouting {
    let a = route_by_point(from.0, from.1);
    if !a.is_inject() {
        return a;
    }
    route_by_point(to.0, to.1)
}

/// 按当前光标判定（滚动用）。
fn route_by_cursor() -> InputRouting {
    let (x, y) = super::hidden_desktop::cursor_pos();
    route_by_point(x, y)
}

/// 按当前前台窗口判定（键盘用）。
///
/// 顺序同 [`route_by_point`]：隔离闸在前（隔离时前台判定更准），自身防护在后。
fn route_by_foreground() -> InputRouting {
    if super::hidden_desktop::foreground_is_isolated() {
        return InputRouting::Forbidden {
            reason: "当前前台窗口属于隐藏桌面".to_owned(),
        };
    }
    if super::self_guard::is_denied_foreground() {
        return InputRouting::Protected {
            reason: "当前前台窗口属于受保护进程".to_owned(),
        };
    }
    InputRouting::Inject
}

/// 鼠标按钮类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// 滚动方向
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

/// 移动鼠标到指定位置
pub fn move_mouse(x: i32, y: i32) -> AppResult<()> {
    route_by_point(x, y).enforce()?;
    let mut enigo = create_enigo()?;
    enigo
        .move_mouse(x, y, enigo::Coordinate::Abs)
        .map_err(|e| AppError::Storage(format!("移动鼠标失败: {e}")))?;
    Ok(())
}

/// 鼠标点击
pub fn mouse_click(x: i32, y: i32, button: MouseButton, double: bool) -> AppResult<()> {
    route_by_point(x, y).enforce()?;
    let mut enigo = create_enigo()?;

    // 先移动鼠标到目标位置
    enigo
        .move_mouse(x, y, enigo::Coordinate::Abs)
        .map_err(|e| AppError::Storage(format!("移动鼠标失败: {e}")))?;

    // 转换按钮类型
    let btn = match button {
        MouseButton::Left => enigo::Button::Left,
        MouseButton::Right => enigo::Button::Right,
        MouseButton::Middle => enigo::Button::Middle,
    };

    // 执行点击
    if double {
        enigo
            .button(btn, enigo::Direction::Click)
            .map_err(|e| AppError::Storage(format!("点击失败: {e}")))?;
        // 短暂延迟后再次点击
        std::thread::sleep(std::time::Duration::from_millis(50));
        enigo
            .button(btn, enigo::Direction::Click)
            .map_err(|e| AppError::Storage(format!("双击失败: {e}")))?;
    } else {
        enigo
            .button(btn, enigo::Direction::Click)
            .map_err(|e| AppError::Storage(format!("点击失败: {e}")))?;
    }

    Ok(())
}

/// 鼠标拖拽
pub fn mouse_drag(from_x: i32, from_y: i32, to_x: i32, to_y: i32) -> AppResult<()> {
    route_by_two_points((from_x, from_y), (to_x, to_y)).enforce()?;
    let mut enigo = create_enigo()?;

    // 移动到起始位置
    enigo
        .move_mouse(from_x, from_y, enigo::Coordinate::Abs)
        .map_err(|e| AppError::Storage(format!("移动鼠标失败: {e}")))?;

    // 按下左键
    enigo
        .button(enigo::Button::Left, enigo::Direction::Press)
        .map_err(|e| AppError::Storage(format!("按下鼠标失败: {e}")))?;

    // 移动到目标位置
    enigo
        .move_mouse(to_x, to_y, enigo::Coordinate::Abs)
        .map_err(|e| AppError::Storage(format!("拖拽移动失败: {e}")))?;

    // 释放左键
    enigo
        .button(enigo::Button::Left, enigo::Direction::Release)
        .map_err(|e| AppError::Storage(format!("释放鼠标失败: {e}")))?;

    Ok(())
}

/// 鼠标滚轮
pub fn mouse_scroll(direction: ScrollDirection, amount: i32) -> AppResult<()> {
    route_by_cursor().enforce()?;
    let mut enigo = create_enigo()?;

    match direction {
        ScrollDirection::Up => {
            enigo
                .scroll(amount, enigo::Axis::Vertical)
                .map_err(|e| AppError::Storage(format!("滚动失败: {e}")))?;
        }
        ScrollDirection::Down => {
            enigo
                .scroll(-amount, enigo::Axis::Vertical)
                .map_err(|e| AppError::Storage(format!("滚动失败: {e}")))?;
        }
        ScrollDirection::Left => {
            enigo
                .scroll(-amount, enigo::Axis::Horizontal)
                .map_err(|e| AppError::Storage(format!("滚动失败: {e}")))?;
        }
        ScrollDirection::Right => {
            enigo
                .scroll(amount, enigo::Axis::Horizontal)
                .map_err(|e| AppError::Storage(format!("滚动失败: {e}")))?;
        }
    }

    Ok(())
}

/// 输入文字（逐字符投递）。
///
/// 🔴 为什么不整串一次投：enigo 的 `text()` 把整串拼成一个大 INPUT 数组一次
///    `SendInput`，目标程序（记事本这类 TSF/IME 控件）会吞字符甚至重排顺序
///    （实测 `MEMOC-NOTEPAD-5521` 落地成 `MEMOCN-OTEPAD-5521`，少一个 `-`）。
pub fn type_text(text: &str) -> AppResult<()> {
    route_by_foreground().enforce()?;
    let mut enigo = create_enigo()?;
    let delay = type_delay_ms();

    for ch in text.chars() {
        enigo
            .text(&ch.to_string())
            .map_err(|e| AppError::Storage(format!("输入文字失败: {e}")))?;
        if delay > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay));
        }
    }

    Ok(())
}

/// 每字投递间隔（毫秒）：环境变量优先，缺省 12。
fn type_delay_ms() -> u64 {
    parse_type_delay(std::env::var(TYPE_DELAY_ENV).ok().as_deref())
}

/// 解析每字间隔（毫秒）：`raw` 是环境变量原值。
fn parse_type_delay(raw: Option<&str>) -> u64 {
    match raw.and_then(|value| value.trim().parse::<u64>().ok()) {
        Some(value) => value,
        None => {
            // 缺省值不许低于实测安全下限（环境变量那条路是刻意的越权通道，不拦）。
            debug_assert!(
                TYPE_DELAY_DEFAULT_MS >= TYPE_DELAY_FLOOR_MS,
                "每字间隔缺省 {TYPE_DELAY_DEFAULT_MS}ms 低于实测安全下限 {TYPE_DELAY_FLOOR_MS}ms —— 会丢字"
            );
            TYPE_DELAY_DEFAULT_MS
        }
    }
}

/// 按键（支持组合键）
pub fn press_key(key: &str, modifiers: &[String]) -> AppResult<()> {
    route_by_foreground().enforce()?;
    let mut enigo = create_enigo()?;

    // 先按下修饰键
    for modifier in modifiers {
        let mod_key = parse_modifier_key(modifier)?;
        enigo
            .key(mod_key, enigo::Direction::Press)
            .map_err(|e| AppError::Storage(format!("按下修饰键失败: {e}")))?;
    }

    // 按下主键
    let main_key = parse_key(key)?;
    enigo
        .key(main_key, enigo::Direction::Click)
        .map_err(|e| AppError::Storage(format!("按键失败: {e}")))?;

    // 释放修饰键（逆序）
    for modifier in modifiers.iter().rev() {
        let mod_key = parse_modifier_key(modifier)?;
        enigo
            .key(mod_key, enigo::Direction::Release)
            .map_err(|e| AppError::Storage(format!("释放修饰键失败: {e}")))?;
    }

    Ok(())
}

/// 创建 enigo 实例
fn create_enigo() -> AppResult<enigo::Enigo> {
    enigo::Enigo::new(&enigo::Settings::default())
        .map_err(|e| AppError::Storage(format!("创建输入控制器失败: {e}")))
}

/// 解析按键名称
fn parse_key(key: &str) -> AppResult<enigo::Key> {
    match key.to_lowercase().as_str() {
        "enter" | "return" => Ok(enigo::Key::Return),
        "tab" => Ok(enigo::Key::Tab),
        "space" => Ok(enigo::Key::Space),
        "backspace" => Ok(enigo::Key::Backspace),
        "delete" | "del" => Ok(enigo::Key::Delete),
        "escape" | "esc" => Ok(enigo::Key::Escape),
        "up" => Ok(enigo::Key::UpArrow),
        "down" => Ok(enigo::Key::DownArrow),
        "left" => Ok(enigo::Key::LeftArrow),
        "right" => Ok(enigo::Key::RightArrow),
        "home" => Ok(enigo::Key::Home),
        "end" => Ok(enigo::Key::End),
        "pageup" => Ok(enigo::Key::PageUp),
        "pagedown" => Ok(enigo::Key::PageDown),
        "f1" => Ok(enigo::Key::F1),
        "f2" => Ok(enigo::Key::F2),
        "f3" => Ok(enigo::Key::F3),
        "f4" => Ok(enigo::Key::F4),
        "f5" => Ok(enigo::Key::F5),
        "f6" => Ok(enigo::Key::F6),
        "f7" => Ok(enigo::Key::F7),
        "f8" => Ok(enigo::Key::F8),
        "f9" => Ok(enigo::Key::F9),
        "f10" => Ok(enigo::Key::F10),
        "f11" => Ok(enigo::Key::F11),
        "f12" => Ok(enigo::Key::F12),
        // 单字符按键
        _ if key.len() == 1 => {
            let ch = key.chars().next().unwrap();
            Ok(enigo::Key::Unicode(ch))
        }
        _ => Err(AppError::Storage(format!("不支持的按键: {key}"))),
    }
}

/// 解析修饰键
fn parse_modifier_key(key: &str) -> AppResult<enigo::Key> {
    match key.to_lowercase().as_str() {
        "ctrl" | "control" => Ok(enigo::Key::Control),
        "alt" => Ok(enigo::Key::Alt),
        "shift" => Ok(enigo::Key::Shift),
        "meta" | "win" | "super" => Ok(enigo::Key::Meta),
        _ => Err(AppError::Storage(format!("不支持的修饰键: {key}"))),
    }
}

/// 解析快捷键字符串（如 "ctrl+c"）
///
/// ⚠️ 这是 7 个出口里**唯一不注入**的一个：纯字符串解析、无副作用，所以不过隔离闸。
/// 把它写在这里是为了让"7 个出口"的清单保持诚实 —— 守卫 `input_exports_signature_stable`
/// 逐个比对签名，多一个少一个都会红。
pub fn parse_shortcut(shortcut: &str) -> AppResult<(String, Vec<String>)> {
    let parts: Vec<&str> = shortcut.split('+').collect();
    if parts.is_empty() {
        return Err(AppError::Storage("快捷键格式错误".to_owned()));
    }

    let key = parts.last().unwrap().to_string();
    // r35: Vec 元素切片，非字符串字节索引
    let modifiers: Vec<String> = parts[..parts.len() - 1]
        .iter()
        .map(|s| s.to_string())
        .collect();

    Ok((key, modifiers))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 🔴 出口签名冻结守卫。
    ///
    /// 7 个 `pub fn` 是**全部**输入出口，隔离闸只开在这一层。谁顺手改了签名（哪怕只是
    /// 把 `&[String]` 换成 `Vec<String>`），调用点就会静默失配或者绕开闸 —— 而
    /// `cargo build` 不一定报错（同名不同签名的重载不存在，但改了参数顺序会编译错在
    /// 调用点，容易被人"顺手修一下调用点"而非回头补闸）。
    ///
    /// 顺带卡住"出口数量"：**新增出口必须同时想清楚它过哪条判据**，数量对不上就是漏了。
    #[test]
    fn input_exports_signature_stable() {
        let src = include_str!("input_control.rs");
        let expected = [
            "pub fn move_mouse(x: i32, y: i32) -> AppResult<()>",
            "pub fn mouse_click(x: i32, y: i32, button: MouseButton, double: bool) -> AppResult<()>",
            "pub fn mouse_drag(from_x: i32, from_y: i32, to_x: i32, to_y: i32) -> AppResult<()>",
            "pub fn mouse_scroll(direction: ScrollDirection, amount: i32) -> AppResult<()>",
            "pub fn type_text(text: &str) -> AppResult<()>",
            "pub fn press_key(key: &str, modifiers: &[String]) -> AppResult<()>",
            "pub fn parse_shortcut(shortcut: &str) -> AppResult<(String, Vec<String>)>",
        ];
        for sig in expected {
            assert!(src.contains(sig), "输入出口签名变了，隔离闸可能被绕过：{sig}");
        }

        let top_level = src.matches("\npub fn ").count();
        assert_eq!(
            top_level,
            expected.len(),
            "input_control.rs 的顶层 pub fn 应恰好 {} 个（全部输入出口，隔离闸在此收口），\
             实际 {top_level} —— 多出来的出口会绕过隔离闸",
            expected.len()
        );
    }

    /// 每个"会注入"的出口都必须先过闸。
    #[test]
    fn every_injecting_export_passes_the_gate() {
        let src = include_str!("input_control.rs");

        // ⚠️ needle 必须拆开拼装：直接写字面量的话，本测试自己的源码就会命中自己，
        // 计数永远多 1（这个坑在本文件里踩过两次）。
        let tail = concat!("?", ";");
        let fg_gate = concat!("route_by_foreground().enforce()", "?;");

        // 闸调用点的四种形态都必须存在（少一种就是某个出口漏了闸）
        for g in [
            concat!("route_by_point(x, y).enforce()", "?;"),
            concat!("route_by_two_points((from_x, from_y), (to_x, to_y)).enforce()", "?;"),
            concat!("route_by_cursor().enforce()", "?;"),
            fg_gate,
        ] {
            assert!(src.contains(g), "隔离闸调用点丢失：{g}");
        }

        assert_eq!(
            src.matches(fg_gate).count(),
            2,
            "type_text 与 press_key 必须各有一道前台闸"
        );

        let any_gate = format!(".enforce(){tail}");
        assert_eq!(
            src.matches(&any_gate).count(),
            6,
            "6 个会注入的出口应各有一道闸（point×2 + two_points×1 + cursor×1 + foreground×2）"
        );
    }

    /// 没有活的隐藏桌面时，所有判据必须放行（向后兼容的硬要求）。
    #[test]
    fn routing_injects_when_no_desktop_exists() {
        assert!(route_by_point(100, 100).is_inject());
        assert!(route_by_two_points((1, 1), (2, 2)).is_inject());
        assert!(route_by_cursor().is_inject());
        assert!(route_by_foreground().is_inject());
        // 放行时 enforce 必须是 Ok
        assert!(route_by_point(100, 100).enforce().is_ok());
    }

    /// 被拒时的错误必须带稳定标记 + 可执行的下一步。
    #[test]
    fn forbidden_error_carries_marker_and_next_action() {
        let r = InputRouting::Forbidden {
            reason: "坐标 (1,2) 落在隐藏桌面的窗口内".to_owned(),
        };
        let msg = format!("{}", r.enforce().expect_err("应报错"));
        // ⚠️ 不能断言 starts_with：`AppError::Storage` 的 Display 是
        // `"storage error: {0}"`，标记前面必然多一段前缀。要的是"标记在、且是稳定可检索的"。
        assert!(
            msg.contains(super::super::hidden_desktop::ISOLATION_VIOLATION_MARKER),
            "错误里必须带稳定标记，实际: {msg}"
        );
        assert!(msg.contains("cdp:"), "必须指明可执行的下一条通道（cdp 元素）");
        assert!(
            msg.contains("element_click"),
            "必须指明可执行的下一条通道（UIA 直调）"
        );
    }

    #[test]
    fn test_parse_key() {
        assert!(parse_key("enter").is_ok());
        assert!(parse_key("tab").is_ok());
        assert!(parse_key("space").is_ok());
        assert!(parse_key("a").is_ok());
        assert!(parse_key("F1").is_ok());
        assert!(parse_key("unknown").is_err());
    }

    #[test]
    fn test_parse_modifier_key() {
        assert!(parse_modifier_key("ctrl").is_ok());
        assert!(parse_modifier_key("alt").is_ok());
        assert!(parse_modifier_key("shift").is_ok());
        assert!(parse_modifier_key("meta").is_ok());
        assert!(parse_modifier_key("unknown").is_err());
    }

    #[test]
    fn test_parse_shortcut() {
        let (key, modifiers) = parse_shortcut("ctrl+c").unwrap();
        assert_eq!(key, "c");
        assert_eq!(modifiers, vec!["ctrl"]);

        let (key, modifiers) = parse_shortcut("ctrl+shift+a").unwrap();
        assert_eq!(key, "a");
        assert_eq!(modifiers, vec!["ctrl", "shift"]);
    }

    /// 每字间隔是**参数**：环境变量能改，缺省 25ms，非法值回落缺省。
    #[test]
    fn type_delay_is_configurable() {
        assert_eq!(parse_type_delay(None), TYPE_DELAY_DEFAULT_MS);
        assert_eq!(parse_type_delay(Some("")), TYPE_DELAY_DEFAULT_MS);
        assert_eq!(parse_type_delay(Some("abc")), TYPE_DELAY_DEFAULT_MS);
        assert_eq!(parse_type_delay(Some(" 25 ")), 25);
        assert_eq!(parse_type_delay(Some("0")), 0);
    }

    /// 🔴 缺省间隔不许低于**实测安全下限**：12ms 实测必丢尾巴上的 1~4 个字符。
    /// （环境变量仍可显式调小——那是刻意的越权；缺省值本身不能烂。）
    #[test]
    fn type_delay_default_is_above_loss_threshold() {
        assert!(
            TYPE_DELAY_DEFAULT_MS >= TYPE_DELAY_FLOOR_MS,
            "每字间隔缺省 {TYPE_DELAY_DEFAULT_MS}ms 低于实测安全下限 {TYPE_DELAY_FLOOR_MS}ms —— 会丢字"
        );
    }

    /// 🔴 打字必须**逐字符**投递：整串一次 SendInput 会被目标程序吞字符/重排。
    #[test]
    fn type_text_sends_one_char_at_a_time() {
        let src = include_str!("input_control.rs");
        let body = src
            .split("pub fn type_text(text: &str) -> AppResult<()> {")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .unwrap_or_default();
        assert!(
            body.contains("for ch in text.chars()"),
            "type_text 必须逐字符投递，否则目标程序会吞字符"
        );
        assert!(
            !body.contains(".text(text)"),
            "type_text 不能整串一次投递"
        );
    }
}
