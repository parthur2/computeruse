//! 插件 crate 内部公共类型——与主 crate `utils::llmflow_common` 保持兼容的子集。
//! 供 computeruse 模块使用，避免插件 crate 依赖整个主 crate。

use thiserror::Error;

pub type AppResult<T> = Result<T, AppError>;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("invalid configuration at `{path}`: {reason}")]
    InvalidConfiguration { path: String, reason: String },

    #[error("storage error: {0}")]
    Storage(String),

    #[error("webview error: {0}")]
    Webview(String),

    #[error("filesystem error: {0}")]
    Filesystem(String),

    #[error("network error: {message}")]
    Network { message: String, retryable: bool },

    #[error("provider failure: {message}")]
    ProviderFailure { message: String, retryable: bool },
}
