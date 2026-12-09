//! 文件元信息列表（l_fs_list）：类型、遍历统计与格式化输出。
use std::collections::HashMap;

use crate::common::AppResult;

// ─── 文件元信息列表（l_fs_list）──────────────────────────────

/// 单个文件的元信息。
#[derive(Debug, Clone, serde::Serialize)]
pub struct FileMeta {
    /// 相对项目根的路径
    pub path: String,
    /// 扩展名（小写，无扩展名时为空串）
    pub ext: String,
    /// 文件大小（字节）
    pub size: u64,
    /// 最后修改时间（Unix timestamp，秒）
    pub modified: u64,
    /// 创建时间（Unix timestamp，秒；Windows 有效，Linux 可能与 modified 相同）
    pub created: u64,
    /// 是否为目录
    pub is_dir: bool,
}

/// 文件列表选项。
#[derive(Debug, Clone)]
pub struct ListFilesOptions {
    /// 搜索根目录
    pub root: std::path::PathBuf,
    /// 子路径过滤（相对 root，如 "src/" 只列出 src 下文件）
    pub sub_path: Option<String>,
    /// 扩展名过滤（如 "rs" 只列出 .rs 文件）
    pub ext_filter: Option<String>,
    /// glob 过滤（如 "*.rs"、"src/**/*.ts"）
    pub glob: Option<String>,
    /// 是否包含隐藏文件
    pub hidden: bool,
    /// 是否遵守 .gitignore
    pub use_gitignore: bool,
    /// 最大深度
    pub max_depth: Option<usize>,
    /// 最大返回条数
    pub max_files: usize,
    /// 排序方式：path / modified / size
    pub sort: String,
    /// 只返回统计摘要（文件数、总大小、扩展名分布），不返回文件列表
    pub stats_only: bool,
    /// 分页偏移（从第 N 个文件开始返回，配合 max_files 实现分页）
    pub offset: usize,
}

impl Default for ListFilesOptions {
    fn default() -> Self {
        Self {
            root: std::path::PathBuf::new(),
            sub_path: None,
            ext_filter: None,
            glob: None,
            hidden: false,
            use_gitignore: true,
            max_depth: None,
            max_files: 500,
            sort: "path".to_owned(),
            stats_only: false,
            offset: 0,
        }
    }
}

/// 文件列表统计摘要（stats_only 模式返回）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct FileListStats {
    /// 总文件数
    pub total_files: usize,
    /// 总大小（字节）
    pub total_size: u64,
    /// 按扩展名分布（ext -> { count, total_size }）
    pub by_extension: Vec<ExtStats>,
    /// 当前过滤条件下的文件数
    pub filtered_files: usize,
    /// 建议分批次数（基于 max_files）
    pub suggested_pages: usize,
}

/// 单个扩展名的统计。
#[derive(Debug, Clone, serde::Serialize)]
pub struct ExtStats {
    pub ext: String,
    pub count: usize,
    pub total_size: u64,
}

/// 遍历配置（walker + 预编译过滤条件）。
struct ListPrepared {
    walker: ignore::WalkBuilder,
    compiled_glob: Option<globset::GlobMatcher>,
    sub_prefix: String,
    ext_filter: Option<String>,
    max_files: usize,
}

/// 构造 walker（gitignore / hidden / 深度 / 线程数）。
fn build_list_walker(opts: &ListFilesOptions) -> ignore::WalkBuilder {
    use ignore::WalkBuilder;

    let mut walker = WalkBuilder::new(&opts.root);
    if opts.use_gitignore {
        walker.require_git(false);
        walker.standard_filters(true);
    } else {
        walker.git_ignore(false);
        walker.git_global(false);
        walker.git_exclude(false);
        walker.hidden(false);
        walker.ignore(false);
    }
    if opts.hidden {
        walker.hidden(true);
    }
    if let Some(depth) = opts.max_depth {
        walker.max_depth(Some(depth));
    }
    walker.threads(
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4),
    );
    walker
}

/// 构造 walker 并预编译过滤条件。
fn prepare_list(opts: &ListFilesOptions) -> ListPrepared {
    let walker = build_list_walker(opts);

    // 预编译 glob
    let compiled_glob = opts
        .glob
        .as_deref()
        .and_then(|g| globset::Glob::new(g).ok())
        .map(|g| g.compile_matcher());

    // 子路径前缀
    let sub_prefix = opts
        .sub_path
        .as_deref()
        .map(|s| {
            let normalized = s.replace('\\', "/");
            normalized
                .trim_start_matches('/')
                .trim_end_matches('/')
                .to_owned()
        })
        .unwrap_or_default();

    let ext_filter = opts.ext_filter.as_deref().map(|e| e.to_ascii_lowercase());
    ListPrepared {
        walker,
        compiled_glob,
        sub_prefix,
        ext_filter,
        max_files: opts.max_files.max(1),
    }
}

/// 相对路径（统一为 `/` 分隔）。
fn rel_path(root: &std::path::Path, path: &std::path::Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 文件扩展名（小写；无扩展名为空串）。
fn file_ext(path: &std::path::Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// 子路径前缀过滤。
fn sub_passes(rel: &str, sub_prefix: &str) -> bool {
    sub_prefix.is_empty() || rel.starts_with(sub_prefix)
}

/// glob 过滤（相对路径或 basename 命中其一即可）。
fn glob_passes(
    path: &std::path::Path,
    root: &std::path::Path,
    matcher: &Option<globset::GlobMatcher>,
) -> bool {
    let Some(matcher) = matcher else {
        return true;
    };
    let relative = path.strip_prefix(root).unwrap_or(path);
    matcher.is_match(relative)
        || path
            .file_name()
            .map(|n| matcher.is_match(n))
            .unwrap_or(false)
}

/// 读取文件大小与 mtime/ctime（Unix 秒；读不到取 0）。
fn read_meta(path: &std::path::Path) -> (u64, u64, u64) {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let (modified, created) = meta
        .map(|m| {
            let mod_ts = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let cre_ts = m
                .created()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(mod_ts);
            (mod_ts, cre_ts)
        })
        .unwrap_or((0, 0));
    (size, modified, created)
}

/// 统计扩展名分布（空扩展名记为 `(无扩展名)`）。
fn bump_ext_stat(ext_map: &mut HashMap<String, (usize, u64)>, ext: &str, size: u64) {
    let key = if ext.is_empty() {
        "(无扩展名)".to_owned()
    } else {
        ext.to_owned()
    };
    let entry = ext_map.entry(key).or_insert((0, 0));
    entry.0 += 1;
    entry.1 += size;
}

/// 遍历全部匹配文件（不提前 break，以支持 stats 和 offset）。
fn collect_files(
    opts: &ListFilesOptions,
    prepared: &ListPrepared,
) -> (Vec<FileMeta>, HashMap<String, (usize, u64)>) {
    let mut all_files: Vec<FileMeta> = Vec::new();
    let mut ext_map: HashMap<String, (usize, u64)> = HashMap::new();

    for entry in prepared.walker.build() {
        let entry = match entry {
            Ok(e) => e,
            Err(_) => continue,
        };
        let path = entry.path();
        if !path.is_file() {
            continue;
        }

        // 相对路径 + 子路径过滤
        let rel = rel_path(&opts.root, path);
        if !sub_passes(&rel, &prepared.sub_prefix) {
            continue;
        }

        // 扩展名过滤
        let ext = file_ext(path);
        if let Some(ref target) = prepared.ext_filter {
            if ext != *target {
                continue;
            }
        }

        // glob 过滤
        if !glob_passes(path, &opts.root, &prepared.compiled_glob) {
            continue;
        }

        // 收集元信息 + 统计扩展名分布
        let (size, modified, created) = read_meta(path);
        bump_ext_stat(&mut ext_map, &ext, size);
        all_files.push(FileMeta {
            path: rel,
            ext,
            size,
            modified,
            created,
            is_dir: false,
        });
    }
    (all_files, ext_map)
}

/// 排序（modified / size 降序，默认 path 升序）。
fn sort_files(all_files: &mut [FileMeta], sort: &str) {
    use std::cmp::Reverse;
    match sort {
        "modified" => all_files.sort_by_key(|f| Reverse(f.modified)),
        "size" => all_files.sort_by_key(|f| Reverse(f.size)),
        _ => all_files.sort_by_key(|f| f.path.clone()),
    }
}

/// stats_only 模式：由已收集文件生成统计摘要。
fn build_stats(
    all_files: &[FileMeta],
    ext_map: HashMap<String, (usize, u64)>,
    total_files: usize,
    max_files: usize,
) -> ListFilesResult {
    use std::cmp::Reverse;
    let total_size = all_files.iter().map(|f| f.size).sum();
    let mut by_ext: Vec<ExtStats> = ext_map
        .into_iter()
        .map(|(ext, (count, total_size))| ExtStats {
            ext,
            count,
            total_size,
        })
        .collect();
    by_ext.sort_by_key(|e| Reverse(e.total_size));

    ListFilesResult::Stats(FileListStats {
        total_files,
        total_size,
        by_extension: by_ext,
        filtered_files: total_files,
        suggested_pages: total_files.div_ceil(max_files),
    })
}

/// 列出项目文件及元信息（创建/修改时间、大小、扩展名）。
/// 支持 `stats_only`（只返回统计摘要）和 `offset`（分页偏移）。
pub fn list_files_with_meta(opts: &ListFilesOptions) -> AppResult<ListFilesResult> {
    let prepared = prepare_list(opts);
    let (mut all_files, ext_map) = collect_files(opts, &prepared);
    let total_files = all_files.len();
    sort_files(&mut all_files, &opts.sort);

    // stats_only 模式：返回统计摘要
    if opts.stats_only {
        return Ok(build_stats(
            &all_files,
            ext_map,
            total_files,
            prepared.max_files,
        ));
    }

    // 分页模式：应用 offset + max_files
    let paged: Vec<FileMeta> = all_files
        .into_iter()
        .skip(opts.offset)
        .take(prepared.max_files)
        .collect();

    Ok(ListFilesResult::Page {
        files: paged,
        total: total_files,
        offset: opts.offset,
        max_files: prepared.max_files,
    })
}

/// 文件列表结果（分页或统计）。
pub enum ListFilesResult {
    /// 分页结果
    Page {
        files: Vec<FileMeta>,
        total: usize,
        offset: usize,
        max_files: usize,
    },
    /// 统计摘要
    Stats(FileListStats),
}

/// 将文件列表结果格式化为文本输出（供 MCP 工具返回）。
pub fn format_list_files_result(result: &ListFilesResult, root: &str) -> String {
    match result {
        ListFilesResult::Page {
            files,
            total,
            offset,
            max_files: _,
        } => {
            if files.is_empty() {
                return format!("目录: {root}\n未找到文件。");
            }
            let total_size: u64 = files.iter().map(|f| f.size).sum();
            let end = offset + files.len();
            let mut lines = Vec::with_capacity(files.len() + 3);
            lines.push(format!("目录: {root}"));
            lines.push(format!(
                "文件 {offset}-{end} / 共 {total} 个，当前页 {} 个，总大小 {}",
                files.len(),
                format_size(total_size)
            ));
            for f in files {
                let mod_time = format_timestamp(f.modified);
                let ext_display = if f.ext.is_empty() {
                    "无扩展名".to_owned()
                } else {
                    format!(".{}", f.ext)
                };
                lines.push(format!(
                    "{}\t{}\t{}\t{}",
                    format_size(f.size),
                    mod_time,
                    ext_display,
                    f.path
                ));
            }
            lines.join("\n")
        }
        ListFilesResult::Stats(stats) => format_file_stats(stats, root),
    }
}

/// 将统计摘要格式化为文本输出。
pub fn format_file_stats(stats: &FileListStats, root: &str) -> String {
    let mut lines = Vec::with_capacity(stats.by_extension.len() + 6);
    lines.push(format!("目录: {root}"));
    lines.push("=== 文件统计摘要 ===".to_string());
    lines.push(format!("总文件数: {}", stats.total_files));
    lines.push(format!("总大小: {}", format_size(stats.total_size)));
    lines.push(format!(
        "建议分批: {} 次（每批 {} 个）",
        stats.suggested_pages, 500
    ));
    lines.push(String::new());
    lines.push("按扩展名分布（按大小降序）:".to_owned());
    for ext in &stats.by_extension {
        let ext_display = if ext.ext == "(无扩展名)" {
            ext.ext.clone()
        } else {
            format!(".{}", ext.ext)
        };
        lines.push(format!(
            "  {:<15} {:>6} 个  {:>10}",
            ext_display,
            ext.count,
            format_size(ext.total_size)
        ));
    }
    lines.join("\n")
}

/// 将文件列表结果格式化为 JSON 输出。
pub fn format_list_files_json(result: &ListFilesResult, root: &str) -> String {
    match result {
        ListFilesResult::Page {
            files,
            total,
            offset,
            max_files,
        } => {
            let output = serde_json::json!({
                "directory": root,
                "total": total,
                "offset": offset,
                "max_files": max_files,
                "count": files.len(),
                "files": files,
            });
            serde_json::to_string_pretty(&output).unwrap_or_else(|_| "{}".to_owned())
        }
        ListFilesResult::Stats(stats) => {
            serde_json::to_string_pretty(stats).unwrap_or_else(|_| "{}".to_owned())
        }
    }
}

/// 格式化文件大小。
fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

/// 格式化 Unix 时间戳为人类可读时间（本地时区）。
fn format_timestamp(ts: u64) -> String {
    if ts == 0 {
        return "N/A".to_owned();
    }
    use chrono::{DateTime, Local};
    let dt = DateTime::from_timestamp(ts as i64, 0).unwrap_or_default();
    dt.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string()
}
