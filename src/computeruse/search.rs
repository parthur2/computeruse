//! 全文搜索（A-16）：内嵌 ripgrep 引擎（ignore + grep-searcher + grep-regex）。
//! 并行遍历 + mmap + gitignore 剪枝 + 二进制跳过 + max_matches 短路。

mod content;
mod fancy;
mod filters;
mod grep;
mod list_files;
mod types;

pub use content::search_content;
pub use grep::grep_search;
pub use list_files::{
    ExtStats, FileListStats, FileMeta, ListFilesOptions, ListFilesResult, format_list_files_json,
    format_list_files_result, list_files_with_meta,
};
pub use types::{RegexEngine, SearchOptions, SearchOutput, SearchReport};

#[cfg(test)]
mod tests;
