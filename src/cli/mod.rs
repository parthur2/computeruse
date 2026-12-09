//! CLI 模式：`cu.exe -script=<文件>...` 与 `cu.exe -agent=<目录>`（沙箱内命令队列）。
//!
//! 同一可执行文件的第二种模式（第一种是既有的「常驻」：无参数启动，NDJSON over stdio）。
//! 参数面与派分判据见 [`args`]，执行流与退出码见 [`run`]，脚本文件加载见 [`script_file`]。
//!
//! 为什么要有它：脚本引擎（`script_engine`）本身能力完整，但**对模型与命令行都不可达** ——
//! `steps` 只在 sidecar 内部按内联数组吃，宿主 schema 里根本没有它。CLI 把脚本变成
//! **文件**：能版本控制、能被命令行独立跑、能一个进程跑多个脚本；也是后续
//! 「Windows Sandbox 档」在客户机里的执行形态。
//!
//! # 与常驻模式的关系（一条硬不变式）
//!
//! **不带 `-script` 时行为逐字不变**：还是纯 stdio 服务循环，不读 `env::args()` 之外的东西、
//! 不改任何默认值。宿主（MemoChat / LLMFlow）不带参数启动它，这条不变式由
//! `tests/cli_mode.rs` 与 `tests::empty_argv_keeps_the_stdio_loop` 双份钉住。

mod agent;
mod args;
mod run;
mod script_file;

pub use agent::run_agent;
pub use args::{CliArgs, Dispatch, dispatch, parse, usage};
pub use run::{apply_process_context, run};
