use super::*;

// ─── 桌面句柄包装 ────────────────────────────────────────────────

/// 一张隐藏桌面。
///
/// `close()` 消费 `self`，同时 `Drop` 也会兜底关闭 —— 两条路径由
/// `closed` 标志互斥，不会重复 `CloseDesktop`（桌面句柄泄漏会累积到会话上限）。
pub struct HiddenDesktop {
    /// 桌面名（不含窗口站前缀），如 `MemoTest-1234`
    name: String,
    /// 建桌面时用的 tag（已过滤 + 截断，见 [`HiddenDesktop::create`]）。
    ///
    /// 单独存一份而不是从 `name` 反推：`name` 尾部带 `-{pid}` 后缀，而 tag 自身
    /// 也可能含 `-`，从字符串反推会歧义。`create_or_reuse` 按它判"是不是同一类桌面"。
    tag: String,
    /// `lpDesktop` 要的完整形式：`WinSta0\<name>`
    full_name: String,
    /// `HDESK` 的裸指针值。存 `isize` 而非 `HDESK`，因为 `HDESK` 不实现 `Send`/`Sync`，
    /// 而桌面对象本身是进程内共享、跨线程可用的（只要访问权限够）。
    handle: isize,
    /// 绑定的被测进程 pid（`launch` 时记录，`close` 时按整棵树杀）
    pids: Mutex<Vec<u32>>,
    /// 本桌面**启动过**的可执行文件名（小写，取 `file_name` 而非全路径）。
    ///
    /// 存在的唯一理由是补 [`Self::reap_targets`] 的漏 —— 见那里的长注释。
    /// 用文件名而非全路径，是因为要杀的往往是**同名但不同路径**的进程
    /// （`System32\notepad.exe` 存根 → `WindowsApps\...\Notepad\Notepad.exe` 真身）。
    launched_exe_names: Mutex<Vec<String>>,
    /// 是否已关闭
    closed: AtomicBool,
    /// 关桌面时间戳（毫秒，排查用）
    closed_at: AtomicI64,
}

impl HiddenDesktop {
    /// 在 `WinSta0` 内新建一张隐藏桌面。
    ///
    /// `tag` 只用于人读的名字（会补上当前进程 id 避免并发重名）。
    #[cfg(target_os = "windows")]
    pub fn create(tag: &str) -> AppResult<Self> {
        use windows::Win32::System::StationsAndDesktops::{CreateDesktopW, DESKTOP_CONTROL_FLAGS};
        use windows::core::{HSTRING, PCWSTR};

        let safe_tag: String = tag
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .take(24)
            .collect();
        let safe_tag = if safe_tag.is_empty() {
            "MemoTest".to_owned()
        } else {
            safe_tag
        };
        let name = format!("{safe_tag}-{}", std::process::id());

        let hdesk = unsafe {
            CreateDesktopW(
                &HSTRING::from(name.as_str()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                DESKTOP_ALL_ACCESS,
                None,
            )
        }
        .map_err(|e| {
            AppError::Storage(format!(
                "[isolation_unavailable] 创建隐藏桌面 WinSta0\\{name} 失败: {e}"
            ))
        })?;

        Ok(Self {
            full_name: format!("WinSta0\\{name}"),
            name,
            tag: safe_tag,
            handle: hdesk.0 as isize,
            pids: Mutex::new(Vec::new()),
            launched_exe_names: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            closed_at: AtomicI64::new(0),
        })
    }

    #[cfg(not(target_os = "windows"))]
    pub fn create(_tag: &str) -> AppResult<Self> {
        Err(AppError::Storage(
            "[isolation_unavailable] 隐藏桌面仅支持 Windows".to_owned(),
        ))
    }

    /// 桌面名（不含窗口站前缀）。
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 建桌面时用的 tag（`create_or_reuse` 的复用键）。
    pub fn tag(&self) -> &str {
        &self.tag
    }

    /// `lpDesktop` 形式：`WinSta0\<name>`。
    pub fn full_name(&self) -> &str {
        &self.full_name
    }

    /// 是否已关闭。
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// 已记录的被测进程 pid。
    pub fn pids(&self) -> Vec<u32> {
        self.pids.lock().map(|v| v.clone()).unwrap_or_default()
    }

    #[cfg(target_os = "windows")]
    fn hdesk(&self) -> windows::Win32::System::StationsAndDesktops::HDESK {
        windows::Win32::System::StationsAndDesktops::HDESK(self.handle as *mut std::ffi::c_void)
    }

    /// 启动一个程序并把它放到这张桌面上。
    ///
    /// 返回 pid。`envs` 为空则继承当前进程环境（走 `None`，不构造环境块）。
    #[cfg(target_os = "windows")]
    pub fn launch(
        &self,
        exe: &Path,
        args: &[String],
        envs: &[(String, String)],
        cwd: Option<&Path>,
    ) -> AppResult<u32> {
        if self.is_closed() {
            return Err(AppError::Storage(format!(
                "[isolation_violation] 桌面 {} 已关闭，不能在其上启动进程",
                self.name
            )));
        }

        let exe_wide = Self::utf16z_path(exe);
        let mut cmdline_wide = Self::build_cmdline(exe, args);

        // 🔴 `CreateProcessW` 的 `lpEnvironment` 是**完整替换**语义，不是「追加」——
        // 只把 `envs` 那几个键塞进去，被测程序就丢掉 `PATH` / `SystemRoot` /
        // `USERPROFILE` / `LOCALAPPDATA`（`dirs::data_local_dir()` 直接返回 `None`，
        // WebView2 连 profile 目录都算不出来）。所以要显式做「父环境 ∪ 覆盖项」，
        // 见 [`child_env_block`]。
        let env_wide = child_env_block(envs).unwrap_or_default();

        // `_desktop_wide` 必须活到 `CreateProcessW` 返回（`si.lpDesktop` 指向它）。
        let (_desktop_wide, cwd_wide, si) = Self::build_startup_info(&self.full_name, cwd);

        let pi = Self::create_process_on_desktop(
            &exe_wide,
            &mut cmdline_wide,
            &env_wide,
            cwd_wide.as_deref(),
            &si,
            &self.name,
            &exe.display().to_string(),
        )?;

        // 父进程侧不再需要这两个句柄；子进程自己持有。
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(pi.hThread);
            let _ = windows::Win32::Foundation::CloseHandle(pi.hProcess);
        }

        let pid = pi.dwProcessId;
        self.record_launch(pid, exe);
        Ok(pid)
    }

    /// `Path` → NUL 结尾的 UTF-16（`CreateProcessW` 的参数格式）。
    #[cfg(target_os = "windows")]
    fn utf16z_path(p: &Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    /// 拼 `CreateProcessW` 的命令行：argv[0]=exe，其余按 MSVCRT 规则引用，NUL 结尾。
    #[cfg(target_os = "windows")]
    fn build_cmdline(exe: &Path, args: &[String]) -> Vec<u16> {
        let utf16z = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        // CreateProcessW 的 lpCommandLine 必须是**可写**缓冲区，且第一段要被当作 argv[0]。
        //
        // 🔴 每个参数都要按 MSVCRT 规则引用后才能拼。`std::process::Command` 会自动做这件事，
        // 我们这里是手拼命令行 —— 漏了引用，带空格的参数（典型：`C:\Users\John Doe\...`、
        // 任何 `--user-data-dir=` 路径）就会被目标程序当成**两个**参数。
        // 后果是静默的：Chromium 会把多余的那段当位置参数（打开成目录索引页），
        // profile 落到默认位置，调试端口再也不通。
        let mut cmdline = format!("\"{}\"", exe.display());
        for a in args {
            cmdline.push(' ');
            cmdline.push_str(&quote_arg(a));
        }
        utf16z(&cmdline)
    }

    /// 准备 `STARTUPINFOW`（含 `lpDesktop`）及需保持存活的宽字符串缓冲。
    #[cfg(target_os = "windows")]
    fn build_startup_info(
        full_name: &str,
        cwd: Option<&Path>,
    ) -> (
        Vec<u16>,
        Option<Vec<u16>>,
        windows::Win32::System::Threading::STARTUPINFOW,
    ) {
        use windows::Win32::System::Threading::STARTUPINFOW;
        use windows::core::PWSTR;

        let utf16z = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
        let mut desktop_wide = utf16z(full_name);
        let cwd_wide = cwd.map(|p| utf16z(&p.to_string_lossy()));

        let mut si = STARTUPINFOW::default();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        // 🔴 这一行就是"用户看不见"的全部来源：进程及其所有子窗口归属该桌面。
        si.lpDesktop = PWSTR(desktop_wide.as_mut_ptr());
        (desktop_wide, cwd_wide, si)
    }

    /// 调 `CreateProcessW` 起进程，返回 `PROCESS_INFORMATION`（父侧关句柄在调用方）。
    #[cfg(target_os = "windows")]
    fn create_process_on_desktop(
        exe_wide: &[u16],
        cmdline_wide: &mut [u16],
        env_wide: &[u16],
        cwd_wide: Option<&[u16]>,
        si: &windows::Win32::System::Threading::STARTUPINFOW,
        desktop_name: &str,
        exe_display: &str,
    ) -> AppResult<windows::Win32::System::Threading::PROCESS_INFORMATION> {
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::System::Threading::{
            CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
        };
        use windows::core::{PCWSTR, PWSTR};

        let mut pi = PROCESS_INFORMATION::default();
        unsafe {
            CreateProcessW(
                PCWSTR(exe_wide.as_ptr()),
                PWSTR(cmdline_wide.as_mut_ptr()),
                None,
                None,
                BOOL(0),
                PROCESS_CREATION_FLAGS(0),
                if env_wide.is_empty() {
                    None
                } else {
                    Some(env_wide.as_ptr() as *const std::ffi::c_void)
                },
                match cwd_wide {
                    Some(w) => PCWSTR(w.as_ptr()),
                    None => PCWSTR::null(),
                },
                si,
                &mut pi,
            )
        }
        .map_err(|e| {
            AppError::Storage(format!(
                "[isolation_launch_failed] 在隐藏桌面 {desktop_name} 上启动 {exe_display} 失败: {e}"
            ))
        })?;
        Ok(pi)
    }

    /// 记录本次启动：pid + 镜像名（小写，供 `reap_targets` 在关桌面时补杀）。
    #[cfg(target_os = "windows")]
    fn record_launch(&self, pid: u32, exe: &Path) {
        if let Ok(mut v) = self.pids.lock() {
            v.push(pid);
        }
        // 记下镜像名（小写）。`reap_targets` 靠它在关桌面时补杀
        // "不是启动器子孙、但确实是它拉起来的"进程。
        if let Some(n) = exe.file_name().and_then(|n| n.to_str()) {
            let n = n.to_ascii_lowercase();
            if let Ok(mut v) = self.launched_exe_names.lock() {
                if !v.iter().any(|x| x == &n) {
                    v.push(n);
                }
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn launch(
        &self,
        _exe: &Path,
        _args: &[String],
        _envs: &[(String, String)],
        _cwd: Option<&Path>,
    ) -> AppResult<u32> {
        Err(AppError::Storage(
            "[isolation_unavailable] 隐藏桌面仅支持 Windows".to_owned(),
        ))
    }

    /// 在**专用线程**上切到本桌面后执行闭包。
    ///
    /// 为什么必须是新线程：`SetThreadDesktop` 一旦调用，该线程就绑定到那张桌面，
    /// **且不能再改绑**（官方约束）。所以每次调用都开一个新线程，用完即弃。
    ///
    /// `SetThreadDesktop` 只切换"当前线程属于哪张桌面"，**用户屏幕不受任何影响**。
    pub fn run_on_desktop<T, F>(&self, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        #[cfg(target_os = "windows")]
        {
            use windows::Win32::System::StationsAndDesktops::{HDESK, SetThreadDesktop};

            if self.is_closed() {
                return Err(AppError::Storage(format!(
                    "[isolation_violation] 桌面 {} 已关闭",
                    self.name
                )));
            }

            let raw = self.handle;
            let (tx, rx) = std::sync::mpsc::channel::<Result<T, String>>();
            std::thread::spawn(move || {
                let hd = HDESK(raw as *mut std::ffi::c_void);
                if let Err(e) = unsafe { SetThreadDesktop(hd) } {
                    let _ = tx.send(Err(format!(
                        "[isolation_violation] SetThreadDesktop({}) 失败: {e}",
                        raw
                    )));
                    return;
                }
                let _ = tx.send(Ok(f()));
            });

            rx.recv()
                .map_err(|_| AppError::Storage("隐藏桌面工作线程异常退出".to_owned()))?
                .map_err(AppError::Storage)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = f;
            Err(AppError::Storage(
                "[isolation_unavailable] 隐藏桌面仅支持 Windows".to_owned(),
            ))
        }
    }

    /// 枚举本桌面上的**顶层窗口**。
    ///
    /// 用 `EnumDesktopWindows` 而不是 `EnumWindows` —— 后者只枚举**调用线程所在桌面**的窗口，
    /// 在用户桌面的线程上永远看不到隐藏桌面的窗口。
    pub fn windows(&self) -> AppResult<Vec<DesktopWindow>> {
        #[cfg(target_os = "windows")]
        {
            if self.is_closed() {
                return Ok(Vec::new());
            }
            Ok(enum_desktop_windows_raw(self.handle))
        }
        #[cfg(not(target_os = "windows"))]
        {
            Ok(Vec::new())
        }
    }

    /// 本桌面上"看起来像主窗口"的那个（可见 + 面积最大）。
    pub fn main_window(&self) -> Option<DesktopWindow> {
        self.windows()
            .ok()?
            .into_iter()
            .filter(DesktopWindow::is_plausible_main)
            .max_by_key(DesktopWindow::area)
    }

    /// 轮询等待主窗口出现（`timeout_ms` 内）。
    ///
    /// 大多数 GUI 程序启动后 1~3 秒建窗；Chromium 系会先建若干不可见消息窗口，
    /// 所以判据是"可见 + 面积过线"，不是"有窗口"。
    pub fn wait_for_main_window(&self, timeout_ms: u64) -> Option<DesktopWindow> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            if let Some(w) = self.main_window() {
                return Some(w);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }

    /// 等**指定 pid** 的主窗口出现；超时后回退成"本桌面最大的可见窗口"。
    ///
    /// 为什么需要按 pid 挑：桌面是可复用的（[`create_or_reuse`]），同一张桌面上
    /// 可能同时有上一个用例留下的窗口。纯按面积取最大，会在"新程序的主窗口比旧的小"
    /// 时把**旧窗口**当成刚启动的那个 —— 后续 click / 截图全会打到错误的程序上，
    /// 而且不会报错。
    ///
    /// 回退的理由：有些程序的主窗口不由被 `launch` 的那个进程持有（启动器/包装器
    /// 先 fork 再退出，如部分 Store 版应用与 Electron 包装层）。宁可退回"最大窗口"
    /// 也不要返回 `None` —— `None` 会让模型以为程序没起来。
    pub fn wait_for_main_window_of(&self, pid: u32, timeout_ms: u64) -> Option<DesktopWindow> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
        loop {
            let wins = self.windows().unwrap_or_default();
            if let Some(w) = wins
                .iter()
                .filter(|w| w.is_plausible_main() && w.pid == pid)
                .max_by_key(|w| w.area())
            {
                return Some(w.clone());
            }
            if std::time::Instant::now() >= deadline {
                return wins
                    .into_iter()
                    .filter(DesktopWindow::is_plausible_main)
                    .max_by_key(DesktopWindow::area);
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
    }

    /// 某个 hwnd 是否属于本桌面。
    pub fn owns(&self, hwnd: isize) -> bool {
        self.windows()
            .map(|ws| ws.iter().any(|w| w.hwnd == hwnd as i64))
            .unwrap_or(false)
    }

    /// 关桌面时真正要杀的 pid 集合 = 记录的启动 pid ∪ **本桌面上同名可执行文件的窗口 pid**。
    ///
    /// ## 为什么不能只杀 `launch` 记录的 pid（实测抓到的真缺陷）
    ///
    /// 2026-09-16 实测：跑完一轮集成测试后，用户桌面上（不可见）**残留 12 个
    /// `Notepad.exe`，每个约 120 MB**，全部 `MainWindowHandle = 0`、父进程已退出。
    /// 可执行文件是 `WindowsApps\Microsoft.WindowsNotepad_.../Notepad/Notepad.exe`。
    ///
    /// 链条：我们 launch 的是 `C:\Windows\System32\notepad.exe`，那是个**存根/激活器**，
    /// 它通过 AppModel broker 激活打包版 Notepad 之后**自己退出**。于是
    /// - 记录的 pid 是存根的，存根一死，`taskkill /T` 找不到任何东西；
    /// - 真身与存根**不是父子关系**（broker 激活）→ `/T` 天生抓不到。
    ///
    /// 一句话：**"按父子关系清理"对"启动器与真身分离"的程序结构性失效**。
    /// §12.4 记的"未观察到 Chromium 孤儿进程"只是运气好（Chromium 是真子进程）。
    ///
    /// ## 判据为什么是"镜像名"而不是"桌面上所有进程"
    ///
    /// 隐藏桌面上必然还有系统窗口（`UAC Input Indicator`、`CiceroUIWndFrame`、
    /// `MSCTFIME UI` —— 见 §12.4）。`CiceroUIWndFrame` / `MSCTFIME UI` 属于
    /// `ctfmon.exe`，**杀掉会破坏用户的输入法**。所以绝不能"桌面上有几个杀几个"。
    ///
    /// 用"镜像名 ∈ 我们 launch 过的镜像名"同时满足两头：
    /// - **够**：打包应用的真身与存根**同名**（`Notepad.exe`），能命中；
    /// - **安全**：`ctfmon.exe` / `consent.exe` 之类不在清单里，绝不会被误杀。
    ///
    /// 取不到镜像名（受保护进程）→ 当**不匹配**处理：宁可漏杀，绝不误杀。
    ///
    /// 必须在 `CloseDesktop` **之前**调用 —— 桌面一关，窗口就枚举不到了。
    pub fn reap_targets(&self) -> Vec<u32> {
        let mut targets = self.pids();
        let names = self
            .launched_exe_names
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default();
        if names.is_empty() {
            return targets;
        }
        for w in self.windows().unwrap_or_default() {
            if targets.contains(&w.pid) {
                continue;
            }
            if let Some(n) = process_image_name(w.pid) {
                if names.iter().any(|x| x == &n) {
                    targets.push(w.pid);
                }
            }
        }
        targets
    }

    /// 杀掉本桌面上记录的所有进程树，然后关闭桌面。
    ///
    /// 顺序不可颠倒：`CloseDesktop` 不杀进程，先关桌面只会让窗口悬空。
    pub fn close(&self) {
        // 🔴 采集清单必须在置 `closed` **之前**：`reap_targets` → `windows()` →
        // `run_on_desktop()`，而后者会拒绝已关闭的桌面（返回 `Err`）——
        // 先置位会让 `reap_targets` 静默拿到**空清单**，表现成"只杀了启动 pid"。
        // 这不是假想：第一版就是这么写的，实测漏掉 12 个 Notepad，
        // 而 `reap_targets` 的单元测试照样全绿（它直接调、没走 `close`）。
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let targets = self.reap_targets();
        if self.closed.swap(true, Ordering::SeqCst) {
            // 并发关闭：让抢到的那个线程去杀，它采集到的集合与我们相同。
            return;
        }
        kill_process_trees(&targets);
        #[cfg(target_os = "windows")]
        unsafe {
            let _ = windows::Win32::System::StationsAndDesktops::CloseDesktop(self.hdesk());
        }
        self.closed_at
            .store(now_ms(), std::sync::atomic::Ordering::SeqCst);
    }

    /// 关闭时间戳（毫秒，0 = 未关闭）。
    pub fn closed_at(&self) -> i64 {
        self.closed_at.load(Ordering::SeqCst)
    }
}

impl Drop for HiddenDesktop {
    fn drop(&mut self) {
        // 兜底：调用方忘了 `close()` 时也不留桌面句柄（句柄泄漏会累积到会话上限）。
        // 采集在置位之前，理由与 `close()` 完全相同。
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let targets = self.reap_targets();
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        kill_process_trees(&targets);
        #[cfg(target_os = "windows")]
        unsafe {
            let _ = windows::Win32::System::StationsAndDesktops::CloseDesktop(self.hdesk());
        }
        self.closed_at.store(now_ms(), Ordering::SeqCst);
    }
}
