use super::*;

/// 本进程占着的槽位，连同**必须活到进程结束**的锁文件句柄。
///
/// 句柄一旦落地就不能再关：关掉等于把槽位让出去，而本进程的浏览器还在用
/// 这个 profile —— 下一个实例会拿到同一个 profile 并撞上 Chromium 的独占锁。
pub(super) static PROFILE_SLOT: std::sync::Mutex<Option<(u32, std::fs::File)>> =
    std::sync::Mutex::new(None);

/// 占一个 profile 槽位：0 号优先，被别的实例占着就往后退到 1..[`PROFILE_SLOT_MAX`]。
///
/// 全被占满时返回 `None`（调用方报错，而不是悄悄共用一个 profile 把对方的
/// 浏览器搞成"端口永远不通"）。
///
/// ## 为什么用锁文件而不是 pid 文件
///
/// 进程消失时内核自动关闭句柄 ⇒ 槽位立刻释放，**不需要任何清理逻辑**，
/// 也不会留下"过期但看起来还在"的标记（pid 文件在崩溃/强杀后会永久留在磁盘上，
/// 下次启动只能靠猜它是否还有效；pid 本身还会被复用，判活天然有歧义）。
pub(super) fn claim_profile_slot() -> Option<u32> {
    let mut guard = PROFILE_SLOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    if let Some((slot, _held)) = guard.as_ref() {
        return Some(*slot);
    }

    for slot in 0..=PROFILE_SLOT_MAX {
        if let Some(file) = try_lock_slot_file(slot) {
            *guard = Some((slot, file));
            return Some(slot);
        }
    }

    None
}

/// 独占打开槽位锁文件；返回的句柄必须一直被持有。
///
/// `share_mode(0)` = 不允许其它句柄同时打开 ⇒ 天然的"谁占着"仲裁，
/// 且进程消失（正常退出 / 崩溃 / 被 taskkill）时由内核释放。
#[cfg(target_os = "windows")]
pub(super) fn try_lock_slot_file(slot: u32) -> Option<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;

    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .share_mode(0)
        .open(slot_lock_path(slot))
        .ok()
}

/// 非 Windows：不做槽位仲裁（本 sidecar 的桌面能力本身就是 Win32 专属），
/// 统一用 0 号槽位。
#[cfg(not(target_os = "windows"))]
pub(super) fn try_lock_slot_file(slot: u32) -> Option<std::fs::File> {
    if slot != 0 {
        return None;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(slot_lock_path(slot))
        .ok()
}

/// 读 profile 里记的调试端口（这个 profile 的浏览器上一次开在哪个端口）。
pub(super) fn read_port_marker(user_data: &std::path::Path) -> Option<u16> {
    let raw = std::fs::read_to_string(user_data.join(PORT_MARKER_FILE)).ok()?;
    raw.split_whitespace().next()?.parse::<u16>().ok()
}

/// 把**实际就绪**的端口写回 profile（写的是真实端口，不是"打算用的端口"）。
pub(super) fn write_port_marker(user_data: &std::path::Path, port: u16) {
    let _ = std::fs::create_dir_all(user_data);
    let _ = std::fs::write(user_data.join(PORT_MARKER_FILE), format!("{port}\n"));
}

/// 端口是否空闲（能本地绑定成功就说明没人占）。
///
/// 用"能不能绑"而不是"能不能连"来判断：要探测的是**任意**监听者
/// （包括我们自己的浏览器、用户自己开的浏览器、别的程序的端口），
/// 而"能不能连"只对已经开着 CDP 的端口成立。
pub(super) fn port_is_free(port: u16) -> bool {
    std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).is_ok()
}

/// 进程级调试端口基准覆盖（CLI `--cdp-port=<N>`）。`0` = 未设置 = 用 [`DEFAULT_BROWSER_PORT`]。
///
/// 用 `0` 当"未设置"哨兵而不是 `Option`：这是个原子量，`0` 不是合法的 TCP 端口，
/// 语义上没有歧义，且免掉一层锁。
static BASE_PORT_OVERRIDE: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// 覆盖本进程的调试端口基准。**只该在进程启动时调一次**（CLI 入口）；
/// 传 `0` 还原默认。常驻模式不调它 ⇒ 基准恒等于 [`DEFAULT_BROWSER_PORT`]。
pub fn set_base_port(port: u16) {
    BASE_PORT_OVERRIDE.store(port, std::sync::atomic::Ordering::Relaxed);
}

/// 本进程的调试端口基准（未覆盖时 = [`DEFAULT_BROWSER_PORT`]）。
pub fn base_port() -> u16 {
    match BASE_PORT_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed) {
        0 => DEFAULT_BROWSER_PORT,
        port => port,
    }
}

/// 按占用情况选一个空闲调试端口。
///
/// 基准端口空闲就用基准端口（单实例时行为与"写死 9222"完全一致）；
/// 被占用就**从随机起点开始往后顺延**，直到找到空闲的 ——
/// 随机起点是为了避免多个实例同时启动时排同一个队（逐个 +1 会让它们
/// 反复撞在同一批端口上）。
///
/// 顺延 [`BROWSER_PORT_PROBE_SPAN`] 个都被占用时返回基准端口，交给上层报错：
/// 报错信息里能看到端口号，比 panic 或返回 0 好得多。
///
/// 基准端口来自 [`base_port`]（`--cdp-port` 可覆盖）。基准靠近 `u16::MAX` 时
/// `saturating_add` 会把候选压到同一个值，探测退化成"只试一次" —— 那种极端取值
/// 本来就装不下 100 个候选，如实退化为"返回基准让上层报错"。
pub(super) fn probe_free_port() -> u16 {
    let base = base_port();
    if port_is_free(base) {
        return base;
    }

    let start = random_port_offset();
    for step in 0..BROWSER_PORT_PROBE_SPAN {
        let offset = (start + step) % BROWSER_PORT_PROBE_SPAN;
        if offset == 0 {
            continue;
        }
        let candidate = base.saturating_add(offset);
        if port_is_free(candidate) {
            return candidate;
        }
    }

    base
}

/// 随机起点（0..[`BROWSER_PORT_PROBE_SPAN`]）。
///
/// 不引入随机数依赖：这里要的只是"不同实例别排同一个队"，时间戳低位异或 pid
/// 再乘一个奇数就够散开了。
pub(super) fn random_port_offset() -> u16 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or(0);
    let mixed = (nanos ^ std::process::id()).wrapping_mul(2_654_435_761);
    ((mixed >> 8) as u16) % BROWSER_PORT_PROBE_SPAN
}

/// 本进程解析出来的浏览器目标（进程内缓存一次，失败时清掉以便重新解析）。
///
/// 缓存是必须的，但**不能只靠它**：真正的"跨进程记忆"是 profile 里的
/// [`PORT_MARKER_FILE`]（下一个进程读它才知道自家浏览器还在不在）。
pub(super) static BROWSER_TARGET: tokio::sync::Mutex<Option<BrowserTarget>> =
    tokio::sync::Mutex::const_new(None);

/// 取本进程的浏览器目标（首次调用解析，之后复用）。
pub(super) async fn instance_browser_target() -> Result<BrowserTarget, AppError> {
    let mut guard = BROWSER_TARGET.lock().await;
    if let Some(target) = guard.as_ref() {
        return Ok(target.clone());
    }
    let target = resolve_browser_target().await?;
    *guard = Some(target.clone());
    Ok(target)
}

/// 忘掉已解析的目标 —— 下一次调用重新占槽位、重新探测端口。
///
/// 用在"浏览器没能在选定的端口上就绪"之后：最常见的原因是那一瞬间端口被
/// 别的实例抢走了，此时唯一正确的动作是下次换一个端口再来，而不是抱着
/// 一个连不上的端口反复失败。
pub(super) async fn forget_browser_target() {
    *BROWSER_TARGET.lock().await = None;
}

/// 解析浏览器目标：占槽位 → 复用同 profile 的现成浏览器 → 否则探测空闲端口。
pub(super) async fn resolve_browser_target() -> Result<BrowserTarget, AppError> {
    let Some(slot) = claim_profile_slot() else {
        return Err(AppError::Storage(format!(
            "并发运行的 MemoChat 实例过多：{} 个浏览器 profile 槽位（0..={PROFILE_SLOT_MAX}）\
             都已被占用。请关掉不用的实例后重试。",
            PROFILE_SLOT_MAX + 1
        )));
    };

    let user_data = profile_dir_for_slot(slot);

    // 这个 profile 的浏览器还活着吗？活着就**直接复用**，不新起一个：
    // profile 相同意味着"I 就是这个浏览器"，再起一个只会被 Chromium 拒绝
    // （转发给已有实例后自杀，端口永不监听）。
    if let Some(recorded) = read_port_marker(&user_data) {
        if port_ready(recorded).await {
            eprintln!(
                "[computeruse][cdp] 复用 profile {} 上已就绪的浏览器（端口 {recorded}，槽位 {slot}）",
                user_data.display()
            );
            return Ok(BrowserTarget {
                port: recorded,
                user_data,
                slot,
            });
        }
    }

    let port = probe_free_port();
    eprintln!(
        "[computeruse][cdp] profile {} 的浏览器不在（槽位 {slot}），选中空闲端口 {port}（基准 {DEFAULT_BROWSER_PORT}，被占用则顺延）",
        user_data.display()
    );
    Ok(BrowserTarget {
        port,
        user_data,
        slot,
    })
}

/// 拉起浏览器调试进程（配置路径优先，否则探测系统 Edge/Chrome）。
///
/// 🔴 **隔离生效时（[`hidden_desktop::isolation_in_effect`]）浏览器必须起在隐藏桌面上。**
/// 这里原本是个裸 `Command::spawn()`：端口不通就弹一个**用户可见**的 Edge/Chrome 窗口，
/// 把"无感测试"直接变成谎言 —— 而调用方（`browser_*` / `cdp:` 元素）根本不需要那扇窗。
///
/// 并且**不做静默降级**：隔离下起不来就报错，不回退到可见窗口。
/// 降级的后果是用户屏幕上真多一个窗口，那正是本方案要消灭的东西；
/// 报错只是让这一次测试失败，两害相权取其轻。
pub(super) async fn launch_browser(target: &BrowserTarget, browser_path: &str) -> AppResult<bool> {
    let port = target.port;
    let user_data = &target.user_data;
    let path = if !browser_path.is_empty() {
        Some(std::path::PathBuf::from(browser_path))
    } else {
        probe_browser_path().await
    };
    let Some(path) = path else {
        return Ok(false);
    };
    if !path.exists() {
        return Ok(false);
    }
    let _ = std::fs::create_dir_all(user_data);
    // 把 profile 落点写进 stderr（Tauri 侧会把它转进应用日志）：
    // "登录态还在不在"「为什么换个位置跑就又要登录」都只能靠这一行查。
    eprintln!(
        "[computeruse][cdp] 启动浏览器：profile {}（槽位 {}，端口 {port}）",
        user_data.display(),
        target.slot
    );
    let args = browser_args(port, user_data);

    if hidden_desktop::isolation_in_effect() {
        let ready = launch_browser_isolated(port, &path, &args).await?;
        if ready {
            write_port_marker(user_data, port);
        }
        return Ok(ready);
    }

    launch_browser_visible(port, &path, &args, user_data).await
}

/// 未启用隔离时的兜底：以**可见窗口**启动浏览器并等待调试端口就绪。
async fn launch_browser_visible(
    port: u16,
    path: &std::path::Path,
    args: &[std::ffi::OsString],
    user_data: &std::path::Path,
) -> AppResult<bool> {
    // 未启用隔离：维持既有行为（可见窗口），但**明确留痕** ——
    // 「用户会看到这个窗口」是已知且被接受的降级，不是一个意外。
    // 走 stderr 而不是新增日志依赖：sidecar 的 stderr 由 Tauri 侧的
    // `ComputerUseClient` 接管并转进应用日志（否则这条提示没人看得见）。
    eprintln!(
        "[computeruse][cdp] 未启用无感隔离，浏览器将以**可见窗口**启动（用户会看到它）：{}。\
         要让测试对用户无感，请设置 MEMOCHAT_ISOLATION_LEVEL=hidden_desktop \
         或用 builtin.desktop.use 的 isolation_launch 启动被测程序。",
        path.display()
    );

    match std::process::Command::new(path).args(args).spawn() {
        Ok(_) => {
            let deadline = std::time::Instant::now() + Duration::from_millis(LAUNCH_WAIT_MS);
            while std::time::Instant::now() < deadline {
                if port_ready(port).await {
                    // 只有端口真就绪了才写标记：标记的含义是"这个端口上确实有
                    // 属于这个 profile 的浏览器"，写早了下次启动会去连一个空端口。
                    write_port_marker(user_data, port);
                    return Ok(true);
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            Ok(false)
        }
        Err(error) => Err(AppError::Network {
            message: format!("启动浏览器调试进程失败：{error}"),
            retryable: true,
        }),
    }
}

/// 在隐藏桌面上拉起浏览器（用户零感知）。
///
/// 用 `CreateProcessW` + `STARTUPINFOW.lpDesktop` 启动，浏览器及其所有 renderer/GPU
/// 子进程都会归属那张桌面。桌面按 `cdp-{port}` 复用（[`hidden_desktop::create_or_reuse`]），
/// 所以反复调用不会累积桌面句柄。
pub(super) async fn launch_browser_isolated(
    port: u16,
    path: &std::path::Path,
    args: &[std::ffi::OsString],
) -> AppResult<bool> {
    let tag = format!("cdp-{port}");
    let desktop = hidden_desktop::create_or_reuse(&tag)?;
    let args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let pid = desktop.launch(path, &args, &[], None)?;

    let deadline = std::time::Instant::now() + Duration::from_millis(ISOLATED_LAUNCH_WAIT_MS);
    while std::time::Instant::now() < deadline {
        if port_ready(port).await {
            eprintln!(
                "[computeruse][cdp] 浏览器已在隐藏桌面 {} 上启动（pid {}），端口 {} 就绪",
                desktop.name(),
                pid,
                port
            );
            return Ok(true);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    // 超时**不**返回 Ok(false)：那会让调用方退化成"请手动启动浏览器"的提示，
    // 把"隔离路径慢/起不来"这个真实原因掩盖掉。进程留着不杀 ——
    // Chromium 冷启动在隐藏桌面上更慢（软渲染），调用方还能用 isolation_status 看画面。
    Err(AppError::Network {
        message: format!(
            "{} 浏览器已在隐藏桌面 {} 上启动（pid {}），但 {ISOLATED_LAUNCH_WAIT_MS}ms 内端口 {port} 未就绪。\
             下一步：用 isolation_status 看该桌面上有没有窗口（有窗口说明是渲染慢，重试即可）。",
            hidden_desktop::ISOLATION_LAUNCH_FAILED_MARKER,
            desktop.name(),
            pid
        ),
        retryable: true,
    })
}

/// 探测系统安装的 Edge/Chrome（Windows 优先，其余平台回退常见路径）。
pub(super) async fn probe_browser_path() -> Option<std::path::PathBuf> {
    let candidates: Vec<String> = {
        #[cfg(target_os = "windows")]
        {
            let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
            let program_files = std::env::var("ProgramFiles").unwrap_or_default();
            let program_files_x86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();
            vec![
                format!("{local}\\Microsoft\\Edge\\Application\\msedge.exe"),
                format!("{program_files}\\Microsoft\\Edge\\Application\\msedge.exe"),
                format!("{program_files_x86}\\Microsoft\\Edge\\Application\\msedge.exe"),
                format!("{local}\\Google\\Chrome\\Application\\chrome.exe"),
                format!("{program_files}\\Google\\Chrome\\Application\\chrome.exe"),
                format!("{program_files_x86}\\Google\\Chrome\\Application\\chrome.exe"),
            ]
        }
        #[cfg(target_os = "macos")]
        {
            vec![
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".to_owned(),
                "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge".to_owned(),
            ]
        }
        #[cfg(target_os = "linux")]
        {
            vec![
                "/usr/bin/google-chrome".to_owned(),
                "/usr/bin/microsoft-edge".to_owned(),
                "/usr/bin/chromium".to_owned(),
            ]
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
        {
            Vec::new()
        }
    };
    candidates
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|p| p.exists())
}

/// GET JSON 响应（短超时）。
pub(super) async fn fetch_json(url: String) -> AppResult<Value> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(1_500))
        .build()
        .map_err(|error| AppError::Network {
            message: format!("CDP HTTP 客户端构建失败：{error}"),
            retryable: false,
        })?;
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|error| AppError::Network {
            message: format!("CDP HTTP 请求失败：{error}"),
            retryable: true,
        })?;
    response
        .json::<Value>()
        .await
        .map_err(|error| AppError::Network {
            message: format!("CDP HTTP 响应解析失败：{error}"),
            retryable: false,
        })
}

