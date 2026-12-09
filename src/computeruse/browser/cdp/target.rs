use super::*;

/// 判断调试端口是否已就绪（/json/version 可达）。
pub(super) async fn port_ready(port: u16) -> bool {
    fetch_json(format!("http://127.0.0.1:{port}/json/version"))
        .await
        .is_ok()
}

/// 浏览器的命令行参数（隔离 / 非隔离两条路径**共用**）。
///
/// 抽出来是为了不可能出现"其中一条路径少传了关键 flag"。
///
/// 🔴 `--user-data-dir` **必须写成 `--key=value` 的**单个**参数**。
/// Chromium 的开关解析不接受空格分隔的值：`--user-data-dir <path>` 会被解析成
/// "开关 `user-data-dir`（空值）+ 一个**位置参数** `<path>`"，位置参数会被当成
/// 待打开的目录 ⇒ Edge/Chrome 起一个**目录索引页**、profile 落到默认位置。
/// 实测证据（`tests/tmp_diag` 的 A/B 对照）：`=` 形式 profile 写入 61 个文件、
/// 端口正常监听；空格分隔形式 profile 目录 **0 个文件**，窗口标题是
/// `"...\\diag-b\\ 的索引 和另外 1 个页面"`。
///
/// 而 profile 一旦没隔离，第二次启动就会挂到用户已有的浏览器实例上 ——
/// 既不产生新窗口、也不监听新调试端口（P0 实测坑，方案 §12.4）。
/// 这个失效是**静默**的：看起来"浏览器起来了"，只是端口永远不通。
///
/// - 路径带空格时由 [`super::super::hidden_desktop`] 的 `launch` 负责加引号
///   （它自己拼命令行，不像 `std::process::Command` 会自动处理）。
/// - `--disable-features=CalculateNativeWinOcclusion`：Chromium 检测到窗口被遮挡/不可见时
///   会把内容区置空以省资源，表现就是"黑屏"（配 `--disable-backgrounding-occluded-windows`
///   一起用）。窗口在隐藏桌面上正属于"对用户不可见"，不关掉这个特性就会截到黑帧。
pub(super) fn browser_args(port: u16, user_data: &std::path::Path) -> Vec<std::ffi::OsString> {
    vec![
        format!("--remote-debugging-port={port}").into(),
        format!("--user-data-dir={}", user_data.display()).into(),
        "--no-first-run".into(),
        "--disable-features=CalculateNativeWinOcclusion".into(),
        "--disable-backgrounding-occluded-windows".into(),
        "about:blank".into(),
    ]
}

// ===========================================================================
// 浏览器 profile（身份固定）与调试端口（按占用探测）
// ===========================================================================

/// 浏览器 profile 目录名 / 槽位锁文件名的前缀。
pub(super) const PROFILE_DIR_PREFIX: &str = "memochat-cu-cdp-";

/// 基准调试端口：机器上只有一份 MemoChat 在跑时用它。
pub(super) const DEFAULT_BROWSER_PORT: u16 = 9222;

/// 端口探测范围：基准端口被占用时，往后最多顺延这么多个端口。
pub(super) const BROWSER_PORT_PROBE_SPAN: u16 = 100;

/// 并发槽位上限（0 号槽位就是固定 profile，见 [`profile_name_for_slot`]）。
pub(super) const PROFILE_SLOT_MAX: u32 = 4;

/// profile 里记录"本 profile 的浏览器开在哪个端口"的标记文件。
///
/// 它是**发现**机制而不是缓存：换一个进程后想知道"我这个 profile 的浏览器
/// 是不是还活着、开在哪个端口"，唯一可靠的来源就是这份记录 —— 端口本身就是
/// 变动的，靠猜端口去连必然连到别人的浏览器上（或自己的旧端口上）。
pub(super) const PORT_MARKER_FILE: &str = ".memochat-browser-port";

/// 宿主（MemoChat 主程序）可执行文件路径的环境变量名。
///
/// 与 Tauri 侧 `ComputerUseClient::spawn` 写入的常量**逐字一致**
/// （守卫 `app_path_env_matches_sidecar` 读本文件比对）：改一边不改另一边
/// 既不会编译失败、也不会让任何测试变红，只会让 profile 目录悄悄换成另一套
/// —— 用户看到的现象是"登录态又没了"。
pub const APP_PATH_ENV: &str = "COMPUTERUSE_APP_PATH";

/// 一次浏览器操作的目标：端口 + profile 目录 + 槽位。
#[derive(Clone, Debug)]
pub struct BrowserTarget {
    pub port: u16,
    pub user_data: std::path::PathBuf,
    pub slot: u32,
}

/// 实例标识 = `md5(MemoChat 运行路径)`（32 位小写十六进制）。
///
/// "本地运行路径"指**宿主（MemoChat 主程序）**的可执行文件路径，不是 sidecar
/// 自己的路径：profile 代表的是"用户眼里那份程序"的浏览器身份，用户关心的是
/// "我这份 MemoChat 的登录态"。宿主启动 sidecar 时把路径写进 [`APP_PATH_ENV`]。
///
/// 取不到宿主路径时（测试、手工直跑）退回**自身 exe 所在目录** —— 注意是目录、
/// 不是完整路径：测试可执行文件在 `target/debug/deps/xxx-<编译哈希>.exe` 下，
/// 用完整路径会让**每次重编译都生成一个新 profile 目录**，那正是要消灭的
/// `%TEMP%` 垃圾。再取不到就退回固定串：宁可所有实例共用一个 profile，
/// 也不要让目录名随机漂移（那等于把登录态扔掉）。
pub(super) fn instance_key() -> String {
    let app_path = std::env::var(APP_PATH_ENV).ok();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.to_string_lossy().into_owned()));

    instance_key_from(app_path.as_deref(), exe_dir.as_deref())
}

/// 实例标识的**优先级**（抽成纯函数以便测试钉住，避免测试去改进程环境）。
pub(super) fn instance_key_from(app_path: Option<&str>, exe_dir: Option<&str>) -> String {
    if let Some(raw) = app_path.map(str::trim).filter(|raw| !raw.is_empty()) {
        return md5_hex(raw.as_bytes());
    }

    md5_hex(exe_dir.unwrap_or("unknown").as_bytes())
}

/// md5 → 32 位小写十六进制。
///
/// 单独抽出来是为了能被测试拿标准向量钉住 —— 目录名一旦换算法（或换错库），
/// 后果是**同一份程序的 profile 悄悄换了个目录**，用户看到的是"登录态又没了"，
/// 而没有任何地方会报错。
pub(super) fn md5_hex(bytes: &[u8]) -> String {
    use md5::{Digest, Md5};

    let mut hasher = Md5::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// 槽位对应的名字：目录名与槽位锁文件名**共用这一份**（两处各写一遍必然漂移）。
pub(super) fn profile_name_for_slot(slot: u32) -> String {
    if slot == 0 {
        format!("{PROFILE_DIR_PREFIX}{}", instance_key())
    } else {
        format!("{PROFILE_DIR_PREFIX}{}-{slot}", instance_key())
    }
}

/// 槽位对应的 profile 目录。
pub(super) fn profile_dir_for_slot(slot: u32) -> std::path::PathBuf {
    std::env::temp_dir().join(profile_name_for_slot(slot))
}

/// 槽位锁文件路径（放在 `%TEMP%` 下与 profile 目录同级）。
pub(super) fn slot_lock_path(slot: u32) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("{}.lock", profile_name_for_slot(slot)))
}

/// 浏览器 profile 目录（0 号槽位）：`%TEMP%/memochat-cu-cdp-{md5(MemoChat 运行路径)}`。
///
/// ## 为什么不能按端口命名（曾经的写法，已纠正）
///
/// 原实现是 `memochat-cu-cdp-{port}`，而端口是变动的 ⇒ **每次启动都是全新
/// profile**：上次登录的 cookies / localStorage 全部丢失，旧目录还留在
/// `%TEMP%` 里永不回收（实测单个目录 ~20MB，开关 N 次就是 N 份）。
/// profile 是"浏览器身份"，它的生命周期应该跟着**这一份程序**走。
///
/// ## 为什么用 md5(路径) 而不是直接写路径
///
/// 路径里有 `\`、空格、中文，不能直接做目录名；而且大小写、短路径（8.3）、
/// 尾随分隔符这些写法差异会让"同一份程序"算出两个目录，反而把登录态又劈开。
/// 哈希把路径规范化成一个定长的、文件名安全的值。
///
/// ## 并发实例：`-1`..`-{PROFILE_SLOT_MAX}` 后缀（见 [`claim_profile_slot`]）
///
/// 0 号槽位是固定目录；并行的第二份实例退到 `-1`。**这不是可选的花样**：
/// 实测同一个 `--user-data-dir` 起第二个浏览器（换端口）时，第二个进程
/// `rc=21` 立即退出、端口永不监听（Chromium 的 profile 独占锁），
/// 所以"每实例一个端口"物理上要求"每实例一个 profile"。
pub(super) fn browser_user_data_dir() -> std::path::PathBuf {
    profile_dir_for_slot(0)
}

/// 「本进程上一条指令落在哪张页上」——按端口记。
///
/// ## 为什么需要它
///
/// `target_id` 缺省时如果永远按「`/json/list` 的第一个 page」选页，
/// **浏览器自己**新开的页就会把位置抢走。实测（Edge 全新 profile 的首次会话）：
/// 导航完成后 T+3s，浏览器异步多出一张 `edge://sync-confirmation-dialog/`
/// （标题「我们现在正在你的所有设备上同步你的浏览数据」）并且排在列表**前面**，
/// 于是紧接着的 `browser_eval` / `browser_click` 全部落到那张弹窗上 ——
/// 模型拿到的是弹窗标题，然后开始对着它猜页面内容。
///
/// 记「上次用过的那张」＝ 会话粘性：同一串操作天然落在同一张页上，
/// 浏览器半路插页也拽不走它。页被关掉后的陈旧值由 [`pick_default_target`] 兜住
/// （找不到就按 URL 重挑，并把新选中的写回来，不会留脏值）。
pub(super) static LAST_TARGET_BY_PORT: std::sync::Mutex<Option<Vec<(u16, String)>>> =
    std::sync::Mutex::new(None);

/// 浏览器**自己的**界面页（内部页），不是用户要操作的内容。
///
/// 挑默认页时这些排最后：它们随时可能被浏览器异步插进来（同步弹窗、恢复上次会话、
/// `about:blank` 初始页、扩展页…），一旦被当成"当前页"，模型读到的就是浏览器的
/// 界面文案而不是网页内容。
pub(super) const BROWSER_INTERNAL_URL_PREFIXES: &[&str] = &[
    "about:",
    "edge://",
    "chrome://",
    "devtools://",
    "chrome-extension://",
    "view-source:",
];

/// 该 URL 是否属于浏览器自身的界面（而非真实网页）。
pub(super) fn is_browser_internal_url(url: &str) -> bool {
    BROWSER_INTERNAL_URL_PREFIXES
        .iter()
        .any(|prefix| url.starts_with(prefix))
}

/// 从一个 target 里取出 `(id, webSocketDebuggerUrl)`；缺任一项即不可用。
pub(super) fn target_pair(target: &Value) -> Option<(String, String)> {
    let id = target.get("id").and_then(Value::as_str)?.to_owned();
    let ws = target
        .get("webSocketDebuggerUrl")
        .and_then(Value::as_str)?
        .to_owned();
    Some((id, ws))
}

/// 记下这个端口「上次用过的那张页」。
///
/// 映射只随端口数增长（有界），不需要淘汰。
pub(super) fn remember_target(port: u16, target_id: &str) {
    if target_id.is_empty() {
        return;
    }
    let mut guard = LAST_TARGET_BY_PORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entries = guard.get_or_insert_with(Vec::new);
    match entries.iter_mut().find(|(known, _)| *known == port) {
        Some(entry) => entry.1 = target_id.to_owned(),
        None => entries.push((port, target_id.to_owned())),
    }
}

/// 读这个端口「上次用过的那张页」的 target id（没有则 `None`）。
pub(super) fn remembered_target(port: u16) -> Option<String> {
    let guard = LAST_TARGET_BY_PORT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()?
        .iter()
        .find(|(known, _)| *known == port)
        .map(|(_, target_id)| target_id.clone())
}

/// 从 `/json/list` 里挑一个默认目标页，返回 `(target_id, webSocketDebuggerUrl)`。
///
/// 优先级（越靠前越优先）：
/// 1. `remembered` —— 本进程上一条指令用过的那张页（见 [`LAST_TARGET_BY_PORT`]）；
/// 2. 真实网页（URL 不以 [`BROWSER_INTERNAL_URL_PREFIXES`] 里任一前缀开头）；
/// 3. 其余（浏览器内部页）—— 只在没有别的选择时才用。
///
/// 🔴 第 2 条**不是**锦上添花：侧车刚起（记忆为空，例如 MemoChat 重启而复用
/// 上一次留下的浏览器）时，列表里可能已经挂着浏览器自己的内部页，而
/// `/json/list` 的顺序由浏览器决定，**不保证**把真实网页排前面 ——
/// 只按顺序取就会稳定地选中错的那张。
pub(super) fn pick_default_target(list: &[Value], remembered: Option<&str>) -> Option<(String, String)> {
    let pages: Vec<&Value> = list
        .iter()
        .filter(|target| target.get("type").and_then(Value::as_str) == Some("page"))
        .collect();

    if let Some(wanted) = remembered {
        if let Some(pair) = pages
            .iter()
            .copied()
            .find(|target: &&Value| target.get("id").and_then(Value::as_str) == Some(wanted))
            .and_then(target_pair)
        {
            return Some(pair);
        }
    }

    pages
        .iter()
        .copied()
        .filter(|target: &&Value| {
            target
                .get("url")
                .and_then(Value::as_str)
                .map(|url| !is_browser_internal_url(url))
                .unwrap_or(false)
        })
        .find_map(target_pair)
        .or_else(|| pages.iter().copied().find_map(target_pair))
}

