//! 插件 crate 内部路径安全模块——与主 crate `security::PathScope` 保持兼容的子集。
//! 供 workspace 模块使用。

use std::path::{Path, PathBuf};

use crate::common::{AppError, AppResult};

#[derive(Debug, Clone)]
pub struct PathScope {
    root: PathBuf,
    unrestricted: bool,
    extra_roots: Vec<PathBuf>,
}

impl PathScope {
    pub fn new(root: &Path) -> AppResult<Self> {
        let root = root
            .canonicalize()
            .map_err(|e| AppError::Filesystem(e.to_string()))?;
        if !root.is_dir() {
            return Err(AppError::Filesystem(
                "project root must be a directory".to_owned(),
            ));
        }
        Ok(Self {
            root,
            unrestricted: false,
            extra_roots: Vec::new(),
        })
    }

    pub fn with_extra_roots(mut self, extra_roots: Vec<PathBuf>) -> Self {
        for root in extra_roots {
            let canonical = root.canonicalize().unwrap_or(root);
            if !self.extra_roots.contains(&canonical) {
                self.extra_roots.push(canonical);
            }
        }
        self
    }

    pub fn with_workspace_roots(root: &Path, extra_roots: Vec<PathBuf>) -> AppResult<Self> {
        Self::new(root).map(|scope| scope.with_extra_roots(extra_roots))
    }

    pub fn unrestricted_with_root(root: PathBuf) -> Self {
        Self {
            root,
            unrestricted: true,
            extra_roots: Vec::new(),
        }
    }

    pub fn unrestricted() -> Self {
        Self {
            root: PathBuf::new(),
            unrestricted: true,
            extra_roots: Vec::new(),
        }
    }

    /// 返回根目录引用。
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn resolve(&self, requested: &Path) -> AppResult<PathBuf> {
        if self.unrestricted {
            if requested.is_absolute() {
                return Ok(requested.to_path_buf());
            }
            let base = if self.root.as_os_str().is_empty() {
                std::env::current_dir()
                    .map_err(|e| AppError::Filesystem(e.to_string()))?
            } else {
                self.root.clone()
            };
            return Ok(base.join(requested));
        }
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        let canonical = candidate
            .canonicalize()
            .map_err(|e| AppError::Filesystem(e.to_string()))?;
        if canonical == self.root {
            return Ok(canonical);
        }
        if canonical.starts_with(&self.root) {
            return Ok(canonical);
        }
        for extra in &self.extra_roots {
            if canonical.starts_with(extra) {
                return Ok(canonical);
            }
        }
        Err(AppError::Filesystem(format!(
            "path traversal blocked: {} is outside allowed roots",
            requested.display()
        )))
    }

    /// 解析路径用于创建新文件（**已存在的最近祖先**必须在范围内，最终组件可不存在）。
    pub fn resolve_for_create(&self, requested: &Path) -> AppResult<PathBuf> {
        if self.unrestricted {
            if requested.is_absolute() {
                return Ok(requested.to_path_buf());
            }
            let base = if self.root.as_os_str().is_empty() {
                std::env::current_dir()
                    .map_err(|e| AppError::Filesystem(e.to_string()))?
            } else {
                self.root.clone()
            };
            return Ok(base.join(requested));
        }
        let candidate = if requested.is_absolute() {
            requested.to_path_buf()
        } else {
            self.root.join(requested)
        };
        // 只需验证**最深的已存在祖先**在范围内。
        //
        // 🔴 为什么不能只看直接父目录：`nested/new.txt` 的 `nested` 可能还不存在
        // —— 这是正常用法（`apply()` 自己会 `create_dir_all`，见 `workspace.rs`）。
        // 父目录不存在时退到 `resolve()`，它会对**完整路径**做 `canonicalize`，
        // 而 Windows 对"中间目录不存在"的路径返回 os error 3（ERROR_PATH_NOT_FOUND），
        // 于是"在新目录里建文件"这条路永远走不通 —— 表现为
        // `workspace.rs::creates_new_file_after_safe_proposal` 长期失败。
        let anchor = Self::deepest_existing_ancestor(&candidate)?;
        match anchor {
            Some(canon) => {
                if canon == self.root
                    || canon.starts_with(&self.root)
                    || self.extra_roots.iter().any(|extra| canon.starts_with(extra))
                {
                    return Ok(candidate);
                }
                Err(AppError::Filesystem(format!(
                    "path traversal blocked: {} is outside allowed roots",
                    requested.display()
                )))
            }
            // 一个祖先都不存在（连盘根都没有）：证明不了它在范围内 ⇒ 保守拒绝。
            // 现实路径到不了这里（`candidate` 由 `self.root.join(..)` 得来，根必然存在），
            // 但"证明不了就拒绝"必须是默认立场。
            None => Err(AppError::Filesystem(format!(
                "path traversal blocked: {} has no existing ancestor inside allowed roots",
                requested.display()
            ))),
        }
    }

    /// `resolve_for_create` 的祖先探测：最深的**已存在**祖先 canonicalize 后的路径。
    fn deepest_existing_ancestor(candidate: &Path) -> AppResult<Option<PathBuf>> {
        let mut probe = candidate.parent();
        let anchor = loop {
            match probe {
                Some(p) if p.exists() => {
                    break Some(
                        p.canonicalize()
                            .map_err(|e| AppError::Filesystem(e.to_string()))?,
                    )
                }
                Some(p) => probe = p.parent(),
                None => break None,
            }
        };
        Ok(anchor)
    }
}