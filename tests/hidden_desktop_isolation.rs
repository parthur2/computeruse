//! P1 验收测试：隐藏桌面底座真的能"起程序、看得见窗口、用户那边零变化"。
//!
//! 对照方案 §11 的 P1 验收标准：
//! 1. 能在隐藏桌面上启动记事本
//! 2. `EnumDesktopWindows` 枚举到它
//! 3. 用户屏幕无任何变化
//!
//! 判据刻意用**用户桌面基线比对**（前台 hwnd / 光标 / 窗口总数）而不是"看起来没弹窗" ——
//! 后者不可验证。这三项基线在 P0 探针里也是同一套（方案 §12.1）。

#![cfg(target_os = "windows")]
//!
//! 拆分说明：P4 残留清理负向对照 / P5 哨兵与 CDP 三个用例迁至
//! `hidden_desktop_isolation_reap_sentinel_cdp.rs`，共享 helper 见 `tests/common/mod.rs`。

mod common;

use std::sync::Arc;

use cu::computeruse::hidden_desktop::{
    self, DesktopWindow, HiddenDesktop, ISOLATION_VIOLATION_MARKER, Sentinel,
};

use common::{notepad_or_skip, serial};

#[test]
fn launches_notepad_invisible_and_leaves_user_desktop_untouched() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    // ── 起哨兵（基线 + 测试期间持续采样）──────────────────────
    let sentinel = Sentinel::start(50);
    let base = sentinel.baseline();

    // ── 建桌面 + 启动 ───────────────────────────────────────
    let desktop = Arc::new(HiddenDesktop::create("P1Accept").expect("建隐藏桌面应成功"));
    hidden_desktop::register(desktop.clone());

    let pid = desktop
        .launch(&exe, &[], &[], None)
        .expect("在隐藏桌面上启动 notepad 应成功");
    assert!(pid > 0, "应拿到有效 pid");

    // ── 枚举到它的窗口 ──────────────────────────────────────
    let win = desktop
        .wait_for_main_window(15_000)
        .expect("15 秒内应在隐藏桌面上看到 notepad 的主窗口");

    assert_window_is_isolated(&desktop, &win);

    // ── 清理：杀进程树 → 关桌面 ─────────────────────────────
    let name = desktop.name().to_owned();
    assert_desktop_closed(&desktop, &name);

    // ── 哨兵报告 = "无感"的机器判据 ─────────────────────────
    let report = sentinel.finish();
    assert!(
        report.samples > 0,
        "哨兵应至少采到一次样，否则判据失效"
    );
    assert!(
        report.is_clean(),
        "哨兵报违规：{} 次，样例 {:?}（基线 {base:?} → 终态 {:?}）",
        report.violations,
        report.first_violations,
        report.final_state
    );
}

/// 窗口隔离断言：主窗口可见、类名像 notepad、归属本桌面，且**不在用户桌面的可见窗口集合里**。
///
/// 这几条合起来才是"看不见"的可验证含义 —— 只断言 `!visible` 会把"窗口压根没建出来"
/// 也算通过。判据全部取自 `hidden_desktop` 的公开查询，与输入守卫用的是同一套实现
/// （`owner_of` / `point_hits_isolated_window` / `foreground_is_isolated`）。
fn assert_window_is_isolated(desktop: &HiddenDesktop, win: &DesktopWindow) {
    assert!(win.visible, "筛出来的主窗口必须是可见的");
    assert!(
        win.class_name.to_lowercase().contains("notepad"),
        "窗口类名应含 notepad，实际是 {:?}",
        win.class_name
    );
    assert!(desktop.owns(win.hwnd as isize), "owns() 应认得自己的窗口");
    assert!(
        hidden_desktop::owner_of(win.hwnd as isize).is_some(),
        "owner_of 应能按 hwnd 反查到这张隐藏桌面（输入守卫的判据）"
    );

    // 窗口有矩形，但它不在用户桌面的可见窗口集合里 —— "看不见"的可验证含义。
    let inner_x = win.x + win.width / 2;
    let inner_y = win.y + win.height / 2;
    assert!(
        hidden_desktop::point_hits_isolated_window(inner_x, inner_y),
        "窗口中心点应被判为落在隔离窗口内（鼠标注入守卫的判据）"
    );
    assert!(
        !hidden_desktop::foreground_is_isolated(),
        "前台窗口绝不该变成隐藏桌面上的窗口"
    );
}

/// 清理断言：关桌面后注册表、状态位、枚举结果都应反映"已关闭"。
fn assert_desktop_closed(desktop: &HiddenDesktop, name: &str) {
    assert!(hidden_desktop::close_desktop(name), "close_desktop 应命中");
    assert!(desktop.is_closed(), "关闭后应置位");
    assert!(
        hidden_desktop::get(name).is_none(),
        "关闭后不应再出现在注册表里"
    );
    assert!(
        desktop.windows().unwrap_or_default().is_empty(),
        "已关闭的桌面枚举应返回空"
    );
}

/// 关闭后的桌面不能再用 —— 否则会静默把程序起在一个悬空桌面上。
#[test]
fn closed_desktop_refuses_launch() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let desktop = HiddenDesktop::create("P1Closed").expect("建桌面应成功");
    desktop.close();

    let err = desktop
        .launch(&exe, &[], &[], None)
        .expect_err("已关闭的桌面必须拒绝启动");
    let msg = format!("{err}");
    assert!(
        msg.contains(ISOLATION_VIOLATION_MARKER),
        "拒绝理由应以稳定标记开头，实际: {msg}"
    );

    let err = desktop
        .run_on_desktop(|| 1)
        .expect_err("已关闭的桌面必须拒绝执行闭包");
    assert!(format!("{err}").contains(ISOLATION_VIOLATION_MARKER));
}

/// `run_on_desktop` 能真的切到目标桌面：在该线程上 `EnumWindows` 只看得见隐藏桌面的窗口。
///
/// 这是"专用线程 + `SetThreadDesktop`"整条链路的验证 —— 也是 UIA / 取帧能成立的前提
/// （它们都按调用线程所在桌面工作）。
#[test]
fn run_on_desktop_binds_the_thread() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let desktop = Arc::new(HiddenDesktop::create("P1Bind").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    desktop.launch(&exe, &[], &[], None).expect("启动应成功");
    assert!(desktop.wait_for_main_window(15_000).is_some());

    let bound_count = desktop
        .run_on_desktop(hidden_desktop::user_window_count)
        .expect("run_on_desktop 应成功");

    // 切过桌面的线程只看得见自己那张桌面上的窗口（系统杂项 + notepad，个位数），
    // 而用户桌面有几百个 —— 这个数量差就是"线程真的被绑过去了"的证据。
    let user_count = hidden_desktop::user_window_count();
    assert!(
        bound_count > 0,
        "切过桌面的线程至少应看得见自己桌面上的窗口"
    );
    assert!(
        bound_count < user_count,
        "切过桌面的线程不应再看得见用户桌面的全部窗口（{bound_count} vs {user_count}）"
    );

    hidden_desktop::close_desktop(desktop.name());
}

/// 句柄不泄漏：连续建 30 张桌面后 `close_all` 必须回到空。
///
/// 对应方案 §11 P4 的"连续 100 次启动-停止无泄漏"，这里是廉价的桌面句柄版。
#[test]
fn create_close_cycle_does_not_leak_registry() {
    let _guard = serial();
    // 先清干净：本测试断言的是"我这 30 张不残留"，前提是起点不含别人。
    hidden_desktop::close_all();

    // ⚠️ `name()` 是 `{tag}-{pid}` 而不是裸 tag（并发重名保护），所以要用 name() 反查，
    // 不能拿自己传进去的 tag 当键 —— 这是写这个测试时踩过的坑。
    let mut names: Vec<String> = Vec::new();
    for i in 0..30 {
        let d = HiddenDesktop::create(&format!("P1Cycle{i}")).expect("建桌面应成功");
        assert!(!d.is_closed(), "新建的桌面不该是已关闭状态");
        assert!(d.name().starts_with(&format!("P1Cycle{i}-")), "名字应带 pid 后缀");
        names.push(d.name().to_owned());
        hidden_desktop::register(Arc::new(d));
    }
    for n in &names {
        assert!(hidden_desktop::get(n).is_some(), "{n} 应已登记");
    }

    hidden_desktop::close_all();
    for n in &names {
        assert!(hidden_desktop::get(n).is_none(), "{n} 关闭后不应残留");
    }
    // 幂等：再来一次不应 panic
    hidden_desktop::close_all();
}

/// 没有活着的隐藏桌面时，所有归属判据必须返回 `false`（向后兼容）。
#[test]
fn no_desktop_means_no_interference() {
    let _guard = serial();
    hidden_desktop::close_all();
    assert!(hidden_desktop::all().is_empty());
    assert!(hidden_desktop::owner_of(0x1234).is_none());
    assert!(!hidden_desktop::point_hits_isolated_window(100, 100));
    assert!(!hidden_desktop::foreground_is_isolated());
    assert!(!hidden_desktop::close_desktop("nonexistent"));
}

// ─── P3 验收：按窗口取证 ────────────────────────────────────────

/// 隐藏桌面上的原生 Win32 窗口必须能抓到**有内容**的帧。
///
/// 判据来自 P0 探针（方案 §12.2）：不能只看"PrintWindow 返回成功" ——
/// 它对 Chromium 会"成功"地只返回背景层。所以这里按像素判定：
/// 帧里必须有足够多的不同颜色，且不能是整片纯色。
#[test]
fn print_window_captures_real_content_on_hidden_desktop() {
    let _guard = serial();
    use base64::Engine as _;

    let Some(exe) = notepad_or_skip() else { return };

    let desktop = Arc::new(HiddenDesktop::create("P3Capture").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    desktop.launch(&exe, &[], &[], None).expect("启动应成功");
    let win = desktop
        .wait_for_main_window(15_000)
        .expect("应等到 notepad 主窗口");

    // 隐藏桌面上取帧必须在**该桌面线程**里做（PrintWindow 按调用线程所在桌面定位窗口）。
    let png = desktop
        .run_on_desktop(move || {
            cu::computeruse::screen_capture::capture_for_window(win.hwnd as u64)
        })
        .expect("run_on_desktop 应成功")
        .expect("窗口取帧应成功");

    assert_eq!(png.format, "png");
    assert!(png.width > 100 && png.height > 100, "尺寸异常: {}x{}", png.width, png.height);

    // 🔴 关键判据：必须是 `print_window` 通道。
    // 只看"图有内容"会被**兜底通道**骗过 —— 「截全屏再裁剪」在窗口坐标落在某块屏幕上时
    // 同样能返回一张有内容的图，只不过那是**用户屏幕**在那块矩形里的画面。
    // 这正是本次改造要消灭的假阳性（方案 §6.5 的动机）。
    assert_eq!(
        png.channel, "print_window",
        "取帧走了兜底通道 —— 说明 PrintWindow 失败或没被执行；\
         兜底截的是用户屏幕，不能作为隔离模式的取证依据"
    );

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&png.base64)
        .expect("base64 应可解码");
    let img = image::load_from_memory(&bytes)
        .expect("PNG 应可解码")
        .to_rgba8();

    assert_frame_has_content(&img);

    hidden_desktop::close_desktop(desktop.name());
}

/// 断言帧里有真实内容：颜色数 ≥5 且近黑像素占比 <95%。
fn assert_frame_has_content(img: &image::RgbaImage) {
    // 统计颜色分布：记事本窗口有菜单栏/编辑区/边框，颜色必然不止一种。
    let mut colors = std::collections::BTreeSet::new();
    let mut dark = 0usize;
    let mut total = 0usize;
    for px in img.pixels() {
        total += 1;
        let (r, g, b) = (px[0], px[1], px[2]);
        colors.insert((r, g, b));
        if r < 8 && g < 8 && b < 8 {
            dark += 1;
        }
    }
    let dark_ratio = dark as f64 / total.max(1) as f64;

    assert!(
        colors.len() >= 5,
        "取到的帧只有 {} 种颜色，几乎肯定是空帧（PrintWindow 失败时的典型表现）",
        colors.len()
    );
    assert!(
        dark_ratio < 0.95,
        "取到的帧 {:.1}% 是纯黑，判定为空帧",
        dark_ratio * 100.0
    );
}

/// 路由判据不能把原生窗口误判成 Chromium（否则会去连不存在的 CDP 端口）。
#[test]
fn chromium_family_detection_on_real_notepad() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let desktop = Arc::new(HiddenDesktop::create("P3Family").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    desktop.launch(&exe, &[], &[], None).expect("启动应成功");
    let win = desktop
        .wait_for_main_window(15_000)
        .expect("应等到 notepad 主窗口");

    assert!(
        !cu::computeruse::screen_capture::window_is_chromium_family(
            win.hwnd as u64
        ),
        "记事本是原生 Win32，不该被判定为 Chromium 系（类名 {}）",
        win.class_name
    );

    hidden_desktop::close_desktop(desktop.name());
}

// ─── P4 验收：桌面复用 / 隔离判据 / 按 pid 找窗口 ────────────────

/// `create_or_reuse` 必须按 tag 幂等：同一 tag 永远同一张桌面，不同 tag 各自一张。
///
/// 这是"桌面句柄不累积"的全部来源（方案 §11 P4 的验收正是句柄归零）。
/// 如果它退化成"每次新建"，模型就得每次都记得 `isolation_close`，忘一次漏一张。
#[test]
fn create_or_reuse_is_idempotent_by_tag() {
    let _guard = serial();
    hidden_desktop::close_all();

    let a1 = hidden_desktop::create_or_reuse("P4Reuse").expect("第一次应建成功");
    let a2 = hidden_desktop::create_or_reuse("P4Reuse").expect("第二次应复用");
    assert_eq!(
        a1.name(),
        a2.name(),
        "同一 tag 的两次调用必须指向同一张桌面"
    );
    assert_eq!(hidden_desktop::all().len(), 1, "复用不该留下第二张桌面");
    assert_eq!(a1.tag(), "P4Reuse", "tag 应可读回（复用键）");

    let b = hidden_desktop::create_or_reuse("P4ReuseOther").expect("另一个 tag 应新建");
    assert_ne!(a1.name(), b.name(), "不同 tag 必须各自一张桌面");
    assert_eq!(hidden_desktop::all().len(), 2);

    assert_eq!(
        hidden_desktop::find_by_tag("P4Reuse").map(|d| d.name().to_owned()),
        Some(a1.name().to_owned()),
        "find_by_tag 应命中同 tag 的那张"
    );

    hidden_desktop::close_all();
    assert!(hidden_desktop::all().is_empty(), "close_all 后应归零");
}

/// `isolation_in_effect` 是"隔离是否正在生效"的**唯一判据**（截图闸与拉起浏览器共用）。
///
/// 语义故意取"或"：等级被显式打开 **或** 有活着的隐藏桌面。两个分支都要能单独成立。
#[test]
fn isolation_in_effect_tracks_live_desktops() {
    let _guard = serial();
    hidden_desktop::close_all();

    let from_env = hidden_desktop::IsolationLevel::from_env().forbids_user_visible_actions();
    assert_eq!(
        hidden_desktop::isolation_in_effect(),
        from_env,
        "没有活桌面时，判据必须退化成\"环境变量是否打开\""
    );

    let d = hidden_desktop::create_or_reuse("P4Effect").expect("建桌面应成功");
    assert!(
        hidden_desktop::isolation_in_effect(),
        "只要有一张活着的隐藏桌面，判据就必须为真 —— \
         否则会出现\"截图被拒、浏览器却弹到用户屏幕上\"这种自相矛盾"
    );

    hidden_desktop::close_desktop(d.name());
    assert_eq!(
        hidden_desktop::isolation_in_effect(),
        from_env,
        "关掉桌面后应回到环境变量分支"
    );
}

/// 按 pid 等窗口：真 pid 要等到；**假 pid 不能返回 `None`** 而要回退到最大可见窗口。
///
/// 回退是刻意的：有些程序的主窗口不由被 `launch` 的那个进程持有（启动器/包装器形态），
/// 返回 `None` 会让模型以为"程序根本没起来"，比拿到一个能用的窗口糟得多。
#[test]
fn wait_for_main_window_of_waits_and_falls_back() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let desktop = Arc::new(HiddenDesktop::create("P4PidWait").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    let pid = desktop.launch(&exe, &[], &[], None).expect("启动应成功");

    let win = desktop
        .wait_for_main_window_of(pid, 15_000)
        .unwrap_or_else(|| panic!("15 秒内应按 pid {pid} 等到窗口，或至少回退到一个可见主窗口"));
    assert!(win.is_plausible_main(), "回退结果也必须是\"看起来像主窗口\"的");
    if win.pid != pid {
        // 合法但值得记录：说明这个程序的主窗口不在被 launch 的那个进程里
        eprintln!(
            "[note] notepad 主窗口 pid {} 与启动 pid {pid} 不同，走的是回退分支（符合设计）",
            win.pid
        );
    }

    // 假 pid：不可能有匹配窗口，必须走到超时回退，而不是 None
    let fallback = desktop
        .wait_for_main_window_of(u32::MAX, 400)
        .expect("假 pid 必须回退到最大可见窗口，不能返回 None");
    assert_eq!(
        fallback.hwnd, win.hwnd,
        "回退应挑到同一扇（唯一可见的）主窗口"
    );

    hidden_desktop::close_desktop(desktop.name());
}

// ─── 残留清理：关桌面必须把真身一起杀掉 ──────────────────────────

/// 关桌面时，要杀的 pid **必须包含持有主窗口的那个进程**，哪怕它不等于启动 pid。
///
/// ## 这条守的是一个实测抓到的真缺陷（2026-09-16）
///
/// 跑完一轮集成测试后，用户桌面上（不可见）残留 **12 个 `Notepad.exe`，每个约
/// 120 MB**，全部父进程已退出。根因：Win11 的 `C:\Windows\System32\notepad.exe`
/// 是**存根/激活器**，它通过 AppModel broker 拉起打包版 Notepad 后自己退出 ——
/// 于是记录的启动 pid 早死了，`taskkill /T` 抓不到任何东西，而真身与存根**不是
/// 父子关系**，`/T` 天生够不着。
///
/// 所以判据从"父子关系"改成"本桌面上同名可执行文件的窗口 pid"。
///
/// 这条测试同时是**回归守卫**：只要有人把 `close()` 改回"只杀 launch pid"，
/// 在 Win11 上它就会红。
#[test]
fn reap_targets_covers_the_real_window_process_not_just_the_launch_pid() {
    let _guard = serial();
    let Some(exe) = notepad_or_skip() else { return };

    let desktop = Arc::new(HiddenDesktop::create("P4Reap").expect("建桌面应成功"));
    hidden_desktop::register(desktop.clone());
    let launch_pid = desktop.launch(&exe, &[], &[], None).expect("启动应成功");

    let win = desktop
        .wait_for_main_window_of(launch_pid, 15_000)
        .unwrap_or_else(|| panic!("15 秒内应等到 notepad 主窗口"));

    let targets = desktop.reap_targets();
    assert!(
        targets.contains(&launch_pid),
        "记录的启动 pid 必须始终在清理清单里（它是兜底），实际 {targets:?}"
    );
    assert!(
        targets.contains(&win.pid),
        "持有主窗口的进程 pid={} 必须在清理清单里；只杀启动 pid={launch_pid} 会留下残留。清单 {targets:?}",
        win.pid
    );

    hidden_desktop::close_desktop(desktop.name());

    // ── 真正的回归断言：持有窗口的那个进程**确实死了** ──────────────
    //
    // 上面两条只证明"清单里有它"，不证明"真的杀了它"。第一版修复就是
    // 清单逻辑正确、但 `close()` 里采集顺序错了 → 清单恒为空 → 静默漏杀。
    // 只有这一条能把那种情况抓住。
    let mut gone = false;
    for _ in 0..50 {
        if hidden_desktop::process_image_name(win.pid).is_none() {
            gone = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        gone,
        "关桌面后，持有主窗口的进程 pid={} 必须已退出；它还在 → 用户桌面上会留下一个看不见的残留进程",
        win.pid
    );
}
