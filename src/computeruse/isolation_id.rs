//! 隔离 id：一个**进程级**字符串，派生出「隐藏桌面 tag」与「WebView2 profile 名」。
//!
//! ## 为什么需要它
//!
//! 隐藏桌面的 tag 现在写死 `MemoTest`（[`super::hidden_desktop::DEFAULT_DESKTOP_TAG`]），
//! WebView2 profile 名在宿主侧也是固定值（`webview_profile.rs:80` 的
//! `memochat-wv-isolated`，那条注释自己承认前提是"用例是串行的"）。
//!
//! 串行时两者都没问题；**一并行就是事故**：两个用例共用同一个 profile 目录 ⇒
//! 共用同一个 `msedgewebview2.exe` ⇒ 一边收尾强杀就连坐把另一边打死。
//! 这正是父进程保护闸要防的那类事故的**同源问题**（那边防的是打到宿主，
//! 这边防的是用例之间互殴）。
//!
//! ## 谁来设
//!
//! **只有 CLI 入口设**（`--id=<uuid>`；不给则用本进程 pid 派生，见
//! [`super::super::cli`]）。**不设就是没设**：常驻模式（宿主经 stdio 驱动，
//! 不带 `-script`）不调 [`configure`]，于是 [`desktop_tag`] 原样返回调用方给的默认值、
//! [`webview_profile`] 返回 `None` —— 既有行为逐字不变。
//!
//! ## 为什么缺省用 pid，不用随机 uuid
//!
//! 随机值会让桌面与 profile 目录**无主累积**：下一次运行再也认不出上一次那份，
//! 收尾时也说不清"这个目录该不该删"。pid 派生则进程一结束就失去意义，天然可回收。
//! 多进程并行时 pid 本来就不同 ⇒ "不同 CLI 进程不撞"这个目标自动达成。
//!
//! ## 与「会话」这个词的关系
//!
//! 这里刻意不叫 `session`：本仓 `process.rs` 的 `conversation_id`、Agent 的会话、
//! 隐藏桌面的会话是三件不同的东西（`doc/computeruse-two-modes-and-script-tool-2026-09-29.md`
//! §1 已把这条歧义钉死）。本模块只管**一个进程的隔离标识**。

use std::sync::{OnceLock, RwLock};

/// 派生的短串长度（uuid 取前 8 位足够区分，且桌面名有 24 字符上限，见
/// `hidden_desktop/desktop.rs::create`）。
const SHORT_LEN: usize = 8;

/// WebView2 profile 名前缀（宿主 `webview_profile.rs` 的 `FILE_PREFIX` 同源约定）。
const WEBVIEW_PROFILE_PREFIX: &str = "memochat-wv-";

/// 由 pid 派生 id 时的前缀，让人一眼看出"这不是一次显式命名的会话"。
const PID_ID_PREFIX: &str = "p";

/// 进程级槽位：id 与「桌面 tag 显式覆盖」。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Slot {
    /// 隔离 id 原文（未过滤）。
    id: Option<String>,
    /// `--desktop-tag=` 显式给的桌面 tag（优先于按 id 派生）。
    desktop_tag_override: Option<String>,
}

fn slot() -> &'static RwLock<Slot> {
    static SLOT: OnceLock<RwLock<Slot>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(Slot::default()))
}

/// 测试里共用的一把锁：本模块的槽位是**进程级**的，而 cargo 的测试是并行线程跑的 ——
/// 两个测试各改一次槽位就会互相把对方的断言打掉。凡是要动 [`configure`] / [`clear`]
/// 的测试都必须先拿这把锁（包括 `cli::run` 那边的测试）。
#[cfg(test)]
pub(crate) static SLOT_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// 设置本进程的隔离 id（CLI 启动时调一次）。
///
/// `desktop_tag` 为 `Some` 时**直接用它**当桌面 tag（`--desktop-tag=`），
/// 不再按 id 派生 —— 显式参数优先于派生规则。
pub fn configure(id: Option<String>, desktop_tag: Option<String>) {
    if let Ok(mut guard) = slot().write() {
        *guard = Slot {
            id: id.filter(|s| !s.trim().is_empty()),
            desktop_tag_override: desktop_tag.filter(|s| !s.trim().is_empty()),
        };
    }
}

/// 清空本进程的隔离 id（回到"没设过"的状态）。
pub fn clear() {
    if let Ok(mut guard) = slot().write() {
        *guard = Slot::default();
    }
}

/// 当前隔离 id 原文；未设置时为 `None`。
pub fn current() -> Option<String> {
    slot().read().ok().and_then(|g| g.id.clone())
}

/// 按 pid 派生一个 id（`--id` 缺省时的兜底）。
pub fn pid_id() -> String {
    format!("{PID_ID_PREFIX}{}", std::process::id())
}

/// 把任意标识串过滤成可安全进桌面名 / 目录名的短串。
///
/// 只留 `[A-Za-z0-9]`（连字符与下划线在这里**故意不留**：它要拼进
/// `{tag}-{short}` 与 `memochat-wv-{short}`，自己再带分隔符会让"从名字反推 id"
/// 变成有歧义的事，而 `desktop.rs` 的 `tag`/`name` 分离正是为了避开这种反推）。
/// 过滤后为空 ⇒ 返回空串，调用方据此退回"不派生"。
pub fn short(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(SHORT_LEN)
        .collect()
}

/// 本进程该用的隐藏桌面 tag。
///
/// - `--desktop-tag=` 给了 ⇒ 原样返回；
/// - 否则有隔离 id（且过滤后非空）⇒ `{default_tag}-{short}`；
/// - 否则 ⇒ 原样返回 `default_tag`（= 既有行为）。
pub fn desktop_tag(default_tag: &str) -> String {
    let Ok(guard) = slot().read() else {
        return default_tag.to_owned();
    };
    if let Some(tag) = guard.desktop_tag_override.as_ref() {
        return tag.clone();
    }
    match guard.id.as_deref().map(short) {
        Some(s) if !s.is_empty() => format!("{default_tag}-{s}"),
        _ => default_tag.to_owned(),
    }
}

/// 本进程该给被隔离程序注入的 WebView2 profile 名；未设置隔离 id 时为 `None`
/// （调用方此时**不要**注入任何 profile 变量，保持既有行为）。
pub fn webview_profile() -> Option<String> {
    let guard = slot().read().ok()?;
    let s = short(guard.id.as_deref()?);
    if s.is_empty() {
        return None;
    }
    Some(format!("{WEBVIEW_PROFILE_PREFIX}{s}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_keeps_only_ascii_alnum_and_caps_length() {
        assert_eq!(short("01a0d6ab-1111-2222"), "01a0d6ab");
        assert_eq!(short("abc"), "abc");
        // 连字符与下划线不进结果：避免 `{tag}-{short}` 出现两个分隔符
        assert_eq!(short("a_b-c"), "abc");
        // 非 ASCII 全部被滤掉；串里仅剩的 ASCII 数字会成为派生串（"对话-1" → "1"）
        assert_eq!(short("对话-1"), "1");
        assert_eq!(short("对话"), "");
        assert_eq!(short(""), "");
    }

    #[test]
    fn pid_id_is_prefixed_and_process_specific() {
        assert_eq!(pid_id(), format!("p{}", std::process::id()));
    }

    /// 动全局槽位的测试必须串行（见 [`SLOT_TEST_LOCK`]）。
    #[test]
    fn desktop_tag_and_profile_follow_the_slot() {
        let _guard = SLOT_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // 未设置：两个派生都不发生（既有行为）
        assert_eq!(desktop_tag("MemoTest"), "MemoTest");
        assert_eq!(webview_profile(), None);

        configure(Some("01a0d6ab-dead-beef".to_owned()), None);
        assert_eq!(desktop_tag("MemoTest"), "MemoTest-01a0d6ab");
        assert_eq!(webview_profile().as_deref(), Some("memochat-wv-01a0d6ab"));
        assert_eq!(current().as_deref(), Some("01a0d6ab-dead-beef"));

        // 显式 tag 优先于按 id 派生
        configure(Some("01a0d6ab".to_owned()), Some("MyOwnTag".to_owned()));
        assert_eq!(desktop_tag("MemoTest"), "MyOwnTag");
        assert_eq!(webview_profile().as_deref(), Some("memochat-wv-01a0d6ab"));

        // id 过滤后为空 ⇒ 退回默认 tag，且不派生 profile
        configure(Some("对话".to_owned()), None);
        assert_eq!(desktop_tag("MemoTest"), "MemoTest");
        assert_eq!(webview_profile(), None);

        clear();
        assert_eq!(desktop_tag("MemoTest"), "MemoTest");
    }
}
