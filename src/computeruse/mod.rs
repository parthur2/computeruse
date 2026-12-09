//! computeruse 模块——桌面自动化实现（独立 sidecar 版本）。
//!
//! 相比 LLMFlow 源实现，已移除依赖宿主应用的模块：
//! - `bridge`（dioxus document::eval）
//! - `vendor`（dioxus AssetHandler + wry）
//! - `platform`（死代码）
//! - `browser::embedded`（wry / 宿主 websearch，见 browser/mod.rs）

/// A-63 桌面断言（OCR 文本 / 窗口状态 / 元素存在，自动重试）。
pub mod assert;
pub mod automation;
/// A-61 computeruse 浏览器操作（外置 CDP，独立于 web_search）。
pub mod browser;
/// 剪贴板读写（`clipboard_get` / `clipboard_set`）。
pub mod clipboard;
/// A-63 WebView2 CDP DOM 穿透（ui_tree source=cdp 读/操作 WebView 页面 DOM）。
pub mod cdp_dom;
/// 交互第 4 优先级通道：`PostMessage` 定向投递（不碰光标、不需要窗口可见）。
pub mod direct_message;
pub mod display_manager;
/// 权限提升模块：Windows UAC 提权支持。
pub mod elevation;
mod encoding;
mod git;
/// 无感测试隔离底座：`WinSta0` 内的隐藏桌面（`CreateDesktopW` + `lpDesktop`）。
pub mod hidden_desktop;
/// 进程级隔离 id：派生出隐藏桌面 tag 与 WebView2 profile 名（CLI 模式设置）。
pub mod isolation_id;
pub mod input_control;
/// OCR 进程内引擎（ONNX Runtime 检测 + 识别 + 表格组装，不依赖外部解释器）。
pub mod ocr;
pub mod ocr_adapter;
pub mod parent_guard;
/// A-41 批次 C：后台进程管理器（l_proc_* 底座）。
pub mod process;
/// A-63 录制回放（回放计划解析 resolve + 验证 verify）。
pub mod replay;
pub mod screen_capture;
/// A-61 完整 JSONL 脚本引擎（r_c_use run_script 统一入口，R3）。
pub mod script_engine;
/// 自身防护：宿主注入的 PID 名单（自身 + 子进程）一律不许被操控。
pub mod self_guard;
mod search;
/// 系统进程枚举与终止（被测程序级；与 `process` 模块的「命令进程」分工见模块头）。
pub mod sys_process;
mod terminal;
/// A-63 UIA 元素树（get_ui_tree + find_element_by_id + element_id 定位）。
pub mod uia;
pub mod window_manager;
mod workspace;

pub use assert::{
    DesktopAssertKind, DesktopAssertRequest, DesktopAssertResult, run_desktop_assert,
};
pub use elevation::{ElevationResult, is_elevated, run_elevated, run_elevated_string};
pub use encoding::{
    FileTextMeta, Newline, decode_to_string, detect, detect_newline, encode_string, is_binary,
};
pub use git::{
    GitGlobalConfig, git_add_commit, git_apply_identity, git_branch, git_branch_delete,
    git_branch_new, git_checkout, git_commit, git_commit_allow_empty, git_current_branch, git_diff,
    git_ensure_identity, git_fetch_all, git_init, git_init_branch, git_log, git_merge, git_push,
    git_reset_hard, git_status, git_worktree_add, git_worktree_add_existing, git_worktree_list,
    git_worktree_remove, is_git_empty, is_git_repo, is_same_git_repo,
};
pub use process::{
    is_elevated as process_is_elevated, is_permission_error, permission_error_hint, start_elevated,
};
pub use replay::{
    ReplayPlan, ReplayResolvedStep, ReplayVerifyResult, resolve_replay_step, verify_replay,
};
pub use script_engine::{DesktopAutomationConfig, ScriptLimits, ScriptResult, execute_script};
pub use search::{
    ExtStats, FileListStats, FileMeta, ListFilesOptions, ListFilesResult, RegexEngine,
    SearchOptions, SearchOutput, SearchReport, format_list_files_json, format_list_files_result,
    grep_search, list_files_with_meta, search_content,
};
pub use terminal::{decode_command_output, decode_command_output_tagged, run_controlled_command};
pub use uia::{UiElement, UiTreeResult, find_element_by_id, get_ui_tree, snapshot_for_assert};
pub use workspace::{FileChange, FileChangeStatus, FileEntry, SearchResult, WorkspaceService};
