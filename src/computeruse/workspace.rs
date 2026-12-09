use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use crate::{
    common::{AppError, AppResult},
    computeruse::{FileTextMeta, decode_to_string, detect, encode_string, is_binary},
    security::PathScope,
};

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum FileChangeStatus {
    Proposed,
    Applied,
    Rejected,
    Stale,
}

#[derive(Debug, Clone)]
pub struct FileChange {
    pub relative_path: PathBuf,
    pub base_hash: u64,
    pub replacement: String,
    /// 字节级保真编辑（A-16）用的原始字节（GBK/UTF-16 等非 UTF-8 内容无法用 String 无损承载）。
    /// 为空时用 `replacement` 的 UTF-8 字节。
    pub replacement_bytes: Vec<u8>,
    pub status: FileChangeStatus,
    pub is_new_file: bool,
}

pub struct WorkspaceService {
    scope: PathScope,
}

impl WorkspaceService {
    pub fn new(root: &Path) -> AppResult<Self> {
        Ok(Self {
            scope: PathScope::new(root)?,
        })
    }

    /// A-26 P2：会话工作区构造（项目根 + 该项目工作区根清单）。工具在会话绑定工作区时
    /// 以工作区路径为 root，同时放行项目根下的其它工作区。
    pub fn new_with_workspace_roots(
        root: &Path,
        extra_roots: Vec<std::path::PathBuf>,
    ) -> AppResult<Self> {
        Ok(Self {
            scope: PathScope::with_workspace_roots(root, extra_roots)?,
        })
    }

    /// full-access 档：不约束路径（A-22 §5.3）；相对路径按进程 cwd 解析（无项目会话）。
    pub fn new_unrestricted() -> Self {
        Self {
            scope: PathScope::unrestricted(),
        }
    }

    /// full-access 档且存在项目 root：相对路径按项目 root 解析（不校验越界），绝对路径原样。
    pub fn new_unrestricted_with_root(root: &Path) -> Self {
        Self {
            scope: PathScope::unrestricted_with_root(root.to_path_buf()),
        }
    }

    /// 解析请求路径（转发 scope.resolve）：full-access 下不校验，其余模式项目根内校验。
    pub fn resolve(&self, path: &Path) -> AppResult<std::path::PathBuf> {
        self.scope.resolve(path)
    }

    pub fn read(&self, relative_path: &Path) -> AppResult<String> {
        let path = self.scope.resolve(relative_path)?;
        if path.is_dir() {
            let mut entries: Vec<String> = std::fs::read_dir(&path)
                .map_err(filesystem_error)?
                .filter_map(|entry| {
                    entry
                        .ok()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                })
                .collect();
            entries.sort();
            return Ok(format!(
                "目录 {} 下的条目：\n{}",
                relative_path.display(),
                entries.join("\n")
            ));
        }
        fs::read_to_string(path).map_err(filesystem_error)
    }

    /// 字节级读取：返回编码元信息 + 解码文本（解码失败降级 U+FFFD + suspect 标注）。
    pub fn read_text(&self, relative_path: &Path) -> AppResult<(FileTextMeta, String)> {
        let path = self.scope.resolve(relative_path)?;
        if path.is_dir() {
            return Err(AppError::Filesystem(format!(
                "不是文件：{}",
                relative_path.display()
            )));
        }
        let raw = fs::read(&path).map_err(filesystem_error)?;
        let mut meta = detect(&raw);
        let text = decode_to_string(&raw, &meta)?;
        if meta.encoding != "utf-8" && text.contains('\u{FFFD}') {
            meta.suspect = true;
        }
        Ok((meta, text))
    }

    /// 字节级保真替换：只动替换区字节，未触碰字节 100% 不变。`occurrence` 为第 N 次匹配（1 起）。
    /// 解码可疑（suspect）时拒绝，避免字节保真无法保证。
    pub fn edit(
        &self,
        relative_path: &Path,
        old: &str,
        new: &str,
        occurrence: usize,
    ) -> AppResult<FileChange> {
        let (raw, text, meta) = self.read_for_edit(relative_path)?;
        let (byte_start, byte_end) = Self::locate_byte_range(&text, old, occurrence, &meta)?;
        // 新文本按主导换行风格归一化后编码。
        let normalized_new = normalize_newlines(new, &meta.newline);
        let new_bytes = encode_string(&normalized_new, &meta)?;
        let mut replacement =
            Vec::with_capacity(raw.len() - (byte_end - byte_start) + new_bytes.len());
        // r35: 字节数组切片（非字符串），无字符边界 panic
        replacement.extend_from_slice(&raw[..byte_start]);
        replacement.extend_from_slice(&new_bytes);
        // r35: 字节数组切片（非字符串），无字符边界 panic
        replacement.extend_from_slice(&raw[byte_end..]);
        // 乐观并发校验 + FileChange。
        let base_hash = hash_bytes(&raw);
        if hash_bytes(&replacement) == base_hash {
            return Err(AppError::InvalidConfiguration {
                path: "file_edit.edit".to_owned(),
                reason: "替换后内容未变化".to_owned(),
            });
        }
        Ok(FileChange {
            relative_path: relative_path.to_path_buf(),
            base_hash,
            replacement: String::from_utf8_lossy(&replacement).into_owned(),
            replacement_bytes: replacement,
            status: FileChangeStatus::Proposed,
            is_new_file: false,
        })
    }

    /// 读源文件并按 `edit` 的准入条件校验：非目录、非二进制、解码后无可疑替换符。
    fn read_for_edit(&self, relative_path: &Path) -> AppResult<(Vec<u8>, String, FileTextMeta)> {
        let path = self.scope.resolve(relative_path)?;
        if path.is_dir() {
            return Err(AppError::Filesystem(format!(
                "不是文件：{}",
                relative_path.display()
            )));
        }
        let raw = fs::read(&path).map_err(filesystem_error)?;
        if is_binary(&raw) {
            return Err(AppError::InvalidConfiguration {
                path: "file_edit.edit".to_owned(),
                reason: "二进制文件不支持 edit_file".to_owned(),
            });
        }
        let meta = detect(&raw);
        let text = decode_to_string(&raw, &meta)?;
        if meta.encoding != "utf-8" && text.contains('\u{FFFD}') {
            return Err(AppError::InvalidConfiguration {
                path: "file_edit.edit".to_owned(),
                reason: format!(
                    "文件编码可疑（{}），无法保证字节级保真，请用 file_write 整文件重编码",
                    meta.encoding
                ),
            });
        }
        Ok((raw, text, meta))
    }

    /// 在解码文本中定位 old（字符级，段间容忍 \r?\n），映射回原始编码的字节区间。
    /// 非 UTF-8 编码下，解码文本的 UTF-8 字节偏移 ≠ 原始编码字节偏移，
    /// 故用"把 char 前缀按目标编码回编码"得到精确字节偏移。
    /// A-23：old 留空 = 在文件开头插入 new（occurrence 忽略）。
    fn locate_byte_range(
        text: &str,
        old: &str,
        occurrence: usize,
        meta: &FileTextMeta,
    ) -> AppResult<(usize, usize)> {
        let (char_start, char_end) = if old.is_empty() {
            (0, 0)
        } else {
            locate_occurrence(text, old, occurrence)?
        };
        let byte_start_in_text = char_to_byte_offset(text, char_start);
        let byte_end_in_text = char_to_byte_offset(text, char_end);
        let bom_len = bom_byte_len(meta.bom);
        // r35: 边界由字符级/str 方法返回，位于字符边界
        let prefix_bytes = encode_string(&text[..byte_start_in_text], meta)?;
        // r35: 边界由字符级/str 方法返回，位于字符边界
        let prefix_end_bytes = encode_string(&text[..byte_end_in_text], meta)?;
        Ok((bom_len + prefix_bytes.len(), bom_len + prefix_end_bytes.len()))
    }

    /// 应用字节级 edit 生成的 change（写替换后的字节）。与整文件覆写共用 `apply` 的乐观并发语义，
    /// 但 replacement_bytes 为字节保真结果，写前校验 base_hash 一致。
    pub fn apply_edit(&self, change: &mut FileChange) -> AppResult<()> {
        if change.status != FileChangeStatus::Proposed {
            return Err(invalid_change("only proposed changes can be applied"));
        }
        let path = self.scope.resolve(&change.relative_path)?;
        let current = fs::read(&path).map_err(filesystem_error)?;
        if hash_bytes(&current) != change.base_hash {
            change.status = FileChangeStatus::Stale;
            return Ok(());
        }
        let bytes = if change.replacement_bytes.is_empty() {
            change.replacement.as_bytes().to_vec()
        } else {
            change.replacement_bytes.clone()
        };
        fs::write(&path, bytes).map_err(filesystem_error)?;
        change.status = FileChangeStatus::Applied;
        Ok(())
    }

    pub fn propose_write(
        &self,
        relative_path: &Path,
        replacement: String,
    ) -> AppResult<FileChange> {
        let current = self.read(relative_path)?;
        Ok(FileChange {
            relative_path: relative_path.to_path_buf(),
            base_hash: hash(&current),
            replacement,
            replacement_bytes: Vec::new(),
            status: FileChangeStatus::Proposed,
            is_new_file: false,
        })
    }

    pub fn propose_create(
        &self,
        relative_path: &Path,
        replacement: String,
    ) -> AppResult<FileChange> {
        let path = self.scope.resolve_for_create(relative_path)?;
        if path.exists() {
            return Err(invalid_change("new file already exists"));
        }
        Ok(FileChange {
            relative_path: relative_path.to_path_buf(),
            base_hash: 0,
            replacement,
            replacement_bytes: Vec::new(),
            status: FileChangeStatus::Proposed,
            is_new_file: true,
        })
    }

    pub fn apply(&self, change: &mut FileChange) -> AppResult<()> {
        if change.status != FileChangeStatus::Proposed {
            return Err(invalid_change("only proposed changes can be applied"));
        }
        let path = if change.is_new_file {
            self.scope.resolve_for_create(&change.relative_path)?
        } else {
            self.scope.resolve(&change.relative_path)?
        };
        if change.is_new_file {
            if path.exists() {
                change.status = FileChangeStatus::Stale;
                return Ok(());
            }
            fs::create_dir_all(
                path.parent()
                    .ok_or_else(|| invalid_change("new file has no parent"))?,
            )
            .map_err(filesystem_error)?;
        } else {
            let current = fs::read_to_string(&path).map_err(filesystem_error)?;
            if hash(&current) != change.base_hash {
                change.status = FileChangeStatus::Stale;
                return Ok(());
            }
        }
        fs::write(path, &change.replacement).map_err(filesystem_error)?;
        change.status = FileChangeStatus::Applied;
        Ok(())
    }

    pub fn search(&self, relative_path: &Path, query: &str) -> AppResult<Vec<usize>> {
        let content = self.read(relative_path)?;
        Ok(content
            .lines()
            .enumerate()
            .filter_map(|(index, line)| line.contains(query).then_some(index + 1))
            .collect())
    }

    pub fn list_tree(&self) -> AppResult<Vec<FileEntry>> {
        let root = self.scope.root();
        let mut entries = Vec::new();
        collect_entries(root, &mut entries)?;
        entries.sort_by(|a, b| {
            let a_is_dir = a.is_dir;
            let b_is_dir = b.is_dir;
            b_is_dir.cmp(&a_is_dir).then_with(|| a.path.cmp(&b.path))
        });
        Ok(entries)
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct FileEntry {
    pub path: String,
    pub is_dir: bool,
}

fn collect_entries(dir: &Path, entries: &mut Vec<FileEntry>) -> AppResult<()> {
    let read_dir = fs::read_dir(dir).map_err(filesystem_error)?;
    for entry in read_dir {
        let entry = entry.map_err(filesystem_error)?;
        let name = entry.file_name();
        let name = name.to_string_lossy().into_owned();
        if name == ".git" || name == "target" || name == "node_modules" {
            continue;
        }
        let path = entry.path();
        let is_dir = path.is_dir();
        entries.push(FileEntry {
            path: path.to_string_lossy().into_owned(),
            is_dir,
        });
        if is_dir {
            collect_entries(&path, entries)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct SearchResult {
    pub path: String,
    pub line: usize,
    pub content: String,
}

fn hash(value: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}
fn hash_bytes(value: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// 在文本中定位 old 第 `occurrence` 次出现（1 起），返回**字符**区间 [start, end)。
/// 段间容忍 `\r?\n`（即 old 按 \n 切分，每段之间允许可选的 \r）。
fn locate_occurrence(text: &str, old: &str, occurrence: usize) -> AppResult<(usize, usize)> {
    if occurrence == 0 || old.is_empty() {
        return Err(invalid_change("old_string 不能为空且 occurrence 从 1 起"));
    }
    let mut found = 0usize;
    let mut search_from_char = 0usize;
    let chars: Vec<char> = text.chars().collect();
    loop {
        let relative = find_with_crlf_tolerance_chars(&chars, search_from_char, old);
        match relative {
            Some(start_char) => {
                found += 1;
                if found == occurrence {
                    return Ok((start_char, start_char + old.chars().count()));
                }
                search_from_char = start_char + 1;
            }
            None => break,
        }
    }
    Err(AppError::InvalidConfiguration {
        path: "file_edit.edit".to_owned(),
        reason: format!(
            "old_string 匹配次数（{}）不足 occurrence（{occurrence}），请用 grep_search 确认实际出现次数",
            found
        ),
    })
}

/// 在字符序列中从 `from` 起查找 old（段间双向容忍 \r?\n 差异），返回起始字符下标。
/// 双向容忍：
///  - needle 用 LF（\n）、文件是 CRLF（\r\n）：needle 的 \n 匹配文件的 \r，跳过 \r 继续。
///  - needle 用 CRLF（\r\n）、文件是 LF（\n）：needle 的 \r 被跳过，让 \n 去匹配文件的 \n。
fn find_with_crlf_tolerance_chars(haystack: &[char], from: usize, needle: &str) -> Option<usize> {
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() || needle_chars.len() > haystack.len().saturating_sub(from) {
        return None;
    }
    'outer: for start in from..=(haystack.len() - needle_chars.len()) {
        let mut i = 0usize;
        let mut j = 0usize;
        while j < needle_chars.len() {
            let h = haystack[start + i];
            let n = needle_chars[j];
            if h == n {
                i += 1;
                j += 1;
            } else if n == '\n' && h == '\r' {
                // needle 为 LF，文件为 CRLF：跳过文件的 \r，让后续字符继续匹配。
                i += 1;
            } else if n == '\r' && h == '\n' && needle_chars.get(j + 1) == Some(&'\n') {
                // needle 为 CRLF，文件为 LF：跳过 needle 的 \r，让 needle 的 \n 匹配文件的 \n。
                j += 1;
            } else {
                continue 'outer;
            }
        }
        return Some(start);
    }
    None
}

/// 字符下标 → 解码文本中的字节偏移。
fn char_to_byte_offset(text: &str, char_index: usize) -> usize {
    text.char_indices()
        .nth(char_index)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len())
}

/// BOM 的字节长度（decode 已剥离，edit 需回加）。
fn bom_byte_len(bom: Option<&str>) -> usize {
    match bom {
        Some("utf-8") => 3,
        Some("utf-16le") | Some("utf-16be") => 2,
        Some("utf-32le") | Some("utf-32be") => 4,
        _ => 0,
    }
}

/// 新文本按文件主导换行风格归一化：把文本中独立出现的 LF/CRLF 统一为文件风格。
fn normalize_newlines(text: &str, newline: &crate::computeruse::Newline) -> String {
    match newline {
        crate::computeruse::Newline::Crlf => {
            let mut out = String::with_capacity(text.len());
            let mut chars = text.chars().peekable();
            while let Some(ch) = chars.next() {
                match ch {
                    '\r' => {
                        out.push('\r');
                        if chars.peek() == Some(&'\n') {
                            out.push('\n');
                            chars.next();
                        }
                    }
                    '\n' => out.push_str("\r\n"),
                    other => out.push(other),
                }
            }
            out
        }
        crate::computeruse::Newline::Cr => {
            let mut out = String::with_capacity(text.len());
            for ch in text.chars() {
                if ch == '\n' || ch == '\r' {
                    out.push('\r');
                } else {
                    out.push(ch);
                }
            }
            out
        }
        crate::computeruse::Newline::Mixed | crate::computeruse::Newline::Lf => text.to_owned(),
    }
}

fn invalid_change(reason: &str) -> AppError {
    AppError::InvalidConfiguration {
        path: "workspace.file_change".to_owned(),
        reason: reason.to_owned(),
    }
}
fn filesystem_error(error: std::io::Error) -> AppError {
    AppError::Filesystem(error.to_string())
}

#[cfg(test)]
mod tests;
