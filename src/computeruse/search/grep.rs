//! 内嵌 rg 搜索引擎：grep_search 主流程、Searcher/matcher 构造与报告生成。
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Instant,
};

use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{MmapChoice, SearcherBuilder};
use ignore::{WalkBuilder, WalkState};

use crate::common::{AppError, AppResult};

use super::fancy::MatchSink;
use super::filters::{
    CompiledGlob, compile_glob, file_type_globs, glob_matches, is_binary_file, looks_like_glob,
    regex_escape,
};
use super::types::{SearchOptions, SearchOutput, SearchReport};

/// 一次搜索内共享的遍历上下文（walker 回调按引用捕获）。
struct WalkCtx<'a> {
    opts: &'a SearchOptions,
    matcher: &'a RegexMatcher,
    filter: &'a TargetFilter<'a>,
    matched: &'a AtomicUsize,
    truncated: &'a AtomicBool,
    files_found: &'a AtomicUsize,
    max_matches: usize,
    results: &'a Mutex<Vec<(String, usize, String)>>,
}

/// 逐文件过滤条件（大小 / 二进制 / 垃圾目录 / glob / 语言类型）。
struct TargetFilter<'a> {
    root: &'a Path,
    opts: &'a SearchOptions,
    extra_globs: &'a [CompiledGlob],
    type_globs: &'a Option<Vec<CompiledGlob>>,
}

impl TargetFilter<'_> {
    fn accept(&self, path: &Path) -> bool {
        // 文件大小限制（--max-filesize，bytes）。
        if let Some(limit) = self.opts.max_filesize {
            if let Ok(meta) = std::fs::metadata(path) {
                if meta.len() > limit {
                    return false;
                }
            }
        }
        // 二进制文件过滤（默认开启）。
        if self.opts.skip_binary && is_binary_file(path) {
            return false;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name == ".git" || name == "target" || name == "node_modules" {
            return false;
        }
        if let Some(glob) = &self.opts.glob {
            if !glob_matches(path, glob, self.root) {
                return false;
            }
        }
        if !self.extra_globs.is_empty()
            && !self.extra_globs.iter().any(|g| g.is_match(path, self.root))
        {
            return false;
        }
        if let Some(type_globs) = self.type_globs {
            if !type_globs.is_empty() && !type_globs.iter().any(|g| g.is_match(path, self.root)) {
                return false;
            }
        }
        true
    }
}

/// 解析搜索目标路径并校验存在性。
fn resolve_target(root: &Path, opts: &SearchOptions) -> AppResult<PathBuf> {
    let target = match &opts.path {
        Some(relative) if !relative.is_empty() => root.join(relative),
        _ => root.to_path_buf(),
    };
    if !target.exists() {
        return Err(AppError::Filesystem(format!(
            "搜索路径不存在：{}",
            target.display()
        )));
    }
    Ok(target)
}

/// 语言类型过滤 glob（-t）预编译 + globs 列表（-g）。
fn compile_filters(opts: &SearchOptions) -> (Option<Vec<CompiledGlob>>, Vec<CompiledGlob>) {
    let type_globs = opts
        .file_type
        .as_deref()
        .and_then(file_type_globs)
        .map(|gs| gs.into_iter().map(compile_glob).collect::<Vec<_>>());
    let extra_globs = opts
        .globs
        .iter()
        .map(|g| compile_glob(g))
        .collect::<Vec<_>>();
    (type_globs, extra_globs)
}

/// 单文件：直接搜索。
fn search_single_file(
    opts: &SearchOptions,
    matcher: &RegexMatcher,
    target: &Path,
    started: Instant,
    truncated: &AtomicBool,
    max_matches: usize,
) -> AppResult<SearchReport> {
    let mut sink = MatchSink {
        lines: Vec::new(),
        structured: Vec::new(),
        matched: 0,
        max_matches,
        output: opts.output,
        truncated: false,
        current_file: Some(target.to_path_buf()),
    };
    let mut searcher = new_searcher(opts);
    searcher
        .search_path(matcher, target, &mut sink)
        .map_err(search_error)?;
    let matched_count = sink.matched;
    let files_count = usize::from(matched_count > 0);
    Ok(finish_report(
        opts,
        sink.lines,
        sink.structured,
        matched_count,
        files_count,
        started,
        truncated.load(Ordering::Relaxed),
    ))
}

/// 目录：ignore::WalkBuilder + gitignore 剪枝。
fn build_walker(opts: &SearchOptions, target: &Path) -> WalkBuilder {
    let mut walker = WalkBuilder::new(target);
    if opts.use_gitignore {
        // 非 git 仓库也读取 .gitignore/.ignore（require_git=false），否则普通目录树不生效。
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
    if opts.follow_symlinks {
        walker.follow_links(true);
    }
    if let Some(depth) = opts.max_depth {
        walker.max_depth(Some(depth));
    }
    if let Some(filesize) = opts.max_filesize {
        use ignore::overrides::OverrideBuilder;
        // ignore 的 max_filesize 作用域是每个文件，用过滤器实现更直接；
        // 这里采用标准做法：不通过 WalkBuilder，而在遍历回调里判断文件大小。
        let _ = filesize;
        let _ = OverrideBuilder::new(target);
    }
    walker.threads(if opts.parallel {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
    } else {
        1
    });
    walker
}

/// 新建一个空 sink（每文件一个）。
fn new_sink(opts: &SearchOptions, max_matches: usize, path: &Path) -> MatchSink {
    MatchSink {
        lines: Vec::new(),
        structured: Vec::new(),
        matched: 0,
        max_matches,
        output: opts.output,
        truncated: false,
        current_file: Some(path.to_path_buf()),
    }
}

/// 并行遍历 + 逐文件搜索。
fn run_parallel(walker: WalkBuilder, ctx: &WalkCtx<'_>) {
    walker.build_parallel().run(|| {
        let matched = ctx.matched;
        let truncated = ctx.truncated;
        let files_found = ctx.files_found;
        let matcher = ctx.matcher.clone();
        let opts = ctx.opts;
        let filter = ctx.filter;
        let max_matches = ctx.max_matches;
        let results = ctx.results;
        Box::new(move |entry| {
            if truncated.load(Ordering::Relaxed) {
                return WalkState::Quit;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => return WalkState::Continue,
            };
            let path = entry.path();
            if !path.is_file() || !filter.accept(path) {
                return WalkState::Continue;
            }
            let mut sink = new_sink(opts, max_matches, path);
            let mut searcher = new_searcher(opts);
            let _ = searcher.search_path(&matcher, path, &mut sink);
            files_found.fetch_add(1, Ordering::Relaxed);
            let mut collected = results.lock().unwrap();
            match opts.output {
                SearchOutput::Matches => collected.extend(sink.structured),
                SearchOutput::Files | SearchOutput::Count => {
                    matched.fetch_add(sink.matched, Ordering::Relaxed);
                }
                SearchOutput::Json => collected.extend(sink.structured),
            }
            if matched.load(Ordering::Relaxed) >= max_matches {
                truncated.store(true, Ordering::Relaxed);
                return WalkState::Quit;
            }
            WalkState::Continue
        })
    });
}

/// 串行遍历 + 逐文件搜索。
fn run_serial(walker: WalkBuilder, ctx: &WalkCtx<'_>) {
    for result in walker.build() {
        if ctx.truncated.load(Ordering::Relaxed) {
            break;
        }
        let entry = match result {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        let path = entry.path();
        if !path.is_file() || !ctx.filter.accept(path) {
            continue;
        }
        let mut sink = new_sink(ctx.opts, ctx.max_matches, path);
        let mut searcher = new_searcher(ctx.opts);
        let _ = searcher.search_path(ctx.matcher, path, &mut sink);
        ctx.files_found.fetch_add(1, Ordering::Relaxed);
        match ctx.opts.output {
            SearchOutput::Matches | SearchOutput::Json => {
                ctx.results.lock().unwrap().extend(sink.structured)
            }
            SearchOutput::Files | SearchOutput::Count => {
                ctx.matched.fetch_add(sink.matched, Ordering::Relaxed);
            }
        }
    }
}

/// 目录遍历结束后汇总生成报告。
fn finish_dir_report(
    opts: &SearchOptions,
    results: Mutex<Vec<(String, usize, String)>>,
    files_found: &AtomicUsize,
    matched: &AtomicUsize,
    truncated: &AtomicBool,
    max_matches: usize,
    started: Instant,
) -> SearchReport {
    let mut structured = results.into_inner().unwrap_or_default();
    if opts.sort {
        structured.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    }
    structured.truncate(max_matches);
    let matched_count = match opts.output {
        SearchOutput::Matches | SearchOutput::Json => structured.len(),
        _ => matched.load(Ordering::Relaxed),
    };
    let lines = structured
        .iter()
        .map(|(path, line, content)| format!("{path}:{line}:{content}"))
        .collect();
    let files_count = files_found.load(Ordering::Relaxed);
    finish_report(
        opts,
        lines,
        structured,
        matched_count,
        files_count,
        started,
        truncated.load(Ordering::Relaxed),
    )
}

/// 目录遍历 + 汇总报告（单文件分支之外的主流程后半段）。
fn search_tree(
    root: &Path,
    opts: &SearchOptions,
    matcher: &RegexMatcher,
    target: &Path,
    type_globs: Option<Vec<CompiledGlob>>,
    extra_globs: Vec<CompiledGlob>,
    matched: &Arc<AtomicUsize>,
    truncated: &Arc<AtomicBool>,
    max_matches: usize,
    started: Instant,
) -> AppResult<SearchReport> {
    let walker = build_walker(opts, target);
    let filter = TargetFilter {
        root,
        opts,
        extra_globs: &extra_globs,
        type_globs: &type_globs,
    };
    let results: Mutex<Vec<(String, usize, String)>> = Mutex::new(Vec::new());
    let files_found = Arc::new(AtomicUsize::new(0));
    let ctx = WalkCtx {
        opts,
        matcher,
        filter: &filter,
        matched,
        truncated,
        files_found: &files_found,
        max_matches,
        results: &results,
    };
    if opts.parallel {
        run_parallel(walker, &ctx);
    } else {
        run_serial(walker, &ctx);
    }
    Ok(finish_dir_report(
        opts,
        results,
        &files_found,
        matched,
        truncated,
        max_matches,
        started,
    ))
}

/// 内嵌 rg 引擎搜索。`root` 为项目根（须已 PathScope 校验）。
pub fn grep_search(root: &Path, opts: &SearchOptions) -> AppResult<SearchReport> {
    let started = Instant::now();
    let matcher = build_regex_matcher(opts)?;

    let matched = Arc::new(AtomicUsize::new(0));
    let truncated = Arc::new(AtomicBool::new(false));
    let max_matches = opts.max_matches.max(1);

    let target = resolve_target(root, opts)?;
    let (type_globs, extra_globs) = compile_filters(opts);

    // 单文件：直接搜索。
    if target.is_file() {
        return search_single_file(opts, &matcher, &target, started, &truncated, max_matches);
    }

    search_tree(
        root,
        opts,
        &matcher,
        &target,
        type_globs,
        extra_globs,
        &matched,
        &truncated,
        max_matches,
        started,
    )
}

/// A-25：按 opts 构造 Searcher（multiline/context/invert/only_matching 支持）。
fn new_searcher(opts: &SearchOptions) -> grep_searcher::Searcher {
    let mut builder = SearcherBuilder::new();
    builder
        .line_number(true)
        .memory_map(unsafe { MmapChoice::auto() });
    if opts.multiline {
        builder.multi_line(true);
    }
    if opts.context_lines > 0 {
        builder
            .before_context(opts.context_lines)
            .after_context(opts.context_lines);
    }
    if opts.invert_match {
        builder.invert_match(true);
    }
    // A-25 only_matching：grep-searcher 0.1.x 不支持该方法，跳过（仅 JSON/replace 输出层实现此语义）。
    builder.build()
}

/// 组合多模式（-e 语义，OR）。literal 时对各模式逐一转义。
fn combine_patterns(opts: &SearchOptions) -> AppResult<String> {
    let mut combined = Vec::new();
    if !opts.pattern.is_empty() {
        combined.push(if opts.literal {
            regex_escape(&opts.pattern)
        } else {
            opts.pattern.clone()
        });
    }
    for pat in &opts.patterns {
        if !pat.is_empty() {
            combined.push(if opts.literal {
                regex_escape(pat)
            } else {
                pat.clone()
            });
        }
    }
    if combined.is_empty() {
        return Err(AppError::InvalidConfiguration {
            path: "file_search.pattern".to_owned(),
            reason: "搜索模式不能为空（pattern 或 patterns 至少提供其一）".to_owned(),
        });
    }
    // 多模式以 (?:p1)|(?:p2) 组合（逐项脱裸分组，避免顶层 | 优先级污染）。
    Ok(combined
        .into_iter()
        .map(|p| format!("(?:{p})"))
        .collect::<Vec<_>>()
        .join("|"))
}

/// A-25：按 engine + 多模式 + literal 构建 matcher（返回具体类型，避免 dyn Matcher trait 对象复杂性）。
fn build_regex_matcher(opts: &SearchOptions) -> AppResult<RegexMatcher> {
    let joined = combine_patterns(opts)?;

    let mut builder = RegexMatcherBuilder::new();
    builder
        .case_smart(!opts.case_sensitive)
        .case_insensitive(opts.case_sensitive)
        .line_terminator(Some(b'\n'));
    let matcher = builder.build(&joined).map_err(|error| {
        // A-24 修复：正则无效时识别 glob 文件模式（如 *.md），给明确纠正引导。
        let hint = if looks_like_glob(&joined) {
            ". 看起来是 glob 文件模式（如 *.md）：glob 应放入 glob/globs 参数做文件过滤，pattern 应填内容搜索正则；或设置 literal=true。若需环视/反向引用请设 engine=fancy".to_owned()
        } else {
            "（如需字面量请设置 literal=true；若需环视/反向引用请设 engine=fancy）".to_owned()
        };
        AppError::InvalidConfiguration {
            path: "file_search.pattern".to_owned(),
            reason: format!("正则无效：{error}{hint}"),
        }
    })?;
    Ok(matcher)
}

/// A-25：判断是否包含 fancy 专属语法（环视/反向引用），auto 引擎据此自动切换。
#[allow(dead_code)]
fn needs_fancy(pattern: &str) -> bool {
    pattern.contains("(?=")
        || pattern.contains("(?!")
        || pattern.contains("(?<=")
        || pattern.contains("(?<!")
        || pattern.contains("\\1")
        || pattern.contains("\\2")
        || pattern.contains("\\k<")
}

fn finish_report(
    opts: &SearchOptions,
    lines: Vec<String>,
    structured: Vec<(String, usize, String)>,
    matched: usize,
    files: usize,
    started: Instant,
    truncated: bool,
) -> SearchReport {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let head = format!(
        "匹配 {} 处 / 文件 {} 个 / 用时 {}ms{}",
        matched,
        files,
        elapsed_ms,
        if truncated { " / 已截断" } else { "" }
    );
    let body = match opts.output {
        SearchOutput::Count | SearchOutput::Files => Vec::new(),
        SearchOutput::Matches => lines,
        SearchOutput::Json => {
            // A-25：结构化 JSON 输出（每条 `{"path":..,"line":..,"content":..}`）。
            structured
                .iter()
                .map(|(path, line, content)| {
                    serde_json::json!({ "path": path, "line": line, "content": content })
                        .to_string()
                })
                .collect()
        }
    };
    let text = if body.is_empty() {
        head
    } else {
        format!("{head}\n{}", body.join("\n"))
    };
    SearchReport {
        text,
        matched,
        files,
        elapsed_ms,
        truncated,
        matches: structured,
    }
}

pub(super) fn search_error(error: impl std::fmt::Display) -> AppError {
    AppError::Storage(format!("搜索失败：{error}"))
}
