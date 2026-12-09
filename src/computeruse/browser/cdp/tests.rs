use super::{
    BROWSER_PORT_PROBE_SPAN, BROWSER_INTERNAL_URL_PREFIXES, DEFAULT_BROWSER_PORT,
    PORT_MARKER_FILE, PROFILE_DIR_PREFIX, browser_user_data_dir, instance_key_from,
    is_browser_internal_url, md5_hex, pick_default_target, probe_browser_path,
    probe_free_port, profile_name_for_slot, read_port_marker, remember_target,
    remembered_target, slot_lock_path, write_port_marker,
};
use serde_json::json;
use std::net::{Ipv4Addr, TcpListener};

#[test]
fn probe_browser_never_panics() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let _ = rt.block_on(probe_browser_path());
}

/// md5 必须是**真的 md5**（拿行业标准向量钉住）。
///
/// 换错算法/库的症状是"同一份程序的 profile 悄悄换了个目录"，
/// 用户看到的是"登录态又没了"，而没有任何地方会报错。
#[test]
fn md5_matches_known_vectors() {
    assert_eq!(md5_hex(b""), "d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(md5_hex(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
}

/// 🔴 实例标识必须按**宿主（MemoChat）的路径**算，不是 sidecar 自己的路径。
///
/// 钉住的是优先级而不是具体取值：宿主路径优先、空串视为没设置、
/// 什么都取不到时也要给出确定值（目录名一旦随机漂移就等于把登录态扔掉）。
#[test]
fn host_path_wins_over_sidecar_dir() {
    let host = r"D:\apps\memochat\app.exe";
    let sidecar_dir = r"D:\x\computeruse-sidecar\target\debug";

    assert_eq!(
        instance_key_from(Some(host), Some(sidecar_dir)),
        md5_hex(host.as_bytes()),
        "有宿主路径时必须按宿主算 —— 否则换个 sidecar 目录就等于换了登录态"
    );
    assert_eq!(
        instance_key_from(Some("   "), Some(sidecar_dir)),
        md5_hex(sidecar_dir.as_bytes()),
        "空串等于没设置，要退回 sidecar 所在目录"
    );
    assert_eq!(
        instance_key_from(None, None),
        md5_hex(b"unknown"),
        "什么都取不到时也必须给出确定值"
    );
}

/// 0 号槽位的 profile 目录必须**稳定**、**不再是端口派生**（也不是 pid 派生）。
///
/// 这条守的是"重启之后登录态还在"：目录名一旦回到按端口/pid 命名，
/// 每次重启就是一个全新 profile（cookies 全丢），旧目录还会在 `%TEMP%` 里
/// 无限堆积。目录名后缀固定是 32 位 hex，端口（≤5 位数字）不可能满足这个形状。
#[test]
fn profile_dir_is_stable_and_not_port_derived() {
    let first = browser_user_data_dir();
    assert_eq!(
        first,
        browser_user_data_dir(),
        "同一进程内两次调用必须得到同一个目录"
    );

    let name = first
        .file_name()
        .expect("profile 目录必须有文件名")
        .to_string_lossy()
        .into_owned();
    let key = name
        .strip_prefix(PROFILE_DIR_PREFIX)
        .unwrap_or_else(|| panic!("目录名应以 {PROFILE_DIR_PREFIX} 开头，实际 {name}"));
    assert_eq!(key.len(), 32, "0 号槽位的后缀应是 32 位 md5 十六进制，实际 {key}");
    assert!(
        key.chars().all(|c| c.is_ascii_hexdigit()),
        "后缀应为十六进制，实际 {key}"
    );
}

/// 并发槽位的名字必须**稳定且不含 pid**。
///
/// 含 pid 就回到"每次运行都留一个新目录"（正是要消灭的垃圾）；
/// 槽位之间重名则两个实例会抢同一个 profile —— 而 Chromium 的 profile
/// 是独占的，后者会静默地连不上自己的端口。
#[test]
fn slot_profiles_are_stable_and_pid_free() {
    let names: Vec<String> = (0..=3).map(profile_name_for_slot).collect();

    assert_eq!(
        names[0].trim_start_matches(PROFILE_DIR_PREFIX).len(),
        32,
        "0 号槽位不该带后缀，实际 {}",
        names[0]
    );
    for (slot, name) in names.iter().enumerate().skip(1) {
        assert!(
            name.ends_with(&format!("-{slot}")),
            "{slot} 号槽位应带 -{slot} 后缀，实际 {name}"
        );
    }

    let unique: std::collections::HashSet<&String> = names.iter().collect();
    assert_eq!(unique.len(), names.len(), "不同槽位不能映射到同一个目录");

    let pid = std::process::id().to_string();
    for name in &names {
        assert!(
            !name.contains(&pid),
            "目录名不该含 pid（{name}）—— 那会让每次运行都换一个目录"
        );
    }

    // 锁文件与 profile 目录必须同名成对（同名才能保证"占住槽位 = 占住目录"）
    let lock = slot_lock_path(1)
        .file_name()
        .expect("锁文件必须有文件名")
        .to_string_lossy()
        .into_owned();
    assert_eq!(lock, format!("{}.lock", names[1]));
}

/// 基准端口是约定值 9222，但**被占用时必须顺延**（不是写死）。
#[test]
fn base_port_is_9222_and_probe_skips_occupied() {
    assert_eq!(DEFAULT_BROWSER_PORT, 9222);

    // 占住基准端口；若这台机器上它本来就被占用（比如上一次留下的浏览器），
    // 那就退化成只验证"返回的端口确实可用"。
    let holder = TcpListener::bind((Ipv4Addr::LOCALHOST, DEFAULT_BROWSER_PORT)).ok();
    let port = probe_free_port();

    assert!(
        port >= DEFAULT_BROWSER_PORT,
        "顺延方向只能是往后，实际 {port}"
    );
    assert!(
        port <= DEFAULT_BROWSER_PORT + BROWSER_PORT_PROBE_SPAN,
        "顺延不该越出探测范围，实际 {port}"
    );
    if holder.is_some() {
        assert_ne!(
            port, DEFAULT_BROWSER_PORT,
            "基准端口被占用时必须让开，否则浏览器起不来（端口永不监听）"
        );
    }
    assert!(
        TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok(),
        "探测返回的端口必须真的可用，实际 {port}"
    );
}

/// 端口标记：缺失或损坏都必须安静地退回 `None` —— 绝不能 panic，
/// 也绝不能"猜一个端口去连"（那会连到别人的浏览器上）。
#[test]
fn port_marker_roundtrip_and_tolerates_garbage() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(read_port_marker(dir.path()), None, "没有标记时要返回 None");
    write_port_marker(dir.path(), 9333);
    assert_eq!(read_port_marker(dir.path()), Some(9333), "写进去要能读回来");

    std::fs::write(dir.path().join(PORT_MARKER_FILE), "这不是端口").unwrap();
    assert_eq!(read_port_marker(dir.path()), None, "损坏的标记要返回 None");

    std::fs::write(dir.path().join(PORT_MARKER_FILE), "8080 残留\n").unwrap();
    assert_eq!(
        read_port_marker(dir.path()),
        Some(8080),
        "只取第一个字段，容忍多余内容"
    );
}

/// 槽位锁必须**独占**：否则两个实例会拿到同一个 profile，
/// 而第二个浏览器会因为 Chromium 的 profile 独占锁而静默地不监听端口。
#[cfg(target_os = "windows")]
#[test]
fn slot_lock_is_exclusive() {
    use super::try_lock_slot_file;

    let first = try_lock_slot_file(0).expect("第一次应能取到槽位锁");
    assert!(
        try_lock_slot_file(0).is_none(),
        "同一槽位的第二次加锁必须失败，否则并发实例会共用 profile"
    );
    drop(first);
    let second = try_lock_slot_file(0).expect("句柄释放（等价于进程退出）后应能重新取到");
    drop(second);
    // 测试自己留的锁文件自己收掉：`%TEMP%` 里不该出现"只会被测试创建"的残留
    let _ = std::fs::remove_file(super::slot_lock_path(0));
}

// ── 目标页解析（v1.8.4）──────────────────────────────────────────────
//
// 守的是「浏览器自己插的页不能抢走当前页」。全部是纯函数级的断言：
// 给一个手写的 `/json/list`，看挑出来的是哪一张 —— 不需要真浏览器。

/// 🔴 浏览器自己的内部页**不该**被当成"当前页"。
///
/// 实测场景：Edge 全新 profile 的首次会话里，导航完成后 T+3s 会异步多出
/// `edge://sync-confirmation-dialog/`（「我们现在正在你的所有设备上同步你的浏览数据」），
/// 并且排在 `/json/list` **前面**。旧实现取"第一个 page" ⇒ 紧随其后的
/// `browser_eval` / `browser_click` 全部落到那张弹窗上，模型读到的是弹窗标题。
#[test]
fn default_target_skips_browser_internal_pages() {
    let list = json!([
        {
            "id": "popup",
            "type": "page",
            "url": "edge://sync-confirmation-dialog/",
            "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/popup",
        },
        {
            "id": "mine",
            "type": "page",
            "url": "https://example.com/report",
            "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/page/mine",
        },
    ]);

    let (id, ws) = pick_default_target(list.as_array().unwrap(), None).expect("应能挑到页");
    assert_eq!(id, "mine", "内部页排在前面也不能被选中");
    assert!(ws.ends_with("/mine"), "ws 地址要与挑中的 target 对应，实际 {ws}");
}

/// 会话粘性：记过的那张页优先于列表顺序（多标签页时不左右横跳）。
#[test]
fn remembered_target_wins_over_list_order() {
    const PORT: u16 = 19_991;
    let list = json!([
        {
            "id": "first",
            "type": "page",
            "url": "https://a.example/",
            "webSocketDebuggerUrl": "ws://x/first",
        },
        {
            "id": "mine",
            "type": "page",
            "url": "https://b.example/",
            "webSocketDebuggerUrl": "ws://x/mine",
        },
    ]);
    let list = list.as_array().unwrap();

    // 记忆为空 ⇒ 取真实网页里的第一张
    assert_eq!(pick_default_target(list, None).unwrap().0, "first");

    // 记过之后 ⇒ 只认记忆
    remember_target(PORT, "mine");
    assert_eq!(remembered_target(PORT).as_deref(), Some("mine"));
    assert_eq!(
        pick_default_target(list, remembered_target(PORT).as_deref())
            .unwrap()
            .0,
        "mine",
        "记过的页即使排在后面也必须被选中 —— 否则浏览器插一张页就能拽走整串调用"
    );

    // 记忆按端口隔离：别的端口不该读到这张页
    assert_eq!(remembered_target(PORT + 1), None, "记忆按端口隔离");
}

/// 记的那张页被关掉之后必须安静回退，不能一直指向不存在的 target。
#[test]
fn default_target_falls_back_when_remembered_page_is_gone() {
    let list = json!([
        {
            "id": "alive",
            "type": "page",
            "url": "https://a.example/",
            "webSocketDebuggerUrl": "ws://x/alive",
        },
    ]);
    let (id, _) = pick_default_target(list.as_array().unwrap(), Some("closed")).unwrap();
    assert_eq!(id, "alive", "记忆里的页已消失时要按 URL 重挑，而不是报错或返回它");

    assert!(
        pick_default_target(&[], Some("closed")).is_none(),
        "一张页都没有时返回 None，由调用方报「请打开一个网页」"
    );
}

/// 只有内部页可用时也得能用（否则全新 profile 的首次导航无从下手）；
/// 非 page 与缺 `webSocketDebuggerUrl` 的一律不参与。
#[test]
fn default_target_uses_internal_page_only_as_last_resort() {
    let only_internal = json!([
        {
            "id": "blank",
            "type": "page",
            "url": "about:blank",
            "webSocketDebuggerUrl": "ws://x/blank",
        },
    ]);
    assert_eq!(
        pick_default_target(only_internal.as_array().unwrap(), None)
            .unwrap()
            .0,
        "blank",
        "没有真实网页时内部页也要用"
    );

    let no_page = json!([
        {
            "id": "w",
            "type": "service_worker",
            "url": "https://a.example/sw.js",
            "webSocketDebuggerUrl": "ws://x/w",
        },
    ]);
    assert!(
        pick_default_target(no_page.as_array().unwrap(), None).is_none(),
        "非 page target 从不参与"
    );

    let no_ws = json!([{"id": "x", "type": "page", "url": "https://a.example/"}]);
    assert!(
        pick_default_target(no_ws.as_array().unwrap(), None).is_none(),
        "没有 webSocketDebuggerUrl 的 page 选中了也连不上"
    );
}

/// 内部页判据本身：漏一个前缀就等于"某个浏览器又会抢页"。
#[test]
fn browser_internal_url_classification() {
    assert!(
        !BROWSER_INTERNAL_URL_PREFIXES.is_empty(),
        "判据表不能是空的（否则全部 URL 都会判成真实网页）"
    );
    for url in [
        "about:blank",
        "edge://sync-confirmation-dialog/",
        "edge://settings/profiles",
        "chrome://version/",
        "devtools://devtools/bundled/inspector.html",
        "chrome-extension://abcdef/options.html",
        "view-source:https://example.com/",
    ] {
        assert!(is_browser_internal_url(url), "{url} 应判为浏览器内部页");
    }
    for url in [
        "https://example.com/",
        "http://127.0.0.1:8080/a.html",
        "file:///D:/tmp/a.html",
        "data:text/html,<h1>x</h1>",
    ] {
        assert!(
            !is_browser_internal_url(url),
            "{url} 是真实内容，不该被判为内部页"
        );
    }
}
