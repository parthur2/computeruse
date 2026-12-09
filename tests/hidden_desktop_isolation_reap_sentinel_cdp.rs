//! 隐藏桌面集成测试（残留清理负向对照 / 无感哨兵 / CDP 拉起浏览器）。
//!
//! 与 `hidden_desktop_isolation.rs` 同批拆出；用例断言与拆分前逐字一致
//!（本次只动文件边界，不改任何断言）。共享 helper 见 `tests/common/mod.rs`。

#![cfg(target_os = "windows")]

mod common;

use std::sync::Arc;

use cu::computeruse::hidden_desktop::{self, HiddenDesktop, Sentinel};

use common::{
    browser_or_skip, create_invisible_user_desktop_window, notepad_or_skip, serial,
};

/// 清理清单**绝不能**吃掉别人的进程。
///
/// ## 为什么必须有一条负向对照
///
/// 最容易写错的实现是"桌面上有几个窗口就杀几个"。那种实现在**功能测试里一样全绿**
/// （该杀的都杀了），但会在真实使用中误杀 **`ctfmon.exe`** ——
/// 隐藏桌面上必然有 `CiceroUIWndFrame` / `MSCTFIME UI` 这类属于输入法的系统窗口
/// （§12.4 实测），杀掉它们会**破坏用户的输入法**。
///
/// ## 前提为什么是"自己造窗口"而不是"等系统窗口出现"
///
/// 第一版写的是"断言桌面上存在系统窗口"，结果**红了** —— 系统窗口何时出现并不确定。
/// 靠外部条件成立才能做的负向对照是脆的：前提不成立时它要么红（误报）、
/// 要么被改成静默通过（退化成空壳）。所以这里**自己造**：
/// 在隐藏桌面上建一个属于**本测试进程**的窗口，镜像名必然 ≠ `notepad.exe`，
/// 前提是确定的，且"不许杀它"这个断言也就有了确切含义。
///
/// ## 判据为什么是"镜像名"而不是"pid != 启动 pid"
///
/// 真身 Notepad 的 pid 本来就不等于启动 pid（存根 vs broker 激活，
/// 见上一条测试），用 `pid != launch_pid` 判"外来"会把它误判成外来。
/// **`pid != launch_pid` 与"这不是我的进程"不是一回事。**
#[test]
fn reap_targets_never_includes_system_windows() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let launched_name = exe
        .file_name()
        .and_then(|n| n.to_str())
        .expect("notepad 路径应有文件名")
        .to_ascii_lowercase();

    let desktop = Arc::new(HiddenDesktop::create("P4ReapSys").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    let launch_pid = desktop.launch(&exe, &[], &[], None).expect("启动应成功");

    // 确定性前提：在**隐藏桌面**上造一个属于本测试进程的窗口。
    let foreign_hwnd = desktop
        .run_on_desktop(|| create_invisible_user_desktop_window().0 as isize)
        .expect("在隐藏桌面上建外来窗口应成功");
    assert!(foreign_hwnd != 0, "外来窗口应拿到有效 hwnd");
    let _ = desktop.wait_for_main_window_of(launch_pid, 15_000);

    let targets = desktop.reap_targets();

    // ── 核心断言：清单里每个 pid 的镜像名都必须等于我们启动过的那个 ──────
    for pid in &targets {
        let Some(name) = hidden_desktop::process_image_name(*pid) else {
            // 进程已退出（存根启动器启动完就死）→ 无可校验，跳过。
            continue;
        };
        assert_eq!(
            name, launched_name,
            "清理清单里出现了非被测程序：pid={pid} 镜像名={name}，\
             本桌面只启动过 {launched_name}。清单 {targets:?}"
        );
    }

    // ── 最直白的一条：绝不能把"我们自己"当目标 ──────────────────────
    //
    // 任何"桌面上有几个杀几个"的实现都会在这里立刻自爆（它会把本进程也列进去）。
    assert!(
        !targets.contains(&std::process::id()),
        "清理清单里出现了测试进程自己（pid={}），说明判据退化成\"桌面上全杀\"",
        std::process::id()
    );

    hidden_desktop::close_desktop(desktop.name());
}

// ─── P5 验收：无感哨兵（"用户没被影响"必须是可验证的，不是声称）──


/// 哨兵必须先"空载判 clean"、再"人为制造违规判 dirty"。
///
/// 两个方向缺一不可：
/// - 只测 clean → 一个永远返回 `clean` 的空壳也能过；
/// - 只测 dirty → 一个永远返回 `dirty` 的空壳也能过。
#[test]
fn sentinel_bracket_reports_clean_then_catches_a_user_desktop_window() {
    let _guard = serial();
    hidden_desktop::close_all();
    // 别的测试可能有哨兵挂着（进程级单例）
    let _ = hidden_desktop::sentinel_stop();

    // ── ① 空载：必须 clean，而且真的采到样 ────────────────────
    hidden_desktop::sentinel_start(20).expect("起哨兵应成功");
    assert!(hidden_desktop::sentinel_running(), "start 之后 running 应为 true");
    std::thread::sleep(std::time::Duration::from_millis(200));
    let idle = hidden_desktop::sentinel_stop().expect("stop 应拿到报告");
    assert!(idle.samples > 0, "哨兵一次都没采样，判据等于失效");
    assert!(
        idle.is_clean(),
        "空载不该报违规（若偶发，通常是别的进程恰好建了窗口）：{:?}",
        idle.first_violations
    );

    // ── ② 负向对照：用户桌面上多一个窗口 → 必须抓住 ─────────────
    hidden_desktop::sentinel_start(20).expect("起哨兵应成功");
    let hwnd = create_invisible_user_desktop_window();
    assert!(!hwnd.0.is_null(), "造不可见顶层窗口失败");
    std::thread::sleep(std::time::Duration::from_millis(200));
    let dirty = hidden_desktop::sentinel_stop().expect("stop 应拿到报告");
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
    }

    assert!(
        dirty.window_count_delta > 0,
        "窗口总数没涨（基线 {} → 终态 {}），说明造的窗口没进 EnumWindows",
        dirty.baseline.window_count,
        dirty.final_state.window_count
    );
    assert!(
        !dirty.is_clean(),
        "用户桌面上多了一个窗口，哨兵却报 clean —— 它是个永远说\"无违规\"的空壳"
    );

    // ── ③ 幂等：停两次不能拿到第二份报告 ────────────────────
    assert!(
        hidden_desktop::sentinel_stop().is_none(),
        "已经停过的哨兵不该再返回报告"
    );
}

// ─── P5 验收：CDP 浏览器必须落在隐藏桌面上 ──────────────────────


/// **端口不通时自动拉起浏览器**这条路径，在隔离模式下必须把浏览器放到隐藏桌面上。
///
/// 这是本轮修掉的一个**用户可见缺陷**：`browser::cdp::launch_browser` 原本是个裸
/// `Command::spawn()`，端口不通就弹一个用户看得见的 Edge/Chrome 窗口 ——
/// 而调用方（`browser_*` / `cdp:` 元素）根本不需要那扇窗。
///
/// 断言分三层，缺一层都会被"看起来成功"骗过：
/// 1. **CDP 真的能用**（`/json/list` 拿得到标签页）—— 证明隔离没把浏览器搞坏；
/// 2. **窗口在隐藏桌面上**（按类名前缀 `Chrome_WidgetWin` 找到它）—— 证明去了对的地方；
/// 3. **用户桌面零变化**（哨兵 clean）—— 证明用户那边什么都没有。
#[test]
fn cdp_launch_puts_the_browser_on_a_hidden_desktop() {
    let _guard = serial();
    let Some(exe) = browser_or_skip() else { return };

    hidden_desktop::close_all();
    let _ = hidden_desktop::sentinel_stop();

    // 端口刻意避开 9222（用户自己的调试端口）与 P0 探针用过的 9333
    const PORT: u16 = 9391;

    // 先建桌面：`launch_browser` 的判据就是"隔离是否正在生效"（有活桌面即为真），
    // 所以这一步同时也是"把这次调用切到隔离模式"的手段，
    // 不用去动 `MEMOCHAT_ISOLATION_LEVEL` 环境变量（那是进程级的，会污染别的测试）。
    let desktop = hidden_desktop::create_or_reuse(&format!("cdp-{PORT}")).expect("建桌面应成功");
    assert!(
        hidden_desktop::isolation_in_effect(),
        "有活着的隐藏桌面时，隔离判据必须为真"
    );

    let sentinel = Sentinel::start(50);
    let base = sentinel.baseline();

    let rt = tokio::runtime::Runtime::new().expect("建 tokio runtime 应成功");
    let path_str = exe.to_string_lossy().into_owned();

    // ── ① CDP 通道可用（这一步内部会触发 launch_browser）─────────
    assert_cdp_list_pages_ok(&rt, PORT, &path_str);

    // ── ② 窗口确实在隐藏桌面上 ────────────────────────────────
    let wins = desktop.windows().unwrap_or_default();
    assert_chromium_window_on_desktop(&wins);

    // ── ③ CDP 取帧：不经 OS、不碰用户屏幕 ──────────────────────
    assert_cdp_capture_ok(PORT);

    // ── 清理 + 无感判据 ───────────────────────────────────────
    let name = desktop.name().to_owned();
    hidden_desktop::close_desktop(&name);

    let report = sentinel.finish();
    assert_sentinel_clean(&report, base);
}

/// ① CDP 通道可用：发 `ListPages`（内部会触发 `launch_browser`）。
fn assert_cdp_list_pages_ok(rt: &tokio::runtime::Runtime, port: u16, path_str: &str) {
    let pages = rt
        .block_on(async {
            cu::computeruse::browser::cdp::run_cdp_operation(
                port,
                path_str,
                None,
                cu::computeruse::browser::cdp::CdpOp::ListPages,
            )
            .await
        })
        .unwrap_or_else(|e| {
            panic!(
                "CDP 应能在隐藏桌面上拉起浏览器并连上 —— 若报 [isolation_launch_failed]，\
                 通常是 Chromium 冷启动超过 {}ms。实际错误: {e}",
                20_000
            )
        });
    assert!(!pages.is_null(), "ListPages 不该返回 null: {pages}");
}

/// ② 窗口确实在隐藏桌面上：按类名前缀找到 Chromium 顶层窗口，且前台未被抢。
fn assert_chromium_window_on_desktop(
    wins: &[cu::computeruse::hidden_desktop::DesktopWindow],
) {
    let chromium_win = wins
        .iter()
        .find(|w| w.class_name.starts_with("Chrome_WidgetWin"))
        .unwrap_or_else(|| {
            panic!(
                "隐藏桌面上没有 Chromium 顶层窗口（`Chrome_WidgetWin_*`）—— \
                 说明浏览器没被放到这张桌面上。实际窗口: {:#?}",
                wins.iter()
                    .map(|w| (&w.class_name, &w.title, w.visible))
                    .collect::<Vec<_>>()
            )
        });
    assert!(
        cu::computeruse::screen_capture::window_is_chromium_family(
            chromium_win.hwnd as u64
        ),
        "按类名判定：Chrome_WidgetWin_* 必须被识别成 Chromium 系（否则取帧会走错通道）"
    );
    assert!(
        !hidden_desktop::foreground_is_isolated(),
        "前台窗口绝不该是隐藏桌面上的浏览器"
    );
}

/// ③ CDP 取帧：必须走 `cdp` 通道（`print_window` 是黑屏，`screen_crop` 是用户屏幕）。
fn assert_cdp_capture_ok(port: u16) {
    // 注意 `capture_page` 是**同步**入口（内部自建 runtime），不能 .await
    let png =
        cu::computeruse::cdp_dom::capture_page(port).expect("CDP 取帧应成功");
    assert_eq!(
        png.channel, "cdp",
        "Chromium 必须走 CDP 取帧通道 —— 走 print_window 是黑屏，走 screen_crop 是用户屏幕"
    );
    assert!(!png.base64.is_empty(), "CDP 截图不该为空");
    assert!(
        png.width > 0 && png.height > 0,
        "尺寸异常: {}x{}",
        png.width,
        png.height
    );
}

/// 无感判据：哨兵必须有采样且报 clean，否则视为打扰到了用户。
fn assert_sentinel_clean(
    report: &cu::computeruse::hidden_desktop::SentinelReport,
    base: cu::computeruse::hidden_desktop::UserDesktopBaseline,
) {
    assert!(report.samples > 0, "哨兵应至少采到一次样，否则判据失效");
    assert!(
        report.is_clean(),
        "哨兵报违规：{} 次，样例 {:?}（基线 {base:?} → 终态 {:?})\
         —— 拉起隐藏桌面上的浏览器这件事本身打扰到了用户",
        report.violations,
        report.first_violations,
        report.final_state
    );
}
