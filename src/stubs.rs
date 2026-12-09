//! 插件 crate 内部桩模块——提供主 crate 中被 computeruse 引用的公共接口的最小实现。

use crate::common::{AppError, AppResult};

// ─── config 桩 ──────────────────────────────────────────────────

pub struct ConfigCatalog;

impl ConfigCatalog {
    pub fn value_bool(&self, _path: &str, _field: &str) -> Option<bool> { None }
    pub fn value_str(&self, _path: &str, _field: &str) -> Option<String> { None }
    pub fn value_json(&self, _path: &str, _field: &str) -> Option<serde_json::Value> { None }
    pub fn value(&self, _path: &str, _field: &str) -> Option<f64> { None }
}

pub fn load_config() -> AppResult<ConfigCatalog> { Ok(ConfigCatalog) }

// ─── services 桩 ────────────────────────────────────────────────

pub fn ocr_models_dir() -> Option<std::path::PathBuf> { None }

// ─── storage 桩 ─────────────────────────────────────────────────

pub fn data_root() -> AppResult<std::path::PathBuf> {
    let dir = std::env::current_dir()
        .map_err(|e| AppError::Filesystem(e.to_string()))?
        .join("data");
    std::fs::create_dir_all(&dir).map_err(|e| AppError::Filesystem(e.to_string()))?;
    Ok(dir)
}

// ─── utils::llmflow_common::text 桩 ────────────────────────────

pub mod llmflow_common {
    pub mod text {
        /// 字符安全截断（与主 crate truncate_chars_with 语义一致）。
        pub fn truncate_chars_with(s: &str, max_chars: usize, suffix: &str) -> String {
            let chars: Vec<char> = s.chars().collect();
            if chars.len() <= max_chars {
                s.to_owned()
            } else {
                let truncated: String = chars[..max_chars].iter().collect();
                format!("{truncated}{suffix}")
            }
        }
    }
}

// ─── utils::websearch::browser 桩 ──────────────────────────────

pub mod websearch {
    pub mod browser {
        pub enum FetchKind {
            Eval(String),
        }

        /// 提交 fetch 请求的桩——返回一个永远不会发送数据的 channel。
        pub fn submit_fetch_kind(
            _url: &str,
            _kind: FetchKind,
        ) -> crate::common::AppResult<std::sync::mpsc::Receiver<String>> {
            let (_tx, rx) = std::sync::mpsc::channel();
            Ok(rx)
        }
    }
}