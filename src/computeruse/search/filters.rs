//! 文件过滤：glob 匹配、语言类型映射、正则转义与二进制嗅探。
use std::path::Path;

pub(super) fn glob_matches(path: &Path, glob: &str, root: &Path) -> bool {
    let relative = path.strip_prefix(root).unwrap_or(path);
    let pattern = glob.trim();
    if let Ok(glob_matcher) = globset::Glob::new(pattern).map(|g| g.compile_matcher()) {
        if glob_matcher.is_match(relative) {
            return true;
        }
        if let Some(name) = relative.file_name() {
            if glob_matcher.is_match(name) {
                return true;
            }
        }
    }
    false
}

/// A-25：预编译 glob（含 basename 匹配），供 globs 列表与 file_type 过滤复用。
pub(super) struct CompiledGlob {
    matcher: globset::GlobMatcher,
}

pub(super) fn compile_glob(pattern: &str) -> CompiledGlob {
    CompiledGlob {
        matcher: globset::Glob::new(pattern)
            .map(|g| g.compile_matcher())
            .unwrap_or_else(|_| globset::Glob::new("**/*").unwrap().compile_matcher()),
    }
}

impl CompiledGlob {
    pub(super) fn is_match(&self, path: &Path, root: &Path) -> bool {
        let relative = path.strip_prefix(root).unwrap_or(path);
        if self.matcher.is_match(relative) {
            return true;
        }
        relative
            .file_name()
            .map(|name| self.matcher.is_match(name))
            .unwrap_or(false)
    }
}

/// A-25：语言类型 → 扩展名 glob 表（-t/--type 语义，内置映射，与 rg --type 等价子集）。
pub(super) fn file_type_globs(name: &str) -> Option<Vec<&'static str>> {
    let list: &[&str] = match name {
        "rust" => &["*.rs"],
        "js" => &["*.js", "*.jsx", "*.mjs"],
        "ts" => &["*.ts", "*.tsx"],
        "py" => &["*.py"],
        "md" => &["*.md"],
        "json" => &["*.json"],
        "toml" => &["*.toml"],
        "yaml" => &["*.yml", "*.yaml"],
        "sql" => &["*.sql"],
        "html" => &["*.html", "*.htm"],
        "css" => &["*.css"],
        "go" => &["*.go"],
        "java" => &["*.java"],
        "c" => &["*.c", "*.h"],
        "cpp" => &["*.cpp", "*.hpp", "*.cc"],
        _ => return None,
    };
    Some(list.to_vec())
}

pub(super) fn regex_escape(pattern: &str) -> String {
    let mut escaped = String::with_capacity(pattern.len());
    for ch in pattern.chars() {
        if r".*+?()|[]{}^$\\".contains(ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// A-24 修复：判断 pattern 是否更像 glob 文件模式（含 `*`/`?` 通配符），用于正则编译失败时的纠正引导。
pub(super) fn looks_like_glob(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

/// 二进制文件扩展名黑名单（小写匹配）。
const BINARY_EXTENSIONS: &[&str] = &[
    // 可执行文件
    "exe", "dll", "so", "dylib", "bin", "msi", "app", // 归档/压缩
    "zip", "tar", "gz", "bz2", "xz", "7z", "rar", "zst", "lz4", // 图片
    "png", "jpg", "jpeg", "gif", "bmp", "ico", "webp", "tiff", "tif", "svg", "heic", "heif",
    "avif", // 音视频
    "mp3", "mp4", "avi", "mkv", "mov", "wmv", "flac", "wav", "ogg", "aac", "webm",
    // 字体
    "ttf", "otf", "woff", "woff2", "eot", // PDF/Office
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods",
    // 数据库/二进制数据
    "db", "sqlite", "sqlite3", "pdb", "wasm", // 编译产物
    "o", "obj", "lib", "a", "rlib", "rmeta", "pdb", // 其他
    "class", "pyc", "pyo", "jar", "war", "ear",
];

/// 二进制文件内容嗅探：检查前 512 字节是否包含 null 字节或高密度不可打印字符。
/// 与 ripgrep 的 `binary Detection` 逻辑一致。
fn is_binary_content(path: &Path) -> bool {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return false, // 无法打开则放过，让后续搜索处理
    };
    let mut buf = [0u8; 512];
    let n = std::io::BufReader::new(file).read(&mut buf).unwrap_or(0);
    if n == 0 {
        return false; // 空文件不是二进制
    }
    // r35: 字节数组切片（非字符串），无字符边界 panic
    let sample = &buf[..n];
    // 快速检测：前 8 字节含 null → 可执行/编译产物
    // r35: 字节数组切片（非字符串），无字符边界 panic
    if sample[..sample.len().min(8)].contains(&0) {
        return true;
    }
    // 统计 null 字节和不可打印控制字符（\x00-\x08, \x0E-\x1A, \x1C-\x1F）比例
    let null_count = sample.iter().filter(|&&b| b == 0).count();
    if null_count > 0 {
        return true;
    }
    let non_printable = sample
        .iter()
        .filter(|&&b| b < 0x20 && b != b'\n' && b != b'\r' && b != b'\t')
        .count();
    // 超过 10% 不可打印字符 → 二进制
    non_printable * 10 > sample.len()
}

/// 判断文件是否为二进制（扩展名 + 内容嗅探）。
pub(super) fn is_binary_file(path: &Path) -> bool {
    // 1. 扩展名快速判断
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let lower = ext.to_ascii_lowercase();
        if BINARY_EXTENSIONS.contains(&lower.as_str()) {
            return true;
        }
    }
    // 2. 内容嗅探（对无扩展名或非常见扩展名的文件）
    is_binary_content(path)
}
