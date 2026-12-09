//! 对外搜索入口 `search_content`（literal 子串语义，对外契约不变）。
use std::path::Path;

use crate::common::AppResult;
use crate::computeruse::SearchResult;

use super::grep::grep_search;
use super::types::{SearchOptions, SearchOutput};

/// 保留的搜索入口：朴素子串语义 → 内嵌 rg（literal 模式），对外契约不变。
pub fn search_content(root: &Path, query: &str) -> AppResult<Vec<SearchResult>> {
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let opts = SearchOptions {
        pattern: query.to_owned(),
        literal: true,
        output: SearchOutput::Matches,
        max_matches: 1000,
        ..SearchOptions::default()
    };
    let report = grep_search(root, &opts)?;
    let results = report
        .matches
        .into_iter()
        .map(|(path, line, content)| SearchResult {
            path,
            line,
            content,
        })
        .collect();
    Ok(results)
}
