use super::*;


// ─── 用户桌面观测 ────────────────────────────────────────────────

/// 用户桌面的三项可观测基线。
///
/// 这三项就是"用户没被影响"的可验证定义（P0 探针用的也是它们，方案 §12.1）：
/// 前台窗口、光标位置、用户桌面顶层窗口总数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct UserDesktopBaseline {
    /// `GetForegroundWindow()` 的 hwnd
    pub foreground_hwnd: isize,
    /// 光标 x
    pub cursor_x: i32,
    /// 光标 y
    pub cursor_y: i32,
    /// 用户桌面顶层窗口总数（`EnumWindows`）
    pub window_count: usize,
}

/// 采样一次用户桌面基线。
pub fn user_desktop_baseline() -> UserDesktopBaseline {
    let (x, y) = cursor_pos();
    UserDesktopBaseline {
        foreground_hwnd: foreground_hwnd(),
        cursor_x: x,
        cursor_y: y,
        window_count: user_window_count(),
    }
}

/// 当前前台窗口 hwnd（0 = 无）。
#[cfg(target_os = "windows")]
pub fn foreground_hwnd() -> isize {
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as isize }
}

#[cfg(not(target_os = "windows"))]
pub fn foreground_hwnd() -> isize {
    0
}

/// 用户桌面顶层窗口总数。
#[cfg(target_os = "windows")]
pub fn user_window_count() -> usize {
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::EnumWindows;

    unsafe extern "system" fn cb(_h: HWND, lp: LPARAM) -> BOOL {
        let c = &mut *(lp.0 as *mut usize);
        *c += 1;
        BOOL(1)
    }

    let mut c: usize = 0;
    let _ = unsafe { EnumWindows(Some(cb), LPARAM(&mut c as *mut usize as isize)) };
    c
}

#[cfg(not(target_os = "windows"))]
pub fn user_window_count() -> usize {
    0
}

// ─── 无感哨兵 ────────────────────────────────────────────────────

/// 哨兵累计结果。
#[derive(Debug, Clone, Serialize)]
pub struct SentinelReport {
    /// 采样次数
    pub samples: usize,
    /// 违规次数（**能归因到我们**的那些）
    pub violations: usize,
    /// 前几条违规描述（每条都带 hwnd / 坐标，便于定位）
    pub first_violations: Vec<String>,
    /// 待观察次数（**无法归因**的异常信号，不计入 `is_clean`）
    pub advisories: usize,
    /// 前几条待观察描述
    pub first_advisories: Vec<String>,
    /// 起始基线
    pub baseline: UserDesktopBaseline,
    /// 结束时的观测值
    pub final_state: UserDesktopBaseline,
    /// 前台窗口是否变过（用户自己切窗口也会变，只作参考不作判据）
    pub foreground_moved: bool,
    /// 用户桌面窗口总数增量（>0 说明有窗口建到了用户桌面上，是硬违规）
    pub window_count_delta: i64,
    /// 采样间隔（毫秒）
    pub interval_ms: u64,
}

impl SentinelReport {
    /// 是否零违规。**这是"无感"的机器判据**。
    ///
    /// 只看**能归因到我们**的两项：注入类违规 + 用户桌面窗口数增加。
    /// 不看 `advisories` —— 那些信号无法断定是谁造成的。
    pub fn is_clean(&self) -> bool {
        self.violations == 0 && self.window_count_delta <= 0
    }
}

/// 无感哨兵：测试期间起一个采样线程，把"用户没被影响"从声称变成可验证。
///
/// ## 硬违规（必须为 0，都能**归因到我们**）
/// - 某一刻的**前台窗口**属于某张隐藏桌面 → 抢了用户的前台焦点
/// - **用户桌面顶层窗口总数变多** → 窗口建到了用户桌面上
///
/// ## 待观察（`advisories`，不计入判定）
/// - **光标移动后落在某个隐藏桌面窗口的矩形内**
///
/// 为什么它只能算待观察：**两张桌面各有独立的坐标空间**，用户光标与被测窗口
/// 落在同一个 `(x,y)` 纯属巧合；而且用户自己动鼠标是完全正常的 ——
/// 靠"看光标"根本无法区分"用户动了自己的鼠标"与"我们动了用户的鼠标"。
///
/// 🔴 实测教训（2026-09-16）：早期版本把这条当**硬违规**，结果在用户光标
/// **一动没动**（基线与终态 `cursor` 完全相同、三项目标全一致）的情况下报了 5 次
/// 违规 —— 纯假阳性。把无法归因的信号当违规，会让"无感"这个命题**永远无法被证成**，
/// 比不测更糟。
///
/// 也不把"光标坐标变了"当违规：用户自己在动鼠标也会变，那样会满天假红。
pub struct Sentinel {
    stop: Arc<AtomicBool>,
    acc: Arc<Mutex<SentinelAcc>>,
    handle: Option<std::thread::JoinHandle<()>>,
    interval_ms: u64,
    baseline: UserDesktopBaseline,
}

struct SentinelAcc {
    samples: usize,
    violations: usize,
    first: Vec<String>,
    advisories: usize,
    first_adv: Vec<String>,
}

impl Sentinel {
    /// 起哨兵。`interval_ms` 建议 50（方案 §6.9 的口径）。
    pub fn start(interval_ms: u64) -> Self {
        let baseline = user_desktop_baseline();
        let stop = Arc::new(AtomicBool::new(false));
        let acc = Arc::new(Mutex::new(SentinelAcc {
            samples: 0,
            violations: 0,
            first: Vec::new(),
            advisories: 0,
            first_adv: Vec::new(),
        }));

        let stop_t = stop.clone();
        let acc_t = acc.clone();
        let handle = std::thread::spawn(move || {
            Self::sentinel_loop(&stop_t, &acc_t, baseline, interval_ms);
        });

        Self {
            stop,
            acc,
            handle: Some(handle),
            interval_ms,
            baseline,
        }
    }

    /// 把本轮采样结果累加进累计器（每类最多留 8 条样本）。
    fn acc_add(acc: &Mutex<SentinelAcc>, local: Vec<String>, local_adv: Vec<String>) {
        if let Ok(mut a) = acc.lock() {
            a.samples += 1;
            for msg in local {
                a.violations += 1;
                if a.first.len() < 8 {
                    a.first.push(msg);
                }
            }
            for msg in local_adv {
                a.advisories += 1;
                if a.first_adv.len() < 8 {
                    a.first_adv.push(msg);
                }
            }
        }
    }

    /// 哨兵采样循环：每 `interval_ms` 采一次用户桌面基线，直至 `stop` 置位。
    fn sentinel_loop(
        stop: &Arc<AtomicBool>,
        acc: &Arc<Mutex<SentinelAcc>>,
        baseline: UserDesktopBaseline,
        interval_ms: u64,
    ) {
        let mut last_count = baseline.window_count;
        let mut last_cursor = (baseline.cursor_x, baseline.cursor_y);
        while !stop.load(Ordering::SeqCst) {
            let mut local: Vec<String> = Vec::new();
            let mut local_adv: Vec<String> = Vec::new();

            if foreground_is_isolated() {
                local.push(format!(
                    "前台窗口落在了隐藏桌面上（hwnd=0x{:x}）",
                    foreground_hwnd()
                ));
            }

            // 坐标类观测：**只有光标动过**才可能与我们有关。
            // 静止的光标不是证据（实测就是靠这一点假阳性）。
            // 即便动过也只算"待观察" —— 用户自己在动鼠标是最正常的事，
            // 光标的移动无法归因到我们。详见 `Sentinel` 的文档。
            let (cx, cy) = cursor_pos();
            if (cx, cy) != last_cursor && point_hits_isolated_window(cx, cy) {
                local_adv.push(format!("光标移动到隐藏桌面窗口范围内（{cx},{cy}）"));
            }
            last_cursor = (cx, cy);

            let n = user_window_count();
            if n > last_count {
                local.push(format!(
                    "用户桌面窗口总数增加：{last_count} → {n}（有窗口建到了用户桌面上）"
                ));
            }
            last_count = n;

            Self::acc_add(acc, local, local_adv);

            std::thread::sleep(std::time::Duration::from_millis(interval_ms));
        }
    }

    /// 起始基线。
    pub fn baseline(&self) -> UserDesktopBaseline {
        self.baseline
    }

    /// 停止并取报告。
    pub fn finish(mut self) -> SentinelReport {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let (samples, violations, first, advisories, first_adv) = self
            .acc
            .lock()
            .map(|a| {
                (
                    a.samples,
                    a.violations,
                    a.first.clone(),
                    a.advisories,
                    a.first_adv.clone(),
                )
            })
            .unwrap_or((0, 0, Vec::new(), 0, Vec::new()));
        let final_state = user_desktop_baseline();
        SentinelReport {
            samples,
            violations,
            first_violations: first,
            advisories,
            first_advisories: first_adv,
            baseline: self.baseline,
            final_state,
            foreground_moved: final_state.foreground_hwnd != self.baseline.foreground_hwnd,
            window_count_delta: final_state.window_count as i64
                - self.baseline.window_count as i64,
            interval_ms: self.interval_ms,
        }
    }
}

// ─── 哨兵挂起（进程内，供工具按测试区间起停）────────────────────

/// 进程内当前挂着的哨兵。
///
/// 🔴 **为什么必须挂在 sidecar 进程里，而不是另起一个独立进程**：
/// 三条判据有两条要靠 [`REGISTRY`]（"前台窗口是否属于隐藏桌面"、
/// "光标是否落在隐藏桌面的窗口内"），而注册表是**进程级**的 ——
/// 独立进程里的哨兵看到的是空注册表，那两条会**静默退化成永远为假**，
/// 剩下"窗口总数变多"一条。一个每次都报"无违规"的哨兵比没有哨兵更坏。
static SENTINEL: OnceLock<Mutex<Option<Sentinel>>> = OnceLock::new();

fn sentinel_slot() -> &'static Mutex<Option<Sentinel>> {
    SENTINEL.get_or_init(|| Mutex::new(None))
}

/// 起哨兵，返回起始基线。已经有一个在跑就把它换掉（旧的那个先停）。
pub fn sentinel_start(interval_ms: u64) -> Result<UserDesktopBaseline, String> {
    let s = Sentinel::start(interval_ms);
    let baseline = s.baseline();
    let mut slot = sentinel_slot()
        .lock()
        .map_err(|e| format!("[isolation_unavailable] 哨兵槽锁失败: {e}"))?;
    // 旧哨兵的 `Drop` 不会停线程（`Sentinel` 没有 Drop 实现），
    // 所以显式 `finish()` 一下再丢弃，避免留下一个永远在采样的孤儿线程。
    if let Some(old) = slot.take() {
        let _ = old.finish();
    }
    *slot = Some(s);
    Ok(baseline)
}

/// 停哨兵并取报告；没在跑就是 `None`。
pub fn sentinel_stop() -> Option<SentinelReport> {
    let taken = sentinel_slot()
        .lock()
        .ok()
        .and_then(|mut slot| slot.take());
    taken.map(Sentinel::finish)
}

/// 哨兵是否在跑。
pub fn sentinel_running() -> bool {
    sentinel_slot()
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(false)
}

