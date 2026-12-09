//! search 对外数据类型：SearchOutput / RegexEngine / SearchOptions / SearchReport。

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum SearchOutput {
    Matches,
    Files,
    Count,
    /// A-25：结构化 JSON 输出（grep-printer JSONBuilder 语义）。
    Json,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum RegexEngine {
    Auto,
    Regex,
    Fancy,
}

impl RegexEngine {
    pub fn parse(name: &str) -> RegexEngine {
        match name {
            "fancy" => RegexEngine::Fancy,
            "regex" => RegexEngine::Regex,
            _ => RegexEngine::Auto,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchOptions {
    pub path: Option<String>,
    pub glob: Option<String>,
    /// A-25：多模式 `patterns`（-e 语义，OR 匹配）。
    pub patterns: Vec<String>,
    pub pattern: String,
    pub case_sensitive: bool,
    pub literal: bool,
    /// A-25：正则引擎（auto/regex/fancy），fancy 支持环视/反向引用。
    pub engine: RegexEngine,
    /// A-25：反向匹配（-v，行级）。
    pub invert_match: bool,
    /// A-25：上下文行（-A/-B/-C 对称）。
    pub context_lines: usize,
    /// A-25：只输出命中片段（-o）。
    pub only_matching: bool,
    /// A-25：跨行匹配（-U）。
    pub multiline: bool,
    /// A-25：替换预览（--replace）。
    pub replace: Option<String>,
    /// A-25：文件过滤 glob 列表（-g，多个 OR）。
    pub globs: Vec<String>,
    /// A-25：按语言类型过滤（-t）。
    pub file_type: Option<String>,
    /// A-25：文件编码（auto/utf8/gbk/utf16le）。
    pub encoding: Option<String>,
    pub hidden: bool,
    pub use_gitignore: bool,
    pub follow_symlinks: bool,
    pub max_depth: Option<usize>,
    pub max_filesize: Option<u64>,
    pub max_matches: usize,
    /// A-25：结果排序（none/path）。
    pub sort: bool,
    /// A-25：附加统计（--stats）。
    pub stats: bool,
    pub output: SearchOutput,
    pub parallel: bool,
    /// 跳过二进制文件（默认 true）。基于扩展名 + 前 512 字节内容嗅探。
    pub skip_binary: bool,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            path: None,
            glob: None,
            patterns: Vec::new(),
            pattern: String::new(),
            case_sensitive: false,
            literal: false,
            engine: RegexEngine::Auto,
            invert_match: false,
            context_lines: 0,
            only_matching: false,
            multiline: false,
            replace: None,
            globs: Vec::new(),
            file_type: None,
            encoding: None,
            hidden: false,
            use_gitignore: true,
            follow_symlinks: false,
            max_depth: None,
            max_filesize: None,
            max_matches: 100,
            sort: false,
            stats: false,
            output: SearchOutput::Matches,
            parallel: true,
            skip_binary: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SearchReport {
    pub text: String,
    pub matched: usize,
    pub files: usize,
    pub elapsed_ms: u64,
    pub truncated: bool,
    /// Matches 输出下的结构化结果（path, line, content），供 search_content 等结构化消费方使用。
    pub matches: Vec<(String, usize, String)>,
}
