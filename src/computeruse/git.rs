use std::{path::Path, process::Command};

use serde::{Deserialize, Serialize};

use super::decode_command_output;
use crate::common::{AppError, AppResult};

/// A-24 B4：全局 Git 配置（非敏感部分，存 memories `global/git/*`；gitea token 存钥匙串）。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GitGlobalConfig {
    pub user_name: String,
    pub user_email: String,
    pub server_url: String,
    pub default_remote: String,
    /// 新建分支默认前缀（未设置用 config `git.branch.prefix`，兜底 "feature/"）。
    pub branch_prefix: String,
}

pub fn git_status(root: &Path) -> AppResult<String> {
    run_git(root, &["status", "--short"])
}

/// A-24：在目录初始化本地 git 仓库（`git init`，幂等）。
pub fn git_init(root: &Path) -> AppResult<String> {
    run_git(root, &["init"])
}

/// A-26 P1：在目录初始化本地 git 仓库并指定初始分支（`git init -b <branch>`，幂等）。
pub fn git_init_branch(root: &Path, branch: &str) -> AppResult<String> {
    match run_git(root, &["init", "-b", branch]) {
        Ok(output) => Ok(output),
        // 旧版 git 不支持 `-b` 时回退 `git init`（后续以 current_branch 探测真实分支）。
        Err(_) => run_git(root, &["init"]),
    }
}

/// A-26：探测目录当前分支（`git symbolic-ref --short HEAD`；非 git/失败返回 None）。
pub fn git_current_branch(root: &Path) -> Option<String> {
    run_git(root, &["symbolic-ref", "--short", "HEAD"])
        .ok()
        .map(|output| output.trim().to_owned())
        .filter(|branch| !branch.is_empty())
}

/// A-26 P2：`git worktree add -b <branch> <path> <base>`（新建独立工作区）。
pub fn git_worktree_add(root: &Path, branch: &str, path: &Path, base: &str) -> AppResult<String> {
    run_git(
        root,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            path.to_str().unwrap_or_default(),
            base,
        ],
    )
}

/// A-30 M2：将已存在目录绑定为既有分支的 worktree（`git worktree add <path> <branch>`）。
/// `--force` 允许目录已存在且非空（S4/S6 场景：项目目录回绑为 worktree checkout）。
pub fn git_worktree_add_existing(root: &Path, branch: &str, path: &Path) -> AppResult<String> {
    run_git(
        root,
        &[
            "worktree",
            "add",
            "--force",
            path.to_str().unwrap_or_default(),
            branch,
        ],
    )
}

/// A-26 P2：工作区列表（`git worktree list`）。
pub fn git_worktree_list(root: &Path) -> AppResult<String> {
    run_git(root, &["worktree", "list"])
}

/// A-26 P3：移除工作区（`git worktree remove --force <path>`）。
pub fn git_worktree_remove(root: &Path, path: &Path) -> AppResult<String> {
    run_git(
        root,
        &[
            "worktree",
            "remove",
            "--force",
            path.to_str().unwrap_or_default(),
        ],
    )
}

/// A-26 P3：删除已合并分支（`git branch -d <branch>`）。
pub fn git_branch_delete(root: &Path, branch: &str) -> AppResult<String> {
    run_git(root, &["branch", "-d", branch])
}

/// A-26 P3：把工作区分支合并回当前分支（`git merge --no-edit <branch>`）。
pub fn git_merge(root: &Path, branch: &str) -> AppResult<String> {
    run_git(root, &["merge", "--no-edit", branch])
}
pub fn git_diff(root: &Path) -> AppResult<String> {
    run_git(root, &["diff", "--no-ext-diff"])
}
pub fn git_log(root: &Path, count: usize) -> AppResult<String> {
    let count = count.to_string();
    run_git(root, &["log", "--oneline", "-n", &count])
}

/// 分支列表（`git branch`：当前分支带 `*`）。
pub fn git_branch(root: &Path) -> AppResult<String> {
    run_git(root, &["branch", "--list"])
}

/// 创建并切换到新分支（名称可带前缀；已存在则直接切换）。
pub fn git_branch_new(root: &Path, name: &str) -> AppResult<String> {
    let args = ["checkout", "-b", name];
    match run_git(root, &args) {
        Ok(output) => Ok(output),
        // 分支已存在 → 直接切换（幂等）。
        Err(_) => run_git(root, &["checkout", name]),
    }
}

/// 切换分支。
pub fn git_checkout(root: &Path, name: &str) -> AppResult<String> {
    run_git(root, &["checkout", name])
}

/// 提交（已暂存内容；消息经调用方审批/校验）。
pub fn git_commit(root: &Path, message: &str) -> AppResult<String> {
    run_git(root, &["commit", "-m", message])
}

/// 推送到指定远程（默认 origin）。失败时返回 stderr 供 UI/工具提示。
pub fn git_push(root: &Path, remote: &str) -> AppResult<String> {
    let remote = if remote.trim().is_empty() {
        "origin"
    } else {
        remote.trim()
    };
    run_git(root, &["push", remote])
}

/// 在项目本地配置 git 身份（不动全局 user.name/email）。
pub fn git_apply_identity(root: &Path, name: &str, email: &str) -> AppResult<String> {
    if !name.is_empty() {
        run_git(root, &["config", "user.name", name])?;
    }
    if !email.is_empty() {
        run_git(root, &["config", "user.email", email])?;
    }
    Ok("identity configured".to_owned())
}

/// A-30 S4/S6：确保仓库有本地提交身份；缺失时写入默认身份（LLMFlow），
/// 保证自动初始化的首提交可执行（`git config user.name` 读取生效值，空则回填本地）。
pub fn git_ensure_identity(root: &Path) -> AppResult<String> {
    let name = run_git(root, &["config", "user.name"])
        .map(|output| output.trim().to_owned())
        .unwrap_or_default();
    if name.is_empty() {
        run_git(root, &["config", "user.name", "LLMFlow"])?;
        run_git(root, &["config", "user.email", "llmflow@local"])?;
        return Ok("default identity configured".to_owned());
    }
    Ok(name)
}

// ─── A-30 M2：Git 真相源辅助函数 ─────────────────────────────────

/// A-30：判断两路径是否属于**同一个 git 仓库**（主 checkout 或 worktree 均可）。
///
/// 比较 `git rev-parse --git-common-dir`（common 目录 = 主仓库 `.git`）；
/// 主 checkout 与它的 worktree 共享同一 common 目录 → true；独立仓库 → false。
pub fn is_same_git_repo(path_a: &Path, path_b: &Path) -> bool {
    match (git_common_dir(path_a), git_common_dir(path_b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// A-30：路径是否为 git 仓库（`.git` 目录或 worktree 元数据存在）。
pub fn is_git_repo(path: &Path) -> bool {
    git_common_dir(path).is_some()
}

/// A-30：git 仓库是否**空**（无任何提交）。非 git 路径也视为空。
pub fn is_git_empty(path: &Path) -> bool {
    run_git(path, &["rev-parse", "--verify", "HEAD"]).is_err()
}

/// A-30：拉取全部远程引用（`git fetch --all`）。
pub fn git_fetch_all(root: &Path) -> AppResult<String> {
    run_git(root, &["fetch", "--all"])
}

/// A-30：硬重置到指定提交（`git reset --hard <target>`，回滚合并用）。
pub fn git_reset_hard(root: &Path, target: &str) -> AppResult<String> {
    run_git(root, &["reset", "--hard", target])
}

/// A-30：暂存全部改动并提交（`git add -A` + `git commit`）。
/// 无改动时 `commit` 报 "nothing to commit" → 容错返回该提示而非错误。
pub fn git_add_commit(root: &Path, message: &str) -> AppResult<String> {
    run_git(root, &["add", "-A"])?;
    match run_git(root, &["commit", "-m", message]) {
        Ok(output) => Ok(output),
        Err(_) => Ok("nothing to commit".to_owned()),
    }
}

/// A-30：空仓库场景补空提交（`git commit --allow-empty`），使初始分支成为真实 ref。
/// S4/S6 空项目导入后 main 分支仍 unborn，`git worktree add ... main` 会失败，需此兜底。
pub fn git_commit_allow_empty(root: &Path, message: &str) -> AppResult<String> {
    run_git(root, &["commit", "--allow-empty", "-m", message])
}

/// 解析 git 仓库的 common 目录（主 checkout 的 `.git`；worktree 指向主仓库 `.git`）。
/// git 输出可能是相对路径（如主 checkout 的 `.git`），此时相对**被探测的仓库根**解析，
/// 再规范化（canonicalize）以便与绝对路径形态统一比较。
fn git_common_dir(path: &Path) -> Option<std::path::PathBuf> {
    let output = run_git(path, &["rev-parse", "--git-common-dir"]).ok()?;
    let raw = output.trim();
    if raw.is_empty() {
        return None;
    }
    let candidate = std::path::PathBuf::from(raw);
    let absolute = if candidate.is_absolute() {
        candidate
    } else {
        path.join(candidate)
    };
    Some(absolute.canonicalize().unwrap_or(absolute))
}

fn run_git(root: &Path, arguments: &[&str]) -> AppResult<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(root)
        .output()
        .map_err(filesystem_error)?;
    if output.status.success() {
        Ok(decode_command_output(&output.stdout))
    } else {
        Err(AppError::Filesystem(decode_command_output(&output.stderr)))
    }
}

fn filesystem_error(error: std::io::Error) -> AppError {
    AppError::Filesystem(error.to_string())
}
#[allow(dead_code)] // A-40 lint cleanup: reserved API for upcoming threads
fn utf8_error(error: std::string::FromUtf8Error) -> AppError {
    AppError::Filesystem(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::{
        git_add_commit, git_commit_allow_empty, git_init, git_init_branch, git_worktree_add,
        is_git_empty, is_same_git_repo,
    };
    use crate::common::AppResult;

    /// 创建带本地身份的临时 git 仓库（提交需要 user.name/email）。
    fn temp_repo(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "llmflow-git-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        git_init_branch(&dir, "main").expect("init -b main");
        let identity = std::process::Command::new("git")
            .args(["config", "user.name", "test"])
            .current_dir(&dir)
            .output()
            .expect("name");
        assert!(identity.status.success(), "set user.name");
        let identity = std::process::Command::new("git")
            .args(["config", "user.email", "test@local"])
            .current_dir(&dir)
            .output()
            .expect("email");
        assert!(identity.status.success(), "set user.email");
        dir
    }

    /// M2-T9：`is_git_empty` —— 无提交仓库 → true；有提交 → false。
    #[test]
    fn git_is_empty_detects_unborn_repo() {
        let dir = temp_repo("empty");
        assert!(is_git_empty(&dir), "init 后无提交 → 空仓库");
        git_commit_allow_empty(&dir, "initial").expect("allow-empty commit");
        assert!(!is_git_empty(&dir), "有提交后 → 非空仓库");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// 空仓库补空提交后 main 分支成为真实 ref（S4/S6 空项目导入的回归保护）。
    #[test]
    fn git_allow_empty_commit_materializes_main() {
        let dir = temp_repo("materialize");
        git_commit_allow_empty(&dir, "chore: empty initial commit").expect("commit");
        let branch = super::git_current_branch(&dir).expect("current branch");
        assert_eq!(branch, "main", "main 分支应已诞生");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    /// M2-T8：`is_same_git_repo` —— worktree 与主仓库同仓库 → true；独立仓库 → false。
    #[test]
    fn git_same_repo_detects_worktree_and_independent() {
        let main_dir = temp_repo("same-main");
        // 主仓库需要一个初始提交，worktree add 才有可检出 ref。
        git_commit_allow_empty(&main_dir, "initial").expect("main commit");

        // 从主仓库创建 worktree → 同仓库。
        let wt = std::env::temp_dir().join(format!(
            "llmflow-git-same-wt-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        git_worktree_add(&main_dir, "feature/x", &wt, "main").expect("worktree add");
        assert!(
            is_same_git_repo(&main_dir, &wt),
            "主 checkout 与其 worktree 应同仓库"
        );

        // 独立仓库 → 不同仓库。
        let other = temp_repo("same-other");
        git_commit_allow_empty(&other, "initial").expect("other commit");
        assert!(
            !is_same_git_repo(&main_dir, &other),
            "独立仓库应判定为不同仓库"
        );

        std::fs::remove_dir_all(&main_dir).expect("cleanup");
        std::fs::remove_dir_all(&wt).expect("cleanup");
        std::fs::remove_dir_all(&other).expect("cleanup");
    }

    /// S4/S6：`git_add_commit` 在空仓库不报错（容错 "nothing to commit"）。
    #[test]
    fn git_add_commit_tolerates_empty_repo() -> AppResult<()> {
        let dir = temp_repo("addcommit");
        let result = git_add_commit(&dir, "nothing to stage")?;
        assert_eq!(result, "nothing to commit", "空仓库 add+commit 应容错");
        std::fs::remove_dir_all(&dir).expect("cleanup");
        Ok(())
    }

    #[test]
    fn git_init_creates_local_repo() {
        // A-24 B：`git init` 在目录创建本地仓库（幂等）。
        let root = std::env::temp_dir().join(format!("llmflow-gitinit-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("root");
        let result = git_init(&root).expect("git init");
        assert!(root.join(".git").exists(), "应创建 .git：{result}");
        // 幂等：再次 init 不报错。
        git_init(&root).expect("git init again");
        std::fs::remove_dir_all(&root).expect("cleanup");
    }
}
