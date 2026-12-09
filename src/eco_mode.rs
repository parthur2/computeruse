//! 效率模式（Efficiency mode / EcoQoS）—— sidecar 进程自报（Windows）
//!
//! 任务管理器「状态」列那片**绿色叶子** = 两件事同时成立：
//!
//! 1. 基础优先级降到 **Idle**：`SetPriorityClass(IDLE_PRIORITY_CLASS)`
//! 2. QoS 档位切到 **EcoQoS**：`SetProcessInformation(ProcessPowerThrottling)`，
//!    `ControlMask` 与 `StateMask` **都**置 `PROCESS_POWER_THROTTLING_EXECUTION_SPEED`
//!    （`ControlMask` 选机制、`StateMask` 说开关；置 0 = 关 = HighQoS）
//!
//! 只做第 2 条时叶子常常不出现 —— 微软文档写明未显式开启时系统用自己的启发式
//! 推断 QoS 档位。两条一起做才有确定结果，见
//! [`tests::efficiency_mode_is_read_back_from_the_kernel`]（它回读内核状态，
//! 不靠人眼看任务管理器）。
//!
//! ## ⚠️ 代价写在这（自动化进程尤其要算清楚）
//!
//! 本进程干的是**桌面自动化**：截屏、输入注入、等待窗口出现。效率模式会
//! **降频 + 优先跑能效核 + 排在调度队尾**，直接后果是：
//!
//! - 单次操作延迟变大（尤其是 `screenshots` 抓帧这类 CPU 密集活）；
//! - 「等到某个窗口出现」的轮询间隔被拉长，肉眼可见地变肉；
//! - 这些子进程（脚本 CLI 的 `cmd` / `powershell`）也会继承 Idle 优先级。
//!
//! 之所以仍然**默认开**：sidecar 绝大多数时间是在**等**宿主下发请求，
//! 属于典型的后台进程，正是 EcoQoS 文档说的适用对象（省电、安静、少抢前台资源）。
//! 觉得自动化变慢就设环境变量 `MEMOCHAT_ECO_MODE=0` 后重启宿主
//! （宿主拉起 sidecar 时环境是继承的，设一次两边都生效）。

/// 关闭效率模式的环境变量（与宿主 `win_ecoqos` 共用同一个名字）。
pub const ECO_MODE_ENV: &str = "MEMOCHAT_ECO_MODE";

/// 环境变量里哪些值算「关掉效率模式」（不区分大小写）。
fn disabled_by_env() -> bool {
    matches!(
        std::env::var(ECO_MODE_ENV)
            .ok()
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref(),
        Some("0") | Some("off") | Some("false") | Some("no")
    )
}

/// 给**当前进程**挂上效率模式（Idle 优先级 + EcoQoS）。
///
/// `Ok(true)` = 挂上了；`Ok(false)` = 被 `MEMOCHAT_ECO_MODE` 关掉；
/// `Err(_)` = 系统调用失败，**调用点必须出声**（静默失败的表现是
/// 「代码写了，任务管理器却没有叶子」）。
pub fn enable_for_current_process() -> Result<bool, String> {
    if disabled_by_env() {
        return Ok(false);
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, SetProcessInformation, IDLE_PRIORITY_CLASS,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        };

        unsafe {
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            };
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                &state as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
            .map_err(|e| format!("SetProcessInformation(ProcessPowerThrottling) 失败：{e}"))?;

            SetPriorityClass(GetCurrentProcess(), IDLE_PRIORITY_CLASS)
                .map_err(|e| format!("SetPriorityClass(IDLE_PRIORITY_CLASS) 失败：{e}"))?;
        }
        Ok(true)
    }
    #[cfg(not(windows))]
    {
        // EcoQoS 是 Windows 11 才有的 QoS 档位；其它平台没有对应开关，
        // 明确返回 false 而不是假装成功（「成功」会让人以为叶子该出现）。
        Ok(false)
    }
}

/// 撤销效率模式（回到系统默认：HighQoS + Normal 优先级）。自检专用。
pub fn disable_for_current_process() -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, SetPriorityClass, SetProcessInformation, NORMAL_PRIORITY_CLASS,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        };

        unsafe {
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: 0, // 关 = HighQoS
            };
            SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                &state as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
            .map_err(|e| format!("SetProcessInformation(ProcessPowerThrottling) 撤销失败：{e}"))?;

            SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS)
                .map_err(|e| format!("SetPriorityClass(NORMAL_PRIORITY_CLASS) 撤销失败：{e}"))?;
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// 重活期间临时解除限速的守卫：作用域结束自动把效率模式装回去。
///
/// 放出去时是空守卫（什么都不改）。
pub struct EcoSuspend {
    restore: bool,
}

impl Drop for EcoSuspend {
    fn drop(&mut self) {
        if self.restore {
            let _ = enable_for_current_process();
        }
    }
}

/// 临时解除限速（关 EcoQoS + 回 Normal 优先级），作用域结束自动还原。
///
/// 🔴 为什么需要它：sidecar 默认挂着效率模式（省电、安静、少抢前台资源），
/// 但**纯 CPU 密集**的活在限速下会被拖慢一个数量级 —— 实测 OCR 抽一张真实
/// 单据：限速 22.6s / 正常 2.9s。Python 版 OCR 跑在**子进程**里，
/// 只继承了 Idle 优先级、没继承 EcoQoS 限速，所以一直比进程内快 3 倍。
/// 现在 OCR 进了本进程，就必须自己把这个差额补回来。
///
/// 还原是**作用域结束自动做**的（Drop）⇒ sidecar 空闲时仍然是省电状态。
/// 返回：守卫对象（放在栈上即可）。
pub fn suspend_for_heavy_work() -> EcoSuspend {
    if disabled_by_env() || !efficiency_mode_is_active() {
        return EcoSuspend { restore: false };
    }
    EcoSuspend {
        restore: disable_for_current_process().is_ok(),
    }
}

/// 回读内核里本进程的效率模式状态 —— 自检专用。
///
/// 两条都要成立：QoS 的 `StateMask` 含 EXECUTION_SPEED，且基础优先级是 Idle。
pub fn efficiency_mode_is_active() -> bool {    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{
            GetCurrentProcess, GetPriorityClass, GetProcessInformation, IDLE_PRIORITY_CLASS,
            PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling,
        };

        unsafe {
            let mut state: PROCESS_POWER_THROTTLING_STATE = std::mem::zeroed();
            state.Version = PROCESS_POWER_THROTTLING_CURRENT_VERSION;
            let got = GetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                &mut state as *mut _ as *mut std::ffi::c_void,
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
            .is_ok();
            let eco_qos = got
                && state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
                && state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0;
            // `GetPriorityClass` 返回裸 u32，而常量是 `PROCESS_CREATION_FLAGS` 新类型
            let idle = GetPriorityClass(GetCurrentProcess()) == IDLE_PRIORITY_CLASS.0;
            eco_qos && idle
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 环境变量是**进程级**的，而 cargo 默认并行跑测试 —— 一条测试把
    /// `MEMOCHAT_ECO_MODE` 设成 0，同进程里另一条就可能读到「已关闭」。
    /// （实测踩到：这条锁加上之前，回读测试偶发报「没设环境变量却返回未开启」。）
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 🔴 真守卫：开了之后回读内核确认两条都成立。
    /// 收尾必须撤销 —— 否则测试进程（以及它拉起的一切）永久停在 Idle。
    #[test]
    fn efficiency_mode_is_read_back_from_the_kernel() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(ECO_MODE_ENV);

        assert!(
            !efficiency_mode_is_active(),
            "测试开始时本进程不应处于效率模式（有别的测试没撤销？）"
        );

        match enable_for_current_process() {
            Ok(true) => {}
            Ok(false) => panic!("没设 {ECO_MODE_ENV} 却返回未开启（非 Windows 平台？）"),
            Err(err) => panic!("开启效率模式失败：{err}"),
        }
        assert!(
            efficiency_mode_is_active(),
            "开启后回读不到效率模式：QoS StateMask 或优先级至少有一条没落地"
        );

        disable_for_current_process().expect("撤销效率模式失败");
        assert!(
            !efficiency_mode_is_active(),
            "撤销后仍处于效率模式，测试进程会被永久降优先级"
        );
    }

    /// 环境变量开关必须真的能关掉（这是唯一的自救入口，静默失效最恶劣）。
    #[test]
    fn the_env_switch_actually_disables_it() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        let saved = std::env::var(ECO_MODE_ENV).ok();
        std::env::set_var(ECO_MODE_ENV, "0");
        let off = enable_for_current_process();
        std::env::set_var(ECO_MODE_ENV, "OFF"); // 大小写不敏感
        let off_upper = enable_for_current_process();

        match saved {
            Some(v) => std::env::set_var(ECO_MODE_ENV, v),
            None => std::env::remove_var(ECO_MODE_ENV),
        }

        assert_eq!(off, Ok(false), "{ECO_MODE_ENV}=0 应关闭效率模式");
        assert_eq!(off_upper, Ok(false), "{ECO_MODE_ENV} 应大小写不敏感");
    }

    /// 启动路径必须真的调用它 —— 只加模块不接线等于功能不存在。
    #[test]
    fn the_sidecar_enables_it_at_startup() {
        let src = std::fs::read_to_string(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
        )
        .expect("读 main.rs 失败");
        assert!(
            src.contains("eco_mode::enable_for_current_process"),
            "main.rs 里找不到效率模式的调用点：模块在但没接线，任务管理器不会有叶子"
        );
    }

    /// 🔴 重活守卫必须**真的解除限速**，而且**作用域结束必须还原**。
    ///
    /// 不还原 = sidecar 永久停在 Normal 优先级（叶子消失，等于把省电特性改掉了）；
    /// 不解除 = OCR 在限速下慢 8 倍（真实单据 22.6s vs 2.9s）。
    #[test]
    fn heavy_work_guard_lifts_and_restores_efficiency_mode() {
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var(ECO_MODE_ENV);

        enable_for_current_process().expect("开启效率模式失败");
        assert!(
            efficiency_mode_is_active(),
            "前置条件不成立：效率模式没开起来"
        );

        {
            let _suspend = suspend_for_heavy_work();
            assert!(
                !efficiency_mode_is_active(),
                "重活期间仍在限速：OCR 会被拖慢一个数量级"
            );
        }
        assert!(
            efficiency_mode_is_active(),
            "作用域结束后没还原效率模式：sidecar 会永久停在 Normal 优先级"
        );

        disable_for_current_process().expect("收尾撤销失败");
    }
}
