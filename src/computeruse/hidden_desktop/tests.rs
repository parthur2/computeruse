use super::*;

/// 🔴 红线守卫：本文件不得出现禁用 API。
///
/// 用 `include_str!` 扫描**自身源码**。禁止符号拆成两段拼装 —— 写字面量的话，
/// 守卫自己的源码就会命中自己，判据当场失效。
///
/// 为什么这五类必须死（方案 §3）：
/// - 屏幕级桌面切换会把用户整块屏幕切走 —— 与"无感"直接冲突，全仓唯一永久禁用项。
/// - 三个全局输入注入 API 会动用户的真实光标 / 键盘。隐藏桌面上它们本来就必然失败，
///   本文件若使用它们，只可能是"误把用户桌面当成了目标桌面"。
#[test]
fn no_forbidden_api_in_hidden_desktop() {
    let src = include_str!("../hidden_desktop.rs");

    let forbidden: [(&str, &str); 5] = [
        (concat!("Switch", "Desktop"), "屏幕级桌面切换"),
        (concat!("Send", "Input"), "键盘/鼠标全局注入"),
        (concat!("keybd", "_event"), "键盘全局注入"),
        (concat!("mouse", "_event"), "鼠标全局注入"),
        (concat!("SetCursor", "Pos"), "全局光标定位"),
    ];

    // 判据要能自证有效：把禁止符号自身拼出来，确认它确实是"能找到"的形式
    assert!(
        src.contains("no_forbidden_api_in_hidden_desktop"),
        "守卫读到的源码不含自身函数名，include_str! 可能读错了文件"
    );

    for (needle, what) in forbidden {
        assert!(
            !src.contains(needle),
            "hidden_desktop.rs 出现禁用 API `{needle}`（{what}）—— \
             这是无感隔离的红线，出现即不可接受"
        );
    }
}

/// `IsolationLevel` 的对外字串是契约（CLI / 工具返回都读它）。
#[test]
fn isolation_level_roundtrip() {
    for lv in [IsolationLevel::None, IsolationLevel::HiddenDesktop] {
        assert_eq!(IsolationLevel::parse(lv.as_str()), Some(lv));
    }
    assert_eq!(IsolationLevel::parse("Hidden-Desktop"), Some(IsolationLevel::HiddenDesktop));
    assert_eq!(IsolationLevel::parse(""), Some(IsolationLevel::None));
    assert_eq!(IsolationLevel::parse("vm"), None);
    // 默认必须是 none —— 产品行为默认不变是这次改造的硬要求
    assert_eq!(IsolationLevel::default(), IsolationLevel::None);
}

#[test]
fn level_str_is_stable_contract() {
    assert_eq!(IsolationLevel::None.as_str(), "none");
    assert_eq!(IsolationLevel::HiddenDesktop.as_str(), "hidden_desktop");
}

/// 把 `K=V\0…\0\0` 环境块解析回条目（测试辅助）
#[cfg(target_os = "windows")]
fn parse_env_block(block: &[u16]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for &c in block {
        if c == 0 {
            if cur.is_empty() {
                break;
            }
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(char::from_u32(u32::from(c)).unwrap_or('\u{fffd}'));
        }
    }
    out
}

/// 🔴 环境块必须是「父环境 ∪ 覆盖项」。
///
/// 老实现把 `envs` 直接拼成环境块往下传，而 `CreateProcessW` 的
/// `lpEnvironment` 是**完整替换** —— 于是 `isolation_launch` 只要带了 `envs`，
/// 被测程序就丢掉 `PATH` / `SystemRoot` / `LOCALAPPDATA` 整个环境，
/// 而接口承诺的却是「追加/覆盖」。这条断言钉住的就是那个缺口。
#[cfg(target_os = "windows")]
#[test]
fn child_env_block_keeps_parent_environment() {
    let key = format!("MEMOCHAT_TEST_PARENT_{}", std::process::id());
    std::env::set_var(&key, "from-parent");

    let block =
        child_env_block(&[("EXTRA".to_owned(), "1".to_owned())]).expect("有覆盖项就该构造");
    let entries = parse_env_block(&block);

    assert!(
        entries.iter().any(|e| e == &format!("{key}=from-parent")),
        "父进程环境必须被保留：{entries:?}"
    );
    assert!(
        entries.iter().any(|e| e == "EXTRA=1"),
        "覆盖项必须写进去：{entries:?}"
    );
    // `PATH` 是「丢了就处处不对」的最典型一条：连 `cmd` 都找不到
    assert!(
        entries
            .iter()
            .any(|e| e.to_ascii_uppercase().starts_with("PATH=")),
        "PATH 必须被保留：{entries:?}"
    );
    assert_eq!(*block.last().unwrap(), 0, "环境块必须以双 NUL 收尾");
}

/// 同键（大小写不敏感）只能剩一条：不然环境里会有两个 `PATH`，
/// 实际生效的是哪一个全看顺序。
///
/// 🔴 键名**大小写不能断言**：命中的是父环境里已有的那条（Windows 上真实键名是 `Path`），
/// 实现只换值、不改键名的大小写 —— 两种拼法在 Windows 上是同一个变量。
/// 断言写成 `PATH=second` 就变成「取决于宿主环境里有没有 Path」的**环境依赖用例**
/// （实测在装了 Windows 的机器上恒失败）。
#[cfg(target_os = "windows")]
#[test]
fn child_env_block_overrides_case_insensitively() {
    let block = child_env_block(&[
        ("Path".to_owned(), "first".to_owned()),
        ("PATH".to_owned(), "second".to_owned()),
    ])
    .expect("有覆盖项就该构造");
    let entries = parse_env_block(&block);

    let path_like: Vec<_> = entries
        .iter()
        .filter(|e| e.to_ascii_uppercase().starts_with("PATH="))
        .collect();
    assert_eq!(path_like.len(), 1, "同键必须只剩一条：{entries:?}");
    assert_eq!(
        path_like[0].to_ascii_uppercase(),
        "PATH=SECOND",
        "后写的值必须覆盖先写的"
    );
}

/// 没有覆盖项 → `None`，交给 `CreateProcessW` 继承
/// （最忠实，也省一次全环境拷贝）
#[cfg(target_os = "windows")]
#[test]
fn child_env_block_is_none_without_overrides() {
    assert!(child_env_block(&[]).is_none());
}

/// 窗口筛选：系统杂项（小面积 / 不可见）必须被筛掉。
#[test]
fn main_window_filter_skips_system_noise() {
    let mk = |w: i32, h: i32, visible: bool| DesktopWindow {
        hwnd: 1,
        title: String::new(),
        class_name: String::new(),
        x: 0,
        y: 0,
        width: w,
        height: h,
        visible,
        pid: 1,
    };
    assert!(!mk(300, 40, true).is_plausible_main(), "小条幅是系统杂项");
    assert!(!mk(900, 700, false).is_plausible_main(), "不可见不算主窗口");
    assert!(mk(900, 700, true).is_plausible_main());
}

#[test]
fn contains_point_is_half_open() {
    let w = DesktopWindow {
        hwnd: 1,
        title: String::new(),
        class_name: String::new(),
        x: 10,
        y: 20,
        width: 100,
        height: 50,
        visible: true,
        pid: 1,
    };
    assert!(w.contains_point(10, 20));
    assert!(w.contains_point(109, 69));
    assert!(!w.contains_point(110, 70));
    assert!(!w.contains_point(9, 20));
}

/// 没有活着的隐藏桌面时，所有归属判据都必须返回 `false`。
///
/// 这条守的是**向后兼容**：别人没用隔离时，输入闸绝不能误伤正常调用。
#[test]
fn empty_registry_never_blocks() {
    assert!(owner_of(0x1234).is_none());
    assert!(!point_hits_isolated_window(100, 100));
    assert!(all().is_empty());
    assert!(!close_desktop("nonexistent"));
}

// ─── 命令行引用（MSVCRT 规则）───────────────────────────────
//
// `launch()` 自己拼 `lpCommandLine`，所以引用必须自己做 ——
// 这正是 `Command` 帮我们省掉的那件事。引用错了的表现**极不显眼**：
// 进程照样起来、退出码照样 0，只是参数被切成了两半。
// 本项目亲身踩过一次：`--user-data-dir <path>`（忘了 `=`）被解析成
// 「开关空值 + 一个位置参数」，Chromium 欢快地把那个路径当目录打开，
// 调试端口永不监听，然后 `[isolation_launch_failed]` 报在 20 秒后。

/// 不含空白与引号的参数必须原样返回，一个字符都不能加。
///
/// 若这里多包一层引号，`--remote-debugging-port=9222` 会变成
/// `"--remote-debugging-port=9222"` —— 多数程序会把这个引号当值的一部分。
#[test]
fn quote_arg_leaves_plain_arguments_untouched() {
    assert_eq!(quote_arg("about:blank"), "about:blank");
    assert_eq!(quote_arg("--no-first-run"), "--no-first-run");
    assert_eq!(quote_arg("--remote-debugging-port=9222"), "--remote-debugging-port=9222");
    assert_eq!(quote_arg(r"C:\Windows\notepad.exe"), r"C:\Windows\notepad.exe");
}

/// 含空白的参数必须整段加引号；反斜杠**不**加倍（它们不在引号前面）。
#[test]
fn quote_arg_wraps_paths_with_spaces() {
    assert_eq!(quote_arg("a b"), "\"a b\"");
    assert_eq!(
        quote_arg(r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"),
        r#""C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe""#
    );
    assert_eq!(quote_arg("a\tb"), "\"a\tb\"");
}

/// 空参数要变成 `""`，否则在命令行里会**整个消失**（被当成分隔符吞掉），
/// 后续参数的位置就全错位了。
#[test]
fn quote_arg_keeps_empty_argument_visible() {
    assert_eq!(quote_arg(""), "\"\"");
}

/// 收尾的反斜杠必须加倍：否则 `"a b\"` 里的 `\"` 会被读成**转义的引号**，
/// 引号配不上对，后面的参数全部被吞进这个值里。
///
/// 注意前提：必须**先**触发加引号（含空白或引号），加倍才有意义。
/// 纯反斜杠的参数不加引号、也就不加倍 —— 那是正确的（下一行守着这点）。
#[test]
fn quote_arg_doubles_trailing_backslashes() {
    assert_eq!(quote_arg("a b\\"), r#""a b\\""#);
    assert_eq!(quote_arg("a b\\\\"), r#""a b\\\\""#);
    // 反向对照：没有空白/引号 → 不加引号 → 半分不加
    assert_eq!(quote_arg("a\\\\"), "a\\\\");
}

/// 内嵌引号要转义；紧挨在引号前面的反斜杠要额外加一倍。
#[test]
fn quote_arg_escapes_embedded_quotes() {
    assert_eq!(quote_arg(r#"a"b"#), r#""a\"b""#);
    // 输入 = 字面反斜杠 + 字面引号 → 前者写 `\\`，后者写 `\"`
    assert_eq!(quote_arg("a\\\"b"), r#""a\\\"b""#);
}
